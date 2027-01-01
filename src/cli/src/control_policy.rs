// ─────────────────────────────────────────────────────────────────────────────
// control_policy.rs — AI-Native CLI + MCP 统一 4 级安全门控与领域工具调度
//
// 安全门控契约:
//   - L0 公开只读: describe_schema (纯本地静态)、system_info、config_read、workflow_approval_status；
//     自动脱敏路径与凭证键；
//   - L1 敏感只读: clipboard_read、ocr_inspect；默认关闭 (`E_L1_DISABLED`)，强制秘钥与密码管理器
//     硬过滤 (`t3k_protocol::filter_l1_sensitive_entry`)；
//   - L2 受控写入: config_write (gui_only 拒绝 `E_GUI_ONLY_PROTECTED`、`--dry-run` 预览 diff +
//     `config.rollback.<seq>.json` 快照提示)、config_rollback、todo_manage、capture_control、window_manage；
//   - L3 高危动作: workflow_propose 严禁阻塞或自动执行，始终非阻塞返回 `pending_approval` + `draftId`。
// ─────────────────────────────────────────────────────────────────────────────

use crate::config::LoadedCliConfig;
use crate::control_transport::{ensure_host_online_or_launch, HostControlTransport};
use crate::json::{parse_json, JsonValue};
use crate::pipe_client::SearchBackend;
use crate::service_api::{
    execute_content_search, execute_file_search, execute_index_status, ApiError, ClientSource,
    ContentSearchParams, FileSearchParams,
};
use crate::todo_store::{
    AddTaskRequest, CliTodoStore, TaskQueryFilter, TaskStatusFilter, UpdateTaskPatch,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use t3k_protocol::{
    describe_schema, filter_l1_sensitive_entry, is_gui_only_config_pointer,
    lookup_mcp_tool, resolve_legacy_tool_alias, ControlRequest, ControlResponse, ControlTransport,
    ProtocolError, ProtocolErrorCode, SecurityTier, TransportError,
};

static REQ_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_req_id() -> u64 {
    REQ_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub fn make_protocol_error_json(err: &ProtocolError) -> JsonValue {
    let mut obj = JsonValue::object();
    obj.insert("success", JsonValue::Bool(false));
    obj.insert("errorCode", JsonValue::String(err.code.as_str().to_string()));
    obj.insert("error", JsonValue::String(err.message.clone()));
    if let Some(ref d) = err.detail {
        obj.insert("detail", JsonValue::String(d.clone()));
    }
    obj
}

fn map_transport_err(err: TransportError) -> ProtocolError {
    err.into()
}

fn map_search_api_err(err: ApiError) -> ProtocolError {
    match err {
        ApiError::ExternalApiDisabled(m) => {
            ProtocolError::new(ProtocolErrorCode::ExternalApiDisabled, m)
        }
        ApiError::InvalidInput(m) => ProtocolError::new(ProtocolErrorCode::InvalidParams, m),
        ApiError::ServiceUnavailable(m) => {
            ProtocolError::new(ProtocolErrorCode::TransportIo, m)
        }
    }
}

fn send_host_request(
    transport: &dyn ControlTransport,
    req: &ControlRequest,
) -> Result<ControlResponse, ProtocolError> {
    if !transport.is_host_online() {
        return Err(ProtocolError::host_offline());
    }
    let resp = transport.send_request(req).map_err(map_transport_err)?;
    if let Some(err) = resp.error {
        return Err(err);
    }
    Ok(resp)
}

/// 若需支持 `--launch` 的真实宿主传输调用，可先调用 `ensure_host_online_or_launch`。
pub fn ensure_launch_if_host_transport(
    host_transport: Option<&HostControlTransport>,
    launch: bool,
) -> Result<(), ProtocolError> {
    if let Some(ht) = host_transport {
        ensure_host_online_or_launch(ht, launch)?;
    }
    Ok(())
}

/// 统一分发全部 15 个高内聚 MCP/CLI 领域工具。
#[allow(clippy::too_many_arguments)]
pub fn execute_domain_tool(
    cfg: &LoadedCliConfig,
    search_backend: &dyn SearchBackend,
    control_transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    source: ClientSource,
    tool_name: &str,
    args: &JsonValue,
    launch_host: bool,
) -> Result<JsonValue, ProtocolError> {
    let canonical = resolve_legacy_tool_alias(tool_name);
    let Some(spec) = lookup_mcp_tool(canonical) else {
        return Err(ProtocolError::new(
            ProtocolErrorCode::UnknownTool,
            format!("unknown tool '{tool_name}'"),
        ));
    };

    match spec.name {
        "search_files" => dispatch_search_files(cfg, search_backend, source, args),
        "search_content" => dispatch_search_content(cfg, search_backend, source, args),
        "get_index_status" => dispatch_index_status(cfg, search_backend, source, args),
        "describe_schema" => dispatch_describe_schema(args),
        "system_info" => {
            ensure_launch_if_host_transport(host_transport, launch_host)?;
            dispatch_system_info(cfg, control_transport, args)
        }
        "config_read" => {
            ensure_launch_if_host_transport(host_transport, launch_host)?;
            dispatch_config_read(control_transport, args)
        }
        "config_write" => dispatch_config_write(cfg, control_transport, host_transport, args, launch_host),
        "config_rollback" => {
            dispatch_config_rollback(cfg, control_transport, host_transport, args, launch_host)
        }
        "todo_manage" => dispatch_todo_manage(cfg, args),
        "clipboard_read" => {
            if !cfg.l1_clipboard_enabled {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::L1Disabled,
                    "L1 clipboard read is disabled by default; enable /mcp/l1ClipboardEnabled in Tools3000 GUI Settings",
                ));
            }
            ensure_launch_if_host_transport(host_transport, launch_host)?;
            dispatch_clipboard_read(control_transport, args)
        }
        "ocr_inspect" => {
            if !cfg.l1_ocr_enabled {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::L1Disabled,
                    "L1 OCR inspect is disabled by default; enable /mcp/l1OcrEnabled in Tools3000 GUI Settings",
                ));
            }
            ensure_launch_if_host_transport(host_transport, launch_host)?;
            dispatch_ocr_inspect(cfg, control_transport, args)
        }
        "capture_control" => {
            dispatch_capture_control(control_transport, host_transport, args, launch_host)
        }
        "window_manage" => {
            dispatch_window_manage(control_transport, host_transport, args, launch_host)
        }
        "workflow_propose" => {
            dispatch_workflow_propose(control_transport, host_transport, args, launch_host)
        }
        "workflow_approval_status" => {
            ensure_launch_if_host_transport(host_transport, launch_host)?;
            dispatch_workflow_approval_status(control_transport, args)
        }
        other => Err(ProtocolError::new(
            ProtocolErrorCode::UnknownTool,
            format!("unhandled tool '{other}'"),
        )),
    }
}

fn extract_extensions(args: &JsonValue) -> Vec<String> {
    if let Some(arr) = args.get("extensions").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
    }
    if let Some(s) = args.get("extensions").and_then(|v| v.as_str()) {
        return vec![s.to_string()];
    }
    Vec::new()
}

fn dispatch_search_files(
    cfg: &LoadedCliConfig,
    backend: &dyn SearchBackend,
    source: ClientSource,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let params = FileSearchParams {
        query: args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        scope: args.get("scope").and_then(|v| v.as_str()).map(str::to_string),
        extensions: extract_extensions(args),
        limit: args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30) as usize,
        include_content_matches: args
            .get("include_content_matches")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        case_sensitive: args
            .get("case_sensitive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        match_path: args
            .get("match_path")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        pinyin: args.get("pinyin").and_then(|v| v.as_bool()),
    };
    execute_file_search(cfg, backend, source, &params).map_err(map_search_api_err)
}

fn dispatch_search_content(
    cfg: &LoadedCliConfig,
    backend: &dyn SearchBackend,
    source: ClientSource,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let params = ContentSearchParams {
        query: args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        scope: args.get("scope").and_then(|v| v.as_str()).map(str::to_string),
        extensions: extract_extensions(args),
        limit: args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize,
        max_snippet_chars: args
            .get("max_snippet_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(240) as usize,
        case_sensitive: args
            .get("case_sensitive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    };
    execute_content_search(cfg, backend, source, &params).map_err(map_search_api_err)
}

fn dispatch_index_status(
    cfg: &LoadedCliConfig,
    backend: &dyn SearchBackend,
    source: ClientSource,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let start_if_stopped = args
        .get("start_if_stopped")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    execute_index_status(cfg, backend, source, start_if_stopped).map_err(map_search_api_err)
}

/// L0 100% 本地静态 Schema 查询（无需 P1/P5 在线）。
pub fn dispatch_describe_schema(args: &JsonValue) -> Result<JsonValue, ProtocolError> {
    let domain = args
        .get("domain")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if domain.is_empty() {
        return Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            "missing required 'domain' argument",
        ));
    }
    let Some(raw_schema) = describe_schema(domain) else {
        return Err(ProtocolError::new(
            ProtocolErrorCode::UnknownTool,
            format!("unknown schema domain '{domain}'"),
        ));
    };
    let parsed = parse_json(raw_schema).map_err(|e| {
        ProtocolError::new(
            ProtocolErrorCode::TransportIo,
            format!("internal schema parse error: {e}"),
        )
    })?;
    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("domain", JsonValue::String(domain.to_string()));
    out.insert("schema", parsed);
    Ok(out)
}

fn dispatch_system_info(
    cfg: &LoadedCliConfig,
    transport: &dyn ControlTransport,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let req = ControlRequest::query(
        next_req_id(),
        "system",
        "system.getRuntimeCapabilities",
        args.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());
    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("airgapMode", JsonValue::Bool(cfg.airgap_mode));
    out.insert("capabilities", data);
    Ok(out)
}

fn is_sensitive_key_name(key: &str) -> bool {
    let kl = key.to_ascii_lowercase();
    kl.contains("apikey")
        || kl.contains("api_key")
        || kl.contains("secret")
        || kl.contains("token")
        || kl.contains("password")
        || kl.contains("credential")
}

fn is_secret_value_prefix(val: &str) -> bool {
    let t = val.trim_start();
    t.starts_with("sk-")
        || t.starts_with("AKIA")
        || t.starts_with("__dpapi_v1__:")
        || t.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
        || t3k_protocol::detect_secret_token_pattern(val).is_some()
}

fn is_sensitive_config_pointer(pointer: &str) -> bool {
    pointer
        .split('/')
        .filter(|seg| !seg.is_empty())
        .any(is_sensitive_key_name)
}

fn redact_sensitive_json_fields(val: &JsonValue) -> JsonValue {
    match val {
        JsonValue::Object(entries) => {
            let mut out = JsonValue::object();
            for (k, v) in entries {
                if is_sensitive_key_name(k) {
                    out.insert(k, JsonValue::String("[REDACTED]".to_string()));
                } else {
                    out.insert(k, redact_sensitive_json_fields(v));
                }
            }
            out
        }
        JsonValue::Array(arr) => {
            JsonValue::Array(arr.iter().map(redact_sensitive_json_fields).collect())
        }
        JsonValue::String(s) if is_secret_value_prefix(s) => {
            JsonValue::String("[REDACTED]".to_string())
        }
        other => other.clone(),
    }
}

fn dispatch_config_read(
    transport: &dyn ControlTransport,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let pointer = args
        .get("pointer")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if pointer.is_empty() {
        return Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            "missing required 'pointer' argument",
        ));
    }
    if is_sensitive_config_pointer(pointer) {
        return Err(ProtocolError::new(
            ProtocolErrorCode::SensitiveRedacted,
            format!("configuration pointer '{pointer}' contains credentials and is redacted in L0"),
        ));
    }
    let mut payload = JsonValue::object();
    payload.insert("pointer", JsonValue::String(pointer.to_string()));
    let req = ControlRequest::query(next_req_id(), "config", "config.get", payload.to_json_string())
        .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let raw_val = parse_json(&resp.data_json).unwrap_or(JsonValue::Null);
    let sanitized = redact_sensitive_json_fields(&raw_val);

    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("pointer", JsonValue::String(pointer.to_string()));
    out.insert("guiOnly", JsonValue::Bool(is_gui_only_config_pointer(pointer)));
    out.insert("data", sanitized);
    Ok(out)
}

fn dispatch_config_write(
    cfg: &LoadedCliConfig,
    transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    args: &JsonValue,
    launch_host: bool,
) -> Result<JsonValue, ProtocolError> {
    let pointer = args
        .get("pointer")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if pointer.is_empty() || !pointer.starts_with('/') {
        return Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            "config_write requires a valid JSON Pointer starting with '/'",
        ));
    }
    let Some(new_val) = args.get("value") else {
        return Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            "config_write requires 'value'",
        ));
    };
    let dry_run = args
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // 1. 强制 gui_only 保护拦截（即使离线也立即拒绝，绝不放行）
    if is_gui_only_config_pointer(pointer) {
        return Err(ProtocolError::gui_only_protected(pointer));
    }

    // 2. `--dry-run` 模式：支持纯本地/在线生成变更预览 diff 且绝不落盘修改
    if dry_run {
        let mut diff = JsonValue::object();
        diff.insert("pointer", JsonValue::String(pointer.to_string()));
        diff.insert("proposedValue", new_val.clone());
        diff.insert("rollbackSnapshotPolicy", JsonValue::String("config.rollback.<seq>.json".to_string()));

        if transport.is_host_online() {
            let mut get_payload = JsonValue::object();
            get_payload.insert("pointer", JsonValue::String(pointer.to_string()));
            let get_req = ControlRequest::query(
                next_req_id(),
                "config",
                "config.get",
                get_payload.to_json_string(),
            )
            .with_caller_pid(std::process::id());
            if let Ok(resp) = send_host_request(transport, &get_req)
                && let Ok(before) = parse_json(&resp.data_json)
            {
                diff.insert("previousValue", before);
            }
        }

        let mut out = JsonValue::object();
        out.insert("success", JsonValue::Bool(true));
        out.insert("dryRun", JsonValue::Bool(true));
        out.insert("applied", JsonValue::Bool(false));
        out.insert("diff", diff);
        return Ok(out);
    }

    ensure_launch_if_host_transport(host_transport, launch_host)?;

    let mut payload = JsonValue::object();
    payload.insert("pointer", JsonValue::String(pointer.to_string()));
    payload.insert("value", new_val.clone());
    payload.insert("createRollbackSnapshot", JsonValue::Bool(true));
    let req = ControlRequest::command(
        next_req_id(),
        "config",
        "config.set",
        SecurityTier::L2,
        payload.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());

    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("dryRun", JsonValue::Bool(false));
    out.insert("pointer", JsonValue::String(pointer.to_string()));
    if let Some(root_dir) = cfg.data_root_dir.as_ref() {
        out.insert(
            "rollbackDir",
            JsonValue::String(root_dir.join("config").display().to_string()),
        );
    }
    out.insert(
        "rollbackHint",
        JsonValue::String("Use `config rollback` or MCP `config_rollback` to restore config.rollback.<seq>.json".to_string()),
    );
    out.insert("result", data);
    Ok(out)
}

fn dispatch_config_rollback(
    _cfg: &LoadedCliConfig,
    transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    args: &JsonValue,
    launch_host: bool,
) -> Result<JsonValue, ProtocolError> {
    let dry_run = args
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let seq = args.get("seq").and_then(|v| v.as_i64());

    if dry_run {
        let mut out = JsonValue::object();
        out.insert("success", JsonValue::Bool(true));
        out.insert("dryRun", JsonValue::Bool(true));
        out.insert("applied", JsonValue::Bool(false));
        if let Some(s) = seq {
            out.insert("targetSnapshot", JsonValue::String(format!("config.rollback.{s}.json")));
        } else {
            out.insert("targetSnapshot", JsonValue::String("latest config.rollback.<seq>.json".to_string()));
        }
        return Ok(out);
    }

    ensure_launch_if_host_transport(host_transport, launch_host)?;
    let mut payload = JsonValue::object();
    if let Some(s) = seq {
        payload.insert("seq", JsonValue::Int(s));
    }
    let req = ControlRequest::command(
        next_req_id(),
        "config",
        "config.rollback",
        SecurityTier::L2,
        payload.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());
    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("result", data);
    Ok(out)
}

fn resolve_todo_data_dir(cfg: &LoadedCliConfig) -> PathBuf {
    if let Some(ref dir) = cfg.data_root_dir {
        return dir.clone();
    }
    crate::todo_store::resolve_todo_data_dir(None)
}

fn dispatch_todo_manage(cfg: &LoadedCliConfig, args: &JsonValue) -> Result<JsonValue, ProtocolError> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let dry_run = args
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let data_dir = resolve_todo_data_dir(cfg);
    if dry_run && action != "list" {
        let mut out = JsonValue::object();
        out.insert("success", JsonValue::Bool(true));
        out.insert("dryRun", JsonValue::Bool(true));
        out.insert("applied", JsonValue::Bool(false));
        out.insert("action", JsonValue::String(action.to_string()));
        if let Some(t) = args.get("title").and_then(|v| v.as_str()) {
            out.insert("title", JsonValue::String(t.to_string()));
        }
        if let Some(id) = args.get("id").and_then(|v| v.as_str()) {
            out.insert("id", JsonValue::String(id.to_string()));
        }
        return Ok(out);
    }

    let mut store = CliTodoStore::open(&data_dir)
        .map_err(|e| ProtocolError::new(ProtocolErrorCode::TransportIo, e.message()))?;

    match action {
        "list" => {
            let filter = TaskQueryFilter {
                view: "all".to_string(),
                status: TaskStatusFilter::All,
                limit: 50,
                ..Default::default()
            };
            let result = store
                .query_tasks(&filter)
                .map_err(|e| ProtocolError::new(ProtocolErrorCode::InvalidParams, e.message()))?;
            let items: Vec<JsonValue> = result
                .tasks
                .into_iter()
                .map(|t| {
                    let mut o = JsonValue::object();
                    o.insert("id", JsonValue::String(t.id));
                    o.insert("title", JsonValue::String(t.title));
                    o.insert("completed", JsonValue::Bool(t.completed));
                    if !t.due_date.is_empty() {
                        o.insert("due", JsonValue::String(t.due_date));
                    }
                    o
                })
                .collect();
            let mut out = JsonValue::object();
            out.insert("success", JsonValue::Bool(true));
            out.insert("count", JsonValue::Int(items.len() as i64));
            out.insert("tasks", JsonValue::Array(items));
            Ok(out)
        }
        "add" => {
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if title.is_empty() {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::InvalidParams,
                    "todo_manage add requires 'title'",
                ));
            }
            let due = args.get("due").and_then(|v| v.as_str()).map(str::to_string);
            let task = store
                .add_task(AddTaskRequest {
                    title: title.to_string(),
                    list: None,
                    note: None,
                    due_expr: due,
                    remind_expr: None,
                    important: false,
                    my_day: false,
                    steps: Vec::new(),
                    assignee: None,
                    recurrence: None,
                    recurrence_interval: None,
                    recurrence_weekdays: Vec::new(),
                    attach_paths: Vec::new(),
                    extra_tags: Vec::new(),
                })
                .map_err(|e| ProtocolError::new(ProtocolErrorCode::InvalidParams, e.message()))?;
            let mut out = JsonValue::object();
            out.insert("success", JsonValue::Bool(true));
            out.insert("id", JsonValue::String(task.id));
            out.insert("title", JsonValue::String(task.title));
            Ok(out)
        }
        "complete" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
            if id.is_empty() {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::InvalidParams,
                    "todo_manage complete requires 'id'",
                ));
            }
            let res = store
                .mark_done(id, None, Some("mcp"))
                .map_err(|e| ProtocolError::new(ProtocolErrorCode::InvalidParams, e.message()))?;
            let mut out = JsonValue::object();
            out.insert("success", JsonValue::Bool(true));
            out.insert("id", JsonValue::String(res.task.id));
            out.insert("completed", JsonValue::Bool(res.task.completed));
            Ok(out)
        }
        "update" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
            if id.is_empty() {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::InvalidParams,
                    "todo_manage update requires 'id'",
                ));
            }
            let patch = UpdateTaskPatch {
                title: args.get("title").and_then(|v| v.as_str()).map(str::to_string),
                due: args
                    .get("due")
                    .and_then(|v| v.as_str())
                    .map(|s| Some(s.to_string())),
                ..Default::default()
            };
            let task = store
                .update_task(id, patch)
                .map_err(|e| ProtocolError::new(ProtocolErrorCode::InvalidParams, e.message()))?;
            let mut out = JsonValue::object();
            out.insert("success", JsonValue::Bool(true));
            out.insert("id", JsonValue::String(task.id));
            out.insert("title", JsonValue::String(task.title));
            Ok(out)
        }
        "delete" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
            if id.is_empty() {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::InvalidParams,
                    "todo_manage delete requires 'id'",
                ));
            }
            let task = store
                .delete_task(id)
                .map_err(|e| ProtocolError::new(ProtocolErrorCode::InvalidParams, e.message()))?;
            let mut out = JsonValue::object();
            out.insert("success", JsonValue::Bool(true));
            out.insert("deletedId", JsonValue::String(task.id));
            Ok(out)
        }
        other => Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            format!("unsupported todo_manage action '{other}'"),
        )),
    }
}

fn dispatch_clipboard_read(
    transport: &dyn ControlTransport,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10).clamp(1, 20);
    let mut payload = JsonValue::object();
    payload.insert("limit", JsonValue::Int(limit as i64));
    let req = ControlRequest::query(
        next_req_id(),
        "clipboard",
        "history.getAll",
        payload.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());
    let raw_items = data
        .get("items")
        .or_else(|| data.get("entries"))
        .and_then(|v| v.as_array())
        .or_else(|| data.as_array())
        .map(|s| s.to_vec())
        .unwrap_or_default();

    let mut clean_items = Vec::new();
    let mut redacted_count = 0usize;
    for item in raw_items {
        let proc_name = item
            .get("sourceProcess")
            .or_else(|| item.get("sourceApp"))
            .and_then(|v| v.as_str());
        let mut allowed = filter_l1_sensitive_entry("", proc_name).is_allowed();
        if allowed {
            for field in ["text", "content", "preview", "note", "html", "rtf"] {
                if let Some(val) = item.get(field).and_then(|v| v.as_str())
                    && !filter_l1_sensitive_entry(val, proc_name).is_allowed()
                {
                    allowed = false;
                    break;
                }
            }
        }
        if allowed {
            clean_items.push(item);
            if clean_items.len() >= limit as usize {
                break;
            }
        } else {
            redacted_count += 1;
        }
    }

    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("count", JsonValue::Int(clean_items.len() as i64));
    out.insert("redactedCount", JsonValue::Int(redacted_count as i64));
    out.insert("items", JsonValue::Array(clean_items));
    Ok(out)
}

fn ocr_json_value_contains_sensitive(val: &JsonValue, joined: &mut String) -> bool {
    match val {
        JsonValue::String(s) => {
            if !filter_l1_sensitive_entry(s, None).is_allowed() {
                return true;
            }
            if !joined.is_empty() {
                joined.push('\n');
            }
            joined.push_str(s);
            false
        }
        JsonValue::Object(_) => {
            for k in ["text", "content", "line", "rawText"] {
                if let Some(s) = val.get(k).and_then(|v| v.as_str()) {
                    if !filter_l1_sensitive_entry(s, None).is_allowed() {
                        return true;
                    }
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    joined.push_str(s);
                }
            }
            if let Some(lines) = val.get("lines").and_then(|v| v.as_array()) {
                for line_item in lines {
                    if ocr_json_value_contains_sensitive(line_item, joined) {
                        return true;
                    }
                }
            }
            false
        }
        JsonValue::Array(items) => {
            for item in items {
                if ocr_json_value_contains_sensitive(item, joined) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn contains_l1_sensitive_ocr_output(data: &JsonValue) -> bool {
    for key in ["text", "content", "rawText"] {
        if let Some(s) = data.get(key).and_then(|v| v.as_str())
            && !filter_l1_sensitive_entry(s, None).is_allowed()
        {
            return true;
        }
    }
    for arr_key in ["lines", "blocks"] {
        if let Some(arr) = data.get(arr_key).and_then(|v| v.as_array()) {
            let mut joined = String::new();
            for item in arr {
                if ocr_json_value_contains_sensitive(item, &mut joined) {
                    return true;
                }
            }
            if !joined.is_empty() && !filter_l1_sensitive_entry(&joined, None).is_allowed() {
                return true;
            }
        }
    }
    false
}

fn dispatch_ocr_inspect(
    cfg: &LoadedCliConfig,
    transport: &dyn ControlTransport,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("latest")
        .trim();
    let (method, payload) = match action {
        "latest" => ("ocr.getStatus", JsonValue::object()),
        "recognize_file" => {
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
            if path.is_empty() || !cfg.policy.is_path_allowed(path) {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::SensitiveRedacted,
                    "OCR file path is missing or blocked by security policy",
                ));
            }
            let mut p = JsonValue::object();
            p.insert("path", JsonValue::String(path.to_string()));
            ("ocr.recognizeImageFile", p)
        }
        other => {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("unsupported ocr_inspect action '{other}'"),
            ));
        }
    };

    let req = ControlRequest::query(next_req_id(), "ocr", method, payload.to_json_string())
        .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());

    if contains_l1_sensitive_ocr_output(&data) {
        return Err(ProtocolError::new(
            ProtocolErrorCode::SensitiveRedacted,
            "OCR text matched sensitive token pattern and was redacted by L1 filter",
        ));
    }

    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("action", JsonValue::String(action.to_string()));
    out.insert("data", data);
    Ok(out)
}

fn dispatch_capture_control(
    transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    args: &JsonValue,
    launch_host: bool,
) -> Result<JsonValue, ProtocolError> {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("").trim();
    let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
    let method = match action {
        "status" => "capture.getSettings",
        "screenshot" => "capture.triggerScreenshot",
        "pin_clipboard" => "capture.pasteAsPin",
        "toggle_recording" => "capture.toggleRecording",
        other => {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("unsupported capture_control action '{other}'"),
            ));
        }
    };

    if dry_run && action != "status" {
        let mut out = JsonValue::object();
        out.insert("success", JsonValue::Bool(true));
        out.insert("dryRun", JsonValue::Bool(true));
        out.insert("method", JsonValue::String(method.to_string()));
        return Ok(out);
    }

    ensure_launch_if_host_transport(host_transport, launch_host)?;
    let req = ControlRequest::command(
        next_req_id(),
        "capture",
        method,
        SecurityTier::L2,
        args.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());
    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("action", JsonValue::String(action.to_string()));
    out.insert("data", data);
    Ok(out)
}

fn dispatch_window_manage(
    transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    args: &JsonValue,
    launch_host: bool,
) -> Result<JsonValue, ProtocolError> {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("").trim();
    let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
    let (method, is_write) = match action {
        "list_windows" => ("window.getOpenWindows", false),
        "list_monitors" => ("windowManager.getMonitors", false),
        "list_workspaces" => ("windowManager.getRuntimeStats", false),
        "apply_layout" | "rescue_offscreen" => ("windowManager.execAction", true),
        other => {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("unsupported window_manage action '{other}'"),
            ));
        }
    };

    if dry_run && is_write {
        let mut out = JsonValue::object();
        out.insert("success", JsonValue::Bool(true));
        out.insert("dryRun", JsonValue::Bool(true));
        out.insert("method", JsonValue::String(method.to_string()));
        return Ok(out);
    }

    ensure_launch_if_host_transport(host_transport, launch_host)?;
    let req = if is_write {
        ControlRequest::command(
            next_req_id(),
            "windowManager",
            method,
            SecurityTier::L2,
            args.to_json_string(),
        )
    } else {
        ControlRequest::query(next_req_id(), "windowManager", method, args.to_json_string())
    }
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());
    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("action", JsonValue::String(action.to_string()));
    out.insert("data", data);
    Ok(out)
}

/// L3 高危工作流提案：严禁阻塞等待或直接自动执行，必须返回 `pending_approval` + `draftId`。
fn dispatch_workflow_propose(
    transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    args: &JsonValue,
    launch_host: bool,
) -> Result<JsonValue, ProtocolError> {
    let summary = args
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let actions = args
        .get("actions")
        .and_then(|v| v.as_array())
        .map(|s| s.to_vec())
        .unwrap_or_default();
    if summary.is_empty() || actions.is_empty() {
        return Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            "workflow_propose requires non-empty 'summary' and 'actions'",
        ));
    }
    let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
    if dry_run {
        let mut out = JsonValue::object();
        out.insert("success", JsonValue::Bool(true));
        out.insert("dryRun", JsonValue::Bool(true));
        out.insert("status", JsonValue::String("preview_only".to_string()));
        out.insert("summary", JsonValue::String(summary.to_string()));
        out.insert("actions", JsonValue::Array(actions));
        return Ok(out);
    }

    ensure_launch_if_host_transport(host_transport, launch_host)?;

    let normalized_actions: Vec<JsonValue> = actions
        .into_iter()
        .map(|item| {
            if let JsonValue::Object(entries) = item {
                let mut obj = JsonValue::object();
                for (k, v) in &entries {
                    obj.insert(k.clone(), v.clone());
                }
                if obj.get("commandPreview").is_none()
                    && let Some(cp) = obj.get("command_preview").cloned()
                {
                    obj.insert("commandPreview", cp);
                }
                if obj.get("command_preview").is_none()
                    && let Some(cp) = obj.get("commandPreview").cloned()
                {
                    obj.insert("command_preview", cp);
                }
                if obj.get("riskNote").is_none()
                    && let Some(rn) = obj.get("risk_note").cloned()
                {
                    obj.insert("riskNote", rn);
                }
                if obj.get("risk_note").is_none() {
                    let rn = obj
                        .get("riskNote")
                        .cloned()
                        .unwrap_or_else(|| JsonValue::String("cli workflow proposal".to_string()));
                    obj.insert("risk_note", rn);
                }
                obj
            } else {
                item
            }
        })
        .collect();

    let mut payload = JsonValue::object();
    payload.insert("summary", JsonValue::String(summary.to_string()));
    payload.insert("actions", JsonValue::Array(normalized_actions));
    payload.insert("callerPid", JsonValue::Int(std::process::id() as i64));

    let req = ControlRequest::command(
        next_req_id(),
        "workflow",
        "workflow.proposeDraft",
        SecurityTier::L3,
        payload.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = send_host_request(transport, &req)?;
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());

    let draft_id = data
        .get("draftId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let status = data
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("pending_approval")
        .to_string();

    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("status", JsonValue::String(status));
    if !draft_id.is_empty() {
        out.insert("draftId", JsonValue::String(draft_id));
    }
    if let Some(exp) = data.get("expiresAt").or_else(|| data.get("expiresAtMs")) {
        out.insert("expiresAt", exp.clone());
    }
    Ok(out)
}

fn dispatch_workflow_approval_status(
    transport: &dyn ControlTransport,
    args: &JsonValue,
) -> Result<JsonValue, ProtocolError> {
    let draft_id = args
        .get("draft_id")
        .or_else(|| args.get("draftId"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if draft_id.is_empty() {
        return Err(ProtocolError::new(
            ProtocolErrorCode::InvalidParams,
            "workflow_approval_status requires 'draft_id'",
        ));
    }
    let mut payload = JsonValue::object();
    payload.insert("draftId", JsonValue::String(draft_id.to_string()));
    let req = ControlRequest::query(
        next_req_id(),
        "workflow",
        "workflow.approvalStatus",
        payload.to_json_string(),
    )
    .with_caller_pid(std::process::id());
    let resp = match send_host_request(transport, &req) {
        Ok(r) => r,
        Err(err) if err.code == ProtocolErrorCode::UnknownTool => {
            let legacy_req = ControlRequest::query(
                next_req_id(),
                "workflow",
                "workflow.getApprovalStatus",
                payload.to_json_string(),
            )
            .with_caller_pid(std::process::id());
            send_host_request(transport, &legacy_req)?
        }
        Err(err) => return Err(err),
    };
    let data = parse_json(&resp.data_json).unwrap_or_else(|_| JsonValue::object());
    let mut out = JsonValue::object();
    out.insert("success", JsonValue::Bool(true));
    out.insert("draftId", JsonValue::String(draft_id.to_string()));
    out.insert("data", data);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_protocol::{LoopbackControlTransport, E_GUI_ONLY_PROTECTED, E_HOST_OFFLINE, E_L1_DISABLED, E_SENSITIVE_REDACTED};

    struct DummySearchBackend;
    impl SearchBackend for DummySearchBackend {
        fn is_pipe_running(&self) -> bool {
            false
        }
        fn send_request(&self, _payload: &JsonValue, _auto_start: bool) -> Result<JsonValue, String> {
            Err("offline".to_string())
        }
    }

    #[test]
    fn l0_config_read_redacts_secrets_and_l1_ocr_filters_tokens() {
        let search = DummySearchBackend;
        let online = LoopbackControlTransport::new("mock", true, |req| match req.method.as_str() {
            "config.get" => Ok(ControlResponse::ok(
                req.id,
                r#"{"theme":"dark","apiKey":"sk-secret-123","nested":{"token":"abc"}}"#,
            )),
            "ocr.getStatus" => Ok(ControlResponse::ok(
                req.id,
                format!(r#"{{"text":"token={}{}"}}"#, "sk-proj-", "1234567890abcdef"),
            )),
            _ => Ok(ControlResponse::ok(req.id, "{}")),
        });

        let mut args = JsonValue::object();
        args.insert("pointer", JsonValue::String("/general".to_string()));
        let res = execute_domain_tool(
            &LoadedCliConfig::default(),
            &search,
            &online,
            None,
            ClientSource::Cli,
            "config_read",
            &args,
            false,
        )
        .unwrap();
        let data = res.get("data").unwrap();
        assert_eq!(data.get("theme").and_then(|v| v.as_str()), Some("dark"));
        assert_eq!(data.get("apiKey").and_then(|v| v.as_str()), Some("[REDACTED]"));
        assert_eq!(
            data.get("nested").and_then(|n| n.get("token")).and_then(|v| v.as_str()),
            Some("[REDACTED]")
        );

        // 敏感指针 /search/pipeToken 直接拒绝
        let mut secret_ptr = JsonValue::object();
        secret_ptr.insert("pointer", JsonValue::String("/search/pipeToken".to_string()));
        let sec_err = execute_domain_tool(
            &LoadedCliConfig::default(),
            &search,
            &online,
            None,
            ClientSource::Cli,
            "config_read",
            &secret_ptr,
            false,
        )
        .unwrap_err();
        assert_eq!(sec_err.code.as_str(), E_SENSITIVE_REDACTED);

        // L1 OCR 默认关闭
        let mut ocr_args = JsonValue::object();
        ocr_args.insert("action", JsonValue::String("latest".to_string()));
        let err_off = execute_domain_tool(
            &LoadedCliConfig::default(),
            &search,
            &online,
            None,
            ClientSource::Cli,
            "ocr_inspect",
            &ocr_args,
            false,
        )
        .unwrap_err();
        assert_eq!(err_off.code.as_str(), E_L1_DISABLED);

        // L1 OCR 开启后对 sk-proj-* 硬过滤
        let cfg_ocr = LoadedCliConfig {
            l1_ocr_enabled: true,
            ..LoadedCliConfig::default()
        };
        let err_tok = execute_domain_tool(
            &cfg_ocr,
            &search,
            &online,
            None,
            ClientSource::Cli,
            "ocr_inspect",
            &ocr_args,
            false,
        )
        .unwrap_err();
        assert_eq!(err_tok.code.as_str(), E_SENSITIVE_REDACTED);
    }

    #[test]
    fn l2_config_write_checks_gui_only_and_offline_contract() {
        let search = DummySearchBackend;
        let offline = LoopbackControlTransport::new("mock-off", false, |_| unreachable!());

        let mut gui_args = JsonValue::object();
        gui_args.insert("pointer", JsonValue::String("/mcp/l1ClipboardEnabled".to_string()));
        gui_args.insert("value", JsonValue::Bool(true));
        let err_gui = execute_domain_tool(
            &LoadedCliConfig::default(),
            &search,
            &offline,
            None,
            ClientSource::Cli,
            "config_write",
            &gui_args,
            false,
        )
        .unwrap_err();
        assert_eq!(err_gui.code.as_str(), E_GUI_ONLY_PROTECTED);

        let mut norm_args = JsonValue::object();
        norm_args.insert("pointer", JsonValue::String("/general/theme".to_string()));
        norm_args.insert("value", JsonValue::String("dark".to_string()));
        let err_off = execute_domain_tool(
            &LoadedCliConfig::default(),
            &search,
            &offline,
            None,
            ClientSource::Cli,
            "config_write",
            &norm_args,
            false,
        )
        .unwrap_err();
        assert_eq!(err_off.code.as_str(), E_HOST_OFFLINE);
    }

    #[test]
    fn config_read_defense_in_depth_redacts_substring_keys_and_secret_prefixes() {
        let search = DummySearchBackend;
        let online = LoopbackControlTransport::new("mock-secrets", true, |req| match req.method.as_str() {
            "config.get" => Ok(ControlResponse::ok(
                req.id,
                format!(
                    r#"{{"customApiKey":"val1","clientSecret":"val2","authToken":"val3","dbPassword":"val4","raw1":"{}{}","raw2":"{}{}","raw3":"Bearer secret.jwt.tok","raw4":"__dpapi_v1__:AQAAANCMnd8","safe":"ok"}}"#,
                    "sk-live-",
                    "999",
                    "AKIA",
                    "IOSFODNN7EXAMPLE"
                ),
            )),
            _ => Ok(ControlResponse::ok(req.id, "{}")),
        });

        let mut args = JsonValue::object();
        args.insert("pointer", JsonValue::String("/general".to_string()));
        let res = execute_domain_tool(
            &LoadedCliConfig::default(),
            &search,
            &online,
            None,
            ClientSource::Cli,
            "config_read",
            &args,
            false,
        )
        .unwrap();
        let data = res.get("data").unwrap();
        for key in ["customApiKey", "clientSecret", "authToken", "dbPassword", "raw1", "raw2", "raw3", "raw4"] {
            assert_eq!(
                data.get(key).and_then(|v| v.as_str()),
                Some("[REDACTED]"),
                "expected key '{key}' to be redacted"
            );
        }
        assert_eq!(data.get("safe").and_then(|v| v.as_str()), Some("ok"));

        for sensitive_ptr in ["/translate/customApiKey", "/ocr/vlmApiKey", "/network/clientSecret"] {
            let mut ptr_args = JsonValue::object();
            ptr_args.insert("pointer", JsonValue::String(sensitive_ptr.to_string()));
            let err = execute_domain_tool(
                &LoadedCliConfig::default(),
                &search,
                &online,
                None,
                ClientSource::Cli,
                "config_read",
                &ptr_args,
                false,
            )
            .unwrap_err();
            assert_eq!(err.code.as_str(), E_SENSITIVE_REDACTED);
        }
    }

    #[test]
    fn l1_clipboard_html_rtf_and_ocr_lines_blocks_redact_modern_secret_patterns() {
        let search = DummySearchBackend;
        let fake_sk = format!("{}{}", "sk-proj-", "1234567890abcdef");
        let fake_hf = format!("{}{}", "hf_", "aBcDeFgHiJkLmNoPqRsTuVwXyZ");
        let fake_aliyun_id = format!("{}{}", "LTAI", "5t7K9mN2pQ4xR8vW1yZ3");
        let fake_tencent_id = format!("{}{}", "AKID", "z8krbsJ5yKBZQpn74WFkmLPx3example");
        let fake_gitlab = format!("{}{}", "glpat-", "1234567890abcdefghij");
        let fake_deepl = format!("{}-{}-{}-{}-{}:fx", "12345678", "1234", "1234", "1234", "1234567890ab");
        let online = LoopbackControlTransport::new("mock-l1-p2-sec-7", true, move |req| match req.method.as_str() {
            "history.getAll" => Ok(ControlResponse::ok(
                req.id,
                format!(
                    r#"{{"items":[
                    {{"text":"safe snippet","html":"<p>KEY_{fake_sk}</p>"}},
                    {{"text":"safe rtf","rtf":"{{\\rtf1 token-{fake_hf}}}"}},
                    {{"text":"aliyun","note":"{fake_aliyun_id}"}},
                    {{"text":"tencent","preview":"{fake_tencent_id}"}},
                    {{"text":"gitlab","content":"{fake_gitlab}"}},
                    {{"text":"deepl","content":"{fake_deepl}"}},
                    {{"text":"json-ws","content":"{{\"apiKey\" : \"my-provider-secret-123\"}}"}},
                    {{"text":"hello normal clipboard item","html":"<b>hello</b>"}}
                ]}}"#
                ),
            )),
            "ocr.getStatus" => Ok(ControlResponse::ok(
                req.id,
                format!(
                    r#"{{"text":"","lines":["header ok",{{"text":"env={fake_tencent_id}"}}]}}"#
                ),
            )),
            "ocr.recognizeImageFile" => Ok(ControlResponse::ok(
                req.id,
                format!(
                    r#"{{"text":"","blocks":[{{"text":"block ok","lines":[{{"text":"token-{fake_gitlab}"}}]}}]}}"#
                ),
            )),
            _ => Ok(ControlResponse::ok(req.id, "{}")),
        });

        let cfg = LoadedCliConfig {
            l1_clipboard_enabled: true,
            l1_ocr_enabled: true,
            ..LoadedCliConfig::default()
        };

        let mut clip_args = JsonValue::object();
        clip_args.insert("limit", JsonValue::Int(10));
        let clip_res = execute_domain_tool(
            &cfg,
            &search,
            &online,
            None,
            ClientSource::Cli,
            "clipboard_read",
            &clip_args,
            false,
        )
        .unwrap();
        assert_eq!(clip_res.get("count").and_then(|v| v.as_i64()), Some(1));
        assert_eq!(clip_res.get("redactedCount").and_then(|v| v.as_i64()), Some(7));

        let mut ocr_latest = JsonValue::object();
        ocr_latest.insert("action", JsonValue::String("latest".to_string()));
        let err_lines = execute_domain_tool(
            &cfg,
            &search,
            &online,
            None,
            ClientSource::Cli,
            "ocr_inspect",
            &ocr_latest,
            false,
        )
        .unwrap_err();
        assert_eq!(err_lines.code.as_str(), E_SENSITIVE_REDACTED);

        let mut ocr_file = JsonValue::object();
        ocr_file.insert("action", JsonValue::String("recognize_file".to_string()));
        ocr_file.insert("path", JsonValue::String("C:\\Temp\\sample.png".to_string()));
        let err_blocks = execute_domain_tool(
            &cfg,
            &search,
            &online,
            None,
            ClientSource::Cli,
            "ocr_inspect",
            &ocr_file,
            false,
        )
        .unwrap_err();
        assert_eq!(err_blocks.code.as_str(), E_SENSITIVE_REDACTED);
    }
}

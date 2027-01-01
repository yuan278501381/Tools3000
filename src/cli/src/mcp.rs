// ─────────────────────────────────────────────────────────────────────────────
// mcp.rs — Model Context Protocol (MCP) stdio JSON-RPC 2.0 统一控制面服务器
//
// 核心特性:
//   1. 双传输帧自动探测：同时兼容 NDJSON（每行一帧）与 Content-Length 帧头，
//      无缝对接 Cursor / Claude Desktop / Claude Code / Antigravity / Windsurf；
//   2. 严格 DEMAND_START：initialize / notifications/initialized / ping / tools/list /
//      describe_schema 100% 本地静态响应，绝不启动或探测 Tools3000_Service 或 Tools3000.exe；
//   3. 完整保留既有 3 个核心只读工具 (search_files, search_content, get_index_status)，
//      并扩展至 t3k_protocol::MCP_TOOL_CATALOG 全部 15 个高内聚领域工具 + 4 级安全门控。
// ─────────────────────────────────────────────────────────────────────────────

use crate::config::{load_cli_config, LoadedCliConfig};
use crate::constants::{CLI_VERSION, MCP_PROTOCOL_VERSION, MCP_SERVER_NAME};
use crate::control_policy::{execute_domain_tool, make_protocol_error_json};
use crate::control_transport::HostControlTransport;
use crate::json::{parse_json, JsonValue};
use crate::pipe_client::SearchBackend;
use crate::service_api::ClientSource;
use std::io::{self, BufRead, BufReader, Write};
use t3k_protocol::{describe_schema, ControlTransport, LoopbackControlTransport, MCP_TOOL_CATALOG};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramingMode {
    Ndjson,
    ContentLength,
}

pub fn run_mcp_stdio(backend: &dyn SearchBackend) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    let cfg0 = load_cli_config();
    let host_transport = HostControlTransport::from_config(&cfg0);

    // 每次收到 tools/call 动态重载 config.json，用户在设置页实时开关外部接口立即生效，无需重启 Agent！
    run_mcp_loop_with_transport(
        &mut reader,
        &mut writer,
        backend,
        &host_transport,
        Some(&host_transport),
        load_cli_config,
    )
}

#[allow(dead_code)]
pub fn run_mcp_loop<R, W, F>(
    reader: &mut R,
    writer: &mut W,
    backend: &dyn SearchBackend,
    config_loader: F,
) -> io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut() -> LoadedCliConfig,
{
    let offline = LoopbackControlTransport::new("offline", false, |_| {
        Err(t3k_protocol::TransportError::HostOffline)
    });
    run_mcp_loop_with_transport(reader, writer, backend, &offline, None, config_loader)
}

pub fn run_mcp_loop_with_transport<R, W, F>(
    reader: &mut R,
    writer: &mut W,
    backend: &dyn SearchBackend,
    control_transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    mut config_loader: F,
) -> io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut() -> LoadedCliConfig,
{
    while let Some((raw_msg, framing)) = read_next_rpc_message(reader)? {
        let response = match parse_json(&raw_msg) {
            Ok(msg) => handle_rpc_message_with_transport(
                &msg,
                backend,
                control_transport,
                host_transport,
                &mut config_loader,
            ),
            Err(err) => Some(make_jsonrpc_error(
                JsonValue::Null,
                -32700,
                &format!("Parse error: {}", err),
            )),
        };

        if let Some(resp) = response {
            write_rpc_message(writer, &resp, framing)?;
        }
    }
    Ok(())
}

fn read_next_rpc_message<R: BufRead>(reader: &mut R) -> io::Result<Option<(String, FramingMode)>> {
    let mut first_line = String::new();
    loop {
        first_line.clear();
        let n = reader.read_line(&mut first_line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = first_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // LSP / MCP Content-Length 帧头自动识别（安全前缀切片，绝不依赖非法字节索引）
        const CONTENT_LEN_PREFIX: &str = "content-length:";
        if trimmed
            .get(..CONTENT_LEN_PREFIX.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(CONTENT_LEN_PREFIX))
        {
            let len_str = trimmed.get(CONTENT_LEN_PREFIX.len()..).unwrap_or("").trim();
            let content_len: usize = len_str.parse().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length header")
            })?;
            if content_len > 8 * 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Content-Length exceeds 8 MiB limit",
                ));
            }
            // 读取剩余 Header 直至空行
            let mut hdr = String::new();
            loop {
                hdr.clear();
                let hn = reader.read_line(&mut hdr)?;
                if hn == 0 || hdr.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0u8; content_len];
            reader.read_exact(&mut body)?;
            let text = String::from_utf8(body)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 MCP payload"))?;
            return Ok(Some((text, FramingMode::ContentLength)));
        }

        return Ok(Some((trimmed.to_string(), FramingMode::Ndjson)));
    }
}

fn write_rpc_message<W: Write>(
    writer: &mut W,
    msg: &JsonValue,
    framing: FramingMode,
) -> io::Result<()> {
    let body = msg.to_json_string();
    match framing {
        FramingMode::Ndjson => {
            writer.write_all(body.as_bytes())?;
            writer.write_all(b"\n")?;
        }
        FramingMode::ContentLength => {
            let header = format!("Content-Length: {}\r\n\r\n", body.len());
            writer.write_all(header.as_bytes())?;
            writer.write_all(body.as_bytes())?;
        }
    }
    writer.flush()
}

#[allow(dead_code)]
pub fn handle_rpc_message<F>(
    msg: &JsonValue,
    backend: &dyn SearchBackend,
    config_loader: &mut F,
) -> Option<JsonValue>
where
    F: FnMut() -> LoadedCliConfig,
{
    let offline = LoopbackControlTransport::new("offline", false, |_| {
        Err(t3k_protocol::TransportError::HostOffline)
    });
    handle_rpc_message_with_transport(msg, backend, &offline, None, config_loader)
}

pub fn handle_rpc_message_with_transport<F>(
    msg: &JsonValue,
    backend: &dyn SearchBackend,
    control_transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    config_loader: &mut F,
) -> Option<JsonValue>
where
    F: FnMut() -> LoadedCliConfig,
{
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = msg.get("id").cloned()?;

    match method {
        // 以下控制与自省方法 100% 静态响应，绝对不唤醒 Tools3000_Service 或 Tools3000.exe
        "initialize" => Some(make_jsonrpc_result(id, build_initialize_result(msg))),
        "ping" => Some(make_jsonrpc_result(id, JsonValue::object())),
        "tools/list" => Some(make_jsonrpc_result(id, build_tools_list_result())),
        "resources/list" => Some(make_jsonrpc_result(id, build_empty_list_result("resources"))),
        "resources/templates/list" => Some(make_jsonrpc_result(
            id,
            build_empty_list_result("resourceTemplates"),
        )),
        "prompts/list" => Some(make_jsonrpc_result(id, build_empty_list_result("prompts"))),
        "tools/call" => {
            let params = msg.get("params");
            let tool_name = params
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = params
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or_else(JsonValue::object);
            let launch_host = args
                .get("launch")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let cfg = config_loader();
            let tool_result = dispatch_tool_call(
                &cfg,
                backend,
                control_transport,
                host_transport,
                tool_name,
                &args,
                launch_host,
            );
            Some(make_jsonrpc_result(id, tool_result))
        }
        _ => Some(make_jsonrpc_error(
            id,
            -32601,
            &format!("Method not found: {}", method),
        )),
    }
}

fn build_initialize_result(req: &JsonValue) -> JsonValue {
    let client_proto = req
        .get("params")
        .and_then(|p| p.get("protocolVersion"))
        .and_then(|v| v.as_str())
        .unwrap_or(MCP_PROTOCOL_VERSION);

    let negotiated = match client_proto {
        "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25" => client_proto,
        _ => MCP_PROTOCOL_VERSION,
    };

    let mut tools_cap = JsonValue::object();
    tools_cap.insert("listChanged", JsonValue::Bool(false));

    let mut caps = JsonValue::object();
    caps.insert("tools", tools_cap);

    let mut info = JsonValue::object();
    info.insert("name", JsonValue::String(MCP_SERVER_NAME.to_string()));
    info.insert("version", JsonValue::String(CLI_VERSION.to_string()));

    let mut res = JsonValue::object();
    res.insert("protocolVersion", JsonValue::String(negotiated.to_string()));
    res.insert("capabilities", caps);
    res.insert("serverInfo", info);
    res.insert(
        "instructions",
        JsonValue::String(
            "Tools3000 AI-Native MCP control & search server (15 domain tools + describe_schema). L0/L1/L2/L3 security tiers and gui_only protections are strictly enforced."
                .to_string(),
        ),
    );
    res
}

fn build_tools_list_result() -> JsonValue {
    let mut tools = Vec::with_capacity(MCP_TOOL_CATALOG.len());
    for spec in MCP_TOOL_CATALOG {
        let schema = build_input_schema_for_tool(spec.name);
        tools.push(build_tool_def(
            spec.name,
            spec.description,
            schema,
            spec.read_only,
            !spec.read_only && spec.tier == t3k_protocol::SecurityTier::L3,
            spec.read_only,
            spec.tier.as_str(),
            spec.gui_only_guarded,
        ));
    }

    let mut out = JsonValue::object();
    out.insert("tools", JsonValue::Array(tools));
    out
}

fn build_input_schema_for_tool(tool_name: &str) -> JsonValue {
    match tool_name {
        "search_files" => build_search_files_schema(),
        "search_content" => build_search_content_schema(),
        "get_index_status" => build_index_status_schema(),
        other => {
            if let Some(raw) = describe_schema(other)
                && let Ok(parsed) = parse_json(raw)
                && let Some(tool_schema) = parsed.get("tools").and_then(|t| t.get(other))
            {
                return tool_schema.clone();
            }
            let mut fallback = JsonValue::object();
            fallback.insert("type", JsonValue::String("object".to_string()));
            fallback
        }
    }
}

fn build_empty_list_result(field: &str) -> JsonValue {
    let mut out = JsonValue::object();
    out.insert(field, JsonValue::Array(Vec::new()));
    out
}

#[allow(clippy::too_many_arguments)]
fn build_tool_def(
    name: &str,
    description: &str,
    input_schema: JsonValue,
    read_only: bool,
    destructive: bool,
    idempotent: bool,
    tier: &str,
    gui_only_guarded: bool,
) -> JsonValue {
    let mut annotations = JsonValue::object();
    annotations.insert("readOnlyHint", JsonValue::Bool(read_only));
    annotations.insert("destructiveHint", JsonValue::Bool(destructive));
    annotations.insert("idempotentHint", JsonValue::Bool(idempotent));
    annotations.insert("openWorldHint", JsonValue::Bool(false));
    annotations.insert("securityTier", JsonValue::String(tier.to_string()));
    annotations.insert("guiOnlyGuarded", JsonValue::Bool(gui_only_guarded));

    let mut tool = JsonValue::object();
    tool.insert("name", JsonValue::String(name.to_string()));
    tool.insert("description", JsonValue::String(description.to_string()));
    tool.insert("inputSchema", input_schema);
    tool.insert("annotations", annotations);
    tool
}

fn schema_prop(prop_type: &str, description: &str) -> JsonValue {
    let mut o = JsonValue::object();
    o.insert("type", JsonValue::String(prop_type.to_string()));
    o.insert("description", JsonValue::String(description.to_string()));
    o
}

fn schema_string_array(description: &str) -> JsonValue {
    let mut items = JsonValue::object();
    items.insert("type", JsonValue::String("string".to_string()));
    let mut o = JsonValue::object();
    o.insert("type", JsonValue::String("array".to_string()));
    o.insert("items", items);
    o.insert("description", JsonValue::String(description.to_string()));
    o
}

fn build_search_files_schema() -> JsonValue {
    let mut props = JsonValue::object();
    props.insert(
        "query",
        schema_prop(
            "string",
            "Search keywords or Tools3000 query syntax (e.g. 'report ext:pdf' or pinyin).",
        ),
    );
    props.insert(
        "scope",
        schema_prop("string", "Optional directory prefix to restrict results (e.g. 'C:\\repo\\Tools3000')."),
    );
    props.insert(
        "extensions",
        schema_string_array("Optional file extensions filter (e.g. ['rs', 'md', 'pdf'])."),
    );
    props.insert(
        "limit",
        schema_prop("integer", "Maximum results to return (1-200, default 30)."),
    );
    props.insert(
        "include_content_matches",
        schema_prop("boolean", "If true, also match document content in addition to filenames."),
    );
    props.insert(
        "case_sensitive",
        schema_prop("boolean", "Enable case-sensitive matching (default false)."),
    );
    props.insert(
        "match_path",
        schema_prop("boolean", "Match query against full path instead of filename only."),
    );

    let mut schema = JsonValue::object();
    schema.insert("type", JsonValue::String("object".to_string()));
    schema.insert("properties", props);
    schema.insert(
        "required",
        JsonValue::Array(vec![JsonValue::String("query".to_string())]),
    );
    schema
}

fn build_search_content_schema() -> JsonValue {
    let mut props = JsonValue::object();
    props.insert(
        "query",
        schema_prop("string", "Text or keywords to search inside file contents."),
    );
    props.insert(
        "scope",
        schema_prop("string", "Recommended directory scope to speed up content scanning."),
    );
    props.insert(
        "extensions",
        schema_string_array("Optional file extensions filter (e.g. ['md', 'ts', 'docx', 'pdf'])."),
    );
    props.insert(
        "limit",
        schema_prop("integer", "Maximum matched files to return (1-100, default 20)."),
    );
    props.insert(
        "max_snippet_chars",
        schema_prop("integer", "Maximum characters per matched line snippet (40-1200, default 240)."),
    );
    props.insert(
        "case_sensitive",
        schema_prop("boolean", "Enable case-sensitive content matching (default false)."),
    );

    let mut schema = JsonValue::object();
    schema.insert("type", JsonValue::String("object".to_string()));
    schema.insert("properties", props);
    schema.insert(
        "required",
        JsonValue::Array(vec![JsonValue::String("query".to_string())]),
    );
    schema
}

fn build_index_status_schema() -> JsonValue {
    let mut props = JsonValue::object();
    props.insert(
        "start_if_stopped",
        schema_prop(
            "boolean",
            "Whether to wake the idle DEMAND_START search service if not yet running (default false).",
        ),
    );
    let mut schema = JsonValue::object();
    schema.insert("type", JsonValue::String("object".to_string()));
    schema.insert("properties", props);
    schema
}

fn dispatch_tool_call(
    cfg: &LoadedCliConfig,
    backend: &dyn SearchBackend,
    control_transport: &dyn ControlTransport,
    host_transport: Option<&HostControlTransport>,
    tool_name: &str,
    args: &JsonValue,
    launch_host: bool,
) -> JsonValue {
    match execute_domain_tool(
        cfg,
        backend,
        control_transport,
        host_transport,
        ClientSource::Mcp,
        tool_name,
        args,
        launch_host,
    ) {
        Ok(payload) => {
            let text = payload.to_json_pretty();
            make_tool_text_result(text, Some(payload), false)
        }
        Err(err) => {
            let err_obj = make_protocol_error_json(&err);
            make_tool_text_result(err_obj.to_json_pretty(), Some(err_obj), true)
        }
    }
}

fn make_tool_text_result(
    text: String,
    structured: Option<JsonValue>,
    is_error: bool,
) -> JsonValue {
    let mut content_item = JsonValue::object();
    content_item.insert("type", JsonValue::String("text".to_string()));
    content_item.insert("text", JsonValue::String(text));

    let mut res = JsonValue::object();
    res.insert("content", JsonValue::Array(vec![content_item]));
    if let Some(sc) = structured {
        res.insert("structuredContent", sc);
    }
    if is_error {
        res.insert("isError", JsonValue::Bool(true));
    }
    res
}

fn make_jsonrpc_result(id: JsonValue, result: JsonValue) -> JsonValue {
    let mut resp = JsonValue::object();
    resp.insert("jsonrpc", JsonValue::String("2.0".to_string()));
    resp.insert("id", id);
    resp.insert("result", result);
    resp
}

fn make_jsonrpc_error(id: JsonValue, code: i64, message: &str) -> JsonValue {
    let mut err = JsonValue::object();
    err.insert("code", JsonValue::Int(code));
    err.insert("message", JsonValue::String(message.to_string()));

    let mut resp = JsonValue::object();
    resp.insert("jsonrpc", JsonValue::String("2.0".to_string()));
    resp.insert("id", id);
    resp.insert("error", err);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Cursor;
    use t3k_protocol::{ControlResponse, SUPPORTED_SCHEMA_DOMAINS};

    struct CountingMockBackend {
        running: bool,
        calls: Cell<usize>,
        auto_starts: Cell<usize>,
    }

    impl SearchBackend for CountingMockBackend {
        fn is_pipe_running(&self) -> bool {
            self.running
        }

        fn send_request(&self, _payload: &JsonValue, auto_start: bool) -> Result<JsonValue, String> {
            self.calls.set(self.calls.get() + 1);
            if auto_start {
                self.auto_starts.set(self.auto_starts.get() + 1);
            }
            let mut item_ok = JsonValue::object();
            item_ok.insert("name", JsonValue::String("README.md".to_string()));
            item_ok.insert("path", JsonValue::String(r"C:\repo\Tools3000\README.md".to_string()));
            item_ok.insert("isDirectory", JsonValue::Bool(false));
            item_ok.insert("size", JsonValue::Int(1024));

            let mut item_secret = JsonValue::object();
            item_secret.insert("name", JsonValue::String("id_ed25519".to_string()));
            item_secret.insert("path", JsonValue::String(r"C:\Users\alice\.ssh\id_ed25519".to_string()));
            item_secret.insert("isDirectory", JsonValue::Bool(false));

            let mut resp = JsonValue::object();
            resp.insert("results", JsonValue::Array(vec![item_secret, item_ok]));
            resp.insert("totalIndexedFiles", JsonValue::Int(50000));
            resp.insert("elapsedMs", JsonValue::Int(4));
            Ok(resp)
        }
    }

    #[test]
    fn handshake_and_tools_list_never_touch_or_start_service() {
        let backend = CountingMockBackend {
            running: false,
            calls: Cell::new(0),
            auto_starts: Cell::new(0),
        };
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"resources/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"resources/templates/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"prompts/list\"}\n"
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut output = Vec::new();
        run_mcp_loop(&mut reader, &mut output, &backend, LoadedCliConfig::default).unwrap();

        // 严格 DEMAND_START 不变量：初始化、通知、心跳与全部自省列表必须 0 次触碰搜索服务
        assert_eq!(backend.calls.get(), 0);
        assert_eq!(backend.auto_starts.get(), 0);

        let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
        assert_eq!(lines.len(), 6);
        let list_resp = parse_json(lines[2]).unwrap();
        let tools = list_resp
            .get("result")
            .and_then(|r| r.get("tools"))
            .and_then(|t| t.as_array())
            .unwrap();
        assert_eq!(tools.len(), 15);
        for legacy in ["search_files", "search_content", "get_index_status", "describe_schema"] {
            assert!(tools.iter().any(|t| t.get("name").and_then(|v| v.as_str()) == Some(legacy)));
        }

        let resources_resp = parse_json(lines[3]).unwrap();
        assert_eq!(
            resources_resp.get("result").and_then(|r| r.get("resources")).and_then(|a| a.as_array()).map(|a| a.len()),
            Some(0)
        );
        let templates_resp = parse_json(lines[4]).unwrap();
        assert_eq!(
            templates_resp.get("result").and_then(|r| r.get("resourceTemplates")).and_then(|a| a.as_array()).map(|a| a.len()),
            Some(0)
        );
        let prompts_resp = parse_json(lines[5]).unwrap();
        assert_eq!(
            prompts_resp.get("result").and_then(|r| r.get("prompts")).and_then(|a| a.as_array()).map(|a| a.len()),
            Some(0)
        );
    }

    #[test]
    fn describe_schema_responds_statically_offline_for_all_domains() {
        let backend = CountingMockBackend {
            running: false,
            calls: Cell::new(0),
            auto_starts: Cell::new(0),
        };
        for domain in SUPPORTED_SCHEMA_DOMAINS {
            let req = parse_json(&format!(
                r#"{{"jsonrpc":"2.0","id":99,"method":"tools/call","params":{{"name":"describe_schema","arguments":{{"domain":"{domain}"}}}}}}"#
            ))
            .unwrap();
            let resp = handle_rpc_message(&req, &backend, &mut LoadedCliConfig::default).unwrap();
            assert_ne!(
                resp.get("result").and_then(|r| r.get("isError")).and_then(|v| v.as_bool()),
                Some(true)
            );
            assert_eq!(backend.calls.get(), 0);
        }
    }

    #[test]
    fn blocks_tool_calls_when_external_api_disabled_and_redacts_secrets_when_enabled() {
        let backend = CountingMockBackend {
            running: false,
            calls: Cell::new(0),
            auto_starts: Cell::new(0),
        };

        // 1. 默认关闭态：拒绝且 0 次唤醒服务
        let call_req = parse_json(
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"search_files","arguments":{"query":"readme"}}}"#,
        )
        .unwrap();
        let resp_disabled = handle_rpc_message(&call_req, &backend, &mut LoadedCliConfig::default).unwrap();
        assert_eq!(
            resp_disabled.get("result").and_then(|r| r.get("isError")).and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(backend.calls.get(), 0);

        // 2. 开启后：按需查询并自动剔除 .ssh/id_ed25519 敏感路径
        let mut loader = || {
            let mut c = LoadedCliConfig::default();
            c.policy.external_api_enabled = true;
            c
        };
        let resp_enabled = handle_rpc_message(&call_req, &backend, &mut loader).unwrap();
        assert_eq!(backend.calls.get(), 1);
        assert_eq!(backend.auto_starts.get(), 1);
        let sc = resp_enabled
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .unwrap();
        assert_eq!(sc.get("count").and_then(|v| v.as_i64()), Some(1));
        assert_eq!(sc.get("redactedCount").and_then(|v| v.as_i64()), Some(1));
    }

    #[test]
    fn four_tier_security_gates_enforced_across_l0_l1_l2_l3() {
        let backend = CountingMockBackend {
            running: false,
            calls: Cell::new(0),
            auto_starts: Cell::new(0),
        };
        let offline = LoopbackControlTransport::new("mock-offline", false, |_| unreachable!());

        // 1. 宿主离线未传 --launch 时桌面控制命令返回 E_HOST_OFFLINE
        let sys_req = parse_json(
            r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"system_info","arguments":{}}}"#,
        )
        .unwrap();
        let sys_resp = handle_rpc_message_with_transport(
            &sys_req,
            &backend,
            &offline,
            None,
            &mut LoadedCliConfig::default,
        )
        .unwrap();
        assert_eq!(
            sys_resp.get("result").and_then(|r| r.get("structuredContent")).and_then(|s| s.get("errorCode")).and_then(|v| v.as_str()),
            Some(t3k_protocol::E_HOST_OFFLINE)
        );

        // 2. gui_only 受保护配置项拒绝写入并返回 E_GUI_ONLY_PROTECTED
        let gui_req = parse_json(
            r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"config_write","arguments":{"pointer":"/network/airgapMode","value":true}}}"#,
        )
        .unwrap();
        let gui_resp = handle_rpc_message_with_transport(
            &gui_req,
            &backend,
            &offline,
            None,
            &mut LoadedCliConfig::default,
        )
        .unwrap();
        assert_eq!(
            gui_resp.get("result").and_then(|r| r.get("structuredContent")).and_then(|s| s.get("errorCode")).and_then(|v| v.as_str()),
            Some(t3k_protocol::E_GUI_ONLY_PROTECTED)
        );

        // 3. L2 --dry-run 不落盘修改并返回 diff 预览
        let dry_req = parse_json(
            r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"config_write","arguments":{"pointer":"/general/theme","value":"dark","dry_run":true}}}"#,
        )
        .unwrap();
        let dry_resp = handle_rpc_message_with_transport(
            &dry_req,
            &backend,
            &offline,
            None,
            &mut LoadedCliConfig::default,
        )
        .unwrap();
        let dry_sc = dry_resp.get("result").and_then(|r| r.get("structuredContent")).unwrap();
        assert_eq!(dry_sc.get("dryRun").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(dry_sc.get("applied").and_then(|v| v.as_bool()), Some(false));

        // 4. L1 默认关闭 -> E_L1_DISABLED；开启后过滤 Bearer / sk- / KeePass
        let cb_req = parse_json(
            r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"clipboard_read","arguments":{"limit":10}}}"#,
        )
        .unwrap();
        let cb_disabled = handle_rpc_message_with_transport(
            &cb_req,
            &backend,
            &offline,
            None,
            &mut LoadedCliConfig::default,
        )
        .unwrap();
        assert_eq!(
            cb_disabled.get("result").and_then(|r| r.get("structuredContent")).and_then(|s| s.get("errorCode")).and_then(|v| v.as_str()),
            Some(t3k_protocol::E_L1_DISABLED)
        );

        let online_cb = LoopbackControlTransport::new("mock-online", true, |req| {
            if req.method == "history.getAll" {
                return Ok(ControlResponse::ok(
                    req.id,
                    r#"{"items":[{"text":"Bearer eyJhbGciOiJIUzI1NiJ9.abcdefg1234.sig_xyz","sourceProcess":"chrome.exe"},{"text":"secret note","sourceProcess":"KeePass.exe"},{"text":"hello safe note","sourceProcess":"notepad.exe"}]}"#,
                ));
            }
            if req.method == "workflow.proposeDraft" {
                return Ok(ControlResponse::ok(
                    req.id,
                    r#"{"status":"pending_approval","draftId":"draft-42","expiresAt":999999}"#,
                ));
            }
            if req.method == "workflow.approvalStatus" || req.method == "workflow.getApprovalStatus" {
                return Ok(ControlResponse::ok(
                    req.id,
                    r#"{"draftId":"draft-42","status":"pending_approval"}"#,
                ));
            }
            Ok(ControlResponse::ok(req.id, "{}"))
        });

        let mut l1_loader = || LoadedCliConfig {
            l1_clipboard_enabled: true,
            ..LoadedCliConfig::default()
        };
        let cb_filtered = handle_rpc_message_with_transport(
            &cb_req,
            &backend,
            &online_cb,
            None,
            &mut l1_loader,
        )
        .unwrap();
        let cb_sc = cb_filtered.get("result").and_then(|r| r.get("structuredContent")).unwrap();
        assert_eq!(cb_sc.get("count").and_then(|v| v.as_i64()), Some(1));
        assert_eq!(cb_sc.get("redactedCount").and_then(|v| v.as_i64()), Some(2));

        // 5. L3 动作流非阻塞返回 pending_approval + draftId，支持 workflow_approval_status 轮询
        let wf_req = parse_json(
            r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"workflow_propose","arguments":{"summary":"run cleanup","actions":[{"kind":"lua","target":"clean","command_preview":"clean()"}]}}}"#,
        )
        .unwrap();
        let wf_resp = handle_rpc_message_with_transport(
            &wf_req,
            &backend,
            &online_cb,
            None,
            &mut LoadedCliConfig::default,
        )
        .unwrap();
        let wf_sc = wf_resp.get("result").and_then(|r| r.get("structuredContent")).unwrap();
        assert_eq!(wf_sc.get("status").and_then(|v| v.as_str()), Some("pending_approval"));
        assert_eq!(wf_sc.get("draftId").and_then(|v| v.as_str()), Some("draft-42"));

        let wf_poll = parse_json(
            r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"workflow_approval_status","arguments":{"draft_id":"draft-42"}}}"#,
        )
        .unwrap();
        let poll_resp = handle_rpc_message_with_transport(
            &wf_poll,
            &backend,
            &online_cb,
            None,
            &mut LoadedCliConfig::default,
        )
        .unwrap();
        assert_eq!(
            poll_resp.get("result").and_then(|r| r.get("structuredContent")).and_then(|s| s.get("draftId")).and_then(|v| v.as_str()),
            Some("draft-42")
        );
    }

    #[test]
    fn supports_content_length_framing() {
        let backend = CountingMockBackend {
            running: false,
            calls: Cell::new(0),
            auto_starts: Cell::new(0),
        };
        let body = r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
        let wire = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        let mut reader = Cursor::new(wire.as_bytes());
        let mut output = Vec::new();
        run_mcp_loop(&mut reader, &mut output, &backend, LoadedCliConfig::default).unwrap();
        let out_str = std::str::from_utf8(&output).unwrap();
        assert!(out_str.starts_with("Content-Length: "));
        assert!(out_str.contains("\"id\":7"));
    }
}

//! 搜索服务命名管道客户端 (`SearchPipeClient`)、端点发现优先链与 `DEMAND_START` 硬守卫。
//!
//! 架构红线（严禁违反）：
//! 1. 端点发现优先链严格遵循 `KernelAuth -> UserSid -> Token`（强制便携模式仅探测 `Token`）；
//! 2. 严格 `DEMAND_START` 生命周期契约：主程序启动、设置轮询、空查询或 `auto_start == false`
//!    时**绝不允许拉起搜索服务**；
//! 3. 完整对齐 4 字节小端长度前缀（请求 `<= 1 MiB`、响应 `<= 64 MiB`）与 `folder:` 无重复拼接逻辑。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE,
    OPEN_EXISTING,
};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::core::PCWSTR;

use crate::constants::{
    KERNEL_AUTH_PIPE_NAME, MAX_DIALOG_PRIORITIES, MAX_SEARCH_QUERY_UTF8_BYTES,
    PIPE_TOKEN_HEX_LENGTH, TOKEN_PIPE_PREFIX, USER_SID_PIPE_PREFIX,
};
use crate::framing::{FrameLimit, read_frame_handle, write_frame_handle};

/// 搜索服务返回的单条文件/目录结果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileItem {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub is_directory: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub last_write_time: u64,
    #[serde(default)]
    pub match_rank: f64,
    #[serde(default)]
    pub frecency_score: f64,
}

/// 管道查询状态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum SearchPipeStatus {
    Ready = 0,
    Starting = 1,
    Busy = 2,
    Timeout = 3,
    Cancelled = 4,
    ServiceNotRunning = 5,
    Unavailable = 6,
    Error = 7,
}

/// 管道文件查询响应。
#[derive(Debug, Clone, PartialEq)]
pub struct SearchQueryResponse {
    pub status: SearchPipeStatus,
    pub items: Vec<SearchFileItem>,
    pub query_id: u64,
    pub elapsed_ms: i64,
    pub initializing: bool,
    pub cancelled: bool,
    pub error_message: String,
}

impl Default for SearchQueryResponse {
    fn default() -> Self {
        Self {
            status: SearchPipeStatus::Unavailable,
            items: Vec::new(),
            query_id: 0,
            elapsed_ms: 0,
            initializing: false,
            cancelled: false,
            error_message: String::new(),
        }
    }
}

/// 文件对话框上下文优先目录加权项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogPriorityEntry {
    pub path: String,
    pub score: f64,
}

/// 端点种类（按优先级 `KernelAuth -> UserSid -> Token` 排序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchEndpointKind {
    KernelAuth,
    UserSid,
    Token,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchEndpointCandidate {
    pub kind: SearchEndpointKind,
    pub pipe_name: String,
}

/// 校验 32 字符小写十六进制 128-bit 管道令牌。
pub fn is_valid_pipe_token(token: &str) -> bool {
    token.len() == PIPE_TOKEN_HEX_LENGTH
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 校验 SID 安全字符集。
pub fn is_safe_sid_characters(sid: &str) -> bool {
    (4..=128).contains(&sid.len())
        && sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// 构造基于 Token 的搜索服务命名管道路径。
pub fn make_token_pipe_name(token: &str) -> Option<String> {
    if !is_valid_pipe_token(token) {
        return None;
    }
    Some(format!(r"\\.\pipe\{TOKEN_PIPE_PREFIX}{token}"))
}

/// 构造基于用户 SID 的搜索服务命名管道路径（大写归一化）。
pub fn make_user_sid_pipe_name(client_sid: &str) -> Option<String> {
    if !is_safe_sid_characters(client_sid) {
        return None;
    }
    Some(format!(
        r"\\.\pipe\{USER_SID_PIPE_PREFIX}{}",
        client_sid.to_ascii_uppercase()
    ))
}

/// 构造便携/用户隔离搜索管道 SDDL（强制附加 `S:(ML;;NW;;;ME)`）。
pub fn make_user_search_pipe_sddl(client_sid: &str) -> Option<String> {
    if !is_safe_sid_characters(client_sid) {
        return None;
    }
    Some(format!(
        "D:(A;;GA;;;SY)(A;;GRGW;;;{client_sid})S:(ML;;NW;;;ME)"
    ))
}

/// 构造 SCM 内核鉴权搜索管道 SDDL。
pub const fn make_kernel_service_sddl() -> &'static str {
    "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)S:(ML;;NW;;;ME)"
}

/// 按严格优先链生成候选搜索管道端点列表：
/// - 常规模式：`KernelAuth -> UserSid -> Token`；
/// - 强制便携隔离模式 (`force_portable == true`)：仅返回 `Token`。
pub fn build_endpoint_discovery_chain(
    client_sid: &str,
    pipe_token: &str,
    force_portable: bool,
) -> Vec<SearchEndpointCandidate> {
    let mut chain = Vec::with_capacity(3);
    if !force_portable {
        chain.push(SearchEndpointCandidate {
            kind: SearchEndpointKind::KernelAuth,
            pipe_name: KERNEL_AUTH_PIPE_NAME.to_string(),
        });
        if let Some(sid_pipe) = make_user_sid_pipe_name(client_sid) {
            chain.push(SearchEndpointCandidate {
                kind: SearchEndpointKind::UserSid,
                pipe_name: sid_pipe,
            });
        }
    }
    if let Some(tok_pipe) = make_token_pipe_name(pipe_token) {
        chain.push(SearchEndpointCandidate {
            kind: SearchEndpointKind::Token,
            pipe_name: tok_pipe,
        });
    }
    chain
}

/// DEMAND_START 启动守卫纯判定函数：
/// 空白查询、`explicit_user_typed == false` 或 `auto_start_requested == false` 绝不允许拉起搜索服务。
pub fn should_allow_auto_start(
    raw_query: &str,
    explicit_user_typed: bool,
    auto_start_requested: bool,
) -> bool {
    if !auto_start_requested || !explicit_user_typed {
        return false;
    }
    !raw_query.trim().is_empty()
}

fn contains_explicit_type_operator(query: &str) -> bool {
    let bytes = query.as_bytes();
    for (i, _) in query.char_indices() {
        let at_boundary = i == 0
            || bytes[i - 1].is_ascii_whitespace()
            || bytes[i - 1] == b'!'
            || bytes[i - 1] == b'-';
        if !at_boundary {
            continue;
        }
        let rest = &query[i..];
        if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case("folder:") {
            return true;
        }
        if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case("dir:") {
            return true;
        }
        if rest.len() >= 5 && rest[..5].eq_ignore_ascii_case("file:") {
            return true;
        }
    }
    false
}

/// 构造下发给搜索服务的查询表达式（`only_folders=true` 时无重复附加 `folder:` 前缀）。
pub fn build_effective_query(raw_query: &str, only_folders: bool) -> String {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !only_folders || contains_explicit_type_operator(trimmed) {
        return trimmed.to_string();
    }
    format!("folder: {trimmed}")
}

/// 依赖倒置传输层抽象（默认 `Win32SearchPipeTransport` 走真实命名管道，测试可注入确定性 Mock）。
pub trait SearchPipeTransport: Send + Sync {
    /// 只读探测指定管道是否存在或处于忙等待态（零副作用，绝不启动服务）。
    fn is_pipe_available(&self, pipe_name: &str, wait_ms: u32) -> bool;

    /// 通过指定管道发送请求帧并读取响应帧（1MB 请求上限 / 64MB 响应上限）。
    fn exchange_frame(&self, pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String>;

    /// 显式按需唤醒服务（仅当 `DEMAND_START` 守卫全部通过时才允许被调用）。
    fn trigger_on_demand_start(&self) -> bool;
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 全局按需拉起搜索服务回调（由 `t3k-search` / P1 宿主在启动时注入，严守 `DEMAND_START`）。
pub type SearchPipeDemandStartHook = Arc<dyn Fn() -> bool + Send + Sync>;

static GLOBAL_SEARCH_PIPE_DEMAND_START_HOOK: OnceLock<Mutex<Option<SearchPipeDemandStartHook>>> =
    OnceLock::new();

/// 注册全局搜索管道按需拉起回调（供 `Win32SearchPipeTransport::trigger_on_demand_start` 消费）。
pub fn set_global_search_pipe_demand_start_hook(hook: SearchPipeDemandStartHook) {
    let slot = GLOBAL_SEARCH_PIPE_DEMAND_START_HOOK.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
}

/// 清除全局搜索管道按需拉起回调（测试清理用）。
pub fn clear_global_search_pipe_demand_start_hook() {
    if let Some(slot) = GLOBAL_SEARCH_PIPE_DEMAND_START_HOOK.get() {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// 触发已注册的全局搜索管道按需拉起回调（未注册时保守返回 `false`）。
pub fn invoke_global_search_pipe_demand_start_hook() -> bool {
    let Some(slot) = GLOBAL_SEARCH_PIPE_DEMAND_START_HOOK.get() else {
        return false;
    };
    let cb = slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
    cb.is_some_and(|f| f())
}

/// 生产级 Win32 命名管道传输实现。
pub struct Win32SearchPipeTransport;

/// 绑定独立按需唤醒回调的 Win32 命名管道传输实现（适合测试或多实例注入）。
pub struct CallbackSearchPipeTransport {
    on_demand_start: SearchPipeDemandStartHook,
}

impl CallbackSearchPipeTransport {
    pub fn new(on_demand_start: SearchPipeDemandStartHook) -> Self {
        Self { on_demand_start }
    }
}

impl SearchPipeTransport for CallbackSearchPipeTransport {
    fn is_pipe_available(&self, pipe_name: &str, wait_ms: u32) -> bool {
        Win32SearchPipeTransport.is_pipe_available(pipe_name, wait_ms)
    }

    fn exchange_frame(&self, pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String> {
        Win32SearchPipeTransport.exchange_frame(pipe_name, request_json)
    }

    fn trigger_on_demand_start(&self) -> bool {
        (self.on_demand_start)()
    }
}

impl SearchPipeTransport for Win32SearchPipeTransport {
    fn is_pipe_available(&self, pipe_name: &str, wait_ms: u32) -> bool {
        if pipe_name.is_empty() {
            return false;
        }
        let wide = to_wide_null(pipe_name);
        if unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), wait_ms).as_bool() } {
            return true;
        }
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        err == ERROR_PIPE_BUSY || err == ERROR_SEM_TIMEOUT
    }

    fn exchange_frame(&self, pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String> {
        let wide = to_wide_null(pipe_name);
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .map_err(|e| format!("failed to open search pipe '{pipe_name}': {e}"))?;

        if handle == INVALID_HANDLE_VALUE || handle.0.is_null() {
            return Err(format!("invalid handle for search pipe '{pipe_name}'"));
        }

        struct Guard(HANDLE);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
        let _guard = Guard(handle);

        write_frame_handle(handle, request_json, FrameLimit::Request1MiB)
            .map_err(|e| format!("write search request failed: {e}"))?;
        read_frame_handle(handle, FrameLimit::SearchResponse64MiB)
            .map_err(|e| format!("read search response failed: {e}"))
    }

    fn trigger_on_demand_start(&self) -> bool {
        // 严守 DEMAND_START：仅当上层显式查询守卫全部通过时才会进入此处，
        // 委托外层已注册的按需唤醒回调（未注册时保守返回 false）。
        invoke_global_search_pipe_demand_start_hook()
    }
}

/// 搜索服务命名管道客户端（严格遵守 `DEMAND_START` 与 `KernelAuth -> UserSid -> Token` 优先链）。
pub struct SearchPipeClient {
    client_sid: String,
    pipe_token: String,
    force_portable: bool,
    transport: Arc<dyn SearchPipeTransport>,
}

impl SearchPipeClient {
    pub fn new(
        client_sid: impl Into<String>,
        pipe_token: impl Into<String>,
        force_portable: bool,
        transport: Arc<dyn SearchPipeTransport>,
    ) -> Self {
        Self {
            client_sid: client_sid.into(),
            pipe_token: pipe_token.into(),
            force_portable,
            transport,
        }
    }

    /// 返回当前端点优先发现链。
    pub fn endpoint_chain(&self) -> Vec<SearchEndpointCandidate> {
        build_endpoint_discovery_chain(&self.client_sid, &self.pipe_token, self.force_portable)
    }

    /// 按 `KernelAuth -> UserSid -> Token` 顺序只读探测当前可用管道（零副作用，绝不启动服务）。
    pub fn resolve_active_endpoint(&self, primary_wait_ms: u32) -> Option<SearchEndpointCandidate> {
        let chain = self.endpoint_chain();
        for (idx, cand) in chain.into_iter().enumerate() {
            let wait = if idx == 0 { primary_wait_ms } else { 1 };
            if self.transport.is_pipe_available(&cand.pipe_name, wait) {
                return Some(cand);
            }
        }
        None
    }

    /// 纯只读探测搜索服务当前是否运行（绝不启动服务）。
    pub fn is_service_running_now(&self, wait_ms: u32) -> bool {
        self.resolve_active_endpoint(wait_ms).is_some()
    }

    /// 显式委托传输层按需唤醒搜索服务（仅允许在 `DEMAND_START` 守卫全部通过时调用）。
    pub fn trigger_on_demand_start(&self) -> bool {
        self.transport.trigger_on_demand_start()
    }

    /// 经当前绑定的 `SearchPipeTransport` 发送任意 JSON 请求帧并解析响应；
    /// `allow_start == false` 时严格零唤醒，`allow_start == true` 且无活跃管道时才调用 `trigger_on_demand_start`。
    pub fn exchange_json_action(
        &self,
        payload: &Value,
        allow_start: bool,
    ) -> Result<Value, String> {
        let mut endpoint = self.resolve_active_endpoint(if allow_start { 40 } else { 1 });
        if endpoint.is_none() && allow_start && self.transport.trigger_on_demand_start() {
            for _ in 0..10 {
                endpoint = self.resolve_active_endpoint(40);
                if endpoint.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(35));
            }
        }
        let Some(ep) = endpoint else {
            return Err("search service not running".to_string());
        };
        let bytes = serde_json::to_vec(payload).map_err(|e| format!("serialize failed: {e}"))?;
        let raw = self.transport.exchange_frame(&ep.pipe_name, &bytes)?;
        serde_json::from_slice::<Value>(&raw).map_err(|e| format!("invalid service JSON: {e}"))
    }

    /// 查询全盘文件索引，严格守卫 `DEMAND_START`（空白查询或 `auto_start == false` 绝不拉起服务）。
    #[allow(clippy::too_many_arguments)]
    pub fn query_files(
        &self,
        raw_query: &str,
        query_id: u64,
        limit: usize,
        only_folders: bool,
        dialog_priorities: &[DialogPriorityEntry],
        explicit_user_typed: bool,
        auto_start: bool,
        external_cancel: Option<&AtomicBool>,
    ) -> SearchQueryResponse {
        let mut resp = SearchQueryResponse {
            query_id,
            ..Default::default()
        };

        let effective_query = build_effective_query(raw_query, only_folders);
        if effective_query.is_empty() {
            resp.status = SearchPipeStatus::Ready;
            return resp;
        }
        if effective_query.len() > MAX_SEARCH_QUERY_UTF8_BYTES {
            resp.status = SearchPipeStatus::Error;
            resp.error_message = "query exceeds byte limit".to_string();
            return resp;
        }
        if external_cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            resp.status = SearchPipeStatus::Cancelled;
            resp.cancelled = true;
            return resp;
        }

        let mut endpoint = self.resolve_active_endpoint(if auto_start { 40 } else { 1 });
        if endpoint.is_none() {
            if !should_allow_auto_start(raw_query, explicit_user_typed, auto_start) {
                resp.status = SearchPipeStatus::ServiceNotRunning;
                resp.error_message = "search service not running".to_string();
                return resp;
            }
            if self.transport.trigger_on_demand_start() {
                endpoint = self.resolve_active_endpoint(120);
            }
            if endpoint.is_none() {
                resp.status = SearchPipeStatus::Starting;
                resp.initializing = true;
                resp.error_message = "search service starting on demand".to_string();
                return resp;
            }
        }
        let endpoint = endpoint.expect("endpoint resolved");

        let clamped_limit = if limit == 0 { 30 } else { limit.clamp(1, 2000) };
        let mut req_json = json!({
            "query": effective_query,
            "queryId": query_id,
            "limit": clamped_limit,
            "searchMode": "name",
        });
        if !dialog_priorities.is_empty() {
            let prios: Vec<Value> = dialog_priorities
                .iter()
                .take(MAX_DIALOG_PRIORITIES)
                .filter(|p| !p.path.is_empty())
                .map(|p| json!({ "path": p.path, "score": p.score }))
                .collect();
            if !prios.is_empty() {
                req_json["dialogPriorities"] = Value::Array(prios);
            }
        }

        let Ok(payload) = serde_json::to_vec(&req_json) else {
            resp.status = SearchPipeStatus::Error;
            resp.error_message = "failed to serialize search request".to_string();
            return resp;
        };

        let raw_resp = match self.transport.exchange_frame(&endpoint.pipe_name, &payload) {
            Ok(bytes) => bytes,
            Err(err) => {
                resp.status = SearchPipeStatus::Unavailable;
                resp.error_message = err;
                return resp;
            }
        };

        let parsed: Value = match serde_json::from_slice(&raw_resp) {
            Ok(v) => v,
            Err(e) => {
                resp.status = SearchPipeStatus::Error;
                resp.error_message = format!("invalid search response JSON: {e}");
                return resp;
            }
        };

        resp.initializing = parsed
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        resp.cancelled = parsed
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        resp.elapsed_ms = parsed
            .get("elapsedMs")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        resp.query_id = parsed
            .get("queryId")
            .and_then(Value::as_u64)
            .unwrap_or(query_id);

        if resp.initializing {
            resp.status = SearchPipeStatus::Starting;
            return resp;
        }
        if resp.cancelled {
            resp.status = SearchPipeStatus::Cancelled;
            return resp;
        }

        if let Some(arr) = parsed.get("results").and_then(Value::as_array) {
            for entry in arr {
                let path = entry
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if path.is_empty() {
                    continue;
                }
                let mut name = entry
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if name.is_empty() {
                    name = path
                        .rsplit_once(['\\', '/'])
                        .map_or(path.as_str(), |(_, f)| f)
                        .to_string();
                }
                resp.items.push(SearchFileItem {
                    name,
                    path,
                    is_directory: entry
                        .get("isDirectory")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    size: entry.get("size").and_then(Value::as_u64).unwrap_or(0),
                    last_write_time: entry
                        .get("lastWriteTime")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    match_rank: entry
                        .get("matchRank")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                    frecency_score: entry
                        .get("frecencyScore")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                });
            }
        }
        resp.status = SearchPipeStatus::Ready;
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    struct MockSearchTransport {
        available_pipes: Mutex<Vec<String>>,
        start_calls: AtomicUsize,
        probe_order: Mutex<Vec<String>>,
    }

    impl MockSearchTransport {
        fn new(available: Vec<String>) -> Self {
            Self {
                available_pipes: Mutex::new(available),
                start_calls: AtomicUsize::new(0),
                probe_order: Mutex::new(Vec::new()),
            }
        }
    }

    impl SearchPipeTransport for MockSearchTransport {
        fn is_pipe_available(&self, pipe_name: &str, _wait_ms: u32) -> bool {
            self.probe_order
                .lock()
                .unwrap()
                .push(pipe_name.to_string());
            self.available_pipes
                .lock()
                .unwrap()
                .iter()
                .any(|p| p == pipe_name)
        }

        fn exchange_frame(&self, _pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String> {
            let req: Value = serde_json::from_slice(request_json).unwrap();
            let qid = req["queryId"].as_u64().unwrap_or(0);
            let resp = json!({
                "queryId": qid,
                "elapsedMs": 4,
                "results": [
                    { "path": r"C:\Work\Cargo.toml", "isDirectory": false, "size": 1024 }
                ]
            });
            Ok(serde_json::to_vec(&resp).unwrap())
        }

        fn trigger_on_demand_start(&self) -> bool {
            self.start_calls.fetch_add(1, Ordering::AcqRel);
            true
        }
    }

    #[test]
    fn endpoint_chain_follows_kernel_auth_then_user_sid_then_token() {
        let sid = "S-1-5-21-1000-2000-3000-1001";
        let tok = "0123456789abcdef0123456789abcdef";
        let chain = build_endpoint_discovery_chain(sid, tok, false);
        assert_eq!(chain.len(), 3);
        assert_eq!(chain[0].kind, SearchEndpointKind::KernelAuth);
        assert_eq!(chain[0].pipe_name, KERNEL_AUTH_PIPE_NAME);
        assert_eq!(chain[1].kind, SearchEndpointKind::UserSid);
        assert!(chain[1].pipe_name.contains("Tools3000SearchPipe_Sid_S-1-5-21"));
        assert_eq!(chain[2].kind, SearchEndpointKind::Token);
        assert!(chain[2].pipe_name.ends_with(tok));

        let portable = build_endpoint_discovery_chain(sid, tok, true);
        assert_eq!(portable.len(), 1);
        assert_eq!(portable[0].kind, SearchEndpointKind::Token);
    }

    #[test]
    fn demand_start_guard_strictly_blocks_empty_query_or_auto_start_false() {
        let sid = "S-1-5-21-1000-2000-3000-1001";
        let tok = "0123456789abcdef0123456789abcdef";
        let transport = Arc::new(MockSearchTransport::new(vec![]));
        let client = SearchPipeClient::new(sid, tok, false, transport.clone());

        // 1. auto_start == false 绝不拉起服务
        let r1 = client.query_files("cargo", 1, 20, false, &[], true, false, None);
        assert_eq!(r1.status, SearchPipeStatus::ServiceNotRunning);
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        // 2. 空查询即使 auto_start == true 也绝不拉起服务
        let r2 = client.query_files("   ", 2, 20, false, &[], true, true, None);
        assert_eq!(r2.status, SearchPipeStatus::Ready);
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        // 3. explicit_user_typed == false 绝不拉起服务
        let r3 = client.query_files("cargo", 3, 20, false, &[], false, true, None);
        assert_eq!(r3.status, SearchPipeStatus::ServiceNotRunning);
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        // 4. 仅用户显式输入非空查询且 auto_start == true 才允许触发按需启动
        let r4 = client.query_files("cargo", 4, 20, false, &[], true, true, None);
        assert_eq!(r4.status, SearchPipeStatus::Starting);
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 1);

        // 验证 folder: 过滤无重复拼接
        assert_eq!(build_effective_query("docs", true), "folder: docs");
        assert_eq!(build_effective_query("folder: docs", true), "folder: docs");
        assert_eq!(build_effective_query("file: docs", true), "file: docs");
    }

    #[test]
    fn resolves_user_sid_fallback_and_parses_results() {
        let sid = "S-1-5-21-1000-2000-3000-1001";
        let tok = "0123456789abcdef0123456789abcdef";
        let sid_pipe = make_user_sid_pipe_name(sid).unwrap();
        let transport = Arc::new(MockSearchTransport::new(vec![sid_pipe.clone()]));
        let client = SearchPipeClient::new(sid, tok, false, transport.clone());

        let resp = client.query_files("cargo", 9, 10, false, &[], true, false, None);
        assert_eq!(resp.status, SearchPipeStatus::Ready);
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.items[0].name, "Cargo.toml");
        // 验证先探测 KernelAuth，再回退 UserSid
        let order = transport.probe_order.lock().unwrap();
        assert_eq!(order[0], KERNEL_AUTH_PIPE_NAME);
        assert_eq!(order[1], sid_pipe);
    }

    #[test]
    fn win32_transport_invokes_registered_demand_start_hook() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        let custom = CallbackSearchPipeTransport::new(Arc::new(move || {
            hits_cb.fetch_add(1, Ordering::AcqRel);
            true
        }));
        assert!(custom.trigger_on_demand_start());
        assert_eq!(hits.load(Ordering::Acquire), 1);

        let global_hits = Arc::new(AtomicUsize::new(0));
        let gh = Arc::clone(&global_hits);
        set_global_search_pipe_demand_start_hook(Arc::new(move || {
            gh.fetch_add(1, Ordering::AcqRel);
            true
        }));
        assert!(Win32SearchPipeTransport.trigger_on_demand_start());
        assert_eq!(global_hits.load(Ordering::Acquire), 1);
        clear_global_search_pipe_demand_start_hook();
        assert!(!Win32SearchPipeTransport.trigger_on_demand_start());
    }
}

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
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BAD_PIPE, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_INVALID_HANDLE,
    ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY,
    ERROR_PIPE_LISTENING, ERROR_PIPE_NOT_CONNECTED, ERROR_SEM_TIMEOUT, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::core::PCWSTR;

use crate::constants::{
    FRAME_HEADER_SIZE, KERNEL_AUTH_PIPE_NAME, MAX_DIALOG_PRIORITIES, MAX_SEARCH_QUERY_UTF8_BYTES,
    PIPE_IO_CHUNK_BYTES, PIPE_TOKEN_HEX_LENGTH, TOKEN_PIPE_PREFIX, USER_SID_PIPE_PREFIX,
};
use crate::framing::{FrameLimit, decode_frame_header, encode_frame_header};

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

/// 客户端命名管道连接池上限（对齐 `main:SearchPlugin.cpp` `kMaxPooledPipes = 4`）。
pub const MAX_POOLED_SEARCH_PIPES: usize = 4;
/// 连接池空闲过期时间（45 秒，对齐 `main:kMaxPooledPipeIdleMs`）。
const MAX_POOLED_PIPE_IDLE: Duration = Duration::from_secs(45);
/// 遇 `ERROR_PIPE_BUSY` 时最大指数退避重试次数。
const MAX_PIPE_OPEN_RETRIES: usize = 6;
/// 透明重连遇瞬时 `ERROR_FILE_NOT_FOUND(2)` 时的极短退避序列（5 次累计 60ms），
/// 专门吸收旧版单帧服务端或服务瞬时重建管道的毫秒级 0 实例窗口，严禁用于首次冷建连。
const RECONNECT_NOT_FOUND_BACKOFF_MS: [u64; 5] = [4, 8, 12, 16, 20];
/// 写请求帧超时（毫秒）。
const PIPE_WRITE_TIMEOUT_MS: u32 = 5_000;
/// 轻量控制/取消帧读超时（毫秒）。
const PIPE_CONTROL_READ_TIMEOUT_MS: u32 = 3_000;
/// 常规检索/视口读超时（毫秒）。
const PIPE_DEFAULT_READ_TIMEOUT_MS: u32 = 30_000;
/// 内容搜索/重建/同步长读超时（毫秒，杜绝永久挂死同时不误杀大内容查询）。
const PIPE_LONG_READ_TIMEOUT_MS: u32 = 120_000;

struct PooledPipeConnection {
    pipe_name: String,
    handle: HANDLE,
    event: HANDLE,
    last_used: Instant,
}

// SAFETY: Win32 命名管道句柄与手工重置事件句柄仅在受互斥池保护检出后由单一线程独占使用，跨线程转移安全。
unsafe impl Send for PooledPipeConnection {}

impl PooledPipeConnection {
    fn is_valid(&self) -> bool {
        self.handle != INVALID_HANDLE_VALUE
            && !self.handle.0.is_null()
            && self.event != INVALID_HANDLE_VALUE
            && !self.event.0.is_null()
    }

    fn close(&mut self) {
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.0.is_null() {
            unsafe {
                let _ = CancelIoEx(self.handle, None);
                let _ = CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
        if self.event != INVALID_HANDLE_VALUE && !self.event.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.event);
            }
            self.event = INVALID_HANDLE_VALUE;
        }
    }
}

impl Drop for PooledPipeConnection {
    fn drop(&mut self) {
        self.close();
    }
}

static SEARCH_PIPE_POOL: OnceLock<Mutex<Vec<PooledPipeConnection>>> = OnceLock::new();

fn search_pipe_pool() -> &'static Mutex<Vec<PooledPipeConnection>> {
    SEARCH_PIPE_POOL.get_or_init(|| Mutex::new(Vec::with_capacity(MAX_POOLED_SEARCH_PIPES)))
}

/// 主动清空并关闭全部搜索命名管道连接池（供宿主退出或测试清理调用）。
pub fn clear_pooled_search_pipes() {
    if let Some(pool) = SEARCH_PIPE_POOL.get() {
        let mut drained = {
            let mut g = pool.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *g)
        };
        for conn in &mut drained {
            conn.close();
        }
    }
}

/// 清理连接池中指向指定管道的全部陈旧句柄（服务停机或重启断连后立即止损，避免后续连续踩雷）。
fn clear_pooled_pipes_for(pipe_name: &str) {
    if let Some(pool) = SEARCH_PIPE_POOL.get() {
        let mut evicted = Vec::new();
        {
            let mut g = pool.lock().unwrap_or_else(|e| e.into_inner());
            let mut i = 0usize;
            while i < g.len() {
                if g[i].pipe_name == pipe_name {
                    evicted.push(g.swap_remove(i));
                } else {
                    i += 1;
                }
            }
        }
        for conn in &mut evicted {
            conn.close();
        }
    }
}

/// 遇 `ERROR_PIPE_BUSY` 时主动驱逐 1 条空闲池连接释放服务端 worker 槽位，杜绝连接池自饥饿死锁。
fn evict_one_pooled_pipe_for(pipe_name: &str) -> bool {
    let Some(pool) = SEARCH_PIPE_POOL.get() else {
        return false;
    };
    let victim = {
        let mut g = pool.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = g.iter().position(|c| c.pipe_name == pipe_name) {
            Some(g.remove(pos))
        } else if !g.is_empty() {
            Some(g.remove(0))
        } else {
            None
        }
    };
    if let Some(mut conn) = victim {
        conn.close();
        true
    } else {
        false
    }
}

fn checkout_pooled_pipe(pipe_name: &str) -> Option<PooledPipeConnection> {
    let now = Instant::now();
    let mut expired = Vec::new();
    let chosen = {
        let mut guard = search_pipe_pool().lock().unwrap_or_else(|e| e.into_inner());
        let mut idx = 0usize;
        while idx < guard.len() {
            let stale = !guard[idx].is_valid()
                || now.saturating_duration_since(guard[idx].last_used) >= MAX_POOLED_PIPE_IDLE;
            if stale {
                expired.push(guard.swap_remove(idx));
            } else {
                idx += 1;
            }
        }
        guard
            .iter()
            .rposition(|c| c.pipe_name == pipe_name)
            .map(|pos| guard.remove(pos))
    };
    for mut conn in expired {
        conn.close();
    }
    chosen
}

fn checkin_pooled_pipe(mut conn: PooledPipeConnection) {
    if !conn.is_valid() {
        conn.close();
        return;
    }
    conn.last_used = Instant::now();
    let mut evicted = None;
    {
        let mut guard = search_pipe_pool().lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_POOLED_SEARCH_PIPES {
            evicted = Some(guard.remove(0));
        }
        guard.push(conn);
    }
    if let Some(mut old) = evicted {
        old.close();
    }
}

#[derive(Debug)]
enum OverlappedPipeError {
    Reconnectable(String),
    Timeout(String),
    Fatal(String),
}

impl OverlappedPipeError {
    fn into_message(self) -> String {
        match self {
            Self::Reconnectable(m) | Self::Timeout(m) | Self::Fatal(m) => m,
        }
    }
}

fn is_reconnectable_win32_err(code: u32) -> bool {
    code == ERROR_BROKEN_PIPE.0
        || code == ERROR_PIPE_NOT_CONNECTED.0
        || code == ERROR_NO_DATA.0
        || code == ERROR_BAD_PIPE.0
        || code == ERROR_OPERATION_ABORTED.0
        || code == ERROR_PIPE_LISTENING.0
        || code == ERROR_INVALID_HANDLE.0
}

fn resolve_read_timeout_ms_for_request(request_json: &[u8]) -> u32 {
    // 扫描完整请求帧（封顶 64KiB）：禁止仅截断前 384 字节，防止长 excludes / contentDisabledExts
    // 数组把排在字母序后面的 `"searchMode":"content"` 挤出扫描窗而错用短超时。
    let scan_len = request_json.len().min(64 * 1024);
    let body = String::from_utf8_lossy(&request_json[..scan_len]);
    if body.contains("\"action\":\"cancel\"")
        || body.contains("\"action\": \"cancel\"")
        || body.contains("\"action\":\"closeViewport\"")
        || body.contains("\"action\": \"closeViewport\"")
        || body.contains("\"action\":\"getIndexGeneration\"")
        || body.contains("\"action\": \"getIndexGeneration\"")
        || body.contains("\"action\":\"getDbStats\"")
        || body.contains("\"action\": \"getDbStats\"")
    {
        return PIPE_CONTROL_READ_TIMEOUT_MS;
    }
    if body.contains("\"searchMode\":\"content\"")
        || body.contains("\"searchMode\": \"content\"")
        || body.contains("\"searchMode\":\"both\"")
        || body.contains("\"searchMode\": \"both\"")
        || body.contains("content:")
        || body.contains("\"action\":\"rebuild\"")
        || body.contains("\"action\": \"rebuild\"")
        || body.contains("\"action\":\"sync\"")
        || body.contains("\"action\": \"sync\"")
        || body.contains("\"action\":\"saveSnapshot\"")
        || body.contains("\"action\": \"saveSnapshot\"")
    {
        return PIPE_LONG_READ_TIMEOUT_MS;
    }
    PIPE_DEFAULT_READ_TIMEOUT_MS
}

fn write_exact_overlapped(
    conn: &PooledPipeConnection,
    mut data: &[u8],
    timeout_ms: u32,
) -> Result<(), OverlappedPipeError> {
    while !data.is_empty() {
        let chunk = data.len().min(PIPE_IO_CHUNK_BYTES);
        unsafe {
            let _ = ResetEvent(conn.event);
        }
        let mut ov = OVERLAPPED {
            hEvent: conn.event,
            ..Default::default()
        };
        let mut written: u32 = 0;
        // 严格遵守 Win32 FILE_FLAG_OVERLAPPED 规范：lpNumberOfBytesWritten 置 None，统一经 GetOverlappedResult 权威读取字节数
        let res = unsafe { WriteFile(conn.handle, Some(&data[..chunk]), None, Some(&mut ov)) };
        if res.is_ok() {
            if unsafe { GetOverlappedResult(conn.handle, &ov, &mut written, false) }.is_err() {
                let gerr = unsafe { GetLastError().0 };
                let msg = format!("write search request result failed (win32={gerr})");
                return if is_reconnectable_win32_err(gerr) {
                    Err(OverlappedPipeError::Reconnectable(msg))
                } else {
                    Err(OverlappedPipeError::Fatal(msg))
                };
            }
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let wait = unsafe { WaitForSingleObject(conn.event, timeout_ms) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(conn.handle, Some(&ov));
                        let mut dummy = 0u32;
                        let _ = GetOverlappedResult(conn.handle, &ov, &mut dummy, true);
                    }
                    return Err(OverlappedPipeError::Timeout(format!(
                        "write search request timed out after {timeout_ms}ms"
                    )));
                }
                if unsafe { GetOverlappedResult(conn.handle, &ov, &mut written, false) }.is_err() {
                    let gerr = unsafe { GetLastError().0 };
                    let msg = format!("write search request failed (win32={gerr})");
                    return if is_reconnectable_win32_err(gerr) {
                        Err(OverlappedPipeError::Reconnectable(msg))
                    } else {
                        Err(OverlappedPipeError::Fatal(msg))
                    };
                }
            } else {
                let msg = format!("write search request failed (win32={})", err.0);
                return if is_reconnectable_win32_err(err.0) {
                    Err(OverlappedPipeError::Reconnectable(msg))
                } else {
                    Err(OverlappedPipeError::Fatal(msg))
                };
            }
        }
        if written == 0 {
            return Err(OverlappedPipeError::Reconnectable(
                "write search request wrote 0 bytes".to_string(),
            ));
        }
        data = &data[written as usize..];
    }
    Ok(())
}

fn read_exact_overlapped(
    conn: &PooledPipeConnection,
    mut buf: &mut [u8],
    timeout_ms: u32,
) -> Result<(), OverlappedPipeError> {
    while !buf.is_empty() {
        let chunk = buf.len().min(PIPE_IO_CHUNK_BYTES);
        unsafe {
            let _ = ResetEvent(conn.event);
        }
        let mut ov = OVERLAPPED {
            hEvent: conn.event,
            ..Default::default()
        };
        let mut got: u32 = 0;
        // 严格遵守 Win32 FILE_FLAG_OVERLAPPED 规范：lpNumberOfBytesRead 置 None，统一经 GetOverlappedResult 权威读取字节数
        let res = unsafe { ReadFile(conn.handle, Some(&mut buf[..chunk]), None, Some(&mut ov)) };
        if res.is_ok() {
            if unsafe { GetOverlappedResult(conn.handle, &ov, &mut got, false) }.is_err() {
                let gerr = unsafe { GetLastError().0 };
                let msg = format!("read search response result failed (win32={gerr})");
                return if is_reconnectable_win32_err(gerr) {
                    Err(OverlappedPipeError::Reconnectable(msg))
                } else {
                    Err(OverlappedPipeError::Fatal(msg))
                };
            }
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let wait = unsafe { WaitForSingleObject(conn.event, timeout_ms) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(conn.handle, Some(&ov));
                        let mut dummy = 0u32;
                        let _ = GetOverlappedResult(conn.handle, &ov, &mut dummy, true);
                    }
                    return Err(OverlappedPipeError::Timeout(format!(
                        "read search response timed out after {timeout_ms}ms"
                    )));
                }
                if unsafe { GetOverlappedResult(conn.handle, &ov, &mut got, false) }.is_err() {
                    let gerr = unsafe { GetLastError().0 };
                    let msg = format!("read search response failed (win32={gerr})");
                    return if is_reconnectable_win32_err(gerr) {
                        Err(OverlappedPipeError::Reconnectable(msg))
                    } else {
                        Err(OverlappedPipeError::Fatal(msg))
                    };
                }
            } else {
                let msg = format!("read search response failed (win32={})", err.0);
                return if is_reconnectable_win32_err(err.0) {
                    Err(OverlappedPipeError::Reconnectable(msg))
                } else {
                    Err(OverlappedPipeError::Fatal(msg))
                };
            }
        }
        if got == 0 {
            return Err(OverlappedPipeError::Reconnectable(
                "read search response hit EOF".to_string(),
            ));
        }
        buf = &mut buf[got as usize..];
    }
    Ok(())
}

fn exchange_overlapped_on_conn(
    conn: &PooledPipeConnection,
    request_json: &[u8],
    read_timeout_ms: u32,
) -> Result<Vec<u8>, OverlappedPipeError> {
    if request_json.is_empty() || request_json.len() > FrameLimit::Request1MiB.max_bytes() as usize {
        return Err(OverlappedPipeError::Fatal(
            "search request payload size out of frame limit".to_string(),
        ));
    }
    let header = encode_frame_header(request_json.len() as u32);
    // 常规请求（<= 64KiB - 4B）合并单次 WriteFile 原子发出，减半内核切换并确保首帧完整到达服务端鉴权前
    if request_json.len() <= PIPE_IO_CHUNK_BYTES - FRAME_HEADER_SIZE {
        let mut combined = Vec::with_capacity(FRAME_HEADER_SIZE + request_json.len());
        combined.extend_from_slice(&header);
        combined.extend_from_slice(request_json);
        write_exact_overlapped(conn, &combined, PIPE_WRITE_TIMEOUT_MS)?;
    } else {
        write_exact_overlapped(conn, &header, PIPE_WRITE_TIMEOUT_MS)?;
        write_exact_overlapped(conn, request_json, PIPE_WRITE_TIMEOUT_MS)?;
    }

    let mut resp_header = [0u8; FRAME_HEADER_SIZE];
    read_exact_overlapped(conn, &mut resp_header, read_timeout_ms)?;
    let resp_len = decode_frame_header(resp_header, FrameLimit::SearchResponse64MiB)
        .map_err(|e| OverlappedPipeError::Fatal(format!("invalid search response header: {e}")))?
        as usize;

    let mut body = Vec::with_capacity(resp_len.min(PIPE_IO_CHUNK_BYTES));
    let mut remaining = resp_len;
    let mut chunk_buf = vec![0u8; remaining.min(PIPE_IO_CHUNK_BYTES)];
    while remaining > 0 {
        let want = remaining.min(chunk_buf.len());
        read_exact_overlapped(conn, &mut chunk_buf[..want], read_timeout_ms)?;
        body.extend_from_slice(&chunk_buf[..want]);
        remaining -= want;
    }
    Ok(body)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipeOpenMode {
    /// 首次冷建连：遇 `ERROR_FILE_NOT_FOUND` 立即返回，零拖慢冷启动与 `DEMAND_START` 触发。
    FreshCold,
    /// 连接池旧连接断开后的透明重连：允许在 `<= 60ms` 短预算内吸收服务端瞬时重建管道窗口。
    TransparentReconnect,
}

fn open_fresh_overlapped_pipe(
    pipe_name: &str,
    mode: PipeOpenMode,
) -> Result<PooledPipeConnection, String> {
    let wide = to_wide_null(pipe_name);
    let mut busy_retries = 0usize;
    let mut not_found_retries = 0usize;
    let last_err = loop {
        let opened = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        if let Ok(handle) = opened
            && handle != INVALID_HANDLE_VALUE
            && !handle.0.is_null()
        {
            let ev = unsafe { CreateEventW(None, true, false, None) };
            match ev {
                Ok(event) if event != INVALID_HANDLE_VALUE && !event.0.is_null() => {
                    return Ok(PooledPipeConnection {
                        pipe_name: pipe_name.to_string(),
                        handle,
                        event,
                        last_used: Instant::now(),
                    });
                }
                _ => {
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                    return Err("CreateEventW for search pipe overlapped IO failed".to_string());
                }
            }
        }
        let err = unsafe { GetLastError() };
        if (err == ERROR_PIPE_BUSY || err == ERROR_SEM_TIMEOUT)
            && busy_retries + 1 < MAX_PIPE_OPEN_RETRIES
        {
            // 若全部服务端实例均被占用，先驱逐 1 条本端空闲池连接释放 worker 槽位，杜绝自饥饿死锁
            let _ = evict_one_pooled_pipe_for(pipe_name);
            // 指数退避等待管道空闲（15ms -> 30ms -> 60ms -> 120ms -> 240ms），杜绝瞬时高并发假离线
            let wait_ms = (15u32 << busy_retries.min(4)).min(300);
            busy_retries += 1;
            unsafe {
                let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), wait_ms);
            }
            continue;
        }
        if mode == PipeOpenMode::TransparentReconnect
            && err == ERROR_FILE_NOT_FOUND
            && not_found_retries < RECONNECT_NOT_FOUND_BACKOFF_MS.len()
        {
            let backoff_ms = RECONNECT_NOT_FOUND_BACKOFF_MS[not_found_retries];
            not_found_retries += 1;
            std::thread::sleep(Duration::from_millis(backoff_ms));
            continue;
        }
        break err.0;
    };
    Err(format!(
        "failed to open search pipe '{pipe_name}' (win32={last_err})"
    ))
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
        let err = unsafe { GetLastError() };
        err == ERROR_PIPE_BUSY || err == ERROR_SEM_TIMEOUT
    }

    fn exchange_frame(&self, pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String> {
        let read_timeout_ms = resolve_read_timeout_ms_for_request(request_json);
        let mut open_mode = PipeOpenMode::FreshCold;

        // 1. 优先复用连接池中的持久连接（零建连、服务端零重复鉴权）
        if let Some(mut pooled) = checkout_pooled_pipe(pipe_name) {
            match exchange_overlapped_on_conn(&pooled, request_json, read_timeout_ms) {
                Ok(resp) => {
                    checkin_pooled_pipe(pooled);
                    return Ok(resp);
                }
                Err(OverlappedPipeError::Reconnectable(_)) => {
                    // 服务端空闲超时/重启或兼容旧版单帧服务端断开连接：静默丢弃并透明新建连接重试
                    pooled.close();
                    open_mode = PipeOpenMode::TransparentReconnect;
                }
                Err(err) => {
                    pooled.close();
                    return Err(err.into_message());
                }
            }
        }

        // 2. 建立新鲜连接并执行带超时控制的 OVERLAPPED 帧交换，成功后归还连接池
        let mut fresh = match open_fresh_overlapped_pipe(pipe_name, open_mode) {
            Ok(conn) => conn,
            Err(err) => {
                clear_pooled_pipes_for(pipe_name);
                return Err(err);
            }
        };
        match exchange_overlapped_on_conn(&fresh, request_json, read_timeout_ms) {
            Ok(resp) => {
                checkin_pooled_pipe(fresh);
                Ok(resp)
            }
            Err(err) => {
                fresh.close();
                if matches!(err, OverlappedPipeError::Reconnectable(_)) {
                    clear_pooled_pipes_for(pipe_name);
                }
                Err(err.into_message())
            }
        }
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

    #[test]
    fn win32_pooled_search_pipe_reuses_persistent_keepalive_connection() {
        use std::sync::atomic::AtomicUsize;
        use windows::Win32::Foundation::ERROR_PIPE_CONNECTED;
        use windows::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX};
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        };
        use crate::framing::{read_frame_handle, write_frame_handle};

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pipe_name = format!(r"\\.\pipe\t3k_pool_test_{}_{ts}", std::process::id());
        let wide_srv = to_wide_null(&pipe_name);
        let accept_count = Arc::new(AtomicUsize::new(0));
        let frame_count = Arc::new(AtomicUsize::new(0));
        let ac = Arc::clone(&accept_count);
        let fc = Arc::clone(&frame_count);

        let srv_handle = std::thread::spawn(move || {
            let h = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide_srv.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    4,
                    65_536,
                    65_536,
                    5_000,
                    None,
                )
            };
            assert!(h != INVALID_HANDLE_VALUE && !h.0.is_null());
            let ok = unsafe {
                ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
            };
            assert!(ok);
            ac.fetch_add(1, Ordering::AcqRel);
            while let Ok(req) = read_frame_handle(h, FrameLimit::Request1MiB) {
                fc.fetch_add(1, Ordering::AcqRel);
                let _ = write_frame_handle(h, &req, FrameLimit::SearchResponse64MiB);
            }
            unsafe {
                let _ = FlushFileBuffers(h);
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            }
        });

        // 等待测试管道服务端挂起
        for _ in 0..30 {
            if Win32SearchPipeTransport.is_pipe_available(&pipe_name, 20) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // 连续发起 10 次请求：必须复用连接池中的同一条连接，服务端仅 accept 1 次！
        for i in 0..10 {
            let payload = format!(r#"{{"action":"getIndexGeneration","seq":{i}}}"#);
            let resp = Win32SearchPipeTransport
                .exchange_frame(&pipe_name, payload.as_bytes())
                .expect("pooled exchange_frame must succeed");
            assert_eq!(resp, payload.as_bytes());
        }
        assert_eq!(accept_count.load(Ordering::Acquire), 1);
        assert_eq!(frame_count.load(Ordering::Acquire), 10);

        clear_pooled_pipes_for(&pipe_name);
        let _ = srv_handle.join();
    }

    #[test]
    fn win32_pooled_search_pipe_recovers_transparently_from_single_frame_legacy_server_and_disconnects() {
        use std::sync::atomic::AtomicUsize;
        use windows::Win32::Foundation::ERROR_PIPE_CONNECTED;
        use windows::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX};
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        };
        use crate::framing::{read_frame_handle, write_frame_handle};

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pipe_name = format!(r"\\.\pipe\t3k_legacy_1frame_test_{}_{ts}", std::process::id());
        let wide_srv = to_wide_null(&pipe_name);
        let served = Arc::new(AtomicUsize::new(0));
        let served_srv = Arc::clone(&served);

        let create_instance = |wide: &[u16]| -> HANDLE {
            let h = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    4,
                    65_536,
                    65_536,
                    5_000,
                    None,
                )
            };
            assert!(h != INVALID_HANDLE_VALUE && !h.0.is_null());
            h
        };

        // 模拟旧版单帧服务端：每处理完 1 帧就立即 DisconnectNamedPipe + CloseHandle；
        // 先预建下一监听实例再释放旧实例，彻底消除高负载下 OS 调度抢占造成的 0 实例窗口。
        let srv_handle = std::thread::spawn(move || {
            let mut cur_h = create_instance(&wide_srv);
            for round in 0..5 {
                let ok = unsafe {
                    ConnectNamedPipe(cur_h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
                };
                assert!(ok);
                if let Ok(req) = read_frame_handle(cur_h, FrameLimit::Request1MiB) {
                    served_srv.fetch_add(1, Ordering::AcqRel);
                    let _ = write_frame_handle(cur_h, &req, FrameLimit::SearchResponse64MiB);
                }
                let next_h = if round + 1 < 5 {
                    Some(create_instance(&wide_srv))
                } else {
                    None
                };
                unsafe {
                    let _ = FlushFileBuffers(cur_h);
                    let _ = DisconnectNamedPipe(cur_h);
                    let _ = CloseHandle(cur_h);
                }
                if let Some(nh) = next_h {
                    cur_h = nh;
                }
            }
        });

        for _ in 0..30 {
            if Win32SearchPipeTransport.is_pipe_available(&pipe_name, 20) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // 客户端连接池复用到旧连接后遇服务端断开，必须自动透明重建连接并 5/5 全部成功！
        for i in 0..5 {
            let payload = format!(r#"{{"action":"getDbStats","legacySeq":{i}}}"#);
            let resp = Win32SearchPipeTransport
                .exchange_frame(&pipe_name, payload.as_bytes())
                .expect("client must transparently reconnect against single-frame legacy server");
            assert_eq!(resp, payload.as_bytes());
        }
        assert_eq!(served.load(Ordering::Acquire), 5);

        clear_pooled_pipes_for(&pipe_name);
        let _ = srv_handle.join();
    }

    #[test]
    fn win32_transparent_reconnect_absorbs_brief_recreate_window_while_cold_open_fails_fast() {
        use std::sync::atomic::AtomicUsize;
        use windows::Win32::Foundation::ERROR_PIPE_CONNECTED;
        use windows::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX};
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        };
        use crate::framing::{read_frame_handle, write_frame_handle};

        // 1. 预算不变量：透明重连遇 ERROR_FILE_NOT_FOUND 的累计退避必须 <= 60ms
        let total_backoff_ms: u64 = RECONNECT_NOT_FOUND_BACKOFF_MS.iter().sum();
        assert!(
            total_backoff_ms <= 60,
            "reconnect backoff budget must stay <= 60ms, got {total_backoff_ms}ms"
        );

        // 2. 首次冷建连遇不存在的管道必须立即返回 win32=2，绝不进入退避拖慢 DEMAND_START
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let absent_pipe = format!(r"\\.\pipe\t3k_absent_cold_test_{}_{ts}", std::process::id());
        let cold_err = open_fresh_overlapped_pipe(&absent_pipe, PipeOpenMode::FreshCold)
            .err()
            .expect("cold open on absent pipe must fail");
        assert!(
            cold_err.contains("win32=2"),
            "expected ERROR_FILE_NOT_FOUND(2), got: {cold_err}"
        );

        // 3. 模拟服务端单实例关闭后存在短暂 0 实例重建窗口（6ms）：
        //    客户端复用池连接遇断开后进入 TransparentReconnect，必须在短退避内无缝恢复！
        let pipe_name = format!(r"\\.\pipe\t3k_recreate_win_test_{}_{ts}", std::process::id());
        let wide_srv = to_wide_null(&pipe_name);
        let served = Arc::new(AtomicUsize::new(0));
        let served_srv = Arc::clone(&served);

        let srv_handle = std::thread::spawn(move || {
            for round in 0..2 {
                let h = unsafe {
                    CreateNamedPipeW(
                        PCWSTR(wide_srv.as_ptr()),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                        4,
                        65_536,
                        65_536,
                        5_000,
                        None,
                    )
                };
                assert!(h != INVALID_HANDLE_VALUE && !h.0.is_null());
                let ok = unsafe {
                    ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
                };
                assert!(ok);
                if let Ok(req) = read_frame_handle(h, FrameLimit::Request1MiB) {
                    served_srv.fetch_add(1, Ordering::AcqRel);
                    let _ = write_frame_handle(h, &req, FrameLimit::SearchResponse64MiB);
                }
                unsafe {
                    let _ = FlushFileBuffers(h);
                    let _ = DisconnectNamedPipe(h);
                    let _ = CloseHandle(h);
                }
                if round == 0 {
                    // 刻意制造 6ms 的 0 实例窗口以验证透明重连短退避自愈能力
                    std::thread::sleep(Duration::from_millis(6));
                }
            }
        });

        for _ in 0..30 {
            if Win32SearchPipeTransport.is_pipe_available(&pipe_name, 20) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        for i in 0..2 {
            let payload = format!(r#"{{"action":"getDbStats","recreateSeq":{i}}}"#);
            let resp = Win32SearchPipeTransport
                .exchange_frame(&pipe_name, payload.as_bytes())
                .expect("transparent reconnect must recover from brief 0-instance pipe recreate window");
            assert_eq!(resp, payload.as_bytes());
        }
        assert_eq!(served.load(Ordering::Acquire), 2);

        clear_pooled_pipes_for(&pipe_name);
        let _ = srv_handle.join();
    }

    #[test]
    fn content_search_timeout_handles_long_excludes_payload_beyond_384_bytes() {
        let long_excludes = (0..40)
            .map(|i| format!(r#""C:\\Users\\demo\\Workspace\\VeryLongExcludeDirectory_{i:02}\\node_modules""#))
            .collect::<Vec<_>>()
            .join(",");
        let payload = format!(
            r#"{{"action":"search","excludes":[{long_excludes}],"query":"update owor","searchMode":"content"}}"#
        );
        assert!(payload.len() > 2048);
        assert_eq!(
            resolve_read_timeout_ms_for_request(payload.as_bytes()),
            PIPE_LONG_READ_TIMEOUT_MS
        );

        let spaced_payload = format!(
            r#"{{"action": "search", "excludes": [{long_excludes}], "searchMode": "content"}}"#
        );
        assert_eq!(
            resolve_read_timeout_ms_for_request(spaced_payload.as_bytes()),
            PIPE_LONG_READ_TIMEOUT_MS
        );

        let name_payload = format!(
            r#"{{"action":"search","excludes":[{long_excludes}],"query":"update","searchMode":"name"}}"#
        );
        assert_eq!(
            resolve_read_timeout_ms_for_request(name_payload.as_bytes()),
            PIPE_DEFAULT_READ_TIMEOUT_MS
        );
    }
}

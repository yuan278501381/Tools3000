//! 跨平台控制面传输层抽象 (`ControlTransport`) 与多实例端点命名规范。
//!
//! - Windows: `\\.\pipe\<ns>_cli_s<sid>_u<compact_sid_tag>`（多实例并发管道）；
//! - macOS / Linux: `$XDG_RUNTIME_DIR/tools3000/<ns>.sock` 或 `/tmp/tools3000-<uid>/<ns>.sock`。

use std::fmt;
use std::path::PathBuf;

use crate::constants::{CLI_PIPE_CHANNEL_TAG, UDS_SOCKET_EXTENSION};
use crate::envelope::{ControlRequest, ControlResponse};
use crate::error::{ProtocolError, ProtocolErrorCode};

/// 传输层错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    HostOffline,
    Io(String),
    InvalidFrame(String),
    Timeout,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HostOffline => write!(f, "control host is offline"),
            Self::Io(msg) => write!(f, "control transport I/O error: {msg}"),
            Self::InvalidFrame(msg) => write!(f, "invalid control frame: {msg}"),
            Self::Timeout => write!(f, "control transport timed out"),
        }
    }
}

impl std::error::Error for TransportError {}

impl From<TransportError> for ProtocolError {
    fn from(value: TransportError) -> Self {
        match value {
            TransportError::HostOffline => Self::host_offline(),
            TransportError::Io(m) => Self::new(ProtocolErrorCode::TransportIo, m),
            TransportError::InvalidFrame(m) => Self::new(ProtocolErrorCode::InvalidParams, m),
            TransportError::Timeout => {
                Self::new(ProtocolErrorCode::TransportIo, "control transport timed out")
            }
        }
    }
}

/// 跨平台控制端通信抽象。
pub trait ControlTransport: Send + Sync {
    /// 返回底层端点名称（Windows 命名管道路径或 Unix Domain Socket 路径）。
    fn endpoint_name(&self) -> &str;

    /// 判断宿主机控制端点当前是否可连接（严守 `DEMAND_START` 不主动拉起服务）。
    fn is_host_online(&self) -> bool;

    /// 发送结构化控制请求并等待响应。
    fn send_request(&self, req: &ControlRequest) -> Result<ControlResponse, TransportError>;
}

/// 对字符串做紧凑 64-bit FNV-1a 编码（与 `t3k-isolation::compact_sid_tag` 1:1 保持算法同构，零跨 crate 依赖）。
pub fn compact_sid_tag(user_sid: &str) -> String {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    for b in user_sid.trim().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{hash:016x}")
}

/// 清洗命名空间标识，仅保留 `[A-Za-z0-9_-]`。
pub fn sanitize_namespace_segment(raw: &str) -> String {
    let filtered: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    if filtered.is_empty() {
        "Tools3000".to_string()
    } else {
        filtered
    }
}

/// 生成 Windows P1 多客户端并发 CLI 控制命名管道路径：`\\.\pipe\<ns>_cli_s<sid>_u<tag>`。
pub fn resolve_windows_cli_pipe_name(
    namespace_prefix: &str,
    session_id: u32,
    user_sid: &str,
) -> String {
    let ns = sanitize_namespace_segment(namespace_prefix);
    let sid_tag = compact_sid_tag(user_sid);
    format!(r"\\.\pipe\{ns}_{CLI_PIPE_CHANNEL_TAG}_s{session_id}_u{sid_tag}")
}

/// 生成跨平台 Unix Domain Socket 控制路径：
/// `$XDG_RUNTIME_DIR/tools3000/<ns>.<ext>` 或 `/tmp/tools3000-<uid>/<ns>.<ext>`。
pub fn resolve_unix_control_socket_path(
    xdg_runtime_dir: Option<&str>,
    uid: u32,
    namespace_prefix: &str,
) -> PathBuf {
    let ns = sanitize_namespace_segment(namespace_prefix);
    let file_name = format!("{ns}.{UDS_SOCKET_EXTENSION}");
    if let Some(dir) = xdg_runtime_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(dir).join("tools3000").join(file_name);
    }
    PathBuf::from(format!("/tmp/tools3000-{uid}")).join(file_name)
}

/// 内存回环传输实现（供纯离线单元测试与 Mock 校验使用）。
pub struct LoopbackControlTransport<F>
where
    F: Fn(&ControlRequest) -> Result<ControlResponse, TransportError> + Send + Sync,
{
    endpoint: String,
    online: bool,
    handler: F,
}

impl<F> LoopbackControlTransport<F>
where
    F: Fn(&ControlRequest) -> Result<ControlResponse, TransportError> + Send + Sync,
{
    pub fn new(endpoint: impl Into<String>, online: bool, handler: F) -> Self {
        Self {
            endpoint: endpoint.into(),
            online,
            handler,
        }
    }
}

impl<F> ControlTransport for LoopbackControlTransport<F>
where
    F: Fn(&ControlRequest) -> Result<ControlResponse, TransportError> + Send + Sync,
{
    fn endpoint_name(&self) -> &str {
        &self.endpoint
    }

    fn is_host_online(&self) -> bool {
        self.online
    }

    fn send_request(&self, req: &ControlRequest) -> Result<ControlResponse, TransportError> {
        if !self.online {
            return Err(TransportError::HostOffline);
        }
        (self.handler)(req)
    }
}

//! 跨平台全双工线协议、4 字节小端分帧编解码 (`FrameLimit` / `FramingError`)、
//! 双管道参数解析 (`HostPipeArgs`) 与前台激活权移交判定 (SSOT)。

use std::fmt;
use std::io::{self, Read, Write};

use crate::constants::{
    FRAME_HEADER_SIZE, MAX_EXTENDED_BRIDGE_BYTES, MAX_REQUEST_FRAME_BYTES,
    MAX_SEARCH_RESPONSE_FRAME_BYTES, MAX_UI_FRAME_BYTES, PIPE_IO_CHUNK_BYTES,
};

/// 标准化帧净荷上限档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLimit {
    Request1MiB,
    Ui32MiB,
    MediaExtended36MiB,
    SearchResponse64MiB,
    Custom(u32),
}

impl FrameLimit {
    #[inline]
    pub const fn max_bytes(self) -> u32 {
        match self {
            Self::Request1MiB => MAX_REQUEST_FRAME_BYTES,
            Self::Ui32MiB => MAX_UI_FRAME_BYTES,
            Self::MediaExtended36MiB => MAX_EXTENDED_BRIDGE_BYTES,
            Self::SearchResponse64MiB => MAX_SEARCH_RESPONSE_FRAME_BYTES,
            Self::Custom(v) => v,
        }
    }
}

/// 分帧编解码错误。
#[derive(Debug)]
pub enum FramingError {
    EmptyFrame,
    ExceedsLimit { actual: usize, limit: u32 },
    Truncated { expected: usize, actual: usize },
    InvalidUtf8(std::string::FromUtf8Error),
    Io(io::Error),
    PipeClosed,
}

impl fmt::Display for FramingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyFrame => write!(f, "IPC frame length must be > 0"),
            Self::ExceedsLimit { actual, limit } => {
                write!(f, "IPC frame size {actual} exceeds limit {limit}")
            }
            Self::Truncated { expected, actual } => {
                write!(
                    f,
                    "truncated IPC frame: expected {expected} bytes, got {actual}"
                )
            }
            Self::InvalidUtf8(e) => write!(f, "invalid UTF-8 IPC frame payload: {e}"),
            Self::Io(e) => write!(f, "IPC framing I/O error: {e}"),
            Self::PipeClosed => write!(f, "named pipe closed or handle invalid"),
        }
    }
}

impl std::error::Error for FramingError {}

impl From<io::Error> for FramingError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// 将净荷长度编码为 4 字节小端前缀。
#[inline]
pub const fn encode_frame_header(payload_bytes: u32) -> [u8; FRAME_HEADER_SIZE] {
    payload_bytes.to_le_bytes()
}

/// 校验净荷大小是否落在 `(0, limit]` 合法区间内。
#[inline]
pub const fn fits_in_frame(payload_bytes: usize, limit: FrameLimit) -> bool {
    let max = limit.max_bytes() as usize;
    payload_bytes > 0 && payload_bytes <= max
}

/// 解析 4 字节小端长度前缀，严格校验非零且不超上限（阻断伪造超大长度头导致 OOM）。
pub const fn decode_frame_header(
    header: [u8; FRAME_HEADER_SIZE],
    limit: FrameLimit,
) -> Result<u32, FramingError> {
    let len = u32::from_le_bytes(header);
    if len == 0 {
        return Err(FramingError::EmptyFrame);
    }
    let max = limit.max_bytes();
    if len > max {
        return Err(FramingError::ExceedsLimit {
            actual: len as usize,
            limit: max,
        });
    }
    Ok(len)
}

/// 将字节切片编码为完整带 4 字节小端头的帧缓冲区。
pub fn encode_frame(payload: &[u8], limit: FrameLimit) -> Result<Vec<u8>, FramingError> {
    if payload.is_empty() {
        return Err(FramingError::EmptyFrame);
    }
    let max = limit.max_bytes();
    if payload.len() > max as usize {
        return Err(FramingError::ExceedsLimit {
            actual: payload.len(),
            limit: max,
        });
    }
    let mut out = Vec::with_capacity(FRAME_HEADER_SIZE + payload.len());
    out.extend_from_slice(&encode_frame_header(payload.len() as u32));
    out.extend_from_slice(payload);
    Ok(out)
}

/// 向任意 `Write` 流写入完整长度前缀帧。
pub fn write_frame<W: Write>(
    writer: &mut W,
    payload: &[u8],
    limit: FrameLimit,
) -> Result<(), FramingError> {
    if payload.is_empty() {
        return Err(FramingError::EmptyFrame);
    }
    let max = limit.max_bytes();
    if payload.len() > max as usize {
        return Err(FramingError::ExceedsLimit {
            actual: payload.len(),
            limit: max,
        });
    }
    let header = encode_frame_header(payload.len() as u32);
    writer.write_all(&header)?;
    writer.write_all(payload)?;
    Ok(())
}

/// 从任意 `Read` 流读取一帧（含防越界截断与短读容错校验）。
pub fn read_frame<R: Read>(reader: &mut R, limit: FrameLimit) -> Result<Vec<u8>, FramingError> {
    let mut header = [0u8; FRAME_HEADER_SIZE];
    read_exact_checked(reader, &mut header)?;
    let len = decode_frame_header(header, limit)? as usize;

    // 延迟分块增长分配，避免对方宣称 32MB 但只发 4 字节后立即断连导致一次性大内存尖峰
    let initial_cap = len.min(PIPE_IO_CHUNK_BYTES);
    let mut body = Vec::with_capacity(initial_cap);
    let mut remaining = len;
    let mut scratch = [0u8; 8192];
    while remaining > 0 {
        let want = remaining.min(scratch.len());
        let n = reader.read(&mut scratch[..want])?;
        if n == 0 {
            return Err(FramingError::Truncated {
                expected: len,
                actual: body.len(),
            });
        }
        body.extend_from_slice(&scratch[..n]);
        remaining -= n;
    }
    Ok(body)
}

fn read_exact_checked<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<(), FramingError> {
    let mut done = 0usize;
    while done < buf.len() {
        let n = reader.read(&mut buf[done..])?;
        if n == 0 {
            return Err(FramingError::Truncated {
                expected: buf.len(),
                actual: done,
            });
        }
        done += n;
    }
    Ok(())
}

/// 写入 UTF-8 JSON/文本帧。
pub fn write_utf8_frame<W: Write>(
    writer: &mut W,
    text: &str,
    limit: FrameLimit,
) -> Result<(), FramingError> {
    write_frame(writer, text.as_bytes(), limit)
}

/// 读取并验证 UTF-8 文本帧。
pub fn read_utf8_frame<R: Read>(reader: &mut R, limit: FrameLimit) -> Result<String, FramingError> {
    let bytes = read_frame(reader, limit)?;
    String::from_utf8(bytes).map_err(FramingError::InvalidUtf8)
}

/// 判断该 RPC 是否可能由宿主或其短命子进程弹出系统文件对话框或独立原生窗口，
/// 需要在发送前将当前活跃 UI 进程的 Windows 前台激活权合法移交给宿主进程链。
pub fn should_handoff_foreground_for_rpc(method: &str) -> bool {
    if matches!(
        method,
        "tray.action"
            | "windowManager.execAction"
            | "windowManager.previewBorderStyle"
            | "feedback.submit"
    ) {
        return true;
    }
    let Some((_, action)) = method.split_once('.') else {
        return false;
    };
    const PREFIXES: &[&str] = &[
        "browse",
        "pick",
        "export",
        "import",
        "open",
        "show",
        "start",
        "launch",
        "capture",
        "execute",
        "run",
        "saveHistoryItemAs",
        "print",
        "restart",
    ];
    PREFIXES.iter().any(|p| action.starts_with(p))
}

/// 宿主双单向命名管道命令行参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPipeArgs {
    pub c2h_pipe: String,
    pub h2c_pipe: String,
    pub parent_pid: u32,
}

/// 解析 `--pipe <prefix> --parent-pid <pid>` 或显式 `--c2h <pipe> --h2c <pipe> --parent-pid <pid>`。
pub fn parse_host_pipe_args<I, S>(args: I) -> Option<HostPipeArgs>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let list: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut pipe_prefix = String::new();
    let mut c2h = String::new();
    let mut h2c = String::new();
    let mut parent_pid = 0u32;

    let mut i = 0;
    while i < list.len() {
        match list[i].as_str() {
            "--pipe" if i + 1 < list.len() => {
                pipe_prefix = list[i + 1].clone();
                i += 2;
            }
            "--c2h" if i + 1 < list.len() => {
                c2h = list[i + 1].clone();
                i += 2;
            }
            "--h2c" if i + 1 < list.len() => {
                h2c = list[i + 1].clone();
                i += 2;
            }
            "--parent-pid" if i + 1 < list.len() => {
                parent_pid = list[i + 1].parse::<u32>().unwrap_or(0);
                i += 2;
            }
            _ => i += 1,
        }
    }

    if !pipe_prefix.is_empty() {
        if c2h.is_empty() {
            c2h = format!("{pipe_prefix}_c2h");
        }
        if h2c.is_empty() {
            h2c = format!("{pipe_prefix}_h2c");
        }
    }
    if c2h.is_empty() || h2c.is_empty() {
        return None;
    }
    Some(HostPipeArgs {
        c2h_pipe: c2h,
        h2c_pipe: h2c,
        parent_pid,
    })
}

/// 全双工统一信封（与 GPUI/Slint/Overlay 宿主客户端 1:1 字段对齐，向后兼容追加可选 `traceId`）。
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEnvelope {
    /// 消息类型：`"hello"` | `"ping"` | `"pong"` | `"cmd"` | `"rpc"` | `"rpc_resp"` | `"event"` | `"shutdown"`
    pub kind: String,
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub payload: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

#[cfg(feature = "serde")]
impl HostEnvelope {
    pub fn hello(payload: serde_json::Value) -> Self {
        Self {
            kind: "hello".to_string(),
            id: 0,
            target: "host".to_string(),
            method: "ready".to_string(),
            payload,
            trace_id: None,
        }
    }

    pub fn ping(id: u64) -> Self {
        Self {
            kind: "ping".to_string(),
            id,
            target: "host".to_string(),
            method: "ping".to_string(),
            payload: serde_json::json!({}),
            trace_id: None,
        }
    }

    pub fn pong(id: u64) -> Self {
        Self {
            kind: "pong".to_string(),
            id,
            target: "host".to_string(),
            method: "pong".to_string(),
            payload: serde_json::json!({ "ok": true }),
            trace_id: None,
        }
    }

    pub fn rpc(
        id: u64,
        target: impl Into<String>,
        method: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            kind: "rpc".to_string(),
            id,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn rpc_resp(
        id: u64,
        target: impl Into<String>,
        method: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            kind: "rpc_resp".to_string(),
            id,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn cmd(
        target: impl Into<String>,
        method: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            kind: "cmd".to_string(),
            id: 0,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn event(
        target: impl Into<String>,
        method: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            kind: "event".to_string(),
            id: 0,
            target: target.into(),
            method: method.into(),
            payload,
            trace_id: None,
        }
    }

    pub fn shutdown() -> Self {
        Self {
            kind: "shutdown".to_string(),
            id: 0,
            target: "*".to_string(),
            method: "shutdown".to_string(),
            payload: serde_json::json!({}),
            trace_id: None,
        }
    }

    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        let tid = trace_id.into();
        if !tid.trim().is_empty() {
            self.trace_id = Some(tid);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn wire_framing_and_pipe_args_work_without_serde() {
        assert_eq!(FrameLimit::Request1MiB.max_bytes(), 1024 * 1024);
        assert_eq!(FrameLimit::Ui32MiB.max_bytes(), 32 * 1024 * 1024);
        assert_eq!(FrameLimit::MediaExtended36MiB.max_bytes(), 36 * 1024 * 1024);
        assert_eq!(FrameLimit::SearchResponse64MiB.max_bytes(), 64 * 1024 * 1024);
        assert!(fits_in_frame(16, FrameLimit::Request1MiB));
        assert!(!fits_in_frame(0, FrameLimit::Request1MiB));

        let payload = "hello-protocol-wire";
        let wire = encode_frame(payload.as_bytes(), FrameLimit::Request1MiB).unwrap();
        let mut cur = Cursor::new(wire);
        assert_eq!(
            read_utf8_frame(&mut cur, FrameLimit::Request1MiB).unwrap(),
            payload
        );

        assert!(should_handoff_foreground_for_rpc("windowManager.execAction"));
        assert!(should_handoff_foreground_for_rpc("backup.browseDirectory"));
        assert!(!should_handoff_foreground_for_rpc("general.getSettings"));

        let args = parse_host_pipe_args([
            "Tools3000_GpuiHost.exe",
            "--pipe",
            r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234",
            "--parent-pid",
            "8888",
        ])
        .unwrap();
        assert_eq!(
            args.c2h_pipe,
            r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234_c2h"
        );
        assert_eq!(
            args.h2c_pipe,
            r"\\.\pipe\Tools3000RustDev_gpui_s1_u1234_h2c"
        );
        assert_eq!(args.parent_pid, 8888);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn host_envelope_serde_roundtrip() {
        let env = HostEnvelope::rpc(
            7,
            "settings",
            "config.get",
            serde_json::json!({ "key": "/general/theme" }),
        )
        .with_trace_id("tr-wire-7");
        let raw = serde_json::to_string(&env).unwrap();
        assert!(raw.contains("\"traceId\":\"tr-wire-7\""));
        let back: HostEnvelope = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, env);
    }
}

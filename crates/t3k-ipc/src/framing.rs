//! 4 字节小端 `u32` 长度前缀分帧公共编解码协议 (SSOT)。
//!
//! 统一支持四档安全上限：
//! - `1 MiB` 常规客户端请求 (`MAX_REQUEST_FRAME_BYTES`)
//! - `32 MiB` UI 全双工帧 (`MAX_UI_FRAME_BYTES`)
//! - `36 MiB` 媒体/反馈/语言包扩展载荷 (`MAX_EXTENDED_BRIDGE_BYTES`)
//! - `64 MiB` 搜索响应净荷 (`MAX_SEARCH_RESPONSE_FRAME_BYTES`)
//!
//! 严格防越界、防 0 长度、防恶意超大帧头 OOM 分配，以及处理 Windows Named Pipe 字节流拆包。

use std::fmt;
use std::io::{self, Read, Write};

use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};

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
                write!(f, "truncated IPC frame: expected {expected} bytes, got {actual}")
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

/// Win32 命名管道句柄精确分块写入（64 KiB 分块，完整处理字节流部分写）。
pub fn write_exact_handle(handle: HANDLE, mut data: &[u8]) -> Result<(), FramingError> {
    if handle == INVALID_HANDLE_VALUE || handle.0.is_null() {
        return Err(FramingError::PipeClosed);
    }
    while !data.is_empty() {
        let chunk = data.len().min(PIPE_IO_CHUNK_BYTES);
        let mut written: u32 = 0;
        let ok = unsafe { WriteFile(handle, Some(&data[..chunk]), Some(&mut written), None).is_ok() };
        if !ok || written == 0 {
            return Err(FramingError::PipeClosed);
        }
        data = &data[written as usize..];
    }
    Ok(())
}

/// Win32 命名管道句柄精确分块读取（64 KiB 分块，完整处理字节流拆包）。
pub fn read_exact_handle(handle: HANDLE, mut buf: &mut [u8]) -> Result<(), FramingError> {
    if handle == INVALID_HANDLE_VALUE || handle.0.is_null() {
        return Err(FramingError::PipeClosed);
    }
    while !buf.is_empty() {
        let chunk = buf.len().min(PIPE_IO_CHUNK_BYTES);
        let mut read: u32 = 0;
        let ok = unsafe { ReadFile(handle, Some(&mut buf[..chunk]), Some(&mut read), None).is_ok() };
        if !ok || read == 0 {
            return Err(FramingError::PipeClosed);
        }
        buf = &mut buf[read as usize..];
    }
    Ok(())
}

/// 向 Win32 命名管道写入长度前缀帧。
pub fn write_frame_handle(
    handle: HANDLE,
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
    write_exact_handle(handle, &header)?;
    write_exact_handle(handle, payload)?;
    Ok(())
}

/// 从 Win32 命名管道读取长度前缀帧（渐进分块读取，防恶意帧头 OOM）。
pub fn read_frame_handle(handle: HANDLE, limit: FrameLimit) -> Result<Vec<u8>, FramingError> {
    let mut header = [0u8; FRAME_HEADER_SIZE];
    read_exact_handle(handle, &mut header)?;
    let len = decode_frame_header(header, limit)? as usize;

    let mut body = Vec::with_capacity(len.min(PIPE_IO_CHUNK_BYTES));
    let mut remaining = len;
    let mut chunk_buf = vec![0u8; remaining.min(PIPE_IO_CHUNK_BYTES)];
    while remaining > 0 {
        let want = remaining.min(chunk_buf.len());
        read_exact_handle(handle, &mut chunk_buf[..want])?;
        body.extend_from_slice(&chunk_buf[..want]);
        remaining -= want;
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn framing_supports_four_limits_and_rejects_zero_oversize_and_truncated() {
        assert_eq!(FrameLimit::Request1MiB.max_bytes(), 1024 * 1024);
        assert_eq!(FrameLimit::Ui32MiB.max_bytes(), 32 * 1024 * 1024);
        assert_eq!(FrameLimit::MediaExtended36MiB.max_bytes(), 36 * 1024 * 1024);
        assert_eq!(FrameLimit::SearchResponse64MiB.max_bytes(), 64 * 1024 * 1024);

        // 0 长度帧拒绝
        assert!(matches!(
            decode_frame_header([0, 0, 0, 0], FrameLimit::Request1MiB),
            Err(FramingError::EmptyFrame)
        ));
        // 超限帧拒绝
        let over_header = encode_frame_header(FrameLimit::Request1MiB.max_bytes() + 1);
        assert!(matches!(
            decode_frame_header(over_header, FrameLimit::Request1MiB),
            Err(FramingError::ExceedsLimit { .. })
        ));
        // 36MB 帧对 MediaExtended36MiB 允许，对 Ui32MiB 拒绝
        let h_35mb = encode_frame_header(35 * 1024 * 1024);
        assert!(decode_frame_header(h_35mb, FrameLimit::MediaExtended36MiB).is_ok());
        assert!(decode_frame_header(h_35mb, FrameLimit::Ui32MiB).is_err());

        // 截断帧校验
        let mut truncated = encode_frame_header(100).to_vec();
        truncated.extend_from_slice(b"short");
        let mut cur = Cursor::new(truncated);
        assert!(matches!(
            read_frame(&mut cur, FrameLimit::Request1MiB),
            Err(FramingError::Truncated {
                expected: 100,
                actual: 5
            })
        ));

        // UTF-8 正常往返
        let payload = r#"{"kind":"rpc","id":42,"method":"search.query","payload":{"q":"中文测试"}}"#;
        let wire = encode_frame(payload.as_bytes(), FrameLimit::Request1MiB).unwrap();
        let mut rd = Cursor::new(wire);
        let decoded = read_utf8_frame(&mut rd, FrameLimit::Request1MiB).unwrap();
        assert_eq!(decoded, payload);
    }
}

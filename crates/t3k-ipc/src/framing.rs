//! 4 字节小端 `u32` 长度前缀分帧公共编解码协议（复用 `t3k_protocol::wire` SSOT）及 Win32 管道句柄适配器。

use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};

use crate::constants::{FRAME_HEADER_SIZE, PIPE_IO_CHUNK_BYTES};

pub use t3k_protocol::wire::{
    FrameLimit, FramingError, decode_frame_header, encode_frame, encode_frame_header,
    fits_in_frame, read_frame, read_utf8_frame, write_frame, write_utf8_frame,
};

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

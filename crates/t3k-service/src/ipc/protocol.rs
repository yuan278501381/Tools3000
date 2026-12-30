//! 命名管道 4B 小端长度分帧协议、端点命名与内核级安全描述符契约（SSOT）。
//!
//! 100% 对齐 `src/common/search_protocol/{PipeProtocol.h,PipeEndpoint.h,SearchRequestLimits.h}`
//! 与 `src/cli/src/pipe_client.rs`。

use windows::Win32::Foundation::{
    ERROR_IO_PENDING, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{ResetEvent, WaitForSingleObject};

// ── 分帧协议常量 ────────────────────────────────────────────────────────────────
pub const HEADER_SIZE: usize = 4;
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
pub const IO_CHUNK_BYTES: usize = 64 * 1024;

// ── 管道端点命名常量 ────────────────────────────────────────────────────────────
pub const KERNEL_AUTH_PIPE_NAME: &str = r"\\.\pipe\Tools3000SearchPipe_KernelAuth";
pub const USER_SID_PIPE_PREFIX: &str = "Tools3000SearchPipe_Sid_";
pub const TOKEN_PIPE_PREFIX: &str = "Tools3000SearchPipe-";
pub const TOKEN_HEX_LENGTH: usize = 32;

// ── 请求边界与渐进预算常量 ──────────────────────────────────────────────────────
pub const MAX_QUERY_UTF8_BYTES: usize = 1024;
pub const MAX_RESULTS: usize = 10_000;
pub const DEFAULT_CONTENT_MAX_RESULTS: usize = 500;
pub const PROGRESSIVE_FIRST_SLICE_MAX_HITS: usize = 25;
pub const PROGRESSIVE_FOLLOWUP_MAX_BATCH_HITS: usize = 60;
pub const PROGRESSIVE_FIRST_SLICE_WITH_HITS_MS: u64 = 160;
pub const PROGRESSIVE_FIRST_SLICE_EMPTY_BUDGET_MS: u64 = 750;
pub const PROGRESSIVE_NEXT_SLICE_BUDGET_MS: u64 = 850;
pub const PER_FILE_CONTENT_EXTRACT_BUDGET_MS: u64 = 350;
pub const MAX_DRIVE_ITEMS: usize = 26;
pub const MAX_EXCLUDE_ITEMS: usize = 128;
pub const MAX_EXCLUDE_UTF8_BYTES: usize = 512;
pub const MAX_FORMAT_ITEMS: usize = 512;
pub const MAX_FORMAT_UTF8_BYTES: usize = 32;
pub const MAX_HISTORY_RESULTS: usize = 500;
pub const MAX_PATH_UTF8_BYTES: usize = 32_767;
pub const MAX_REGEX_CHARACTERS: usize = 256;
pub const MAX_FOLDER_SNAPSHOT_RECORDS: usize = 2_000_000;

/// 校验 128-bit 小写十六进制管道令牌（严格 32 字符 `[0-9a-f]`）。
pub fn is_valid_pipe_token(token: &str) -> bool {
    token.len() == TOKEN_HEX_LENGTH
        && token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 校验 SID 字符集安全边界（仅允许 ASCII 字母数字与连字符，长度 `[4, 128]`）。
pub fn is_safe_sid_characters(sid: &str) -> bool {
    let len = sid.len();
    (4..=128).contains(&len)
        && sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// 构造令牌管道名 `\\.\pipe\Tools3000SearchPipe-<32hex>`。
pub fn make_token_pipe_name(token: &str) -> Option<String> {
    if !is_valid_pipe_token(token) {
        return None;
    }
    Some(format!(r"\\.\pipe\{TOKEN_PIPE_PREFIX}{token}"))
}

/// 构造确定性用户 SID 管道名 `\\.\pipe\Tools3000SearchPipe_Sid_<UPPER_SID>`。
pub fn make_user_sid_pipe_name(client_sid: &str) -> Option<String> {
    if !is_safe_sid_characters(client_sid) {
        return None;
    }
    Some(format!(
        r"\\.\pipe\{USER_SID_PIPE_PREFIX}{}",
        client_sid.to_ascii_uppercase()
    ))
}

/// 构造便携/单用户模式 SDDL（受保护 DACL `D:P` + 当前用户 + Admins + SYSTEM + Medium-IL 强制标签，
/// 与 `t3k_isolation::build_current_user_pipe_sddl` 100% 单一事实源对齐）。
pub fn make_user_pipe_sddl(client_sid: &str) -> Option<String> {
    if !t3k_isolation::is_valid_windows_sid(client_sid) {
        return None;
    }
    Some(t3k_isolation::build_current_user_pipe_sddl(client_sid, true))
}

/// 构造 SCM LocalSystem 内核鉴权管道 SDDL（SYSTEM + Admins + Interactive Users + Medium-IL）。
pub fn make_kernel_service_pipe_sddl() -> &'static str {
    "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)S:(ML;;NW;;;ME)"
}

/// 编码 4 字节小端帧长度前缀。
pub fn encode_frame_header(payload_bytes: usize, limit: usize) -> Result<[u8; HEADER_SIZE], String> {
    if payload_bytes == 0 || payload_bytes > limit {
        return Err(format!(
            "frame payload length {payload_bytes} out of range (limit {limit})"
        ));
    }
    Ok((payload_bytes as u32).to_le_bytes())
}

/// 解码并校验 4 字节小端帧长度前缀。
pub fn decode_frame_header(header: [u8; HEADER_SIZE], limit: usize) -> Result<usize, String> {
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > limit {
        return Err(format!("invalid frame length {len} (limit {limit})"));
    }
    Ok(len)
}

/// 精确从 Win32 命名管道分块读取 `buf.len()` 字节（处理任意流式拆分）。
pub fn read_exact_pipe(pipe: HANDLE, buf: &mut [u8]) -> Result<(), String> {
    if pipe.is_invalid() || pipe.0.is_null() || buf.is_empty() {
        return Err("invalid pipe handle or empty read buffer".to_string());
    }
    let mut offset = 0usize;
    while offset < buf.len() {
        let want = (buf.len() - offset).min(IO_CHUNK_BYTES);
        let mut received = 0u32;
        // SAFETY: pipe 为已连接命名管道句柄，buf 切片范围有效。
        let ok = unsafe {
            ReadFile(
                pipe,
                Some(&mut buf[offset..offset + want]),
                Some(&mut received),
                None,
            )
        };
        if ok.is_err() || received == 0 {
            return Err("pipe ReadFile failed or EOF".to_string());
        }
        offset += received as usize;
    }
    Ok(())
}

/// 精确向 Win32 命名管道分块写入完整 `data`。
pub fn write_exact_pipe(pipe: HANDLE, data: &[u8]) -> Result<(), String> {
    if pipe.is_invalid() || pipe.0.is_null() || data.is_empty() {
        return Err("invalid pipe handle or empty write buffer".to_string());
    }
    let mut offset = 0usize;
    while offset < data.len() {
        let want = (data.len() - offset).min(IO_CHUNK_BYTES);
        let mut sent = 0u32;
        // SAFETY: pipe 为已连接命名管道句柄，data 切片范围有效。
        let ok = unsafe {
            WriteFile(
                pipe,
                Some(&data[offset..offset + want]),
                Some(&mut sent),
                None,
            )
        };
        if ok.is_err() || sent == 0 {
            return Err("pipe WriteFile failed".to_string());
        }
        offset += sent as usize;
    }
    Ok(())
}

/// 读取一帧完整请求净荷（4B 长度头 + UTF-8 JSON 体，受 `limit` 上限保护）。
pub fn read_pipe_frame(pipe: HANDLE, limit: usize) -> Result<Vec<u8>, String> {
    let mut header = [0u8; HEADER_SIZE];
    read_exact_pipe(pipe, &mut header)?;
    let len = decode_frame_header(header, limit)?;
    let mut payload = vec![0u8; len];
    read_exact_pipe(pipe, &mut payload)?;
    Ok(payload)
}

/// 写出一帧完整响应净荷（4B 长度头 + UTF-8 JSON 体）。
pub fn write_pipe_frame(pipe: HANDLE, payload: &[u8], limit: usize) -> Result<(), String> {
    let header = encode_frame_header(payload.len(), limit)?;
    write_exact_pipe(pipe, &header)?;
    write_exact_pipe(pipe, payload)?;
    Ok(())
}

/// 基于 `FILE_FLAG_OVERLAPPED` 管道句柄执行带超时的精确读取（超时安全 `CancelIoEx` 收尾，严防栈悬垂）。
pub fn read_exact_pipe_overlapped(
    pipe: HANDLE,
    event: HANDLE,
    buf: &mut [u8],
    timeout_ms: u32,
) -> Result<(), String> {
    if pipe.is_invalid() || pipe.0.is_null() || event.is_invalid() || buf.is_empty() {
        return Err("invalid overlapped pipe handle or empty buffer".to_string());
    }
    let mut offset = 0usize;
    while offset < buf.len() {
        let want = (buf.len() - offset).min(IO_CHUNK_BYTES);
        unsafe {
            let _ = ResetEvent(event);
        }
        let mut ov = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let mut received = 0u32;
        // 严格遵守 Win32 FILE_FLAG_OVERLAPPED 规范：lpNumberOfBytesRead 置 None，统一经 GetOverlappedResult 权威读取字节数
        let ok = unsafe { ReadFile(pipe, Some(&mut buf[offset..offset + want]), None, Some(&mut ov)) };
        if ok.is_ok() {
            if unsafe { GetOverlappedResult(pipe, &ov, &mut received, false) }.is_err() {
                return Err("pipe overlapped ReadFile result failed".to_string());
            }
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(pipe, Some(&ov));
                        let mut dummy = 0u32;
                        let _ = GetOverlappedResult(pipe, &ov, &mut dummy, true);
                    }
                    return Err("pipe overlapped ReadFile timed out".to_string());
                }
                if unsafe { GetOverlappedResult(pipe, &ov, &mut received, false) }.is_err() {
                    return Err("pipe overlapped ReadFile failed".to_string());
                }
            } else {
                return Err(format!("pipe overlapped ReadFile error (win32={})", err.0));
            }
        }
        if received == 0 {
            return Err("pipe overlapped ReadFile EOF".to_string());
        }
        offset += received as usize;
    }
    Ok(())
}

/// 基于 `FILE_FLAG_OVERLAPPED` 管道句柄执行带超时的精确写入。
pub fn write_exact_pipe_overlapped(
    pipe: HANDLE,
    event: HANDLE,
    data: &[u8],
    timeout_ms: u32,
) -> Result<(), String> {
    if pipe.is_invalid() || pipe.0.is_null() || event.is_invalid() || data.is_empty() {
        return Err("invalid overlapped pipe handle or empty write buffer".to_string());
    }
    let mut offset = 0usize;
    while offset < data.len() {
        let want = (data.len() - offset).min(IO_CHUNK_BYTES);
        unsafe {
            let _ = ResetEvent(event);
        }
        let mut ov = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let mut sent = 0u32;
        // 严格遵守 Win32 FILE_FLAG_OVERLAPPED 规范：lpNumberOfBytesWritten 置 None，统一经 GetOverlappedResult 权威读取字节数
        let ok = unsafe { WriteFile(pipe, Some(&data[offset..offset + want]), None, Some(&mut ov)) };
        if ok.is_ok() {
            if unsafe { GetOverlappedResult(pipe, &ov, &mut sent, false) }.is_err() {
                return Err("pipe overlapped WriteFile result failed".to_string());
            }
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(pipe, Some(&ov));
                        let mut dummy = 0u32;
                        let _ = GetOverlappedResult(pipe, &ov, &mut dummy, true);
                    }
                    return Err("pipe overlapped WriteFile timed out".to_string());
                }
                if unsafe { GetOverlappedResult(pipe, &ov, &mut sent, false) }.is_err() {
                    return Err("pipe overlapped WriteFile failed".to_string());
                }
            } else {
                return Err(format!("pipe overlapped WriteFile error (win32={})", err.0));
            }
        }
        if sent == 0 {
            return Err("pipe overlapped WriteFile wrote 0 bytes".to_string());
        }
        offset += sent as usize;
    }
    Ok(())
}

/// 读取一帧完整 OVERLAPPED 请求净荷（帧头与帧体分别受独立超时保护，支持 keep-alive 空闲退出）。
pub fn read_pipe_frame_overlapped(
    pipe: HANDLE,
    event: HANDLE,
    limit: usize,
    header_timeout_ms: u32,
    body_timeout_ms: u32,
) -> Result<Vec<u8>, String> {
    let mut header = [0u8; HEADER_SIZE];
    read_exact_pipe_overlapped(pipe, event, &mut header, header_timeout_ms)?;
    let len = decode_frame_header(header, limit)?;
    let mut payload = vec![0u8; len];
    read_exact_pipe_overlapped(pipe, event, &mut payload, body_timeout_ms)?;
    Ok(payload)
}

/// 写出一帧完整 OVERLAPPED 响应净荷（小响应合并单次 WriteFile 减半内核切换）。
pub fn write_pipe_frame_overlapped(
    pipe: HANDLE,
    event: HANDLE,
    payload: &[u8],
    limit: usize,
    timeout_ms: u32,
) -> Result<(), String> {
    let header = encode_frame_header(payload.len(), limit)?;
    if payload.len() <= IO_CHUNK_BYTES - HEADER_SIZE {
        let mut combined = Vec::with_capacity(HEADER_SIZE + payload.len());
        combined.extend_from_slice(&header);
        combined.extend_from_slice(payload);
        write_exact_pipe_overlapped(pipe, event, &combined, timeout_ms)?;
    } else {
        write_exact_pipe_overlapped(pipe, event, &header, timeout_ms)?;
        write_exact_pipe_overlapped(pipe, event, payload, timeout_ms)?;
    }
    Ok(())
}

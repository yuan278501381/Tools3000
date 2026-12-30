// ─────────────────────────────────────────────────────────────────────────────
// control_transport.rs — 跨平台 P1 控制面传输层 (`ControlTransport` 实现)
//
// 契约对齐:
//   - Windows: 连接 P1 `CliControlPipeServer` 多实例并发命名管道
//     `\\.\pipe\<ns>_cli_s<sid>_u<compact_sid_tag>`（4 字节 LE 长度前缀 + UTF-8 JSON）；
//   - macOS / Linux: 连接 `$XDG_RUNTIME_DIR/tools3000/<ns>.sock` 或
//     `/tmp/tools3000-<uid>/<ns>.sock` Unix Domain Socket；
//   - 严守 DEMAND_START：默认绝不拉起 P1 或 P5，仅在显式 `--launch` 时启动同目录 `Tools3000.exe`。
// ─────────────────────────────────────────────────────────────────────────────

use crate::config::LoadedCliConfig;
use crate::json::{parse_json, JsonValue};
use t3k_protocol::{
    ControlRequest, ControlResponse, ControlTransport, ProtocolError, ProtocolErrorCode,
    TransportError,
};

#[cfg(windows)]
mod platform {
    use super::{parse_host_wire_response, ControlRequest, ControlResponse, ControlTransport, TransportError};
    use std::env;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr;
    use std::thread;
    use std::time::{Duration, Instant};
    use t3k_protocol::{resolve_windows_cli_pipe_name, MAX_CONTROL_FRAME_BYTES};

    type Handle = *mut core::ffi::c_void;
    type Bool = i32;
    type Dword = u32;

    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const GENERIC_READ: Dword = 0x8000_0000;
    const GENERIC_WRITE: Dword = 0x4000_0000;
    const OPEN_EXISTING: Dword = 3;
    const ERROR_PIPE_BUSY: Dword = 231;
    const ERROR_SEM_TIMEOUT: Dword = 121;
    const TOKEN_QUERY: Dword = 0x0008;
    const TOKEN_USER_CLASS: Dword = 1;
    const CREATE_NO_WINDOW: Dword = 0x0800_0000;
    const DETACHED_PROCESS: Dword = 0x0000_0008;
    const STARTF_USESHOWWINDOW: Dword = 0x0000_0001;
    const SW_HIDE: u16 = 0;
    const PIPE_IO_CHUNK: usize = 64 * 1024;

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut core::ffi::c_void,
        attributes: Dword,
    }

    #[repr(C)]
    struct TokenUser {
        user: SidAndAttributes,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: Dword,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: Dword,
        y: Dword,
        x_size: Dword,
        y_size: Dword,
        x_count_chars: Dword,
        y_count_chars: Dword,
        fill_attribute: Dword,
        flags: Dword,
        show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        std_input: Handle,
        std_output: Handle,
        std_error: Handle,
    }

    #[repr(C)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        process_id: Dword,
        thread_id: Dword,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> Dword;
        fn CloseHandle(handle: Handle) -> Bool;
        fn LocalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GetCurrentProcess() -> Handle;
        fn GetCurrentProcessId() -> Dword;
        fn ProcessIdToSessionId(dw_process_id: Dword, p_session_id: *mut Dword) -> Bool;
        fn WaitNamedPipeW(pipe_name: *const u16, timeout_ms: Dword) -> Bool;
        fn CreateFileW(
            file_name: *const u16,
            desired_access: Dword,
            share_mode: Dword,
            security_attributes: *mut core::ffi::c_void,
            creation_disposition: Dword,
            flags_and_attributes: Dword,
            template_file: Handle,
        ) -> Handle;
        fn ReadFile(
            file: Handle,
            buffer: *mut u8,
            bytes_to_read: Dword,
            bytes_read: *mut Dword,
            overlapped: *mut core::ffi::c_void,
        ) -> Bool;
        fn WriteFile(
            file: Handle,
            buffer: *const u8,
            bytes_to_write: Dword,
            bytes_written: *mut Dword,
            overlapped: *mut core::ffi::c_void,
        ) -> Bool;
        fn CreateProcessW(
            application_name: *const u16,
            command_line: *mut u16,
            process_attributes: *mut core::ffi::c_void,
            thread_attributes: *mut core::ffi::c_void,
            inherit_handles: Bool,
            creation_flags: Dword,
            environment: *mut core::ffi::c_void,
            current_directory: *const u16,
            startup_info: *const StartupInfoW,
            process_information: *mut ProcessInformation,
        ) -> Bool;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(
            process_handle: Handle,
            desired_access: Dword,
            token_handle: *mut Handle,
        ) -> Bool;
        fn GetTokenInformation(
            token_handle: Handle,
            token_information_class: Dword,
            token_information: *mut u8,
            token_information_length: Dword,
            return_length: *mut Dword,
        ) -> Bool;
        fn ConvertSidToStringSidW(sid: *mut core::ffi::c_void, string_sid: *mut *mut u16) -> Bool;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn wide_ptr_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        unsafe {
            while *ptr.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
        }
    }

    fn query_session_and_user_sid() -> (u32, String) {
        let mut sid_num: Dword = 0;
        unsafe {
            let pid = GetCurrentProcessId();
            let _ = ProcessIdToSessionId(pid, &mut sid_num);
        }
        let user_sid = query_current_user_sid().unwrap_or_else(|| "S-1-5-18".to_string());
        (sid_num, user_sid)
    }

    fn query_current_user_sid() -> Option<String> {
        let mut token: Handle = ptr::null_mut();
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token.is_null()
            {
                return None;
            }
            let mut needed: Dword = 0;
            GetTokenInformation(token, TOKEN_USER_CLASS, ptr::null_mut(), 0, &mut needed);
            if needed == 0 {
                CloseHandle(token);
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            let ok = GetTokenInformation(token, TOKEN_USER_CLASS, buf.as_mut_ptr(), needed, &mut needed);
            CloseHandle(token);
            if ok == 0 {
                return None;
            }
            let user = &*(buf.as_ptr() as *const TokenUser);
            if user.user.sid.is_null() {
                return None;
            }
            let mut raw_sid: *mut u16 = ptr::null_mut();
            if ConvertSidToStringSidW(user.user.sid, &mut raw_sid) == 0 || raw_sid.is_null() {
                return None;
            }
            let sid = wide_ptr_to_string(raw_sid);
            LocalFree(raw_sid as *mut core::ffi::c_void);
            if sid.is_empty() { None } else { Some(sid) }
        }
    }

    fn read_exact_handle(handle: Handle, buf: &mut [u8]) -> Result<(), TransportError> {
        let mut offset = 0usize;
        while offset < buf.len() {
            let want = (buf.len() - offset).min(PIPE_IO_CHUNK) as Dword;
            let mut got: Dword = 0;
            let ok = unsafe {
                ReadFile(
                    handle,
                    buf[offset..].as_mut_ptr(),
                    want,
                    &mut got,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || got == 0 {
                let err = unsafe { GetLastError() };
                return Err(TransportError::Io(format!("ReadFile failed (win32={err})")));
            }
            offset += got as usize;
        }
        Ok(())
    }

    fn write_exact_handle(handle: Handle, data: &[u8]) -> Result<(), TransportError> {
        let mut offset = 0usize;
        while offset < data.len() {
            let want = (data.len() - offset).min(PIPE_IO_CHUNK) as Dword;
            let mut sent: Dword = 0;
            let ok = unsafe {
                WriteFile(
                    handle,
                    data[offset..].as_ptr(),
                    want,
                    &mut sent,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || sent == 0 {
                let err = unsafe { GetLastError() };
                return Err(TransportError::Io(format!("WriteFile failed (win32={err})")));
            }
            offset += sent as usize;
        }
        Ok(())
    }

    pub struct HostControlTransport {
        pipe_name: String,
    }

    impl HostControlTransport {
        pub fn from_namespace(namespace_prefix: &str) -> Self {
            let (session_id, user_sid) = query_session_and_user_sid();
            let pipe_name = resolve_windows_cli_pipe_name(namespace_prefix, session_id, &user_sid);
            Self { pipe_name }
        }

        pub fn launch_host_process(&self) -> Result<(), String> {
            let exe = env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
            let dir = exe
                .parent()
                .ok_or_else(|| "missing current_exe parent dir".to_string())?;
            let host_exe: PathBuf = dir.join("Tools3000.exe");
            if !host_exe.is_file() {
                return Err(format!("Tools3000.exe not found next to CLI: {}", host_exe.display()));
            }
            let wide_exe = to_wide_null(&host_exe.to_string_lossy());
            let wide_dir = to_wide_null(&dir.to_string_lossy());
            let mut wide_cmd = to_wide_null(&format!("\"{}\"", host_exe.to_string_lossy()));
            let si = StartupInfoW {
                cb: std::mem::size_of::<StartupInfoW>() as Dword,
                reserved: ptr::null_mut(),
                desktop: ptr::null_mut(),
                title: ptr::null_mut(),
                x: 0,
                y: 0,
                x_size: 0,
                y_size: 0,
                x_count_chars: 0,
                y_count_chars: 0,
                fill_attribute: 0,
                flags: STARTF_USESHOWWINDOW,
                show_window: SW_HIDE,
                cb_reserved2: 0,
                lp_reserved2: ptr::null_mut(),
                std_input: ptr::null_mut(),
                std_output: ptr::null_mut(),
                std_error: ptr::null_mut(),
            };
            let mut pi = ProcessInformation {
                process: ptr::null_mut(),
                thread: ptr::null_mut(),
                process_id: 0,
                thread_id: 0,
            };
            let ok = unsafe {
                CreateProcessW(
                    wide_exe.as_ptr(),
                    wide_cmd.as_mut_ptr(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                    CREATE_NO_WINDOW | DETACHED_PROCESS,
                    ptr::null_mut(),
                    wide_dir.as_ptr(),
                    &si,
                    &mut pi,
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(format!("failed to start Tools3000.exe (win32={err})"));
            }
            unsafe {
                if !pi.process.is_null() {
                    CloseHandle(pi.process);
                }
                if !pi.thread.is_null() {
                    CloseHandle(pi.thread);
                }
            }
            Ok(())
        }
    }

    impl ControlTransport for HostControlTransport {
        fn endpoint_name(&self) -> &str {
            &self.pipe_name
        }

        fn is_host_online(&self) -> bool {
            let wide = to_wide_null(&self.pipe_name);
            if unsafe { WaitNamedPipeW(wide.as_ptr(), 1) } != 0 {
                return true;
            }
            let err = unsafe { GetLastError() };
            err == ERROR_PIPE_BUSY || err == ERROR_SEM_TIMEOUT
        }

        fn send_request(&self, req: &ControlRequest) -> Result<ControlResponse, TransportError> {
            let wire = req.to_wire_json();
            let req_bytes = wire.as_bytes();
            if req_bytes.is_empty() || req_bytes.len() > MAX_CONTROL_FRAME_BYTES {
                return Err(TransportError::InvalidFrame(
                    "request exceeds control frame limit".to_string(),
                ));
            }
            let wide = to_wide_null(&self.pipe_name);
            let deadline = Instant::now() + Duration::from_millis(2000);
            let handle = loop {
                let h = unsafe {
                    CreateFileW(
                        wide.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        ptr::null_mut(),
                        OPEN_EXISTING,
                        0,
                        ptr::null_mut(),
                    )
                };
                if h != INVALID_HANDLE_VALUE && !h.is_null() {
                    break h;
                }
                let err = unsafe { GetLastError() };
                if err != ERROR_PIPE_BUSY && err != ERROR_SEM_TIMEOUT {
                    if !self.is_host_online() {
                        return Err(TransportError::HostOffline);
                    }
                    return Err(TransportError::Io(format!("CreateFileW failed (win32={err})")));
                }
                if Instant::now() >= deadline {
                    return Err(TransportError::Timeout);
                }
                unsafe {
                    WaitNamedPipeW(wide.as_ptr(), 50);
                }
                thread::sleep(Duration::from_millis(5));
            };

            let io_res = (|| -> Result<ControlResponse, TransportError> {
                let len_hdr = (req_bytes.len() as u32).to_le_bytes();
                write_exact_handle(handle, &len_hdr)?;
                write_exact_handle(handle, req_bytes)?;

                let mut resp_hdr = [0u8; 4];
                read_exact_handle(handle, &mut resp_hdr)?;
                let resp_len = u32::from_le_bytes(resp_hdr) as usize;
                if resp_len == 0 || resp_len > MAX_CONTROL_FRAME_BYTES {
                    return Err(TransportError::InvalidFrame(format!(
                        "invalid control response length {resp_len}"
                    )));
                }
                let mut resp_buf = vec![0u8; resp_len];
                read_exact_handle(handle, &mut resp_buf)?;
                let resp_text = String::from_utf8(resp_buf)
                    .map_err(|_| TransportError::InvalidFrame("non-UTF-8 response".to_string()))?;
                parse_host_wire_response(req.id, req.trace_id.clone(), &resp_text)
            })();

            unsafe {
                CloseHandle(handle);
            }
            io_res
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{parse_host_wire_response, ControlRequest, ControlResponse, ControlTransport, TransportError};
    use std::env;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use t3k_protocol::{resolve_unix_control_socket_path, MAX_CONTROL_FRAME_BYTES};

    pub struct HostControlTransport {
        socket_path: PathBuf,
        endpoint: String,
    }

    impl HostControlTransport {
        pub fn from_namespace(namespace_prefix: &str) -> Self {
            let xdg = env::var("XDG_RUNTIME_DIR").ok();
            let uid = env::var("UID")
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1000);
            let socket_path = resolve_unix_control_socket_path(xdg.as_deref(), uid, namespace_prefix);
            let endpoint = socket_path.to_string_lossy().to_string();
            Self {
                socket_path,
                endpoint,
            }
        }

        pub fn launch_host_process(&self) -> Result<(), String> {
            Err("auto --launch of Tools3000.exe is only supported on Windows".to_string())
        }
    }

    impl ControlTransport for HostControlTransport {
        fn endpoint_name(&self) -> &str {
            &self.endpoint
        }

        fn is_host_online(&self) -> bool {
            UnixStream::connect(&self.socket_path).is_ok()
        }

        fn send_request(&self, req: &ControlRequest) -> Result<ControlResponse, TransportError> {
            let mut stream = UnixStream::connect(&self.socket_path)
                .map_err(|_| TransportError::HostOffline)?;
            let wire = req.to_wire_json();
            let bytes = wire.as_bytes();
            if bytes.is_empty() || bytes.len() > MAX_CONTROL_FRAME_BYTES {
                return Err(TransportError::InvalidFrame(
                    "request exceeds control frame limit".to_string(),
                ));
            }
            stream
                .write_all(&(bytes.len() as u32).to_le_bytes())
                .map_err(|e| TransportError::Io(e.to_string()))?;
            stream
                .write_all(bytes)
                .map_err(|e| TransportError::Io(e.to_string()))?;

            let mut hdr = [0u8; 4];
            stream
                .read_exact(&mut hdr)
                .map_err(|e| TransportError::Io(e.to_string()))?;
            let len = u32::from_le_bytes(hdr) as usize;
            if len == 0 || len > MAX_CONTROL_FRAME_BYTES {
                return Err(TransportError::InvalidFrame(format!(
                    "invalid control response length {len}"
                )));
            }
            let mut buf = vec![0u8; len];
            stream
                .read_exact(&mut buf)
                .map_err(|e| TransportError::Io(e.to_string()))?;
            let text = String::from_utf8(buf)
                .map_err(|_| TransportError::InvalidFrame("non-UTF-8 response".to_string()))?;
            parse_host_wire_response(req.id, req.trace_id.clone(), &text)
        }
    }
}

pub use platform::HostControlTransport;

impl HostControlTransport {
    pub fn from_config(cfg: &LoadedCliConfig) -> Self {
        Self::from_namespace(&cfg.runtime_namespace)
    }
}

/// 确保宿主机在线；若离线且 `launch == false` 立即返回 `E_HOST_OFFLINE`。
pub fn ensure_host_online_or_launch(
    transport: &HostControlTransport,
    launch: bool,
) -> Result<(), ProtocolError> {
    if transport.is_host_online() {
        return Ok(());
    }
    if !launch {
        return Err(ProtocolError::host_offline());
    }
    transport
        .launch_host_process()
        .map_err(|e| ProtocolError::new(ProtocolErrorCode::HostOffline, e))?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(3000);
    while std::time::Instant::now() < deadline {
        if transport.is_host_online() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    Err(ProtocolError::new(
        ProtocolErrorCode::HostOffline,
        "launched Tools3000.exe but control pipe did not become ready within 3s",
    ))
}

/// 解析宿主 `CliControlPipeServer` 返回 JSON（兼容 `RpcResponse` 与 `ControlResponse` 格式）。
pub fn parse_host_wire_response(
    req_id: u64,
    trace_id: Option<String>,
    raw_json: &str,
) -> Result<ControlResponse, TransportError> {
    let val = parse_json(raw_json)
        .map_err(|e| TransportError::InvalidFrame(format!("invalid JSON from host: {e}")))?;

    let ok = val.get("ok").and_then(JsonValue::as_bool).unwrap_or(false);
    let resp_trace = val
        .get("traceId")
        .and_then(JsonValue::as_str)
        .map(str::to_string)
        .or(trace_id);

    if ok {
        let data_json = val
            .get("data")
            .map(JsonValue::to_json_string)
            .unwrap_or_else(|| "{}".to_string());
        let mut resp = ControlResponse::ok(req_id, data_json).with_trace_id(resp_trace);
        if let Some(diff) = val.get("dryRunDiff") {
            resp = resp.with_dry_run_diff(diff.to_json_string());
        }
        return Ok(resp);
    }

    let err_obj = val.get("error").filter(|v| matches!(v, JsonValue::Object(_)));
    let err_code_str = val
        .get("errorCode")
        .and_then(JsonValue::as_str)
        .or_else(|| err_obj.and_then(|o| o.get("code")).and_then(JsonValue::as_str))
        .unwrap_or("");
    let raw_msg = val
        .get("error")
        .and_then(JsonValue::as_str)
        .or_else(|| err_obj.and_then(|o| o.get("message")).and_then(JsonValue::as_str))
        .unwrap_or("host returned failure");

    let code = if let Some(parsed_code) = ProtocolErrorCode::parse(err_code_str) {
        parsed_code
    } else {
        let cu = err_code_str.trim().to_ascii_uppercase();
        let ml = raw_msg.to_ascii_lowercase();
        match cu.as_str() {
            "INVALID_PARAMS" | "INVALID_ARGUMENT" | "E_INVALID_PARAMS" => {
                ProtocolErrorCode::InvalidParams
            }
            "METHOD_NOT_FOUND" | "UNKNOWN_METHOD" | "UNKNOWN_RPC_METHOD" | "NOT_FOUND" => {
                ProtocolErrorCode::UnknownTool
            }
            "E_APPROVAL_REQUIRED" | "APPROVAL_REQUIRED" | "E_APPROVAL_EXPIRED" => {
                ProtocolErrorCode::ApprovalExpired
            }
            "E_APPROVAL_CALMDOWN_ACTIVE" | "APPROVAL_CALMDOWN_ACTIVE" => {
                ProtocolErrorCode::ApprovalCalmdownActive
            }
            "E_APPROVAL_QUEUE_FULL" | "APPROVAL_QUEUE_FULL" => {
                ProtocolErrorCode::ApprovalQueueFull
            }
            "E_AIRGAP_BLOCKED" | "AIRGAP_BLOCKED" => ProtocolErrorCode::AirgapBlocked,
            "E_GUI_ONLY_PROTECTED" | "GUI_ONLY_PROTECTED" => ProtocolErrorCode::GuiOnlyProtected,
            "E_POLICY_LOCKED" | "POLICY_LOCKED" => ProtocolErrorCode::PolicyLocked,
            _ if ml.contains("unknown rpc method")
                || ml.contains("unknown method")
                || ml.contains("not registered") =>
            {
                ProtocolErrorCode::UnknownTool
            }
            _ => ProtocolErrorCode::TransportIo,
        }
    };

    let msg = if !err_code_str.trim().is_empty() && ProtocolErrorCode::parse(err_code_str).is_none() {
        format!("[{}] {}", err_code_str.trim(), raw_msg)
    } else {
        raw_msg.to_string()
    };

    let mut err = ProtocolError::new(code, msg);
    if let Some(detail) = val.get("detail").and_then(JsonValue::as_str) {
        err = err.with_detail(detail);
    } else if !err_code_str.trim().is_empty() {
        err = err.with_detail(err_code_str.trim());
    }
    Ok(ControlResponse::err(req_id, err).with_trace_id(resp_trace))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_host_wire_response_extracts_nested_rpc_error_code_and_message() {
        let raw = r#"{"traceId":"tr-1","ok":false,"error":{"code":"METHOD_NOT_FOUND","message":"unknown rpc method: workflow.proposeDraft"}}"#;
        let resp = parse_host_wire_response(7, None, raw).unwrap();
        let err = resp.error.expect("expected error");
        assert_eq!(err.code, ProtocolErrorCode::UnknownTool);
        assert!(err.message.contains("workflow.proposeDraft"));
        assert!(!err.message.contains("host returned failure"));

        let raw_invalid = r#"{"traceId":"tr-2","ok":false,"error":{"code":"INVALID_PARAMS","message":"missing draftId"}}"#;
        let resp2 = parse_host_wire_response(8, None, raw_invalid).unwrap();
        let err2 = resp2.error.expect("expected invalid params error");
        assert_eq!(err2.code, ProtocolErrorCode::InvalidParams);
        assert!(err2.message.contains("missing draftId"));
    }
}

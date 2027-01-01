//! Arke v1 命名管道/WM_COPYDATA 协议与 XYplorer WM_COPYDATA 异步兜底通信子模块。
//!
//! 1:1 对齐 `main:src/core/utils/ArkeIntegrationClient.cpp` 与 `XyplorerIntegrationClient.cpp`：
//! - Arke v1 命名管道使用 `FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`、
//!   `WaitNamedPipeW(90ms)`、`GetNamedPipeServerProcessId` 同进程验真、`PIPE_READMODE_MESSAGE`、
//!   UTF-16LE `"api\0<json>\0"` 帧与 380ms `OVERLAPPED` 超时保护；
//! - 新增 `build_arke_open_folder_request_json` / `arke_open_folder` 支持 Arke 原地导航与高亮选中；
//! - XYplorer 活动路径脚本修正为 `::$r = "<curpath>"; copydata <replyHwnd>, "$r", 2;`，并补齐
//!   `PeekMessageW(WM_COPYDATA)` + `MsgWaitForMultipleObjects(QS_SENDMESSAGE)` 异步回包兜底。

use serde_json::{Value, json};

/// 构造 Arke v1 `open` 文件夹/高亮选中 JSON 请求体（100% 离线可测）。
pub fn build_arke_open_folder_request_json(
    folder_path: &str,
    select_names: &[String],
    new_tab: bool,
) -> String {
    let mut obj = serde_json::Map::new();
    obj.insert("v".to_string(), json!(1));
    obj.insert("cmd".to_string(), json!("open"));
    obj.insert("path".to_string(), json!(folder_path));
    if !select_names.is_empty() {
        obj.insert("select".to_string(), json!(select_names));
    }
    obj.insert("newTab".to_string(), json!(new_tab));
    Value::Object(obj).to_string()
}

/// 校验 Arke v1 响应是否为 `{"ok": true}`。
pub fn parse_arke_ok_reply_json(reply_json: &str) -> bool {
    serde_json::from_str::<Value>(reply_json)
        .ok()
        .and_then(|v| v.get("ok").and_then(Value::as_bool))
        == Some(true)
}

/// 构造 XYplorer 活动目录查询脚本（回传到指定 `reply_hwnd`）。
pub fn build_xyplorer_active_path_script(reply_hwnd: usize) -> String {
    format!("::$r = \"<curpath>\"; copydata {reply_hwnd}, \"$r\", 2;")
}

/// 构造 XYplorer 选中项查询脚本（含 `"<curitem>"` 引号兜底，回传到指定 `reply_hwnd`）。
pub fn build_xyplorer_selected_items_script(reply_hwnd: usize) -> String {
    format!(
        "::$r = get(\"SelectedItemsPathNames\", \"|\"); if ($r == \"\") {{ $r = \"<curitem>\"; }} copydata {reply_hwnd}, \"$r\", 2;"
    )
}

/// 编码 Arke v1 管道请求帧：UTF-16LE `"api\0<json>\0"`。
pub fn encode_arke_pipe_frame_utf16le(request_json_utf8: &str) -> Vec<u8> {
    let mut units: Vec<u16> = Vec::with_capacity(request_json_utf8.len() + 6);
    units.extend("api".encode_utf16());
    units.push(0);
    units.extend(request_json_utf8.encode_utf16());
    units.push(0);
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for u in units {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

/// 解码 Arke v1 管道回包（兼容 UTF-8 与 UTF-16LE JSON）。
pub fn decode_arke_pipe_reply_bytes(raw: &[u8]) -> String {
    if raw.is_empty() {
        return String::new();
    }
    // UTF-16LE 检测（存在 BOM 或 ASCII '{' 以 `0x7B 0x00` 开头）
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let units: Vec<u16> = raw[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units)
            .trim_matches('\0')
            .trim()
            .to_string();
    }
    if raw.len() >= 4 && raw.len().is_multiple_of(2) && raw[1] == 0 && (raw[0] == b'{' || raw[0] == b'[') {
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units)
            .trim_matches('\0')
            .trim()
            .to_string();
    }
    String::from_utf8_lossy(raw)
        .trim_matches('\0')
        .trim()
        .to_string()
}

#[cfg(windows)]
pub(crate) mod win32_ipc {
    use std::ffi::c_void;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
        DispatchMessageW, GWLP_USERDATA, GetWindowLongPtrW, GetWindowThreadProcessId, HWND_MESSAGE,
        IsWindow, MSG, MSGFLT_ALLOW, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
        QS_SENDMESSAGE, RegisterClassExW, SMTO_ABORTIFHUNG, SMTO_NORMAL, SendMessageTimeoutW,
        SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WNDCLASSEXW,
    };
    use windows::core::PCWSTR;

    use crate::constants::{
        ARKE_COPYDATA_TAG, ARKE_COPYDATA_TIMEOUT_MS, ARKE_MAX_REPLY_BYTES, XYPLORER_COPYDATA_TAG,
        XYPLORER_COPYDATA_TIMEOUT_MS, XYPLORER_MAX_REPLY_BYTES,
    };

    use super::super::{ArkeStateSnapshot, parse_arke_state_reply_json};
    use super::{
        build_arke_open_folder_request_json, decode_arke_pipe_reply_bytes,
        encode_arke_pipe_frame_utf16le, parse_arke_ok_reply_json,
    };

    const ARKE_PIPE_CONNECT_TIMEOUT_MS: u32 = 90;
    const ARKE_PIPE_IO_TIMEOUT_MS: u32 = 380;
    const ASYNC_COPYDATA_FALLBACK_WAIT_MS: u64 = 120;

    const GENERIC_READ_FLAG: u32 = 0x8000_0000;
    const GENERIC_WRITE_FLAG: u32 = 0x4000_0000;
    const OPEN_EXISTING_DISP: u32 = 3;
    const FILE_FLAG_OVERLAPPED_BIT: u32 = 0x4000_0000;
    const SECURITY_SQOS_PRESENT_BIT: u32 = 0x0010_0000;
    const SECURITY_IDENTIFICATION_BIT: u32 = 0x0001_0000;
    const PIPE_READMODE_MESSAGE_BIT: u32 = 0x0000_0002;
    const ERROR_PIPE_BUSY_CODE: u32 = 231;
    const ERROR_IO_PENDING_CODE: u32 = 997;
    const ERROR_MORE_DATA_CODE: u32 = 234;
    const INVALID_HANDLE_VAL: *mut c_void = (-1isize) as *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct RawOverlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ProcessIdToSessionId(dwprocessid: u32, psessionid: *mut u32) -> i32;
        fn CreateFileW(
            lpfilename: *const u16,
            dwdesiredaccess: u32,
            dwsharemode: u32,
            lpsecurityattributes: *const c_void,
            dwcreationdisposition: u32,
            dwflagsandattributes: u32,
            htemplatefile: *mut c_void,
        ) -> *mut c_void;
        fn WaitNamedPipeW(lpnamedpipename: *const u16, ntimeout: u32) -> i32;
        fn GetNamedPipeServerProcessId(pipe: *mut c_void, serverprocessid: *mut u32) -> i32;
        fn SetNamedPipeHandleState(
            hnamedpipe: *mut c_void,
            lpmode: *const u32,
            lpmaxcollectioncount: *const u32,
            lpcollectdatatimeout: *const u32,
        ) -> i32;
        fn CreateEventW(
            lpeventattributes: *const c_void,
            bmanualreset: i32,
            binitialstate: i32,
            lpname: *const u16,
        ) -> *mut c_void;
        fn ResetEvent(hevent: *mut c_void) -> i32;
        fn WriteFile(
            hfile: *mut c_void,
            lpbuffer: *const c_void,
            nnumberofbytestowrite: u32,
            lpnumberofbyteswritten: *mut u32,
            lpoverlapped: *mut RawOverlapped,
        ) -> i32;
        fn ReadFile(
            hfile: *mut c_void,
            lpbuffer: *mut c_void,
            nnumberofbytestoread: u32,
            lpnumberofbytesread: *mut u32,
            lpoverlapped: *mut RawOverlapped,
        ) -> i32;
        fn WaitForSingleObject(hhandle: *mut c_void, dwmilliseconds: u32) -> u32;
        fn GetOverlappedResult(
            hfile: *mut c_void,
            lpoverlapped: *const RawOverlapped,
            lpnumberofbytestransferred: *mut u32,
            bwait: i32,
        ) -> i32;
        fn CancelIoEx(hfile: *mut c_void, lpoverlapped: *const RawOverlapped) -> i32;
        fn GetLastError() -> u32;
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct ScopedRawHandle(*mut c_void);
    impl ScopedRawHandle {
        fn is_valid(&self) -> bool {
            !self.0.is_null() && self.0 != INVALID_HANDLE_VAL
        }
    }
    impl Drop for ScopedRawHandle {
        fn drop(&mut self) {
            if self.is_valid() {
                unsafe {
                    let _ = CloseHandle(HANDLE(self.0));
                }
            }
        }
    }

    fn wait_overlapped_io(
        pipe: *mut c_void,
        event: *mut c_void,
        ov: &mut RawOverlapped,
        transferred: &mut u32,
    ) -> Result<(), u32> {
        let wait_res = unsafe { WaitForSingleObject(event, ARKE_PIPE_IO_TIMEOUT_MS) };
        if wait_res != WAIT_OBJECT_0.0 {
            unsafe {
                let _ = CancelIoEx(pipe, ov);
                let mut dummy = 0u32;
                let _ = GetOverlappedResult(pipe, ov, &mut dummy, 1);
            }
            return Err(wait_res);
        }
        let ok = unsafe { GetOverlappedResult(pipe, ov, transferred, 0) };
        if ok != 0 {
            Ok(())
        } else {
            Err(unsafe { GetLastError() })
        }
    }

    fn exchange_arke_via_named_pipe(arke_hwnd: HWND, req_json_utf8: &str) -> Option<String> {
        let mut owner_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(arke_hwnd, Some(&mut owner_pid));
        }
        if owner_pid == 0 {
            return None;
        }
        let mut session_id = 0u32;
        if unsafe { ProcessIdToSessionId(owner_pid, &mut session_id) } == 0 {
            return None;
        }
        let user = std::env::var("USERNAME").unwrap_or_default();
        if user.is_empty() {
            return None;
        }
        let pipe_path = format!(r"\\.\pipe\arke.{session_id}.{user}");
        let pipe_w = to_wide_nul(&pipe_path);
        let flags = FILE_FLAG_OVERLAPPED_BIT
            | SECURITY_SQOS_PRESENT_BIT
            | SECURITY_IDENTIFICATION_BIT;

        let mut h_pipe = unsafe {
            CreateFileW(
                pipe_w.as_ptr(),
                GENERIC_READ_FLAG | GENERIC_WRITE_FLAG,
                0,
                std::ptr::null(),
                OPEN_EXISTING_DISP,
                flags,
                std::ptr::null_mut(),
            )
        };
        if h_pipe == INVALID_HANDLE_VAL {
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY_CODE
                && unsafe { WaitNamedPipeW(pipe_w.as_ptr(), ARKE_PIPE_CONNECT_TIMEOUT_MS) } != 0
            {
                h_pipe = unsafe {
                    CreateFileW(
                        pipe_w.as_ptr(),
                        GENERIC_READ_FLAG | GENERIC_WRITE_FLAG,
                        0,
                        std::ptr::null(),
                        OPEN_EXISTING_DISP,
                        flags,
                        std::ptr::null_mut(),
                    )
                };
            }
        }
        let pipe_guard = ScopedRawHandle(h_pipe);
        if !pipe_guard.is_valid() {
            return None;
        }

        // 同进程 PID 验真（防恶意进程抢注管道）
        let mut server_pid = 0u32;
        if unsafe { GetNamedPipeServerProcessId(pipe_guard.0, &mut server_pid) } == 0
            || server_pid != owner_pid
        {
            return None;
        }

        let read_mode = PIPE_READMODE_MESSAGE_BIT;
        unsafe {
            let _ = SetNamedPipeHandleState(
                pipe_guard.0,
                &read_mode,
                std::ptr::null(),
                std::ptr::null(),
            );
        }

        let h_event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        let event_guard = ScopedRawHandle(h_event);
        if !event_guard.is_valid() {
            return None;
        }

        // 写入 UTF-16LE "api\0<json>\0" 帧
        let frame_bytes = encode_arke_pipe_frame_utf16le(req_json_utf8);
        let mut write_ov = RawOverlapped {
            h_event: event_guard.0,
            ..Default::default()
        };
        let mut written = 0u32;
        let w_ok = unsafe {
            WriteFile(
                pipe_guard.0,
                frame_bytes.as_ptr().cast::<c_void>(),
                frame_bytes.len() as u32,
                &mut written,
                &mut write_ov,
            )
        };
        if w_ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_IO_PENDING_CODE {
                return None;
            }
            if wait_overlapped_io(pipe_guard.0, event_guard.0, &mut write_ov, &mut written).is_err()
            {
                return None;
            }
        }

        // 读取完整响应消息（支持 ERROR_MORE_DATA 分片）
        let mut reply_buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 4096];
        while reply_buf.len() < ARKE_MAX_REPLY_BYTES {
            unsafe {
                let _ = ResetEvent(event_guard.0);
            }
            let mut read_ov = RawOverlapped {
                h_event: event_guard.0,
                ..Default::default()
            };
            let mut read_bytes = 0u32;
            let remaining = (ARKE_MAX_REPLY_BYTES - reply_buf.len()).min(chunk.len()) as u32;
            let r_ok = unsafe {
                ReadFile(
                    pipe_guard.0,
                    chunk.as_mut_ptr().cast::<c_void>(),
                    remaining,
                    &mut read_bytes,
                    &mut read_ov,
                )
            };
            if r_ok != 0 {
                reply_buf.extend_from_slice(&chunk[..read_bytes as usize]);
                break;
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_MORE_DATA_CODE {
                reply_buf.extend_from_slice(&chunk[..read_bytes as usize]);
                continue;
            }
            if err != ERROR_IO_PENDING_CODE {
                break;
            }
            match wait_overlapped_io(pipe_guard.0, event_guard.0, &mut read_ov, &mut read_bytes) {
                Ok(()) => {
                    reply_buf.extend_from_slice(&chunk[..read_bytes as usize]);
                    break;
                }
                Err(code) if code == ERROR_MORE_DATA_CODE => {
                    reply_buf.extend_from_slice(&chunk[..read_bytes as usize]);
                    continue;
                }
                Err(_) => return None,
            }
        }

        if reply_buf.is_empty() {
            return None;
        }
        let decoded = decode_arke_pipe_reply_bytes(&reply_buf);
        if decoded.is_empty() {
            None
        } else {
            Some(decoded)
        }
    }

    /// 经 Arke 官方 v1 命名管道（`FILE_FLAG_OVERLAPPED` + UTF-16LE `api\0<json>\0`）或 `WM_COPYDATA` 查询状态。
    pub fn query_arke_window_state(
        arke_hwnd: HWND,
        include_selection: bool,
    ) -> ArkeStateSnapshot {
        if arke_hwnd.0.is_null() || !unsafe { IsWindow(Some(arke_hwnd)).as_bool() } {
            return ArkeStateSnapshot::default();
        }
        let req_json = format!(
            r#"{{"v":1,"cmd":"state","includeSelection":{}}}"#,
            if include_selection { "true" } else { "false" }
        );
        if let Some(reply_text) = exchange_arke_via_named_pipe(arke_hwnd, &req_json) {
            let snap = parse_arke_state_reply_json(&reply_text, arke_hwnd.0 as usize);
            if snap.valid {
                return snap;
            }
        }
        if let Some(reply_bytes) = exchange_copydata_with_message_window(
            arke_hwnd,
            ARKE_COPYDATA_TAG,
            req_json.as_bytes(),
            ARKE_COPYDATA_TIMEOUT_MS,
            ARKE_MAX_REPLY_BYTES,
        ) && let Ok(text) = std::str::from_utf8(&reply_bytes)
        {
            return parse_arke_state_reply_json(text, arke_hwnd.0 as usize);
        }
        ArkeStateSnapshot::default()
    }

    /// 经 Arke 官方 v1 `WM_COPYDATA` 原地打开目录并高亮选中文件。
    pub fn arke_open_folder_win32(
        arke_hwnd: HWND,
        folder_path: &str,
        select_names: &[String],
        new_tab: bool,
    ) -> bool {
        if arke_hwnd.0.is_null()
            || !unsafe { IsWindow(Some(arke_hwnd)).as_bool() }
            || folder_path.trim().is_empty()
        {
            return false;
        }
        let req_json = build_arke_open_folder_request_json(folder_path, select_names, new_tab);
        if let Some(reply_bytes) = exchange_copydata_with_message_window(
            arke_hwnd,
            ARKE_COPYDATA_TAG,
            req_json.as_bytes(),
            ARKE_COPYDATA_TIMEOUT_MS,
            ARKE_MAX_REPLY_BYTES,
        ) && let Ok(text) = std::str::from_utf8(&reply_bytes)
        {
            return parse_arke_ok_reply_json(text);
        }
        false
    }

    struct ReplyCtx {
        expected_tag: usize,
        max_bytes: usize,
        data: Vec<u8>,
        received: bool,
    }

    unsafe extern "system" fn copydata_reply_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_COPYDATA {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ReplyCtx;
            if !ptr.is_null() {
                let ctx = unsafe { &mut *ptr };
                let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
                if !ctx.received
                    && cds.dwData == ctx.expected_tag
                    && !cds.lpData.is_null()
                    && cds.cbData > 0
                    && (cds.cbData as usize) <= ctx.max_bytes
                {
                    let slice = unsafe {
                        std::slice::from_raw_parts(cds.lpData.cast::<u8>(), cds.cbData as usize)
                    };
                    ctx.data = slice.to_vec();
                    ctx.received = true;
                    return LRESULT(1);
                }
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn wait_async_copydata_fallback(reply_hwnd: HWND, ctx: &mut ReplyCtx) {
        if ctx.received {
            return;
        }
        let deadline = unsafe { GetTickCount64() }.saturating_add(ASYNC_COPYDATA_FALLBACK_WAIT_MS);
        loop {
            if unsafe { std::ptr::read_volatile(&ctx.received) } {
                break;
            }
            let mut msg = MSG::default();
            while unsafe {
                PeekMessageW(&mut msg, Some(reply_hwnd), WM_COPYDATA, WM_COPYDATA, PM_REMOVE)
                    .as_bool()
            } {
                unsafe {
                    let _ = DispatchMessageW(&msg);
                }
            }
            if unsafe { std::ptr::read_volatile(&ctx.received) } {
                break;
            }
            let now = unsafe { GetTickCount64() };
            if now >= deadline {
                break;
            }
            let remain = (deadline - now).min(ASYNC_COPYDATA_FALLBACK_WAIT_MS) as u32;
            let wait_res = unsafe { MsgWaitForMultipleObjects(None, false, remain, QS_SENDMESSAGE) };
            // WAIT_TIMEOUT (258) / WAIT_FAILED (0xFFFFFFFF)
            if wait_res.0 == 258 || wait_res.0 == u32::MAX {
                break;
            }
        }
    }

    fn create_copydata_reply_window() -> Option<HWND> {
        let cls_name = to_wide_nul("Tools3000_CopyDataReplyWnd_M2");
        let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }
            .map(|m| windows::Win32::Foundation::HINSTANCE(m.0))
            .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(copydata_reply_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        let _ = unsafe { RegisterClassExW(&wc) };

        let reply_hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_name.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                None,
            )
        }
        .ok()?;
        let _ = unsafe {
            ChangeWindowMessageFilterEx(reply_hwnd, WM_COPYDATA, MSGFLT_ALLOW, None)
        };
        Some(reply_hwnd)
    }

    /// 创建临时 `HWND_MESSAGE` 窗、放行 UIPI `WM_COPYDATA` 并同步交换一次 `WM_COPYDATA`（含异步 `PeekMessageW` 兜底）。
    pub fn exchange_copydata_with_message_window(
        target_hwnd: HWND,
        tag: usize,
        payload_bytes: &[u8],
        timeout_ms: u32,
        max_reply_bytes: usize,
    ) -> Option<Vec<u8>> {
        if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)).as_bool() } {
            return None;
        }
        let reply_hwnd = create_copydata_reply_window()?;
        let mut ctx = ReplyCtx {
            expected_tag: tag,
            max_bytes: max_reply_bytes,
            data: Vec::new(),
            received: false,
        };
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, &mut ctx as *mut _ as isize);
        }

        let cds = COPYDATASTRUCT {
            dwData: tag,
            cbData: payload_bytes.len() as u32,
            lpData: payload_bytes.as_ptr() as *mut c_void,
        };
        let mut ignored = 0usize;
        let send_ok = unsafe {
            SendMessageTimeoutW(
                target_hwnd,
                WM_COPYDATA,
                WPARAM(reply_hwnd.0 as usize),
                LPARAM(&cds as *const _ as isize),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                timeout_ms,
                Some(&mut ignored),
            )
        };
        if send_ok.0 != 0 && !ctx.received {
            wait_async_copydata_fallback(reply_hwnd, &mut ctx);
        }
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(reply_hwnd);
        }
        if ctx.received { Some(ctx.data) } else { None }
    }

    /// 获取本地 `HWND_MESSAGE` 回调句柄以格式化 XYplorer 脚本并同步/异步兜底接收回包。
    pub fn exchange_xyplorer_script_with_placeholder<F>(
        target_hwnd: HWND,
        build_script: F,
    ) -> Option<Vec<u8>>
    where
        F: FnOnce(usize) -> String,
    {
        if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)).as_bool() } {
            return None;
        }
        let reply_hwnd = create_copydata_reply_window()?;
        let mut ctx = ReplyCtx {
            expected_tag: XYPLORER_COPYDATA_TAG,
            max_bytes: XYPLORER_MAX_REPLY_BYTES,
            data: Vec::new(),
            received: false,
        };
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, &mut ctx as *mut _ as isize);
        }

        let script = build_script(reply_hwnd.0 as usize);
        let wide: Vec<u16> = script.encode_utf16().collect();
        let cds = COPYDATASTRUCT {
            dwData: XYPLORER_COPYDATA_TAG,
            cbData: (wide.len() * 2) as u32,
            lpData: wide.as_ptr() as *mut c_void,
        };
        let mut ignored = 0usize;
        let send_ok = unsafe {
            SendMessageTimeoutW(
                target_hwnd,
                WM_COPYDATA,
                WPARAM(reply_hwnd.0 as usize),
                LPARAM(&cds as *const _ as isize),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                XYPLORER_COPYDATA_TIMEOUT_MS,
                Some(&mut ignored),
            )
        };
        if send_ok.0 != 0 && !ctx.received {
            wait_async_copydata_fallback(reply_hwnd, &mut ctx);
        }
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(reply_hwnd);
        }
        if ctx.received { Some(ctx.data) } else { None }
    }

    /// 经 XYplorer WM_COPYDATA 发送 UTF-16LE 脚本并获取回包字节（兼容保留旧签名）。
    #[allow(dead_code)]
    pub fn query_xyplorer_copydata(
        xy_hwnd: HWND,
        script: &str,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let wide: Vec<u16> = script.encode_utf16().collect();
        let bytes =
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
        exchange_copydata_with_message_window(
            xy_hwnd,
            XYPLORER_COPYDATA_TAG,
            bytes,
            XYPLORER_COPYDATA_TIMEOUT_MS,
            max_bytes.min(XYPLORER_MAX_REPLY_BYTES),
        )
    }
}

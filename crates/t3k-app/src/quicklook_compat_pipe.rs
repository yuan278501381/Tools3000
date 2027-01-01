//! QuickLook 兼容命名管道服务端 (`\\.\pipe\QuickLook.App.Pipe.<UserSID>`) 与
//! `KeyboardSlotKind::QuickLook` (槽 5) 空格快速预览主链路 (`quicklook_compat_pipe.rs`)。
//!
//! 1:1 复刻 `main:src/core/utils/QuickLookCompatPipeServer.{h,cpp}` 与
//! `main:src/main.cpp:2488-2552, 4939-5068, 5717-5735`：
//! 1. 按当前用户 SID 创建 `\\.\pipe\QuickLook.App.Pipe.<SID>`（Medium-IL SDDL + `FILE_FLAG_FIRST_PIPE_INSTANCE`）；
//! 2. 检测到原版 `QuickLook.exe` 运行或管道已被占用时礼貌退让，和平共存；
//! 3. 完整解析 7 条标准协议指令 (`Toggle`/`Switch`/`Invoke`/`Close`/`Forget`/`RunAndClose`/`Quit`) 并派发；
//! 4. 随 `/quicklook/enabled` 动态启停，进程退场时确定性 `stop()`；
//! 5. 挂载 `KeyboardSlotKind::QuickLook` 槽 5：无修饰裸按 `VK_SPACE` 经酷呆接管放行 ->
//!    `can_handle_foreground_fast()` -> 后台解析选中文件 -> `quicklook.show` / 归还带魔术标签空格，
//!    叠加裸 `ESC` 关非前台 QuickLook 与方向键 80ms 防抖跟随刷新。

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::json;
use t3k_app::{P1RuntimeCoordinator, ResidentRole};
use t3k_config::{ConfigStore, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_dialog::{QuickLookAdapterSettings, QuickLookResolveStatus, QuickLookSelectionProvider};
use t3k_hooks::constants::{
    TAG_INTERNAL_KB, TAG_REMAPPER_OUTPUT, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
    VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_UP,
};
use t3k_hooks::{KeyboardSlotKind, input_context_bits};
use t3k_ipc::{HostEnvelope, MessageBridge, OutboundPriority};
use t3k_isolation::query_current_process_user_sid;
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, HWND, LPARAM, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextW,
    GetWindowThreadProcessId, IsChild, IsWindowVisible,
};
use windows::core::{BOOL, PCWSTR};

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount64() -> u64;
}

const PIPE_OUT_BUFFER_SIZE: u32 = 4096;
const PIPE_IN_BUFFER_SIZE: u32 = 16384;
const MAX_PIPE_MESSAGE_BYTES: usize = 16384;
const PIPE_MAX_INSTANCES: u32 = 4;
const CLIENT_READ_TIMEOUT_MS: u32 = 1500;
const QUICKLOOK_ARROW_REFRESH_DELAY_MS: u64 = 80;

/// 标准 QuickLook v1 命名管道指令集（7 条协议指令）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickLookPipeCommand {
    Unknown,
    Toggle,
    Switch,
    Invoke,
    Close,
    Forget,
    RunAndClose,
    Quit,
}

/// 解析后的 QuickLook 管道消息载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickLookPipeMessage {
    pub command: QuickLookPipeCommand,
    pub path: String,
    pub raw_command: String,
}

/// 构造当前用户的标准 QuickLook 兼容命名管道名。
pub fn build_pipe_name_for_sid(user_sid: &str) -> Option<String> {
    let sid = user_sid.trim();
    if sid.is_empty() {
        return None;
    }
    Some(format!(r"\\.\pipe\QuickLook.App.Pipe.{sid}"))
}

/// 构造 Medium-IL 兼容 SDDL（保护性 DACL `D:P`，阻断继承弱化，并校验 SID 字符安全）。
pub fn build_pipe_sddl_for_sid(user_sid: &str) -> Option<String> {
    let sid = user_sid.trim();
    if sid.is_empty() || !sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    Some(format!("D:P(A;;GRGW;;;{sid})S:(ML;;NW;;;ME)"))
}

fn classify_command_token(token_raw: &str) -> QuickLookPipeCommand {
    let mut lower = token_raw
        .trim_matches(|c: char| c.is_ascii_whitespace() || c == '\0')
        .to_ascii_lowercase();
    const PREFIX: &str = "quicklook.app.pipemessages.";
    if let Some(stripped) = lower.strip_prefix(PREFIX) {
        lower = stripped.to_string();
    }
    match lower.as_str() {
        "toggle" => QuickLookPipeCommand::Toggle,
        "switch" => QuickLookPipeCommand::Switch,
        "invoke" => QuickLookPipeCommand::Invoke,
        "close" => QuickLookPipeCommand::Close,
        "forget" => QuickLookPipeCommand::Forget,
        "runandclose" => QuickLookPipeCommand::RunAndClose,
        "quit" => QuickLookPipeCommand::Quit,
        _ => QuickLookPipeCommand::Unknown,
    }
}

fn normalize_absolute_pipe_path(raw: &str) -> String {
    let first_seg = raw.split('|').next().unwrap_or("");
    let mut s = first_seg
        .trim_matches(|c: char| c.is_whitespace() || c == '\0')
        .to_string();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].to_string();
    }
    if s.is_empty() {
        return String::new();
    }
    s = s.replace('/', "\\");
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    let bytes = s.as_bytes();
    let is_drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    let is_unc = bytes.len() >= 5 && bytes[0] == b'\\' && bytes[1] == b'\\' && bytes[2] != b'\\';
    if !is_drive && !is_unc {
        return String::new();
    }
    s
}

/// 纯函数：解析 QuickLook v1 UTF-8 协议消息行 (`<message>|<path>|<options>` 或 `<message>|<path>`)。
pub fn parse_message_utf8(raw_utf8: &str) -> Option<QuickLookPipeMessage> {
    let stripped_bom = raw_utf8.strip_prefix('\u{FEFF}').unwrap_or(raw_utf8);
    let trimmed = stripped_bom.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\0');
    if trimmed.is_empty() {
        return None;
    }
    let (cmd_part, path_part) = match trimmed.find('|') {
        Some(first_bar) => {
            let cmd = &trimmed[..first_bar];
            let rest = &trimmed[first_bar + 1..];
            let path = match rest.find('|') {
                Some(second_bar) => &rest[..second_bar],
                None => rest,
            };
            (cmd, path)
        }
        None => (trimmed, ""),
    };
    let command = classify_command_token(cmd_part);
    if command == QuickLookPipeCommand::Unknown {
        return None;
    }
    let path = if path_part.is_empty() {
        String::new()
    } else {
        normalize_absolute_pipe_path(path_part)
    };
    Some(QuickLookPipeMessage {
        command,
        path,
        raw_command: cmd_part.trim().to_string(),
    })
}

#[cfg(windows)]
mod win32_pipe_ffi {
    use super::*;

    pub const INVALID_HANDLE_VAL: isize = -1;
    pub const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    pub const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    pub const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    pub const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    pub const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    pub const PIPE_WAIT: u32 = 0x0000_0000;
    pub const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    pub const ERROR_ACCESS_DENIED_CODE: u32 = 5;
    pub const ERROR_PIPE_BUSY_CODE: u32 = 231;
    pub const ERROR_PIPE_CONNECTED_CODE: u32 = 535;
    pub const ERROR_IO_PENDING_CODE: u32 = 997;
    pub const WAIT_OBJECT_0_CODE: u32 = 0;
    pub const INFINITE_MS: u32 = 0xFFFF_FFFF;
    pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

    #[repr(C)]
    pub struct OverlappedRaw {
        pub internal: usize,
        pub internal_high: usize,
        pub offset: u32,
        pub offset_high: u32,
        pub h_event: *mut c_void,
    }

    impl OverlappedRaw {
        pub fn with_event(h_event: *mut c_void) -> Self {
            Self {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event,
            }
        }
    }

    #[repr(C)]
    pub struct ProcessEntry32W {
        pub dw_size: u32,
        pub cnt_usage: u32,
        pub th32_process_id: u32,
        pub th32_default_heap_id: usize,
        pub th32_module_id: u32,
        pub cnt_threads: u32,
        pub th32_parent_process_id: u32,
        pub pc_pri_class_base: i32,
        pub dw_flags: u32,
        pub sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateNamedPipeW(
            lp_name: *const u16,
            dw_open_mode: u32,
            dw_pipe_mode: u32,
            n_max_instances: u32,
            n_out_buffer_size: u32,
            n_in_buffer_size: u32,
            n_default_time_out: u32,
            lp_security_attributes: *const SECURITY_ATTRIBUTES,
        ) -> *mut c_void;
        pub fn ConnectNamedPipe(
            h_named_pipe: *mut c_void,
            lp_overlapped: *mut OverlappedRaw,
        ) -> i32;
        pub fn DisconnectNamedPipe(h_named_pipe: *mut c_void) -> i32;
        pub fn ReadFile(
            h_file: *mut c_void,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut OverlappedRaw,
        ) -> i32;
        pub fn CancelIoEx(h_file: *mut c_void, lp_overlapped: *mut OverlappedRaw) -> i32;
        pub fn GetOverlappedResult(
            h_file: *mut c_void,
            lp_overlapped: *mut OverlappedRaw,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: i32,
        ) -> i32;
        pub fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        pub fn SetEvent(h_event: *mut c_void) -> i32;
        pub fn ResetEvent(h_event: *mut c_void) -> i32;
        pub fn WaitForMultipleObjects(
            n_count: u32,
            lp_handles: *const *mut c_void,
            b_wait_all: i32,
            dw_milliseconds: u32,
        ) -> u32;
        pub fn GetLastError() -> u32;
        pub fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
        pub fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        pub fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    }

    pub fn has_running_process(exe_names: &[&str]) -> bool {
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap.is_null() || snap as isize == INVALID_HANDLE_VAL {
            return false;
        }
        let mut pe = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };
        let mut found = false;
        if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
            loop {
                let len = pe
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.sz_exe_file.len());
                let name = String::from_utf16_lossy(&pe.sz_exe_file[..len]);
                if exe_names.iter().any(|t| name.eq_ignore_ascii_case(t)) {
                    found = true;
                    break;
                }
                if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                    break;
                }
            }
        }
        unsafe {
            let _ = CloseHandle(HANDLE(snap));
        }
        found
    }
}

/// 检测原版 `QuickLook.exe` 是否正在运行（用于礼貌退让和平共存）。
pub fn is_original_quicklook_process_running() -> bool {
    #[cfg(windows)]
    {
        win32_pipe_ffi::has_running_process(&["QuickLook.exe"])
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 检测酷呆桌面 (`coodesker.exe`) 进程是否正在运行。
pub fn is_coodesker_process_running() -> bool {
    #[cfg(windows)]
    {
        win32_pipe_ffi::has_running_process(&[
            "coodesker.exe",
            "coodesker64.exe",
            "coodesker-x64.exe",
        ])
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 检测当前前台窗口是否正由酷呆桌面接管（此时放行 `VK_SPACE` 给酷呆 `Native-x64.dll` 走兼容管道推送精确路径）。
pub fn is_coodesker_desktop_takeover(fg_hwnd: HWND) -> bool {
    if fg_hwnd.0.is_null() || !is_coodesker_process_running() {
        return false;
    }
    let cls = query_class_name(fg_hwnd);
    if cls.starts_with("_cls_desk_") || cls.starts_with("_cls_shellbrowser_") {
        return true;
    }
    if cls.eq_ignore_ascii_case("Progman") || cls.eq_ignore_ascii_case("WorkerW") {
        let mut has_coodesker_child = false;
        unsafe extern "system" fn enum_child(child: HWND, lp: LPARAM) -> BOOL {
            let flag = unsafe { &mut *(lp.0 as *mut bool) };
            let c = query_class_name(child);
            if c.starts_with("_cls_desk_") || c.starts_with("_cls_shellbrowser_") {
                *flag = true;
                return BOOL(0);
            }
            BOOL(1)
        }
        let _ = unsafe {
            EnumChildWindows(
                Some(fg_hwnd),
                Some(enum_child),
                LPARAM((&mut has_coodesker_child as *mut bool) as isize),
            )
        };
        return has_coodesker_child;
    }
    false
}

fn query_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

type PipeMessageHandler = Arc<dyn Fn(QuickLookPipeMessage) + Send + Sync>;

struct PipeServerLifecycle {
    worker: Option<JoinHandle<()>>,
    stop_event: usize,
    pipe_name: String,
}

/// 标准 QuickLook 兼容命名管道服务端 (`\\.\pipe\QuickLook.App.Pipe.<UserSID>`)。
pub struct QuickLookCompatPipeServer {
    running: Arc<AtomicBool>,
    lifecycle: Mutex<PipeServerLifecycle>,
    handler: Mutex<Option<PipeMessageHandler>>,
}

impl QuickLookCompatPipeServer {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            lifecycle: Mutex::new(PipeServerLifecycle {
                worker: None,
                stop_event: 0,
                pipe_name: String::new(),
            }),
            handler: Mutex::new(None),
        }
    }

    pub fn set_message_handler(&self, handler: PipeMessageHandler) {
        if let Ok(mut g) = self.handler.lock() {
            *g = Some(handler);
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn start(&self, only_when_coodesker_detected: bool) -> bool {
        #[cfg(windows)]
        {
            use win32_pipe_ffi::*;
            let mut lc = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
            if self.running.load(Ordering::Acquire) {
                return true;
            }
            if is_original_quicklook_process_running() {
                t3k_info!(
                    "QuickLookCompatPipeServer: 检测到原版 QuickLook.exe 运行中，礼貌退让命名管道"
                );
                return false;
            }
            if only_when_coodesker_detected && !is_coodesker_process_running() {
                return false;
            }
            let Ok(user_sid) = query_current_process_user_sid() else {
                t3k_warn!("QuickLookCompatPipeServer: 获取当前用户 SID 失败，跳过兼容管道启动");
                return false;
            };
            let (Some(pipe_name), Some(sddl)) = (
                build_pipe_name_for_sid(&user_sid),
                build_pipe_sddl_for_sid(&user_sid),
            ) else {
                return false;
            };

            let wide_name: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
            let wide_sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
            let mut sd = PSECURITY_DESCRIPTOR::default();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(wide_sddl.as_ptr()),
                    SDDL_REVISION_1,
                    &mut sd,
                    None,
                )
            }
            .is_err()
                || sd.0.is_null()
            {
                t3k_warn!("QuickLookCompatPipeServer: 构造 Medium-IL SDDL 失败");
                return false;
            }

            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: BOOL(0),
            };
            let open_mode =
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE;
            let pipe_mode =
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
            let h_pipe = unsafe {
                CreateNamedPipeW(
                    wide_name.as_ptr(),
                    open_mode,
                    pipe_mode,
                    PIPE_MAX_INSTANCES,
                    PIPE_OUT_BUFFER_SIZE,
                    PIPE_IN_BUFFER_SIZE,
                    0,
                    &sa,
                )
            };
            let create_err = unsafe { GetLastError() };
            unsafe {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }

            if h_pipe.is_null() || h_pipe as isize == INVALID_HANDLE_VAL {
                if create_err == ERROR_ACCESS_DENIED_CODE || create_err == ERROR_PIPE_BUSY_CODE {
                    t3k_info!(
                        "QuickLookCompatPipeServer: 命名管道已被原版 QuickLook 或他实例占用，礼貌退让"
                    );
                } else {
                    t3k_warn!(
                        "QuickLookCompatPipeServer: CreateNamedPipeW 失败, err={create_err}"
                    );
                }
                return false;
            }

            let stop_ev = unsafe { CreateEventW(null_mut(), 1, 0, std::ptr::null()) };
            if stop_ev.is_null() {
                unsafe {
                    let _ = CloseHandle(HANDLE(h_pipe));
                }
                return false;
            }

            let running_bg = Arc::clone(&self.running);
            let handler_bg = self.handler.lock().ok().and_then(|g| g.clone());
            let pipe_raw = h_pipe as usize;
            let stop_raw = stop_ev as usize;
            self.running.store(true, Ordering::Release);

            match thread::Builder::new()
                .name("t3k-quicklook-compat-pipe".to_string())
                .spawn(move || {
                    run_compat_pipe_server_loop(pipe_raw, stop_raw, running_bg, handler_bg);
                }) {
                Ok(handle) => {
                    lc.worker = Some(handle);
                    lc.stop_event = stop_raw;
                    lc.pipe_name = pipe_name.clone();
                    t3k_info!("QuickLookCompatPipeServer 启动成功: pipe={pipe_name}");
                    true
                }
                Err(err) => {
                    self.running.store(false, Ordering::Release);
                    unsafe {
                        let _ = CloseHandle(HANDLE(stop_ev));
                        let _ = CloseHandle(HANDLE(h_pipe));
                    }
                    t3k_warn!("QuickLookCompatPipeServer 启动监听线程失败: {err}");
                    false
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = only_when_coodesker_detected;
            false
        }
    }

    pub fn stop(&self) {
        #[cfg(windows)]
        {
            use win32_pipe_ffi::SetEvent;
            let (worker_opt, stop_ev) = {
                let mut lc = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
                self.running.store(false, Ordering::Release);
                if lc.stop_event != 0 {
                    unsafe {
                        let _ = SetEvent(lc.stop_event as *mut c_void);
                    }
                }
                let w = lc.worker.take();
                let ev = std::mem::take(&mut lc.stop_event);
                lc.pipe_name.clear();
                (w, ev)
            };
            if let Some(h) = worker_opt
                && h.thread().id() != thread::current().id()
            {
                let _ = h.join();
            }
            if stop_ev != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(stop_ev as *mut c_void));
                }
            }
        }
    }
}

impl Drop for QuickLookCompatPipeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
fn run_compat_pipe_server_loop(
    pipe_raw: usize,
    stop_raw: usize,
    running: Arc<AtomicBool>,
    handler: Option<PipeMessageHandler>,
) {
    use win32_pipe_ffi::*;

    let h_pipe = pipe_raw as *mut c_void;
    let stop_event = stop_raw as *mut c_void;
    let io_event = unsafe { CreateEventW(null_mut(), 1, 0, std::ptr::null()) };
    if io_event.is_null() {
        unsafe {
            let _ = CloseHandle(HANDLE(h_pipe));
        }
        running.store(false, Ordering::Release);
        return;
    }

    let wait_io_or_stop = |ov: &mut OverlappedRaw, timeout_ms: u32| -> Option<u32> {
        let handles = [stop_event, io_event];
        let res = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) };
        if res == WAIT_OBJECT_0_CODE {
            let mut ignored = 0u32;
            unsafe {
                let _ = CancelIoEx(h_pipe, ov);
                let _ = GetOverlappedResult(h_pipe, ov, &mut ignored, 1);
            }
            return None;
        }
        if res != WAIT_OBJECT_0_CODE + 1 {
            let mut ignored = 0u32;
            unsafe {
                let _ = CancelIoEx(h_pipe, ov);
                let _ = GetOverlappedResult(h_pipe, ov, &mut ignored, 1);
            }
            return None;
        }
        let mut transferred = 0u32;
        if unsafe { GetOverlappedResult(h_pipe, ov, &mut transferred, 0) } != 0 {
            Some(transferred)
        } else {
            None
        }
    };

    let mut message_buf = Vec::<u8>::with_capacity(512);
    let mut chunk_buf = [0u8; 2048];

    while running.load(Ordering::Acquire) {
        unsafe {
            let _ = ResetEvent(io_event);
        }
        let mut connect_ov = OverlappedRaw::with_event(io_event);
        let mut connected = unsafe { ConnectNamedPipe(h_pipe, &mut connect_ov) } != 0;
        if !connected {
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_CONNECTED_CODE {
                connected = true;
            } else if err == ERROR_IO_PENDING_CODE {
                connected = wait_io_or_stop(&mut connect_ov, INFINITE_MS).is_some();
            } else {
                if !running.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(30));
                continue;
            }
        }
        if !connected || !running.load(Ordering::Acquire) {
            break;
        }

        message_buf.clear();
        while running.load(Ordering::Acquire) && message_buf.len() < MAX_PIPE_MESSAGE_BYTES {
            unsafe {
                let _ = ResetEvent(io_event);
            }
            let mut read_ov = OverlappedRaw::with_event(io_event);
            let max_read = chunk_buf
                .len()
                .min(MAX_PIPE_MESSAGE_BYTES - message_buf.len()) as u32;
            let mut bytes_read = 0u32;
            let ok = unsafe {
                ReadFile(
                    h_pipe,
                    chunk_buf.as_mut_ptr(),
                    max_read,
                    &mut bytes_read,
                    &mut read_ov,
                )
            } != 0;
            if !ok {
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING_CODE {
                    match wait_io_or_stop(&mut read_ov, CLIENT_READ_TIMEOUT_MS) {
                        Some(n) => bytes_read = n,
                        None => break,
                    }
                } else {
                    break;
                }
            }
            if bytes_read == 0 {
                break;
            }
            message_buf.extend_from_slice(&chunk_buf[..bytes_read as usize]);
            if message_buf.contains(&b'\n') {
                break;
            }
        }

        if !message_buf.is_empty() && running.load(Ordering::Acquire) {
            let text = String::from_utf8_lossy(&message_buf);
            if let Some(ref cb) = handler {
                for line in text.split('\n') {
                    if let Some(parsed) = parse_message_utf8(line) {
                        cb(parsed);
                    }
                }
            }
        }

        unsafe {
            let _ = DisconnectNamedPipe(h_pipe);
        }
    }

    unsafe {
        let _ = CloseHandle(HANDLE(io_event));
        let _ = CloseHandle(HANDLE(h_pipe));
    }
    running.store(false, Ordering::Release);
    t3k_info!("QuickLookCompatPipeServer: 兼容管道监听线程已安全停止");
}

fn find_gpui_window_by_title_contains(gpui_pid: u32, needle: &str) -> Option<HWND> {
    if gpui_pid == 0 {
        return None;
    }
    struct SearchCtx {
        pid: u32,
        needle_lower: String,
        found: Option<HWND>,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lp.0 as *mut SearchCtx) };
        if ctx.found.is_some() {
            return BOOL(0);
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != ctx.pid || !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return BOOL(1);
        }
        let mut buf = [0u16; 160];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
            if title.contains(&ctx.needle_lower) {
                ctx.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut ctx = SearchCtx {
        pid: gpui_pid,
        needle_lower: needle.to_ascii_lowercase(),
        found: None,
    };
    let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut SearchCtx) as isize)) };
    ctx.found
}

/// QuickLook 主链路运行期桥接器（兼容管道 + `KeyboardSlotKind::QuickLook` 槽 5 + 方向键跟随刷新）。
pub struct QuickLookRuntimeBridge {
    enabled: AtomicBool,
    visible_hint: AtomicBool,
    current_path: Mutex<String>,
    arrow_refresh_gen: AtomicU64,
    pipe_server: QuickLookCompatPipeServer,
    selection_provider: Arc<QuickLookSelectionProvider>,
    coordinator: Arc<P1RuntimeCoordinator>,
    config: Arc<ConfigStore>,
    bridge: Arc<MessageBridge>,
}

impl QuickLookRuntimeBridge {
    pub fn install(
        coordinator: Arc<P1RuntimeCoordinator>,
        config: Arc<ConfigStore>,
        bridge: Arc<MessageBridge>,
    ) -> Arc<Self> {
        let inst = Arc::new(Self {
            enabled: AtomicBool::new(false),
            visible_hint: AtomicBool::new(false),
            current_path: Mutex::new(String::new()),
            arrow_refresh_gen: AtomicU64::new(0),
            pipe_server: QuickLookCompatPipeServer::new(),
            selection_provider: Arc::new(QuickLookSelectionProvider::new()),
            coordinator: Arc::clone(&coordinator),
            config: Arc::clone(&config),
            bridge,
        });

        let pipe_handler_inst = Arc::clone(&inst);
        inst.pipe_server.set_message_handler(Arc::new(move |msg| {
            pipe_handler_inst.handle_compat_pipe_message(msg);
        }));
        inst.sync_from_config();

        let cfg_watch = Arc::clone(&inst);
        let _ = config.on_change(move |key| {
            if key.is_empty()
                || key == WILDCARD_NOTIFICATION_KEY
                || key == "/quicklook"
                || key.starts_with("/quicklook/")
                || key == "/quickLook"
                || key.starts_with("/quickLook/")
                || key == "/plugins/quicklook/enabled"
                || key == "/plugins/quick_look/enabled"
            {
                cfg_watch.sync_from_config();
            }
        });

        let hook_inst = Arc::clone(&inst);
        coordinator.arbitrator().set_keyboard_slot(
            KeyboardSlotKind::QuickLook,
            input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK
                | input_context_bits::CAPTURE_OVERLAY
                | input_context_bits::CAPTURE_FREEZE
                | input_context_bits::SCROLL_OVERLAY
                | input_context_bits::QUICK_SWITCH_ACTIVE,
            Some(Arc::new(move |ev| {
                hook_inst.handle_low_level_key(ev.vk_code, ev.is_key_up, ev.is_injected, ev.extra_info)
            })),
        );

        t3k_info!(
            "QuickLookRuntimeBridge 已挂载 KeyboardSlotKind::QuickLook (enabled={}, compat_pipe={})",
            inst.enabled.load(Ordering::Acquire),
            inst.pipe_server.is_running()
        );
        inst
    }

    pub fn sync_from_config(&self) {
        let ql_enabled = self
            .config
            .get_value("/plugins/quick_look/enabled")
            .and_then(|v| v.as_bool())
            .or_else(|| {
                self.config
                    .get_value("/plugins/quicklook/enabled")
                    .and_then(|v| v.as_bool())
            })
            .or_else(|| {
                self.config
                    .get_value("/quicklook/enabled")
                    .and_then(|v| v.as_bool())
            })
            .or_else(|| {
                self.config
                    .get_value("/quickLook/enabled")
                    .and_then(|v| v.as_bool())
            })
            .unwrap_or(true);
        let prev = self.enabled.swap(ql_enabled, Ordering::AcqRel);

        let mut adapters = QuickLookAdapterSettings::default();
        if let Some(obj) = self
            .config
            .get_value("/quicklook/adapters")
            .or_else(|| self.config.get_value("/quickLook/adapters"))
            .and_then(|v| v.as_object().cloned())
        {
            if let Some(v) = obj.get("totalCommander").and_then(|v| v.as_bool()) {
                adapters.total_commander = v;
            }
            if let Some(v) = obj.get("coodesker").and_then(|v| v.as_bool()) {
                adapters.coodesker = v;
            }
            if let Some(v) = obj.get("oneCommander").and_then(|v| v.as_bool()) {
                adapters.one_commander = v;
            }
            if let Some(v) = obj.get("arke").and_then(|v| v.as_bool()) {
                adapters.arke = v;
            }
            if let Some(v) = obj.get("directoryOpus").and_then(|v| v.as_bool()) {
                adapters.directory_opus = v;
            }
            if let Some(v) = obj.get("desktop360").and_then(|v| v.as_bool()) {
                adapters.desktop360 = v;
            }
            if let Some(v) = obj.get("fileDialog").and_then(|v| v.as_bool()) {
                adapters.file_dialog = v;
            }
            if let Some(v) = obj.get("xyplorer").and_then(|v| v.as_bool()) {
                adapters.xyplorer = v;
            }
        }
        self.selection_provider.set_settings(adapters);

        if ql_enabled {
            if !self.pipe_server.is_running() {
                let _ = self.pipe_server.start(false);
            }
        } else if prev || self.pipe_server.is_running() {
            self.pipe_server.stop();
            self.hide_quicklook_async();
        }
    }

    pub fn shutdown(&self) {
        self.enabled.store(false, Ordering::Release);
        self.coordinator
            .arbitrator()
            .set_keyboard_slot(KeyboardSlotKind::QuickLook, 0, None);
        self.pipe_server.stop();
    }

    fn is_quicklook_window_visible_live(&self) -> (bool, Option<HWND>) {
        if let Some(gpui_pid) = self
            .coordinator
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
            && let Some(h) = find_gpui_window_by_title_contains(gpui_pid, "quicklook")
        {
            self.visible_hint.store(true, Ordering::Release);
            return (true, Some(h));
        }
        let hint = self.visible_hint.load(Ordering::Acquire);
        (hint, None)
    }

    fn is_gpui_search_foreground(&self) -> bool {
        let Some(gpui_pid) = self
            .coordinator
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
        else {
            return false;
        };
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() {
            return false;
        }
        let mut fg_pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut fg_pid)) };
        if fg_pid != gpui_pid {
            return false;
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetWindowTextW(fg, &mut buf) };
        if len <= 0 {
            return false;
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
        title.contains("search") || title.contains("搜索")
    }

    fn show_or_preview_quicklook(&self, path: String, preview_only: bool) {
        if path.trim().is_empty() {
            return;
        }
        if let Ok(mut cur) = self.current_path.lock() {
            *cur = path.clone();
        }
        self.visible_hint.store(true, Ordering::Release);
        let now_ms = unsafe { GetTickCount64() };
        if self
            .coordinator
            .registry()
            .ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(&self.bridge)),
                None,
                preview_only,
                now_ms,
            )
            .is_ok()
        {
            if !preview_only {
                let _ = self
                    .coordinator
                    .registry()
                    .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
            }
            let cmd = if preview_only { "preview" } else { "show" };
            let _ = self.coordinator.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("quicklook", cmd, json!({ "path": path })),
                OutboundPriority::ControlHigh,
            );
        }
    }

    fn hide_quicklook_async(&self) {
        self.visible_hint.store(false, Ordering::Release);
        if let Ok(mut cur) = self.current_path.lock() {
            cur.clear();
        }
        if self
            .coordinator
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
            .is_some()
        {
            let reg = Arc::clone(self.coordinator.registry());
            let _ = thread::Builder::new()
                .name("t3k-ql-hide".to_string())
                .spawn(move || {
                    let _ = reg.send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &HostEnvelope::cmd("quicklook", "hide", json!({})),
                        OutboundPriority::ControlHigh,
                    );
                });
        }
    }

    fn handle_compat_pipe_message(&self, msg: QuickLookPipeMessage) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        match msg.command {
            QuickLookPipeCommand::Toggle => {
                let (visible, _) = self.is_quicklook_window_visible_live();
                if visible {
                    let cur = self
                        .current_path
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    if msg.path.is_empty()
                        || (!cur.is_empty() && cur.eq_ignore_ascii_case(&msg.path))
                    {
                        self.hide_quicklook_async();
                        return;
                    }
                }
                if !msg.path.is_empty() {
                    self.show_or_preview_quicklook(msg.path, false);
                }
            }
            QuickLookPipeCommand::Switch => {
                let (visible, _) = self.is_quicklook_window_visible_live();
                if visible && !msg.path.is_empty() {
                    self.show_or_preview_quicklook(msg.path, true);
                }
            }
            QuickLookPipeCommand::Invoke => {
                if !msg.path.is_empty() {
                    self.show_or_preview_quicklook(msg.path, false);
                }
            }
            QuickLookPipeCommand::RunAndClose => {
                if !msg.path.is_empty() {
                    let _ = self.bridge.dispatch_sync(t3k_extension_sdk::RpcRequest {
                        method: "quicklook.open".to_string(),
                        trace_id: "ql-pipe-run".to_string(),
                        payload: json!({ "path": msg.path }),
                    });
                }
                self.hide_quicklook_async();
            }
            QuickLookPipeCommand::Close
            | QuickLookPipeCommand::Forget
            | QuickLookPipeCommand::Quit => {
                self.hide_quicklook_async();
            }
            QuickLookPipeCommand::Unknown => {}
        }
    }

    fn handle_low_level_key(
        self: &Arc<Self>,
        vk: u32,
        is_key_up: bool,
        is_injected: bool,
        extra_info: usize,
    ) -> bool {
        if is_key_up
            || is_injected
            || extra_info == TAG_INTERNAL_KB
            || extra_info == TAG_REMAPPER_OUTPUT
        {
            return false;
        }
        if !self.enabled.load(Ordering::Acquire) {
            return false;
        }

        let has_mods = unsafe {
            let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;
            let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            let win = ((GetAsyncKeyState(VK_LWIN as i32) as u16
                | GetAsyncKeyState(VK_RWIN as i32) as u16)
                & 0x8000)
                != 0;
            ctrl || alt || shift || win
        };

        // 1. 裸按 VK_SPACE：触发/关闭 QuickLook 预览
        if vk == VK_SPACE && !has_mods {
            let (ql_visible, ql_hwnd_opt) = self.is_quicklook_window_visible_live();
            if ql_visible {
                if self.is_gpui_search_foreground() {
                    return false;
                }
                let fg = unsafe { GetForegroundWindow() };
                if let Some(ql_h) = ql_hwnd_opt
                    && !fg.0.is_null()
                    && (fg == ql_h || unsafe { IsChild(ql_h, fg).as_bool() })
                {
                    return false;
                }
                self.hide_quicklook_async();
                return true;
            }

            let fg = unsafe { GetForegroundWindow() };
            if self.pipe_server.is_running() && is_coodesker_desktop_takeover(fg) {
                return false;
            }

            if self.selection_provider.can_handle_foreground_fast() {
                let this = Arc::clone(self);
                let _ = thread::Builder::new()
                    .name("t3k-ql-space-resolve".to_string())
                    .spawn(move || {
                        let res = this.selection_provider.resolve_selected_file_for_foreground();
                        match res.status {
                            QuickLookResolveStatus::MatchedFile
                                if !res.file_path.trim().is_empty() =>
                            {
                                this.show_or_preview_quicklook(res.file_path, false);
                            }
                            QuickLookResolveStatus::TextInputFocused => {
                                // 归还带内部魔术标签的原生空格脉冲，100% 绝不重入钩子
                                t3k_app::input_exec::send_vk_tap(VK_SPACE, TAG_INTERNAL_KB);
                            }
                            _ => {}
                        }
                    });
                return true;
            }
            return false;
        }

        // 2. 裸按 VK_ESCAPE：关闭非前台 QuickLook 窗口（QuickLook 获焦时交由窗口内分级退出）
        if vk == VK_ESCAPE && !has_mods {
            let (ql_visible, ql_hwnd_opt) = self.is_quicklook_window_visible_live();
            if ql_visible {
                let fg = unsafe { GetForegroundWindow() };
                if let Some(ql_h) = ql_hwnd_opt
                    && !fg.0.is_null()
                    && (fg == ql_h || unsafe { IsChild(ql_h, fg).as_bool() })
                {
                    return false;
                }
                self.hide_quicklook_async();
                return true;
            }
            return false;
        }

        // 3. 方向键/翻页键：QuickLook 可见且焦点在外部文件管理器时，80ms 防抖跟随刷新选中文件（不吞键）
        if matches!(
            vk,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
        ) && !has_mods
            && self.visible_hint.load(Ordering::Acquire)
        {
            let (ql_visible, ql_hwnd_opt) = self.is_quicklook_window_visible_live();
            if ql_visible {
                let fg = unsafe { GetForegroundWindow() };
                let focused_self = ql_hwnd_opt.is_some_and(|ql_h| {
                    !fg.0.is_null() && (fg == ql_h || unsafe { IsChild(ql_h, fg).as_bool() })
                });
                if !focused_self {
                    let refresh_gen = self.arrow_refresh_gen.fetch_add(1, Ordering::AcqRel) + 1;
                    let this = Arc::clone(self);
                    let _ = thread::Builder::new()
                        .name("t3k-ql-follow".to_string())
                        .spawn(move || {
                            thread::sleep(Duration::from_millis(QUICKLOOK_ARROW_REFRESH_DELAY_MS));
                            if this.arrow_refresh_gen.load(Ordering::Acquire) != refresh_gen
                                || !this.enabled.load(Ordering::Acquire)
                                || !this.visible_hint.load(Ordering::Acquire)
                            {
                                return;
                            }
                            let res = this.selection_provider.resolve_selected_file_for_foreground();
                            if res.status == QuickLookResolveStatus::MatchedFile
                                && !res.file_path.trim().is_empty()
                            {
                                let same = this
                                    .current_path
                                    .lock()
                                    .map(|cur| cur.eq_ignore_ascii_case(&res.file_path))
                                    .unwrap_or(false);
                                if !same {
                                    this.show_or_preview_quicklook(res.file_path, true);
                                }
                            }
                        });
                }
            }
        }

        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_standard_pipe_name_and_medium_il_sddl() {
        assert_eq!(
            build_pipe_name_for_sid("S-1-5-21-1001").as_deref(),
            Some(r"\\.\pipe\QuickLook.App.Pipe.S-1-5-21-1001")
        );
        assert_eq!(
            build_pipe_sddl_for_sid("S-1-5-21-1001").as_deref(),
            Some("D:P(A;;GRGW;;;S-1-5-21-1001)S:(ML;;NW;;;ME)")
        );
        assert!(build_pipe_sddl_for_sid("S-1-5-21)(A;;GA;;;WD").is_none());
        assert!(build_pipe_name_for_sid("").is_none());
    }

    #[test]
    fn parses_all_seven_quicklook_pipe_commands_and_normalizes_paths() {
        let m1 = parse_message_utf8(
            "\u{FEFF}QuickLook.App.PipeMessages.Toggle|\"C:/Users/demo/pic.png\"|/top\r\n",
        )
        .expect("parse Toggle");
        assert_eq!(m1.command, QuickLookPipeCommand::Toggle);
        assert_eq!(m1.path, r"C:\Users\demo\pic.png");

        let m2 = parse_message_utf8(r"QuickLook.App.PipeMessages.Switch|\\?\D:\Docs\a.pdf|")
            .expect("parse Switch");
        assert_eq!(m2.command, QuickLookPipeCommand::Switch);
        assert_eq!(m2.path, r"D:\Docs\a.pdf");

        let m3 = parse_message_utf8(r"QuickLook.App.PipeMessages.Invoke|\\server\share\x.txt")
            .expect("parse Invoke");
        assert_eq!(m3.command, QuickLookPipeCommand::Invoke);
        assert_eq!(m3.path, r"\\server\share\x.txt");

        assert_eq!(
            parse_message_utf8("Close").unwrap().command,
            QuickLookPipeCommand::Close
        );
        assert_eq!(
            parse_message_utf8("Forget").unwrap().command,
            QuickLookPipeCommand::Forget
        );
        assert_eq!(
            parse_message_utf8("RunAndClose|C:\\a.txt").unwrap().command,
            QuickLookPipeCommand::RunAndClose
        );
        assert_eq!(
            parse_message_utf8("Quit").unwrap().command,
            QuickLookPipeCommand::Quit
        );
        assert!(parse_message_utf8("InvalidCmd|C:\\a.txt").is_none());
        // 相对路径必须被规范化器安全拒绝为空串
        let rel = parse_message_utf8("Toggle|relative\\foo.txt").unwrap();
        assert!(rel.path.is_empty());
    }

    #[test]
    fn quicklook_sync_defaults_true_and_reacts_to_quick_look_and_legacy_keys() {
        let mut ns = t3k_isolation::RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kQlPipeTest_{}", std::process::id());
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        let _ = std::fs::remove_dir_all(&data_dir);
        let root = t3k_app::HostCompositionRoot::bootstrap(t3k_app::HostBootConfig::for_probe(
            ns,
            data_dir.clone(),
        ))
        .expect("bootstrap probe root");
        let cfg = root.config();
        let ql = QuickLookRuntimeBridge::install(
            root.coordinator(),
            Arc::clone(&cfg),
            Arc::new(MessageBridge::new()),
        );
        assert!(ql.enabled.load(Ordering::Acquire));

        let _ = cfg.set_value("/plugins/quick_look/enabled", json!(false));
        assert!(!ql.enabled.load(Ordering::Acquire));

        let _ = cfg.set_value("/plugins/quick_look/enabled", json!(true));
        assert!(ql.enabled.load(Ordering::Acquire));

        let _ = cfg.set_value("/quickLook/adapters/totalCommander", json!(false));
        assert!(!ql.selection_provider.settings().total_commander);
        ql.shutdown();
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}

//! Lua 5.4 本地可信脚本执行宿主桥接 (`P0-29` / `P1`: `t3k-lua` -> `lua.execute`)。
//!
//! 严格兼顾 `lua-runtime` 默认特性与 `--no-default-features --features prod-namespace`
//! 无 C 依赖交叉编译路径 (ARM64)。

#[cfg(feature = "lua-runtime")]
use std::ffi::c_void;
#[cfg(feature = "lua-runtime")]
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
#[cfg(feature = "lua-runtime")]
use std::sync::{Mutex, Weak};
#[cfg(feature = "lua-runtime")]
use std::time::{Duration, Instant};

use serde_json::Value;
#[cfg(feature = "lua-runtime")]
use serde_json::json;
use t3k_extension_sdk::RpcError;
#[cfg(feature = "lua-runtime")]
use t3k_hooks::constants::TAG_REMAPPER_OUTPUT;
#[cfg(feature = "lua-runtime")]
use t3k_ipc::{HostEnvelope, OutboundPriority};
#[cfg(feature = "lua-runtime")]
use t3k_logging::{t3k_error, t3k_info, t3k_warn};
#[cfg(feature = "lua-runtime")]
use t3k_lua::{LuaHostBridge, LuaPermission, WindowToggleOutcome, parse_lua_permissions};

#[cfg(feature = "lua-runtime")]
use super::super::input_exec;
#[cfg(feature = "lua-runtime")]
use super::super::managed_registry::ResidentRole;
use super::super::runtime_wiring::{LuaExecuteHandler, P1RuntimeCoordinator};

#[cfg(feature = "lua-runtime")]
const DEFAULT_LUA_TIMEOUT_MS: u64 = 5_000;
#[cfg(feature = "lua-runtime")]
const MAX_LUA_TIMEOUT_MS: u64 = 30_000;
#[cfg(feature = "lua-runtime")]
const MAX_CAPTURED_LOGS: usize = 256;

/// 接入 `P1RuntimeCoordinator` 的真实 `LuaHostBridge` 实现。
#[cfg(feature = "lua-runtime")]
pub(crate) struct AppLuaHostBridge {
    coord: Weak<P1RuntimeCoordinator>,
    logs: Mutex<Vec<String>>,
}

#[cfg(feature = "lua-runtime")]
impl AppLuaHostBridge {
    pub(crate) fn new(coord: &Arc<P1RuntimeCoordinator>) -> Self {
        Self {
            coord: Arc::downgrade(coord),
            logs: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn take_logs(&self) -> Vec<String> {
        let mut g = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *g)
    }

    fn push_log(&self, level: &str, msg: &str) {
        let mut g = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        if g.len() < MAX_CAPTURED_LOGS {
            g.push(format!("[{level}] {msg}"));
        }
    }
}

#[cfg(all(feature = "lua-runtime", windows))]
fn resolve_target_hwnd(opt: Option<i64>) -> isize {
    if let Some(h) = opt
        && h != 0
    {
        return h as isize;
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize }
}

#[cfg(feature = "lua-runtime")]
impl LuaHostBridge for AppLuaHostBridge {
    fn log_info(&self, message: &str) {
        t3k_info!("[Lua] {message}");
        self.push_log("INFO", message);
    }

    fn log_warn(&self, message: &str) {
        t3k_warn!("[Lua] {message}");
        self.push_log("WARN", message);
    }

    fn log_error(&self, message: &str) {
        t3k_error!("[Lua] {message}");
        self.push_log("ERROR", message);
    }

    fn keyboard_send_keys(&self, combo: &str) {
        if let Some((mods, vk)) = t3k_remapper::parse_combo_string(combo) {
            input_exec::send_combo(mods, 0, vk, TAG_REMAPPER_OUTPUT);
        } else {
            let vk = t3k_remapper::parse_key_name_to_vk(combo);
            if vk != 0 {
                input_exec::send_vk_tap(vk, TAG_REMAPPER_OUTPUT);
            }
        }
    }

    fn keyboard_key_down(&self, vk: u32) {
        if vk != 0 {
            input_exec::send_vk_event(vk, false, false, TAG_REMAPPER_OUTPUT);
        }
    }

    fn keyboard_key_up(&self, vk: u32) {
        if vk != 0 {
            input_exec::send_vk_event(vk, true, false, TAG_REMAPPER_OUTPUT);
        }
    }

    fn keyboard_type_text(&self, text: &str) -> bool {
        if text.is_empty() {
            return true;
        }
        input_exec::send_unicode_text(text, TAG_REMAPPER_OUTPUT, false);
        true
    }

    fn mouse_move_to(&self, x: i32, y: i32) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y);
        }
        #[cfg(not(windows))]
        let _ = (x, y);
    }

    fn mouse_click(&self, button: i32) {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
                MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
                MOUSEEVENTF_RIGHTUP, MOUSEINPUT, SendInput,
            };
            let (down, up) = match button {
                1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                2 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            };
            let inputs = [
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: down,
                            dwExtraInfo: TAG_REMAPPER_OUTPUT,
                            ..Default::default()
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: up,
                            dwExtraInfo: TAG_REMAPPER_OUTPUT,
                            ..Default::default()
                        },
                    },
                },
            ];
            unsafe {
                let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }
        }
        #[cfg(not(windows))]
        let _ = button;
    }

    fn mouse_scroll(&self, amount: i32) {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
            };
            let input = [INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        mouseData: (amount * 120) as u32,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        dwExtraInfo: TAG_REMAPPER_OUTPUT,
                        ..Default::default()
                    },
                },
            }];
            unsafe {
                let _ = SendInput(&input, std::mem::size_of::<INPUT>() as i32);
            }
        }
        #[cfg(not(windows))]
        let _ = amount;
    }

    fn clipboard_get_text(&self) -> String {
        #[cfg(windows)]
        {
            use t3k_clipboard::ScopedClipboardSession;
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetClipboardData(uFormat: u32) -> *mut c_void;
            }
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
                fn GlobalUnlock(hMem: *mut c_void) -> i32;
                fn GlobalSize(hMem: *mut c_void) -> usize;
            }
            let owner = self
                .coord
                .upgrade()
                .map(|c| c.bound_hwnd_raw() as usize)
                .unwrap_or(0);
            let mut s = ScopedClipboardSession::new_win32();
            if !s.open(owner, 2, 5, None) {
                return String::new();
            }
            let h = unsafe { GetClipboardData(13) };
            if h.is_null() {
                return String::new();
            }
            let ptr = unsafe { GlobalLock(h) } as *const u16;
            let sz = unsafe { GlobalSize(h) };
            let mut out = String::new();
            if !ptr.is_null() && sz >= 2 {
                let slice = unsafe { std::slice::from_raw_parts(ptr, (sz / 2).min(65536)) };
                let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                out = String::from_utf16_lossy(&slice[..end]);
            }
            if !ptr.is_null() {
                unsafe {
                    let _ = GlobalUnlock(h);
                }
            }
            out
        }
        #[cfg(not(windows))]
        {
            String::new()
        }
    }

    fn clipboard_set_text(&self, text: &str) -> bool {
        #[cfg(windows)]
        if let Some(coord) = self.coord.upgrade() {
            return crate::clipboard_win32::write_text_and_rich_to_os_clipboard(
                coord.clipboard_mgr(),
                text,
                None,
                None,
            );
        }
        #[cfg(not(windows))]
        let _ = text;
        false
    }

    fn clipboard_capture_selected(&self) -> String {
        self.coord
            .upgrade()
            .map(|c| super::capture_selection_text_nondestructive(&c))
            .unwrap_or_default()
    }

    fn window_get_foreground(&self) -> i64 {
        #[cfg(windows)]
        {
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as i64 }
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    fn window_get_title(&self, hwnd: Option<i64>) -> String {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
            let target = resolve_target_hwnd(hwnd);
            if target == 0 {
                return String::new();
            }
            let mut buf = [0u16; 512];
            let n = unsafe { GetWindowTextW(HWND(target as *mut c_void), &mut buf) }.max(0) as usize;
            String::from_utf16_lossy(&buf[..n.min(buf.len())])
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd;
            String::new()
        }
    }

    fn window_get_class(&self, hwnd: Option<i64>) -> String {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
            let target = resolve_target_hwnd(hwnd);
            if target == 0 {
                return String::new();
            }
            let mut buf = [0u16; 256];
            let n = unsafe { GetClassNameW(HWND(target as *mut c_void), &mut buf) }.max(0) as usize;
            String::from_utf16_lossy(&buf[..n.min(buf.len())])
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd;
            String::new()
        }
    }

    fn window_get_process(&self, _hwnd: Option<i64>) -> String {
        input_exec::probe_foreground_window_info().1
    }

    fn window_minimize(&self, hwnd: Option<i64>) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, ShowWindow};
            let target = resolve_target_hwnd(hwnd);
            if target != 0 {
                let _ = ShowWindow(HWND(target as *mut c_void), SW_MINIMIZE);
            }
        }
        #[cfg(not(windows))]
        let _ = hwnd;
    }

    fn window_maximize(&self, hwnd: Option<i64>) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{SW_MAXIMIZE, ShowWindow};
            let target = resolve_target_hwnd(hwnd);
            if target != 0 {
                let _ = ShowWindow(HWND(target as *mut c_void), SW_MAXIMIZE);
            }
        }
        #[cfg(not(windows))]
        let _ = hwnd;
    }

    fn window_restore(&self, hwnd: Option<i64>) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{SW_RESTORE, ShowWindow};
            let target = resolve_target_hwnd(hwnd);
            if target != 0 {
                let _ = ShowWindow(HWND(target as *mut c_void), SW_RESTORE);
            }
        }
        #[cfg(not(windows))]
        let _ = hwnd;
    }

    fn window_close(&self, hwnd: Option<i64>) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            let target = resolve_target_hwnd(hwnd);
            if target != 0 {
                let _ = PostMessageW(Some(HWND(target as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        #[cfg(not(windows))]
        let _ = hwnd;
    }

    fn window_set_topmost(&self, topmost: bool, hwnd: Option<i64>) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{
                HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
            };
            let target = resolve_target_hwnd(hwnd);
            if target != 0 {
                let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                let _ = SetWindowPos(
                    HWND(target as *mut c_void),
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
        #[cfg(not(windows))]
        let _ = (topmost, hwnd);
    }

    fn window_activate_by_exe(&self, exe_name: &str, _cmd_line_contains: Option<&str>) -> bool {
        let spec = t3k_remapper::ProgramLaunchSpec {
            path: exe_name.to_string(),
            run_mode: t3k_remapper::ProgramRunMode::ActivateOrRun,
            ..Default::default()
        };
        input_exec::try_launch_program_spec(&spec).is_ok()
    }

    fn window_toggle_by_exe(
        &self,
        exe_name: &str,
        _cmd_line_contains: Option<&str>,
    ) -> WindowToggleOutcome {
        let spec = t3k_remapper::ProgramLaunchSpec {
            path: exe_name.to_string(),
            run_mode: t3k_remapper::ProgramRunMode::ToggleOrRun,
            ..Default::default()
        };
        if input_exec::try_launch_program_spec(&spec).is_ok() {
            WindowToggleOutcome::Activated
        } else {
            WindowToggleOutcome::NotFound
        }
    }

    fn ui_toast(&self, message: &str) {
        if let Some(coord) = self.coord.upgrade()
            && coord.registry().resident_pid(ResidentRole::OverlayHost).is_some()
        {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("toast", "show", json!({ "message": message })),
                OutboundPriority::Normal,
            );
        }
    }

    fn ui_notify(&self, title: &str, message: &str) {
        if let Some(coord) = self.coord.upgrade()
            && coord.registry().resident_pid(ResidentRole::OverlayHost).is_some()
        {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd(
                    "toast",
                    "show",
                    json!({ "title": title, "message": message }),
                ),
                OutboundPriority::Normal,
            );
        }
    }

    fn shell_open(&self, target: &str) {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return;
        }
        let spec = t3k_remapper::ProgramLaunchSpec {
            path: trimmed.to_string(),
            ..Default::default()
        };
        input_exec::launch_program_spec(&spec);
    }

    fn shell_run(&self, command: &str) -> bool {
        run_shell_command_impl(command, true)
    }

    fn shell_run_async(&self, command: &str) -> bool {
        run_shell_command_impl(command, false)
    }

    fn fs_exists(&self, path: &str) -> bool {
        !path.contains('\0') && std::path::Path::new(path).exists()
    }

    fn fs_read_file(&self, path: &str) -> String {
        if path.contains('\0') {
            return String::new();
        }
        let Ok(meta) = std::fs::metadata(path) else {
            return String::new();
        };
        if meta.len() > 2 * 1024 * 1024 {
            return String::new();
        }
        std::fs::read_to_string(path).unwrap_or_default()
    }

    fn fs_write_file(&self, path: &str, content: &str) -> bool {
        if path.contains('\0') || content.len() > 2 * 1024 * 1024 {
            return false;
        }
        std::fs::write(path, content).is_ok()
    }
}

pub(crate) fn run_shell_command_impl(command: &str, wait: bool) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;
        let mut cmd = Command::new("cmd.exe");
        cmd.creation_flags(CREATE_NO_WINDOW_FLAG);
        cmd.args(["/C", trimmed]);
        if wait {
            cmd.status().map(|s| s.success()).unwrap_or(false)
        } else {
            cmd.spawn().is_ok()
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (trimmed, wait);
        false
    }
}

#[cfg(feature = "lua-runtime")]
fn parse_lua_permissions_from_payload(payload: &Value) -> LuaPermission {
    if let Some(mask) = payload.get("permissionMask").and_then(Value::as_u64) {
        return LuaPermission(mask as u32);
    }
    if let Some(arr) = payload.get("permissions").and_then(Value::as_array) {
        let strs: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
        return LuaPermission::SAFE | parse_lua_permissions(&strs);
    }
    if let Some(s) = payload.get("permissions").and_then(Value::as_str) {
        let parts: Vec<&str> = s.split([',', ';', ' ']).filter(|p| !p.is_empty()).collect();
        let parsed = parse_lua_permissions(&parts);
        if !parsed.is_empty() {
            return parsed;
        }
    }
    LuaPermission::STANDARD
}

/// 生成供 `P1RuntimeCoordinator::set_lua_execute_handler` 使用的执行闭包（`lua.execute`）。
pub(crate) fn create_lua_execute_handler(coord: &Arc<P1RuntimeCoordinator>) -> LuaExecuteHandler {
    let coord_weak = Arc::downgrade(coord);
    #[cfg(feature = "lua-runtime")]
    {
        let bridge = Arc::new(AppLuaHostBridge::new(coord));
        let engine_cell: Arc<Mutex<Option<t3k_lua::LuaSandboxEngine>>> =
            Arc::new(Mutex::new(None));
        Arc::new(move |payload: &Value| {
            let script = payload
                .get("script")
                .or_else(|| payload.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if script.trim().is_empty() {
                return Err(RpcError::new("INVALID_PARAMS", "missing 'script'"));
            }
            let permissions = parse_lua_permissions_from_payload(payload);
            let timeout_ms = payload
                .get("timeoutMs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_LUA_TIMEOUT_MS)
                .clamp(50, MAX_LUA_TIMEOUT_MS);

            let mut guard = engine_cell.lock().unwrap_or_else(|p| p.into_inner());
            if guard.is_none() {
                let engine = t3k_lua::LuaSandboxEngine::new(Arc::clone(&bridge) as Arc<dyn LuaHostBridge>)
                    .map_err(|e| RpcError::new("LUA_INIT_FAILED", e.to_string()))?;
                *guard = Some(engine);
            }
            let engine = guard.as_ref().expect("lua engine initialized");
            let started = Instant::now();
            let cancel = coord_weak
                .upgrade()
                .map(|_| Arc::new(AtomicBool::new(false)));
            let res = engine.execute_script(
                &script,
                permissions,
                Duration::from_millis(timeout_ms),
                cancel,
            );
            let logs = bridge.take_logs();
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match res {
                Ok(()) => Ok(json!({
                    "success": true,
                    "ok": true,
                    "logs": logs,
                    "elapsedMs": elapsed_ms,
                })),
                Err(err) => Ok(json!({
                    "success": false,
                    "ok": false,
                    "error": err.to_string(),
                    "logs": logs,
                    "elapsedMs": elapsed_ms,
                })),
            }
        })
    }
    #[cfg(not(feature = "lua-runtime"))]
    {
        let _ = coord_weak;
        Arc::new(|_payload: &Value| {
            Err(RpcError::new(
                "LUA_RUNTIME_DISABLED",
                "t3k-lua lua-runtime feature is disabled in this build",
            ))
        })
    }
}

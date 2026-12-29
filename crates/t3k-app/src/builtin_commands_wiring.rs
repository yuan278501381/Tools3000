//! 全量 62 项内置命令注册总线 (`BuiltinCommandBus`)、4 段式动作流跨领域步骤/输入采集/输出分发、
//! 与 `TextExpanderManager` 动态模板求值器统一接线模块。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use t3k_actions::{
    ActionPipelineEngine, BuiltinCommand, BuiltinCommandBus, CloseTabFallbackPolicy,
    CommandExecutionContext, DetectedContextSnapshot, FnCommandHandler, WorkflowDefinition,
    should_close_window_for_close_tab_action,
};
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::constants::{
    APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, TAG_INTERNAL_KB,
};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_info;
use t3k_text_expander::{
    DynamicTemplateEvaluator, ScriptExpansionResult, TextExpanderRule,
    extract_cursor_placeholders,
};
use t3k_translate::TranslateService;

use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::runtime_wiring::P1RuntimeCoordinator;

// ── Win32 窗口/桌面/锁屏/媒体/亮度原语 ────────────────────────────────────────

#[cfg(windows)]
mod win_actions {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow,
        GetWindowLongW, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsZoomed, LWA_ALPHA, PostMessageW,
        SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, ShowWindow, SW_HIDE, SW_SHOW,
        WM_SYSCOMMAND, WS_EX_LAYERED, WS_EX_TOPMOST,
    };
    use windows::core::PCWSTR;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LockWorkStation() -> i32;
        fn GetLayeredWindowAttributes(
            hwnd: *mut c_void,
            pcr_key: *mut u32,
            pb_alpha: *mut u8,
            pdw_flags: *mut u32,
        ) -> i32;
        fn EnumWindows(
            cb: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
    }

    pub fn foreground_hwnd() -> HWND {
        unsafe { GetForegroundWindow() }
    }

    pub fn window_class_name(hwnd: HWND) -> String {
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }

    pub fn post_sys_command(hwnd: HWND, sc: u32) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(sc as usize), LPARAM(0)).is_ok() }
    }

    pub fn close_window(hwnd: HWND) -> bool {
        post_sys_command(hwnd, SC_CLOSE)
    }

    pub fn maximize_or_restore(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
        post_sys_command(hwnd, if zoomed { SC_RESTORE } else { SC_MAXIMIZE })
    }

    pub fn minimize_window(hwnd: HWND) -> bool {
        post_sys_command(hwnd, SC_MINIMIZE)
    }

    pub fn restore_window(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let iconic = unsafe { IsIconic(hwnd).as_bool() };
        let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
        if iconic || zoomed {
            post_sys_command(hwnd, SC_RESTORE)
        } else {
            true
        }
    }

    pub fn toggle_topmost(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let is_top = (ex & WS_EX_TOPMOST.0) != 0;
            let insert_after = if is_top { HWND_NOTOPMOST } else { HWND_TOPMOST };
            SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .is_ok()
        }
    }

    pub fn toggle_transparency(hwnd: HWND, alpha_when_translucent: u8) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let is_layered = (ex & WS_EX_LAYERED.0) != 0;
            let mut cur_alpha = 255u8;
            let mut flags = 0u32;
            if is_layered
                && GetLayeredWindowAttributes(hwnd.0, null_mut(), &mut cur_alpha, &mut flags) != 0
                && (flags & LWA_ALPHA.0) != 0
                && cur_alpha < 250
            {
                let _ = SetLayeredWindowAttributes(
                    hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    255,
                    LWA_ALPHA,
                );
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
                return true;
            }
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as i32);
            SetLayeredWindowAttributes(
                hwnd,
                windows::Win32::Foundation::COLORREF(0),
                alpha_when_translucent.clamp(60, 240),
                LWA_ALPHA,
            )
            .is_ok()
        }
    }

    pub fn lock_workstation() -> bool {
        unsafe { LockWorkStation() != 0 }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 切换 Windows 桌面图标显隐（查找 Progman/WorkerW 下的 SHELLDLL_DefView）。
    pub fn toggle_desktop_icons() -> bool {
        unsafe {
            let progman_w = to_wide_null("Progman");
            let defview_w = to_wide_null("SHELLDLL_DefView");
            let listview_w = to_wide_null("SysListView32");
            let mut def_view = HWND(null_mut());
            if let Ok(progman) = FindWindowW(PCWSTR(progman_w.as_ptr()), PCWSTR::null())
                && let Ok(dv) = FindWindowExW(
                    Some(progman),
                    None,
                    PCWSTR(defview_w.as_ptr()),
                    PCWSTR::null(),
                )
                && !dv.0.is_null()
            {
                def_view = dv;
            }
            if def_view.0.is_null() {
                struct SearchCtx {
                    def_view: *mut c_void,
                    defview_w: Vec<u16>,
                }
                unsafe extern "system" fn enum_cb(hwnd: *mut c_void, lparam: isize) -> i32 {
                    let ctx = unsafe { &mut *(lparam as *mut SearchCtx) };
                    if let Ok(dv) = unsafe {
                        FindWindowExW(
                            Some(HWND(hwnd)),
                            None,
                            PCWSTR(ctx.defview_w.as_ptr()),
                            PCWSTR::null(),
                        )
                    } && !dv.0.is_null()
                    {
                        ctx.def_view = dv.0;
                        return 0;
                    }
                    1
                }
                let mut ctx = SearchCtx {
                    def_view: null_mut(),
                    defview_w,
                };
                EnumWindows(enum_cb, (&mut ctx as *mut SearchCtx) as isize);
                def_view = HWND(ctx.def_view);
            }
            if def_view.0.is_null() {
                return false;
            }
            let target = FindWindowExW(
                Some(def_view),
                None,
                PCWSTR(listview_w.as_ptr()),
                PCWSTR::null(),
            )
            .ok()
            .filter(|h| !h.0.is_null())
            .unwrap_or(def_view);

            let visible = windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(target);
            let _ = ShowWindow(target, if visible.as_bool() { SW_HIDE } else { SW_SHOW });
            true
        }
    }

    /// 通过动态加载 `dxva2.dll` (DDC/CI) 调节主外接显示器亮度，失败时静默回退 WMI 笔记本背光。
    pub fn adjust_monitor_brightness(delta_percent: i32) -> bool {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{
            HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint,
        };
        use windows::Win32::System::LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        };
        use windows::core::PCSTR;

        #[repr(C)]
        struct PhysicalMonitor {
            handle: *mut c_void,
            desc: [u16; 128],
        }
        type GetCountFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> i32;
        type GetMonsFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> i32;
        type GetBrightFn =
            unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32, *mut u32) -> i32;
        type SetBrightFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        type DestroyMonsFn = unsafe extern "system" fn(u32, *mut PhysicalMonitor) -> i32;

        let ddcci_ok = unsafe {
            let dll = to_wide_null("dxva2.dll");
            if let Ok(hmod) = LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            {
                let get_cnt = GetProcAddress(hmod, PCSTR(c"GetNumberOfPhysicalMonitorsFromHMONITOR".as_ptr().cast()));
                let get_mons = GetProcAddress(hmod, PCSTR(c"GetPhysicalMonitorsFromHMONITOR".as_ptr().cast()));
                let get_br = GetProcAddress(hmod, PCSTR(c"GetMonitorBrightness".as_ptr().cast()));
                let set_br = GetProcAddress(hmod, PCSTR(c"SetMonitorBrightness".as_ptr().cast()));
                let destroy = GetProcAddress(hmod, PCSTR(c"DestroyPhysicalMonitors".as_ptr().cast()));

                if let (Some(f_cnt), Some(f_mons), Some(f_get), Some(f_set), Some(f_des)) =
                    (get_cnt, get_mons, get_br, set_br, destroy)
                {
                    let f_cnt: GetCountFn = std::mem::transmute(f_cnt);
                    let f_mons: GetMonsFn = std::mem::transmute(f_mons);
                    let f_get: GetBrightFn = std::mem::transmute(f_get);
                    let f_set: SetBrightFn = std::mem::transmute(f_set);
                    let f_des: DestroyMonsFn = std::mem::transmute(f_des);

                    let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
                    let mut cnt = 0u32;
                    if f_cnt(hmon, &mut cnt) != 0 && cnt > 0 && cnt <= 8 {
                        let mut mons: Vec<PhysicalMonitor> = (0..cnt)
                            .map(|_| PhysicalMonitor {
                                handle: null_mut(),
                                desc: [0; 128],
                            })
                            .collect();
                        if f_mons(hmon, cnt, mons.as_mut_ptr()) != 0 {
                            let mut any_ok = false;
                            for m in &mons {
                                let (mut min_v, mut cur_v, mut max_v) = (0u32, 0u32, 0u32);
                                if f_get(m.handle, &mut min_v, &mut cur_v, &mut max_v) != 0
                                    && max_v > min_v
                                {
                                    let span = (max_v - min_v) as i32;
                                    let step = ((span * delta_percent) / 100).clamp(-span, span);
                                    let next = (cur_v as i32 + step).clamp(min_v as i32, max_v as i32) as u32;
                                    if f_set(m.handle, next) != 0 {
                                        any_ok = true;
                                    }
                                }
                            }
                            let _ = f_des(cnt, mons.as_mut_ptr());
                            any_ok
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            }
        };

        if ddcci_ok {
            return true;
        }
        // WMI 笔记本内建屏背光静默兜底（后台异步执行避免卡顿）
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let ps = format!(
                "$b=(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1).CurrentBrightness; if($null -ne $b){{ $n=[Math]::Max(5,[Math]::Min(100,$b+({delta_percent}))); (Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction SilentlyContinue) | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness=[byte]$n}} | Out-Null }}"
            );
            let _ = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        });
        true
    }
}

// ── TextExpander Lua 动态模板求值器 ──────────────────────────────────────────

struct HostTextExpanderLuaEvaluator;

impl DynamicTemplateEvaluator for HostTextExpanderLuaEvaluator {
    fn evaluate_lua(
        &self,
        rule: &TextExpanderRule,
        matched_text: &str,
        captures: &[String],
        clipboard_text: &str,
    ) -> ScriptExpansionResult {
        if rule.lua_script.trim().is_empty() {
            return ScriptExpansionResult {
                success: false,
                output: String::new(),
                move_left_steps: 0,
                error: "empty_lua_script".to_string(),
            };
        }
        let mut vars = HashMap::new();
        vars.insert("trigger".to_string(), matched_text.to_string());
        vars.insert("match".to_string(), matched_text.to_string());
        vars.insert("clipboard".to_string(), clipboard_text.to_string());
        for (idx, cap) in captures.iter().enumerate() {
            vars.insert(format!("cap{idx}"), cap.clone());
        }
        let args_lua = captures
            .iter()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let wrapped = format!(
            "trigger = {trigger:?}\nmatch = trigger\nclipboard = {clip:?}\nargs = {{{args}}}\n{body}",
            trigger = matched_text,
            clip = clipboard_text,
            args = args_lua,
            body = rule.lua_script,
        );
        let timeout_ms = u64::from(rule.external_script.timeout_ms.max(500));
        match run_trusted_lua_inline_with_timeout(&wrapped, matched_text, &vars, timeout_ms) {
            Ok(raw_out) => {
                let parsed = extract_cursor_placeholders(&raw_out);
                ScriptExpansionResult {
                    success: true,
                    output: parsed.text,
                    move_left_steps: parsed.move_left_steps,
                    error: String::new(),
                }
            }
            Err(err) => ScriptExpansionResult {
                success: false,
                output: String::new(),
                move_left_steps: 0,
                error: err,
            },
        }
    }
}

fn run_trusted_lua_inline(
    script: &str,
    input: &str,
    vars: &HashMap<String, String>,
) -> Result<String, String> {
    run_trusted_lua_inline_with_timeout(script, input, vars, 5_000)
}

fn run_trusted_lua_inline_with_timeout(
    script: &str,
    input: &str,
    vars: &HashMap<String, String>,
    timeout_ms: u64,
) -> Result<String, String> {
    let trimmed = script.trim();
    if trimmed.is_empty() {
        return Ok(input.to_string());
    }
    #[cfg(feature = "lua-runtime")]
    {
        use std::sync::Mutex;
        use std::time::Duration;
        use t3k_lua::{DefaultNoopHostBridge, LuaHostBridge, LuaPermission, LuaSandboxEngine};

        struct CaptureOutputBridge {
            captured: Arc<Mutex<Vec<String>>>,
        }

        impl LuaHostBridge for CaptureOutputBridge {
            fn log_info(&self, msg: &str) {
                self.captured
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(msg.to_string());
            }

            fn clipboard_get_text(&self) -> String {
                read_current_clipboard_unicode_text()
                    .unwrap_or_else(|| DefaultNoopHostBridge.clipboard_get_text())
            }
        }

        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let bridge = Arc::new(CaptureOutputBridge {
            captured: Arc::clone(&captured),
        });
        let engine = LuaSandboxEngine::new(bridge)
            .map_err(|e| format!("lua_engine_unavailable: {e}"))?;

        let mut preamble = String::new();
        preamble.push_str(&format!("input = {input:?}\nlocal vars = {{}}\n"));
        for (k, v) in vars {
            if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                preamble.push_str(&format!("vars[{k:?}] = {v:?}\n"));
            }
        }
        let full_code = format!(
            "{preamble}local __fn = function()\n{trimmed}\nend\nlocal __res = __fn()\nif __res ~= nil then t3k.log.info(tostring(__res)) elseif output ~= nil then t3k.log.info(tostring(output)) end\n"
        );
        let perms = LuaPermission(LuaPermission::SAFE.0 | LuaPermission::CLIPBOARD.0);
        engine
            .execute_script(&full_code, perms, Duration::from_millis(timeout_ms.max(200)), None)
            .map_err(|e| e.to_string())?;

        let lines = captured.lock().unwrap_or_else(|p| p.into_inner());
        Ok(lines.last().cloned().unwrap_or_default())
    }
    #[cfg(not(feature = "lua-runtime"))]
    {
        let _ = (vars, timeout_ms);
        Err("lua_runtime_disabled".to_string())
    }
}

// ── 62 项 BuiltinCommand 完整注册器 ──────────────────────────────────────────

fn resolve_target_hwnd_from_ctx(ctx: &CommandExecutionContext) -> windows::Win32::Foundation::HWND {
    if ctx.target_window_hwnd != 0 {
        windows::Win32::Foundation::HWND(ctx.target_window_hwnd as *mut c_void)
    } else {
        win_actions::foreground_hwnd()
    }
}

fn send_overlay_cmd(coord: &P1RuntimeCoordinator, target: &str, method: &str, payload: Value, wake: bool) {
    let env = HostEnvelope::cmd(target, method, payload);
    let reg = coord.registry();
    if !reg.send_resident_envelope(ResidentRole::OverlayHost, &env, OutboundPriority::Normal) && wake {
        let reg_bg = Arc::clone(reg);
        let br_bg = Arc::clone(coord.bridge());
        std::thread::spawn(move || {
            let now = crate::rpc_domains::monotonic_now_ms();
            if reg_bg
                .ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, false, now)
                .is_ok()
            {
                let _ = reg_bg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &env,
                    OutboundPriority::Normal,
                );
            }
        });
    }
}

fn send_gpui_cmd(coord: &P1RuntimeCoordinator, target: &str, method: &str, payload: Value) {
    let env = HostEnvelope::cmd(target, method, payload);
    let reg = coord.registry();
    if !reg.send_resident_envelope(ResidentRole::GpuiHost, &env, OutboundPriority::Normal) {
        let reg_bg = Arc::clone(reg);
        let br_bg = Arc::clone(coord.bridge());
        std::thread::spawn(move || {
            let now = crate::rpc_domains::monotonic_now_ms();
            if reg_bg
                .ensure_resident(ResidentRole::GpuiHost, Some(br_bg), None, false, now)
                .is_ok()
            {
                let _ = reg_bg.send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &env,
                    OutboundPriority::Normal,
                );
            }
        });
    }
}

fn dispatch_window_kit_action(coord: &P1RuntimeCoordinator, action: &str, ctx: &CommandExecutionContext) {
    let code = t3k_ipc::resolve_action_code(action).unwrap_or(0);
    let mut payload = json!({
        "action": action,
        "actionCode": code,
        "param": ctx.param,
    });
    if ctx.target_window_hwnd != 0 {
        payload["hwnd"] = json!(ctx.target_window_hwnd);
    }
    send_overlay_cmd(coord, "windowManager", "execAction", payload, true);
}

/// 向 `BuiltinCommandBus` 注册全量 62 项活跃内置命令与 1 项保留槽位处理器，实现 1:1 `main` 业务闭环。
pub fn register_all_62_builtin_commands(
    bus: &Arc<BuiltinCommandBus>,
    coord_weak: Weak<P1RuntimeCoordinator>,
) {
    macro_rules! reg {
        ($cmd:expr, $body:expr) => {{
            let cw = coord_weak.clone();
            let f: fn(&Arc<P1RuntimeCoordinator>, &CommandExecutionContext) -> bool = $body;
            bus.register_handler(
                $cmd,
                Arc::new(FnCommandHandler(move |ctx: &CommandExecutionContext| {
                    let Some(coord) = cw.upgrade() else {
                        return Err("host_coordinator_dropped".to_string());
                    };
                    if f(&coord, ctx) {
                        Ok(String::new())
                    } else {
                        Err("command_returned_false".to_string())
                    }
                })),
            );
        }};
    }

    // ── 窗口管理 ─────────────────────────────────────────────────────────────
    reg!(BuiltinCommand::CloseWindow, |_c, ctx| {
        win_actions::close_window(resolve_target_hwnd_from_ctx(ctx))
    });
    reg!(BuiltinCommand::CloseTab, |c, ctx| {
        let hwnd = resolve_target_hwnd_from_ctx(ctx);
        let cls = win_actions::window_class_name(hwnd);
        let policy_raw: String = c
            .config_store()
            .get_or("/gesture/closeTabFallbackPolicy", "passthrough".to_string());
        let policy = CloseTabFallbackPolicy::parse(&policy_raw);
        let fg_exe = c.foreground_process_name();
        if should_close_window_for_close_tab_action(&cls, policy, &fg_exe) {
            win_actions::close_window(hwnd)
        } else {
            crate::input_exec::send_combo(APP_MOD_MASK_CTRL, 0, b'W' as u32, TAG_INTERNAL_KB);
            true
        }
    });
    reg!(BuiltinCommand::MaximizeWindow, |_c, ctx| {
        win_actions::maximize_or_restore(resolve_target_hwnd_from_ctx(ctx))
    });
    reg!(BuiltinCommand::MinimizeWindow, |_c, ctx| {
        win_actions::minimize_window(resolve_target_hwnd_from_ctx(ctx))
    });
    reg!(BuiltinCommand::RestoreWindow, |_c, ctx| {
        win_actions::restore_window(resolve_target_hwnd_from_ctx(ctx))
    });
    reg!(BuiltinCommand::ToggleTopmost, |_c, ctx| {
        win_actions::toggle_topmost(resolve_target_hwnd_from_ctx(ctx))
    });
    reg!(BuiltinCommand::ToggleWindowTransparency, |c, ctx| {
        let alpha = c
            .config_store()
            .get_or("/windowManager/transparency/defaultAlpha", 210u64)
            .clamp(60, 240) as u8;
        win_actions::toggle_transparency(resolve_target_hwnd_from_ctx(ctx), alpha)
    });
    reg!(BuiltinCommand::RestoreClosedTab, |_c, _ctx| {
        crate::input_exec::send_combo(
            APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT,
            0,
            b'T' as u32,
            TAG_INTERNAL_KB,
        );
        true
    });

    // ── 桌面与系统 ───────────────────────────────────────────────────────────
    reg!(BuiltinCommand::ShowDesktop, |_c, _ctx| {
        crate::input_exec::send_combo(APP_MOD_MASK_WIN, 0, b'D' as u32, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::SwitchDesktop, |_c, _ctx| {
        crate::input_exec::send_combo(
            APP_MOD_MASK_WIN | APP_MOD_MASK_CTRL,
            0,
            0x27, // VK_RIGHT
            TAG_INTERNAL_KB,
        );
        true
    });
    reg!(BuiltinCommand::PrevVirtualDesktop, |_c, _ctx| {
        crate::input_exec::send_combo(
            APP_MOD_MASK_WIN | APP_MOD_MASK_CTRL,
            0,
            0x25, // VK_LEFT
            TAG_INTERNAL_KB,
        );
        true
    });
    reg!(BuiltinCommand::NextVirtualDesktop, |_c, _ctx| {
        crate::input_exec::send_combo(
            APP_MOD_MASK_WIN | APP_MOD_MASK_CTRL,
            0,
            0x27, // VK_RIGHT
            TAG_INTERNAL_KB,
        );
        true
    });
    reg!(BuiltinCommand::TaskView, |_c, _ctx| {
        crate::input_exec::send_combo(APP_MOD_MASK_WIN, 0, 0x09, TAG_INTERNAL_KB); // Win+Tab
        true
    });
    reg!(BuiltinCommand::ShowStartMenu, |_c, _ctx| {
        crate::input_exec::send_combo(APP_MOD_MASK_CTRL, 0, 0x1B, TAG_INTERNAL_KB); // Ctrl+Esc
        true
    });
    reg!(BuiltinCommand::LockScreen, |_c, _ctx| {
        win_actions::lock_workstation()
    });
    reg!(BuiltinCommand::ToggleDesktopIcons, |_c, _ctx| {
        win_actions::toggle_desktop_icons()
    });

    // ── 按键与 SmartScroll ───────────────────────────────────────────────────
    reg!(BuiltinCommand::DeleteKey, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0x2E, TAG_INTERNAL_KB); // VK_DELETE
        true
    });
    reg!(BuiltinCommand::BackspaceKey, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0x08, TAG_INTERNAL_KB); // VK_BACK
        true
    });
    reg!(BuiltinCommand::ScrollToTop, |_c, _ctx| {
        crate::input_exec::send_combo(APP_MOD_MASK_CTRL, 0, 0x24, TAG_INTERNAL_KB); // Ctrl+Home
        true
    });
    reg!(BuiltinCommand::ScrollToBottom, |_c, _ctx| {
        crate::input_exec::send_combo(APP_MOD_MASK_CTRL, 0, 0x23, TAG_INTERNAL_KB); // Ctrl+End
        true
    });

    // ── 媒体、音量与屏幕亮度（AppVolume* 若已由 audio_bridge 注册 WASAPI 控制器则保留） ──
    reg!(BuiltinCommand::MediaNext, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0xB0, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::MediaPrev, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0xB1, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::MediaPlayPause, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0xB3, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::VolumeUp, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0xAF, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::VolumeDown, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0xAE, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::VolumeMute, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0xAD, TAG_INTERNAL_KB);
        true
    });
    if !bus.has_handler(BuiltinCommand::AppVolumeUp) {
        reg!(BuiltinCommand::AppVolumeUp, |_c, _ctx| {
            crate::input_exec::send_combo(0, 0, 0xAF, TAG_INTERNAL_KB);
            true
        });
    }
    if !bus.has_handler(BuiltinCommand::AppVolumeDown) {
        reg!(BuiltinCommand::AppVolumeDown, |_c, _ctx| {
            crate::input_exec::send_combo(0, 0, 0xAE, TAG_INTERNAL_KB);
            true
        });
    }
    if !bus.has_handler(BuiltinCommand::AppVolumeMute) {
        reg!(BuiltinCommand::AppVolumeMute, |_c, _ctx| {
            crate::input_exec::send_combo(0, 0, 0xAD, TAG_INTERNAL_KB);
            true
        });
    }
    reg!(BuiltinCommand::BrightnessUp, |_c, _ctx| {
        win_actions::adjust_monitor_brightness(10)
    });
    reg!(BuiltinCommand::BrightnessDown, |_c, _ctx| {
        win_actions::adjust_monitor_brightness(-10)
    });

    // ── 搜索与网页搜索 ───────────────────────────────────────────────────────
    reg!(BuiltinCommand::ToggleSearch, |c, _ctx| {
        send_gpui_cmd(c, "search", "toggle", json!({ "source": "builtin_command" }));
        true
    });
    reg!(BuiltinCommand::WebSearch, |c, ctx| {
        let query = if !ctx.param.trim().is_empty() {
            ctx.param.trim().to_string()
        } else {
            crate::runtime_inbound::capture_selection_text_nondestructive(c)
        };
        if query.trim().is_empty() {
            return false;
        }
        let tmpl: String = c.config_store().get_or(
            "/search/webSearchUrlTemplate",
            "https://www.bing.com/search?q={query}".to_string(),
        );
        let encoded = t3k_actions::text_transforms::url_encode_utf8(query.trim());
        let url = if tmpl.contains("{query}") {
            tmpl.replace("{query}", &encoded)
        } else {
            format!("{tmpl}{encoded}")
        };
        crate::rpc_domains::open_whitelisted_url(&url).is_ok()
    });

    // ── 手势控制 ─────────────────────────────────────────────────────────────
    reg!(BuiltinCommand::PauseGestures, |c, _ctx| {
        let cur = c.config_store().get_or("/gesture/enabled", true);
        let _ = c.config_store().set_value("/gesture/enabled", json!(!cur));
        crate::runtime_inbound::sync_gesture_and_hotcorner_from_config(c);
        true
    });
    reg!(BuiltinCommand::DisableGesturesForCurrentApp, |c, _ctx| {
        let exe = c.foreground_process_name();
        if exe.is_empty() {
            return false;
        }
        let mut bl = c
            .config_store()
            .get_value("/gesture/blacklist")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        if !bl
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&exe)))
        {
            bl.push(json!(exe));
            let _ = c.config_store().set_value("/gesture/blacklist", Value::Array(bl));
            crate::runtime_inbound::sync_gesture_and_hotcorner_from_config(c);
        }
        true
    });

    // ── 截图 / 录屏 / 贴图 / OCR / 屏幕画笔（含手势包围盒 spatial 上下文） ──
    reg!(BuiltinCommand::TakeScreenshot, |c, _ctx| {
        send_overlay_cmd(c, "capture", "start", json!({ "source": "builtin" }), true);
        true
    });
    reg!(BuiltinCommand::TakeScreenshotFromGestureBounds, |c, ctx| {
        let payload = if let Some(sp) = ctx.spatial_bounds {
            json!({
                "source": "gesture_bounds",
                "presetRect": {
                    "x": sp.left,
                    "y": sp.top,
                    "width": (sp.right - sp.left).max(0),
                    "height": (sp.bottom - sp.top).max(0),
                },
            })
        } else {
            json!({ "source": "gesture_bounds" })
        };
        send_overlay_cmd(c, "capture", "start", payload, true);
        true
    });
    reg!(BuiltinCommand::StartRecording, |c, _ctx| {
        send_overlay_cmd(c, "capture", "startRecording", json!({ "source": "builtin" }), true);
        true
    });
    reg!(BuiltinCommand::PasteAsPin, |c, _ctx| {
        let _ = c.bridge().dispatch_sync(RpcRequest {
            method: "capture.pinClipboard".to_string(),
            trace_id: "builtin-pin-clipboard".to_string(),
            payload: json!({}),
        });
        true
    });
    reg!(BuiltinCommand::CaptureRegionOcr, |c, _ctx| {
        send_overlay_cmd(
            c,
            "capture",
            "start",
            json!({ "mode": "ocr", "source": "builtin" }),
            true,
        );
        true
    });
    reg!(BuiltinCommand::CaptureRegionOcrSilentCopy, |c, _ctx| {
        send_overlay_cmd(
            c,
            "capture",
            "start",
            json!({ "mode": "ocr", "silentCopy": true, "source": "builtin" }),
            true,
        );
        true
    });
    reg!(BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds, |c, ctx| {
        let payload = if let Some(sp) = ctx.spatial_bounds {
            json!({
                "mode": "ocr",
                "silentCopy": true,
                "source": "gesture_bounds",
                "presetRect": {
                    "x": sp.left,
                    "y": sp.top,
                    "width": (sp.right - sp.left).max(0),
                    "height": (sp.bottom - sp.top).max(0),
                }
            })
        } else {
            json!({ "mode": "ocr", "silentCopy": true, "source": "gesture_bounds" })
        };
        send_overlay_cmd(c, "capture", "start", payload, true);
        true
    });
    reg!(BuiltinCommand::CaptureRegionTranslate, |c, _ctx| {
        send_overlay_cmd(
            c,
            "capture",
            "start",
            json!({ "mode": "translate", "source": "builtin" }),
            true,
        );
        true
    });
    reg!(BuiltinCommand::ToggleScreenAnnotator, |c, _ctx| {
        send_overlay_cmd(c, "screenAnnotator", "toggle", json!({}), true);
        true
    });

    // ── 翻译 / 简繁 / 超级面板 / 动作流 / To Do ─────────────────────────────
    reg!(BuiltinCommand::QuickTranslate, |c, _ctx| {
        crate::runtime_inbound::trigger_selection_translate_action(c, "popup");
        true
    });
    reg!(BuiltinCommand::TranslateInPlaceReplace, |c, _ctx| {
        crate::runtime_inbound::trigger_selection_translate_action(c, "in_place");
        true
    });
    reg!(BuiltinCommand::ConvertChineseScript, |c, _ctx| {
        crate::runtime_inbound::trigger_selection_translate_action(c, "zh_convert");
        true
    });
    reg!(BuiltinCommand::OpenSuperPanel, |c, _ctx| {
        send_gpui_cmd(c, "superPanel", "show", json!({ "source": "builtin" }));
        true
    });
    reg!(BuiltinCommand::ExecuteWorkflow, |c, ctx| {
        let wf_id = ctx.param.trim();
        if wf_id.is_empty() {
            return false;
        }
        let resp = c.bridge().dispatch_sync(RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "builtin-exec-workflow".to_string(),
            payload: json!({ "id": wf_id }),
        });
        resp.ok
    });
    reg!(BuiltinCommand::OpenTodo, |c, _ctx| {
        send_gpui_cmd(c, "todo", "show", json!({ "source": "builtin" }));
        true
    });

    // ── WindowKit 全 12 项内置动作转发 P3 OverlayHost ────────────────────────
    reg!(BuiltinCommand::WindowKitNextZone, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_next_zone", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitPrevZone, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_prev_zone", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitRestoreZone, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_restore_zone", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitMoveNextMonitor, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_move_next_monitor", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitMinimizeToTray, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_minimize_to_tray", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitQuickSwitch, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_quick_switch", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitOpenLayoutEditor, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_open_layout_editor", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitApplyLayout, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_apply_layout", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitLaunchWorkspace, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_launch_workspace", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitStartWorkspaceCapture, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_start_workspace_capture", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitRestoreAllTray, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_restore_all_tray", ctx);
        true
    });
    reg!(BuiltinCommand::WindowKitRescueOffscreen, |c, ctx| {
        dispatch_window_kit_action(c, "window_kit_rescue_offscreen", ctx);
        true
    });
}

/// 为 `ActionPipelineEngine` 注入跨领域步骤（`translate`/`zh_convert`/`ocr`/`lua_inline`/`external_script`/`file_hash`）、
/// 段 2 实时选区/剪贴板输入采集器与段 4 副作用输出分发器，并为 `TextExpanderManager` 注入 Lua 求值器。
pub fn wire_action_pipeline_and_text_expander_extensions(
    pipeline: &Arc<ActionPipelineEngine>,
    coord: &Arc<P1RuntimeCoordinator>,
    translate_svc: &Arc<TranslateService>,
) {
    // 1. TextExpander Lua 动态模板求值器
    coord
        .text_expander_mgr()
        .set_dynamic_evaluator(Arc::new(HostTextExpanderLuaEvaluator));

    // 2. ActionPipeline 跨领域步骤注册
    let tr_svc = Arc::clone(translate_svc);
    let cfg_tr = Arc::clone(coord.config_store());
    pipeline.register_text_step("translate", move |input, wf, _vars| {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty_input".to_string());
        }
        let settings = tr_svc.load_settings();
        let ui_lang = cfg_tr.get_or("/general/language", "zh-CN".to_string());
        let dst = if wf.target_lang.trim().is_empty() || wf.target_lang.eq_ignore_ascii_case("auto") {
            t3k_translate::resolve_effective_target_language(
                &[trimmed.to_string()],
                &settings.target_lang,
                &settings.secondary_target_lang,
                &ui_lang,
            )
        } else {
            wf.target_lang.trim().to_string()
        };
        let res = tr_svc.engine_executor().translate_single(
            &settings.active_profile_id,
            trimmed,
            "auto",
            &dst,
            &settings,
        );
        if res.success && !res.translated_text.is_empty() {
            Ok(res.translated_text)
        } else {
            Err(if res.error_detail.is_empty() {
                res.error_code
            } else {
                res.error_detail
            })
        }
    });

    let cfg_zh = Arc::clone(coord.config_store());
    pipeline.register_text_step("zh_convert", move |input, wf, _vars| {
        let profile_raw = cfg_zh.get_or("/translate/zhConvertProfile", "standard".to_string());
        let profile = crate::opencc::ChineseConvertProfile::parse(&profile_raw);
        let dir = if wf.target_lang.eq_ignore_ascii_case("zh-TW")
            || wf.target_lang.eq_ignore_ascii_case("s2t")
        {
            crate::opencc::ChineseConvertDirection::ToTraditional
        } else if wf.target_lang.eq_ignore_ascii_case("zh-CN")
            || wf.target_lang.eq_ignore_ascii_case("t2s")
        {
            crate::opencc::ChineseConvertDirection::ToSimplified
        } else {
            crate::opencc::ChineseConvertDirection::Auto
        };
        Ok(crate::opencc::convert_chinese_script(input, dir, profile).text)
    });

    let reg_ocr = Arc::clone(coord.registry());
    let data_dir_ocr = coord.data_dir().to_path_buf();
    let cfg_ocr = Arc::clone(coord.config_store());
    pipeline.register_text_step("ocr", move |input, _wf, _vars| {
        let candidate = input.trim().trim_matches('"');
        if candidate.is_empty() || !Path::new(candidate).is_file() {
            return Err("ocr_step_requires_existing_image_path".to_string());
        }
        let res = crate::rpc_domains::dispatch_p4_worker_job(
            &reg_ocr,
            &data_dir_ocr,
            WorkerMode::Ocr,
            json!({
                "imagePath": candidate,
                "language": "auto",
                "modelDir": data_dir_ocr.join("models").join("ocr").display().to_string(),
                "computeBackend": cfg_ocr.get_or("/ocr/computeBackend", "auto".to_string()),
                "safeCpuMode": cfg_ocr.get_or("/ocr/safeCpuMode", false),
                "modelTier": cfg_ocr.get_or("/ocr/modelTier", "mobile".to_string()),
                "scriptMode": cfg_ocr.get_or("/ocr/scriptMode", "auto".to_string()),
            }),
        );
        if let Some(txt) = res
            .get("mergedText")
            .or_else(|| res.get("text"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            Ok(txt.to_string())
        } else {
            Err(res
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("ocr_step_empty_result")
                .to_string())
        }
    });

    pipeline.register_text_step("lua_inline", |input, wf, vars| {
        run_trusted_lua_inline(&wf.step_replacement, input, vars)
    });

    pipeline.register_text_step("external_script", |input, wf, _vars| {
        let script_path = wf.step_pattern.trim();
        if script_path.is_empty() || !Path::new(script_path).is_file() {
            return Err("external_script_not_found".to_string());
        }
        let ext = Path::new(script_path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut cmd = if ext == "ps1" {
            let mut c = std::process::Command::new("powershell.exe");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script_path]);
            c
        } else if ext == "py" {
            let mut c = std::process::Command::new("python");
            c.arg(script_path);
            c
        } else if ext == "bat" || ext == "cmd" {
            let mut c = std::process::Command::new("cmd.exe");
            c.args(["/C", script_path]);
            c
        } else {
            std::process::Command::new(script_path)
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd
            .env("T3K_WORKFLOW_INPUT", input)
            .output()
            .map_err(|e| format!("external_script_spawn_failed: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    });

    pipeline.register_text_step("file_hash", |input, _wf, _vars| {
        let mut lines = Vec::new();
        for raw in input.lines() {
            let p = raw.trim().trim_matches('"');
            if p.is_empty() {
                continue;
            }
            if !Path::new(p).is_file() {
                return Err(format!("file_not_found:{p}"));
            }
            let sha = t3k_update::compute_file_sha256_hex(Path::new(p))
                .map_err(|e| format!("file_hash_failed:{e}"))?;
            lines.push(format!("{sha}  {p}"));
        }
        if lines.is_empty() {
            Err("file_hash_no_files".to_string())
        } else {
            Ok(lines.join("\n"))
        }
    });

    // 3. 段 2 实时输入源采集器（无显式输入时自动抓取当前选区或剪贴板）
    let coord_in = Arc::downgrade(coord);
    pipeline.set_input_collector(Arc::new(move |wf: &WorkflowDefinition| {
        match wf.input_source.as_str() {
            "clipboard" => read_current_clipboard_unicode_text(),
            "selected_text" => coord_in.upgrade().map(|c| {
                crate::runtime_inbound::capture_selection_text_nondestructive(&c)
            }),
            "smart_auto" => coord_in
                .upgrade()
                .map(|c| crate::runtime_inbound::capture_selection_text_nondestructive(&c))
                .filter(|s| !s.trim().is_empty())
                .or_else(read_current_clipboard_unicode_text),
            _ => None,
        }
    }));

    // 4. 段 4 输出动作分发器
    let coord_out = Arc::downgrade(coord);
    pipeline.set_output_dispatcher(Arc::new(
        move |wf: &WorkflowDefinition, _ctx: &DetectedContextSnapshot, output: &str| {
            let Some(c) = coord_out.upgrade() else {
                return Ok(());
            };
            match wf.output_action.trim() {
                "copy_clipboard" => {
                    if !output.is_empty() {
                        crate::rpc_domains::copy_unicode_text_safely(output)?;
                    }
                    Ok(())
                }
                "replace_inplace" => {
                    if !output.is_empty() {
                        crate::input_exec::execute_text_expansion_injection(0, output, 0);
                    }
                    Ok(())
                }
                "popup_translate" => {
                    send_overlay_cmd(
                        &c,
                        "quickTranslate",
                        "show",
                        json!({
                            "text": output,
                            "translatedText": output,
                            "source": "workflow",
                        }),
                        true,
                    );
                    Ok(())
                }
                "send_to_todo" => {
                    send_gpui_cmd(
                        &c,
                        "todo",
                        "quickAddTask",
                        json!({
                            "title": output.lines().next().unwrap_or(output).trim(),
                            "note": output,
                            "source": "workflow",
                        }),
                    );
                    Ok(())
                }
                "open_url" => {
                    let target = output.trim();
                    if !target.is_empty() {
                        crate::rpc_domains::open_whitelisted_url(target)
                            .map_err(|e| e.message)?;
                    }
                    Ok(())
                }
                _ => Ok(()),
            }
        },
    ));

    t3k_info!("[OK] 已完成 62 项 BuiltinCommand、ActionPipeline 跨领域步骤与 TextExpander Lua 求值器接线");
}

/// 零阻塞读取系统剪贴板纯文本（供动作流段 2 与快捷短语 `{clipboard}` 模板安全调用）。
pub fn read_current_clipboard_unicode_text() -> Option<String> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetClipboardData(u_format: u32) -> *mut c_void;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
            fn GlobalUnlock(h_mem: *mut c_void) -> i32;
            fn GlobalSize(h_mem: *mut c_void) -> usize;
        }
        const CF_UNICODETEXT: u32 = 13;
        let mut sess = t3k_clipboard::ScopedClipboardSession::new_win32();
        if !sess.open(0, 2, 10, None) {
            return None;
        }
        unsafe {
            let h = GetClipboardData(CF_UNICODETEXT);
            if h.is_null() {
                return None;
            }
            let bytes = GlobalSize(h);
            let ptr = GlobalLock(h) as *const u16;
            if ptr.is_null() || bytes < 2 {
                return None;
            }
            let max_u16 = bytes / 2;
            let slice = std::slice::from_raw_parts(ptr, max_u16);
            let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            let out = String::from_utf16_lossy(&slice[..len]);
            let _ = GlobalUnlock(h);
            Some(out)
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use t3k_actions::BUILTIN_COMMAND_CATALOG;

    use super::*;
    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn all_62_active_builtin_commands_are_registered_on_bus() {
        let root = make_test_root("All62Builtins");
        let coord = root.coordinator();
        let bus = coord.actions_bus();
        let active_cmds: Vec<_> = BUILTIN_COMMAND_CATALOG.iter().filter(|m| m.active).collect();
        assert_eq!(active_cmds.len(), 62);
        for meta in active_cmds {
            let cmd = BuiltinCommand::from_index(meta.index).expect("valid index");
            assert!(
                bus.has_handler(cmd),
                "BuiltinCommand {:?} ({}) must have a registered handler",
                cmd,
                meta.code
            );
        }
    }
}

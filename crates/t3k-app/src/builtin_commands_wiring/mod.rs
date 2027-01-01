//! 全量 64 项内置命令注册总线 (`BuiltinCommandBus`)、4 段式动作流跨领域步骤/输入采集/输出分发、
//! 多屏硬件亮度双引擎控制器 (`brightness_ctrl`) 与 `ActionScriptRunner` (`action_script_runner`) 统一接线模块。

pub mod action_script_runner;
pub mod brightness_ctrl;
mod pipeline_wiring;

pub use pipeline_wiring::wire_action_pipeline_and_text_expander_extensions;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};

use serde_json::{Value, json};
use t3k_actions::{
    BuiltinCommand, BuiltinCommandBus, CloseTabFallbackPolicy, CommandExecutionContext,
    FnCommandHandler, should_close_window_for_close_tab_action,
};
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, TAG_INTERNAL_KB,
};
use t3k_ipc::{HostEnvelope, OutboundPriority};

use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::P1RuntimeCoordinator;

use brightness_ctrl::{
    DEFAULT_BRIGHTNESS_STEP_PERCENT, MonitorBrightnessController, format_brightness_osd_label,
    parse_brightness_step_param,
};

/// 系统音量键异步生效后触发提示音的延迟毫秒数（对齐 `main:BuiltinCommandBus.h` 25ms）。
const SYSTEM_VOLUME_FEEDBACK_DELAY_MS: u64 = 25;
/// 关闭窗口后观察窗口销毁的超时毫秒数（对齐 `main:BuiltinCommandBus.cpp` 40ms）。
const CLOSE_OBSERVE_TIMEOUT_MS: u64 = 40;

// ── 跨子模块共享宿主辅助函数 ──────────────────────────────────────────────────

pub(super) fn is_zh_ui(coord: &P1RuntimeCoordinator) -> bool {
    let lang = coord
        .config_store()
        .get_or("/general/language", "zh-CN".to_string());
    let low = lang.trim().to_ascii_lowercase();
    low.is_empty() || low.starts_with("zh")
}

pub(super) fn send_overlay_cmd(
    coord: &P1RuntimeCoordinator,
    target: &str,
    method: &str,
    payload: Value,
    wake: bool,
) {
    let env = HostEnvelope::cmd(target, method, payload);
    let reg = coord.registry();
    if !reg.send_resident_envelope(ResidentRole::OverlayHost, &env, OutboundPriority::Normal)
        && wake
    {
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

pub(super) fn send_gpui_cmd(
    coord: &P1RuntimeCoordinator,
    target: &str,
    method: &str,
    payload: Value,
) {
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

pub(super) fn show_osd_toast(coord: &P1RuntimeCoordinator, text: &str, duration_ms: u64) {
    if text.trim().is_empty() {
        return;
    }
    send_overlay_cmd(
        coord,
        "toast",
        "show",
        json!({
            "text": text,
            "durationMs": duration_ms,
        }),
        true,
    );
}

/// 统一实时居中 OSD 通道（1:1 对标 `v1.7.25` `BuiltinCommandBus::emitFeedbackToast -> GestureTrailOverlay::showStandaloneToast`）：
/// 走 P3 独立高优 DComp 渲染线程，大号 24dp 胶囊 + 纯矢量图标 + 0 重绘硬件淡出，不受截图/Toast 状态干扰。
pub(crate) fn show_standalone_osd(
    coord: &P1RuntimeCoordinator,
    text: &str,
    icon: &str,
    hold_ms: u32,
) {
    if text.trim().is_empty() {
        return;
    }
    let env = HostEnvelope::cmd(
        "gesture",
        "standaloneToast",
        json!({
            "text": text,
            "icon": icon,
            "holdMs": hold_ms.clamp(150, 3_000),
            "fadeOutMs": 160u32,
        }),
    );
    let reg = coord.registry();
    if !reg.send_resident_envelope(ResidentRole::OverlayHost, &env, OutboundPriority::ControlHigh) {
        let reg_bg = Arc::clone(reg);
        let br_bg = Arc::clone(coord.bridge());
        std::thread::spawn(move || {
            let now = crate::rpc_domains::monotonic_now_ms();
            if reg_bg
                .ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, true, now)
                .is_ok()
            {
                let _ = reg_bg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &env,
                    OutboundPriority::ControlHigh,
                );
            }
        });
    }
}

/// 供 `P1RuntimeCoordinator` 装配音频内置命令（`AppVolumeUp/Down/Mute`）的居中独立 OSD 与提示音联动回调。
pub(crate) fn build_audio_standalone_osd_callback(
    cfg: Arc<t3k_config::ConfigStore>,
    bus: Arc<BuiltinCommandBus>,
    reg: Arc<crate::managed_registry::ManagedChildRegistry>,
    br: Arc<t3k_ipc::MessageBridge>,
) -> crate::audio_bridge::AudioOsdFeedbackCallback {
    Arc::new(move |text: String| {
        if text.trim().is_empty() {
            return;
        }
        let low = text.to_ascii_lowercase();
        let is_unavail = text.contains("不可用")
            || text.contains("无音频")
            || low.contains("unavailable")
            || low.contains("no audio");
        let is_muted = text.contains("已静音") || (low.contains("muted") && !low.contains("unmuted"));
        let icon = if is_unavail {
            "blocked"
        } else if is_muted {
            "volume_muted"
        } else {
            "volume"
        };
        let env = HostEnvelope::cmd(
            "gesture",
            "standaloneToast",
            json!({
                "text": text,
                "icon": icon,
                "holdMs": 900u32,
                "fadeOutMs": 160u32,
            }),
        );
        if reg.resident_pid(ResidentRole::OverlayHost).is_some()
            || reg
                .ensure_resident(
                    ResidentRole::OverlayHost,
                    Some(Arc::clone(&br)),
                    None,
                    true,
                    crate::rpc_domains::monotonic_now_ms(),
                )
                .is_ok()
        {
            let _ = reg.send_resident_envelope(
                ResidentRole::OverlayHost,
                &env,
                OutboundPriority::ControlHigh,
            );
        }
        // 1:1 对齐 v1.7.25 `BuiltinCommandBus.cpp:940`：调应用音量成功且非静音/非 0% 时同步播放节流提示音
        let is_unmute_toggle = text.contains("已取消静音") || low.contains("unmuted");
        let is_zero_pct = text.ends_with(" 0%") || text.ends_with("- 0%");
        if !is_unavail && !is_muted && !is_unmute_toggle && !is_zero_pct {
            let sound_on = cfg.get_or("/general/volumeFeedbackSound", false)
                || cfg.get_or("/gesture/volumeFeedbackSound", false);
            bus.set_volume_feedback_sound_enabled(sound_on);
            if sound_on {
                let now_ms = crate::rpc_domains::monotonic_now_ms();
                if bus.try_consume_volume_sound_quota(false, now_ms) {
                    win_actions::play_volume_feedback_cue_async();
                }
            }
        }
    })
}

pub(super) fn build_quicklook_adapter_settings(
    cfg: &t3k_config::ConfigStore,
) -> t3k_dialog::QuickLookAdapterSettings {
    let legacy = cfg.get_value("/quickLook").unwrap_or_else(|| json!({}));
    let primary = cfg.get_value("/quicklook").unwrap_or_else(|| json!({}));
    let legacy_adapters = legacy.get("adapters").unwrap_or(&legacy);
    let primary_adapters = primary.get("adapters").unwrap_or(&primary);
    let read_flag = |k: &str| -> bool {
        primary_adapters
            .get(k)
            .or_else(|| primary.get(k))
            .or_else(|| legacy_adapters.get(k))
            .or_else(|| legacy.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    t3k_dialog::QuickLookAdapterSettings {
        total_commander: read_flag("totalCommander"),
        coodesker: read_flag("coodesker"),
        one_commander: read_flag("oneCommander"),
        arke: read_flag("arke"),
        directory_opus: read_flag("directoryOpus"),
        desktop360: read_flag("desktop360"),
        file_dialog: read_flag("fileDialog"),
        xyplorer: read_flag("xyplorer"),
    }
}

pub(super) fn resolve_foreground_selected_file(coord: &P1RuntimeCoordinator) -> Option<String> {
    let provider = t3k_dialog::QuickLookSelectionProvider::new();
    provider.set_settings(build_quicklook_adapter_settings(coord.config_store()));
    let sel = provider.resolve_selected_file_for_foreground();
    if sel.status == t3k_dialog::QuickLookResolveStatus::MatchedFile
        && !sel.file_path.trim().is_empty()
    {
        Some(sel.file_path)
    } else {
        None
    }
}

fn global_virtual_desktop_controller() -> &'static t3k_system::VirtualDesktopController {
    static CTRL: OnceLock<t3k_system::VirtualDesktopController> = OnceLock::new();
    CTRL.get_or_init(t3k_system::VirtualDesktopController::new)
}

fn dispatch_virtual_desktop_switch(coord: &P1RuntimeCoordinator, next: bool) -> bool {
    let loop_enabled = coord
        .config_store()
        .get_or("/gesture/loopVirtualDesktop", true);
    let ctrl = global_virtual_desktop_controller();
    ctrl.set_loop_enabled(loop_enabled);
    std::thread::spawn(move || {
        let _ = ctrl.switch_desktop(next);
    });
    true
}

fn resolve_overlay_exe_path() -> Option<PathBuf> {
    let cur = std::env::current_exe().ok()?;
    let dir = cur.parent()?;
    let candidate = dir.join("Tools3000_Overlay.exe");
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn dispatch_file_locksmith_command(
    coord: &P1RuntimeCoordinator,
    ctx: &CommandExecutionContext,
) -> bool {
    let target_path = {
        let p = ctx.param.trim().trim_matches('"');
        if !p.is_empty() {
            p.to_string()
        } else {
            resolve_foreground_selected_file(coord).unwrap_or_default()
        }
    };

    // 优先经已注册 `system.openFileLocksmith` RPC 派发至受管 P3 OverlayHost（自动唤起并预检占用句柄）
    let resp = coord.bridge().dispatch_sync(RpcRequest {
        method: "system.openFileLocksmith".to_string(),
        trace_id: "builtin-file-locksmith".to_string(),
        payload: json!({ "path": target_path }),
    });
    if resp.ok {
        return true;
    }

    // 兜底直接拉起同目录 `Tools3000_Overlay.exe --file-locksmith [path]`
    if let Some(overlay_exe) = resolve_overlay_exe_path() {
        let mut cmd = std::process::Command::new(overlay_exe);
        cmd.arg("--file-locksmith");
        if !target_path.is_empty() {
            cmd.arg(&target_path);
        }
        if cmd.spawn().is_ok() {
            return true;
        }
    }
    false
}

fn dispatch_quicklook_command(
    coord: &P1RuntimeCoordinator,
    ctx: &CommandExecutionContext,
) -> bool {
    let target_path = {
        let p = ctx.param.trim().trim_matches('"');
        if !p.is_empty() {
            Some(p.to_string())
        } else {
            resolve_foreground_selected_file(coord)
        }
    };
    let Some(path) = target_path else {
        return false;
    };
    let resp = coord.bridge().dispatch_sync(RpcRequest {
        method: "quicklook.previewFile".to_string(),
        trace_id: "builtin-quicklook".to_string(),
        payload: json!({
            "path": path,
            "source": "builtin_command",
        }),
    });
    resp.ok
}

// ── Win32 窗口/桌面/锁屏/透明/置顶/提示音原语 ────────────────────────────────

#[cfg(windows)]
mod win_actions {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::ptr::null_mut;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::Media::Audio::{
        PlaySoundW, SND_ALIAS, SND_ASYNC, SND_FILENAME, SND_NODEFAULT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, FindWindowExW, FindWindowW, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE,
        GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
        GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
        IsZoomed, LWA_ALPHA, MSG, PM_REMOVE, PeekMessageW, PostMessageW, SC_CLOSE, SW_MAXIMIZE,
        SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
        WM_CLOSE, WM_COMMAND, WM_SYSCOMMAND, WS_EX_LAYERED, WS_EX_TOPMOST,
    };
    use windows::core::PCWSTR;

    use super::{CLOSE_OBSERVE_TIMEOUT_MS, SYSTEM_VOLUME_FEEDBACK_DELAY_MS};

    /// Windows Shell 原生桌面视图命令 ID：切换“查看 -> 显示桌面图标”。
    const IDM_VIEW_SHOW_DESKTOP_ICONS: usize = 0x7402;
    const RDW_INVALIDATE: u32 = 0x0001;
    const RDW_ERASE: u32 = 0x0004;
    const RDW_ALLCHILDREN: u32 = 0x0080;
    const RDW_FRAME: u32 = 0x0400;

    #[derive(Debug, Clone, Copy, Default)]
    pub struct LayeredWindowStateRecord {
        pub originally_layered: bool,
        pub original_color_key: u32,
        pub original_flags: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ToggleTopmostOutcome {
        Ignored,
        Pinned,
        Unpinned,
        FailedElevation,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LockWorkStation() -> i32;
        fn GetLayeredWindowAttributes(
            hwnd: *mut c_void,
            pcr_key: *mut u32,
            pb_alpha: *mut u8,
            pdw_flags: *mut u32,
        ) -> i32;
        fn RedrawWindow(
            hwnd: *mut c_void,
            lprc_update: *const RECT,
            hrgn_update: *mut c_void,
            flags: u32,
        ) -> i32;
    }

    fn layered_state_map() -> &'static Mutex<HashMap<isize, LayeredWindowStateRecord>> {
        static MAP: OnceLock<Mutex<HashMap<isize, LayeredWindowStateRecord>>> = OnceLock::new();
        MAP.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn foreground_hwnd() -> HWND {
        unsafe { GetForegroundWindow() }
    }

    pub fn cursor_screen_point() -> (i32, i32) {
        let mut pt = POINT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_ok() {
                (pt.x, pt.y)
            } else {
                (0, 0)
            }
        }
    }

    pub fn window_center_point(hwnd: HWND) -> Option<(i32, i32)> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut rc = RECT::default();
        unsafe {
            if IsWindow(Some(hwnd)).as_bool()
                && GetWindowRect(hwnd, &mut rc).is_ok()
                && rc.right > rc.left
                && rc.bottom > rc.top
            {
                Some(((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2))
            } else {
                None
            }
        }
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

    fn is_system_desktop_or_shell_class_name(cls: &str) -> bool {
        matches!(
            cls,
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "NotifyIconOverflowWindow"
                | "TopLevelWindowForOverflowXamlIsland"
        )
    }

    pub fn is_protected_system_shell_window(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return true;
        }
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return true;
            }
            let root = {
                let r = GetAncestor(hwnd, GA_ROOT);
                if r.0.is_null() { hwnd } else { r }
            };
            let cls = window_class_name(root);
            is_system_desktop_or_shell_class_name(&cls)
        }
    }

    /// 1:1 对齐 `main:resolveCloseableWindowCore`：拦截桌面/任务栏/非 `CabinetWClass` 的 `explorer.exe`。
    pub fn resolve_closeable_window_core(hwnd: HWND) -> Option<HWND> {
        if hwnd.0.is_null() {
            return None;
        }
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return None;
            }
            let is_blocked = |h: HWND| -> bool {
                !h.0.is_null()
                    && IsWindow(Some(h)).as_bool()
                    && is_system_desktop_or_shell_class_name(&window_class_name(h))
            };
            if is_blocked(hwnd) {
                return None;
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            if is_blocked(root) {
                return None;
            }
            let owner_root = GetAncestor(hwnd, GA_ROOTOWNER);
            if is_blocked(owner_root) {
                return None;
            }
            let close_target = if !owner_root.0.is_null() {
                owner_root
            } else if !root.0.is_null() {
                root
            } else {
                hwnd
            };
            if close_target.0.is_null() || !IsWindow(Some(close_target)).as_bool() {
                return None;
            }
            if let Some(exe) = crate::clipboard_win32::query_exe_name_for_hwnd(close_target)
                && exe.eq_ignore_ascii_case("explorer.exe")
                && window_class_name(close_target) != "CabinetWClass"
            {
                return None;
            }
            Some(close_target)
        }
    }

    /// 发送 `WM_SYSCOMMAND(SC_CLOSE)` + `WM_CLOSE`，40ms 内观察窗口是否销毁/隐藏，未关闭则回退 `Alt+F4`。
    pub fn close_window_with_fallback(hwnd: HWND) -> bool {
        let Some(target) = resolve_closeable_window_core(hwnd) else {
            return false;
        };
        unsafe {
            let _ = PostMessageW(Some(target), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
            let _ = PostMessageW(Some(target), WM_CLOSE, WPARAM(0), LPARAM(0));

            let deadline = Instant::now() + Duration::from_millis(CLOSE_OBSERVE_TIMEOUT_MS);
            let mut still_pending = false;
            while IsWindow(Some(target)).as_bool() && IsWindowVisible(target).as_bool() {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, Some(target), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if !IsWindow(Some(target)).as_bool() || !IsWindowVisible(target).as_bool() {
                    still_pending = false;
                    break;
                }
                if Instant::now() >= deadline {
                    still_pending = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if still_pending {
                crate::input_exec::send_combo(
                    super::APP_MOD_MASK_ALT,
                    0,
                    0x73, // VK_F4
                    super::TAG_INTERNAL_KB,
                );
            }
        }
        true
    }

    pub fn maximize_or_restore(hwnd: HWND) -> bool {
        if is_protected_system_shell_window(hwnd) {
            return false;
        }
        unsafe {
            let zoomed = IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            true
        }
    }

    pub fn minimize_window(hwnd: HWND) -> bool {
        if is_protected_system_shell_window(hwnd) {
            return false;
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            true
        }
    }

    pub fn restore_window(hwnd: HWND) -> bool {
        if is_protected_system_shell_window(hwnd) {
            return false;
        }
        unsafe {
            if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            true
        }
    }

    pub fn toggle_topmost_safe(hwnd: HWND) -> ToggleTopmostOutcome {
        if is_protected_system_shell_window(hwnd) {
            return ToggleTopmostOutcome::Ignored;
        }
        unsafe {
            let ex_before = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
            let was_topmost = (ex_before & (WS_EX_TOPMOST.0 as usize)) != 0;
            let insert_after = if was_topmost {
                HWND_NOTOPMOST
            } else {
                HWND_TOPMOST
            };
            let set_ok = SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .is_ok();
            let ex_after = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
            let is_now_topmost = (ex_after & (WS_EX_TOPMOST.0 as usize)) != 0;

            if !was_topmost && set_ok && is_now_topmost {
                ToggleTopmostOutcome::Pinned
            } else if was_topmost && set_ok && !is_now_topmost {
                ToggleTopmostOutcome::Unpinned
            } else {
                ToggleTopmostOutcome::FailedElevation
            }
        }
    }

    /// 1:1 对齐 `main:toggleTransparencySafe`：
    /// 仅当窗口原本非 `WS_EX_LAYERED` 时才在还原不透明时移除 `WS_EX_LAYERED` 并重绘；
    /// 若窗口原本自带 `WS_EX_LAYERED`，仅恢复原始 `color_key`/`flags` 与 `alpha=255`。
    pub fn toggle_transparency_safe(hwnd: HWND, alpha_when_translucent: u8) -> bool {
        if is_protected_system_shell_window(hwnd) {
            return false;
        }
        let target_alpha = alpha_when_translucent.clamp(60, 240);
        let key = hwnd.0 as isize;
        let mut map = layered_state_map()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        map.retain(|&h, _| unsafe { h != 0 && IsWindow(Some(HWND(h as *mut c_void))).as_bool() });

        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
            if (ex & (WS_EX_LAYERED.0 as usize)) == 0 {
                map.insert(
                    key,
                    LayeredWindowStateRecord {
                        originally_layered: false,
                        original_color_key: 0,
                        original_flags: 0,
                    },
                );
                let _ = SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    (ex | (WS_EX_LAYERED.0 as usize)) as isize,
                );
                return SetLayeredWindowAttributes(hwnd, COLORREF(0), target_alpha, LWA_ALPHA)
                    .is_ok();
            }

            let mut color_key = 0u32;
            let mut cur_alpha = 255u8;
            let mut flags = 0u32;
            let query_ok = GetLayeredWindowAttributes(
                hwnd.0,
                &mut color_key,
                &mut cur_alpha,
                &mut flags,
            ) != 0;
            let has_alpha_under_255 =
                query_ok && (flags & LWA_ALPHA.0) != 0 && cur_alpha < 255;

            if has_alpha_under_255 {
                let rec = map.remove(&key);
                let was_originally_layered = rec.map(|r| r.originally_layered).unwrap_or(true);
                if was_originally_layered {
                    let restore_flags = rec
                        .filter(|r| r.original_flags != 0)
                        .map(|r| r.original_flags | LWA_ALPHA.0)
                        .unwrap_or_else(|| (if flags != 0 { flags } else { LWA_ALPHA.0 }) | LWA_ALPHA.0);
                    let restore_key = rec.map(|r| r.original_color_key).unwrap_or(color_key);
                    let _ = SetLayeredWindowAttributes(
                        hwnd,
                        COLORREF(restore_key),
                        255,
                        windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(
                            restore_flags,
                        ),
                    );
                } else {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                    let _ = SetWindowLongPtrW(
                        hwnd,
                        GWL_EXSTYLE,
                        (ex & !(WS_EX_LAYERED.0 as usize)) as isize,
                    );
                    let _ = RedrawWindow(
                        hwnd.0,
                        null_mut(),
                        null_mut(),
                        RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN,
                    );
                }
                true
            } else {
                map.entry(key).or_insert(LayeredWindowStateRecord {
                    originally_layered: true,
                    original_color_key: color_key,
                    original_flags: flags,
                });
                let apply_flags = if query_ok && flags != 0 {
                    flags | LWA_ALPHA.0
                } else {
                    LWA_ALPHA.0
                };
                SetLayeredWindowAttributes(
                    hwnd,
                    COLORREF(if query_ok { color_key } else { 0 }),
                    target_alpha,
                    windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(
                        apply_flags,
                    ),
                )
                .is_ok()
            }
        }
    }

    pub fn lock_workstation() -> bool {
        unsafe { LockWorkStation() != 0 }
    }

    /// 查找承载 Windows 桌面图标视图的 `SHELLDLL_DefView`（兼容 Win10 / Win11 23H2/24H2 多层 WorkerW 拓扑）。
    fn find_desktop_def_view() -> Option<HWND> {
        unsafe {
            let progman_w = to_wide_null("Progman");
            let worker_w = to_wide_null("WorkerW");
            let defview_w = to_wide_null("SHELLDLL_DefView");

            if let Ok(progman) = FindWindowW(PCWSTR(progman_w.as_ptr()), PCWSTR::null())
                && !progman.0.is_null()
                && IsWindow(Some(progman)).as_bool()
            {
                if let Ok(dv) = FindWindowExW(
                    Some(progman),
                    None,
                    PCWSTR(defview_w.as_ptr()),
                    PCWSTR::null(),
                ) && !dv.0.is_null()
                {
                    return Some(dv);
                }
                let mut child_worker = HWND(null_mut());
                for _ in 0..16 {
                    let next = FindWindowExW(
                        Some(progman),
                        if child_worker.0.is_null() {
                            None
                        } else {
                            Some(child_worker)
                        },
                        PCWSTR(worker_w.as_ptr()),
                        PCWSTR::null(),
                    )
                    .ok()
                    .filter(|h| !h.0.is_null());
                    let Some(cw) = next else { break };
                    child_worker = cw;
                    if let Ok(dv) = FindWindowExW(
                        Some(cw),
                        None,
                        PCWSTR(defview_w.as_ptr()),
                        PCWSTR::null(),
                    ) && !dv.0.is_null()
                    {
                        return Some(dv);
                    }
                }
            }

            let mut top_worker = HWND(null_mut());
            for _ in 0..64 {
                let next = FindWindowExW(
                    None,
                    if top_worker.0.is_null() {
                        None
                    } else {
                        Some(top_worker)
                    },
                    PCWSTR(worker_w.as_ptr()),
                    PCWSTR::null(),
                )
                .ok()
                .filter(|h| !h.0.is_null());
                let Some(tw) = next else { break };
                top_worker = tw;
                if let Ok(dv) = FindWindowExW(
                    Some(tw),
                    None,
                    PCWSTR(defview_w.as_ptr()),
                    PCWSTR::null(),
                ) && !dv.0.is_null()
                {
                    return Some(dv);
                }
            }
            None
        }
    }

    /// 1:1 对齐 `main:toggleDesktopIconsNative`：向 `SHELLDLL_DefView` 投递 `WM_COMMAND 0x7402`，
    /// 原生切换桌面图标显隐并同步资源管理器右键菜单勾选状态。
    pub fn toggle_desktop_icons_native() -> bool {
        let Some(def_view) = find_desktop_def_view() else {
            return false;
        };
        unsafe {
            if !IsWindow(Some(def_view)).as_bool() {
                return false;
            }
            PostMessageW(
                Some(def_view),
                WM_COMMAND,
                WPARAM(IDM_VIEW_SHOW_DESKTOP_ICONS),
                LPARAM(0),
            )
            .is_ok()
        }
    }

    /// 延迟 25ms 播放 Windows 原生音量滑块提示音 (`%WINDIR%\Media\Windows Background.wav`，失败回退 `SystemDefault`)。
    pub fn schedule_volume_feedback_sound_delayed() {
        let _ = std::thread::Builder::new()
            .name("t3k-vol-cue".to_string())
            .spawn(|| {
                std::thread::sleep(Duration::from_millis(SYSTEM_VOLUME_FEEDBACK_DELAY_MS));
                play_system_volume_feedback_cue_now();
            });
    }

    /// 立即异步播放音量反馈提示音（用于 WASAPI 应用音量调节生效后无延迟反馈）。
    pub fn play_volume_feedback_cue_async() {
        let _ = std::thread::Builder::new()
            .name("t3k-appvol-cue".to_string())
            .spawn(play_system_volume_feedback_cue_now);
    }

    fn play_system_volume_feedback_cue_now() {
        let win_root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("WINDIR"))
            .map(PathBuf::from);
        if let Some(root) = win_root {
            let wav = root.join("Media").join("Windows Background.wav");
            if wav.is_file() {
                let w = to_wide_null(&wav.display().to_string());
                let ok = unsafe {
                    PlaySoundW(
                        PCWSTR(w.as_ptr()),
                        None,
                        SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
                    )
                    .as_bool()
                };
                if ok {
                    return;
                }
            }
        }
        let alias = to_wide_null("SystemDefault");
        unsafe {
            let _ = PlaySoundW(
                PCWSTR(alias.as_ptr()),
                None,
                SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }
}

#[cfg(not(windows))]
mod win_actions {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ToggleTopmostOutcome {
        Ignored,
        Pinned,
        Unpinned,
        FailedElevation,
    }
    pub fn cursor_screen_point() -> (i32, i32) {
        (0, 0)
    }
    pub fn lock_workstation() -> bool {
        false
    }
    pub fn toggle_desktop_icons_native() -> bool {
        false
    }
    pub fn schedule_volume_feedback_sound_delayed() {}
    pub fn play_volume_feedback_cue_async() {}
}

// ── 64 项 BuiltinCommand 完整注册器 ──────────────────────────────────────────

#[cfg(windows)]
fn resolve_target_hwnd_from_ctx(ctx: &CommandExecutionContext) -> windows::Win32::Foundation::HWND {
    if ctx.target_window_hwnd != 0 {
        windows::Win32::Foundation::HWND(ctx.target_window_hwnd as *mut c_void)
    } else {
        win_actions::foreground_hwnd()
    }
}

#[cfg(windows)]
fn resolve_brightness_screen_point(ctx: &CommandExecutionContext) -> (i32, i32) {
    if let Some(pt) = ctx.cursor_pos {
        return pt;
    }
    if ctx.prefer_foreground_window {
        let fg = resolve_target_hwnd_from_ctx(ctx);
        if let Some(center) = win_actions::window_center_point(fg) {
            return center;
        }
    }
    win_actions::cursor_screen_point()
}

#[cfg(not(windows))]
fn resolve_brightness_screen_point(ctx: &CommandExecutionContext) -> (i32, i32) {
    ctx.cursor_pos.unwrap_or((0, 0))
}

fn dispatch_window_kit_action(
    coord: &P1RuntimeCoordinator,
    action: &str,
    ctx: &CommandExecutionContext,
) {
    let code = t3k_protocol::resolve_action_code(action).unwrap_or(0);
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

fn handle_system_volume_key_and_cue(
    coord: &P1RuntimeCoordinator,
    vk: u32,
    play_cue: bool,
) -> bool {
    let enabled = coord
        .config_store()
        .get_or("/general/volumeFeedbackSound", false);
    let bus = coord.actions_bus();
    bus.set_volume_feedback_sound_enabled(enabled);
    crate::input_exec::send_combo(0, 0, vk, TAG_INTERNAL_KB);
    if play_cue {
        let now_ms = crate::rpc_domains::monotonic_now_ms();
        if bus.try_consume_volume_sound_quota(false, now_ms) {
            win_actions::schedule_volume_feedback_sound_delayed();
        }
    }
    true
}

/// 向 `BuiltinCommandBus` 注册全量 64 项活跃内置命令（含新增 `FileLocksmith` 与 `QuickLook`），
/// 保持公开函数名向后兼容，1:1 对齐 `main:BuiltinCommandBus.cpp` 业务闭环。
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

    // ── 窗口管理（全量系统壳保护 + 40ms 关窗回退 + 置顶 Toast + 分层样式保留） ──
    reg!(BuiltinCommand::CloseWindow, |_c, ctx| {
        #[cfg(windows)]
        {
            win_actions::close_window_with_fallback(resolve_target_hwnd_from_ctx(ctx))
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            false
        }
    });
    reg!(BuiltinCommand::CloseTab, |c, ctx| {
        #[cfg(windows)]
        {
            let hwnd = resolve_target_hwnd_from_ctx(ctx);
            if win_actions::is_protected_system_shell_window(hwnd) {
                return false;
            }
            let cls = win_actions::window_class_name(hwnd);
            let policy_raw: String = c
                .config_store()
                .get_or("/gesture/closeTabFallbackPolicy", "passthrough".to_string());
            let policy = CloseTabFallbackPolicy::parse(&policy_raw);
            let fg_exe = c.foreground_process_name();
            if should_close_window_for_close_tab_action(&cls, policy, &fg_exe) {
                win_actions::close_window_with_fallback(hwnd)
            } else {
                crate::input_exec::send_combo(APP_MOD_MASK_CTRL, 0, b'W' as u32, TAG_INTERNAL_KB);
                true
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (c, ctx);
            false
        }
    });
    reg!(BuiltinCommand::MaximizeWindow, |_c, ctx| {
        #[cfg(windows)]
        {
            win_actions::maximize_or_restore(resolve_target_hwnd_from_ctx(ctx))
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            false
        }
    });
    reg!(BuiltinCommand::MinimizeWindow, |_c, ctx| {
        #[cfg(windows)]
        {
            win_actions::minimize_window(resolve_target_hwnd_from_ctx(ctx))
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            false
        }
    });
    reg!(BuiltinCommand::RestoreWindow, |_c, ctx| {
        #[cfg(windows)]
        {
            win_actions::restore_window(resolve_target_hwnd_from_ctx(ctx))
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            false
        }
    });
    reg!(BuiltinCommand::ToggleTopmost, |c, ctx| {
        #[cfg(windows)]
        {
            let outcome = win_actions::toggle_topmost_safe(resolve_target_hwnd_from_ctx(ctx));
            let zh = is_zh_ui(c);
            match outcome {
                win_actions::ToggleTopmostOutcome::Pinned => {
                    show_standalone_osd(
                        c,
                        if zh { "窗口已置顶" } else { "Window pinned on top" },
                        "info",
                        900,
                    );
                    true
                }
                win_actions::ToggleTopmostOutcome::Unpinned => {
                    show_standalone_osd(
                        c,
                        if zh { "已取消窗口置顶" } else { "Window unpinned" },
                        "info",
                        900,
                    );
                    true
                }
                win_actions::ToggleTopmostOutcome::FailedElevation => {
                    show_standalone_osd(
                        c,
                        if zh {
                            "无法置顶该窗口（可能为管理员权限）"
                        } else {
                            "Cannot pin this window (requires elevation)"
                        },
                        "blocked",
                        1_400,
                    );
                    false
                }
                win_actions::ToggleTopmostOutcome::Ignored => false,
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (c, ctx);
            false
        }
    });
    reg!(BuiltinCommand::ToggleWindowTransparency, |c, ctx| {
        #[cfg(windows)]
        {
            let alpha = c
                .config_store()
                .get_or("/windowManager/transparency/defaultAlpha", 180u64)
                .clamp(60, 240) as u8;
            win_actions::toggle_transparency_safe(resolve_target_hwnd_from_ctx(ctx), alpha)
        }
        #[cfg(not(windows))]
        {
            let _ = (c, ctx);
            false
        }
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

    // ── 桌面与系统（COM 虚拟桌面直切 + WM_COMMAND 0x7402 桌面图标切换） ───────
    reg!(BuiltinCommand::ShowDesktop, |_c, _ctx| {
        crate::input_exec::send_combo(APP_MOD_MASK_WIN, 0, b'D' as u32, TAG_INTERNAL_KB);
        true
    });
    reg!(BuiltinCommand::SwitchDesktop, |c, _ctx| {
        dispatch_virtual_desktop_switch(c, true)
    });
    reg!(BuiltinCommand::PrevVirtualDesktop, |c, _ctx| {
        dispatch_virtual_desktop_switch(c, false)
    });
    reg!(BuiltinCommand::NextVirtualDesktop, |c, _ctx| {
        dispatch_virtual_desktop_switch(c, true)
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
        win_actions::toggle_desktop_icons_native()
    });

    // ── 按键与 3 层 SmartScroll ──────────────────────────────────────────────
    reg!(BuiltinCommand::DeleteKey, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0x2E, TAG_INTERNAL_KB); // VK_DELETE
        true
    });
    reg!(BuiltinCommand::BackspaceKey, |_c, _ctx| {
        crate::input_exec::send_combo(0, 0, 0x08, TAG_INTERNAL_KB); // VK_BACK
        true
    });
    reg!(BuiltinCommand::ScrollToTop, |_c, ctx| {
        !matches!(
            t3k_actions::smart_scroll::execute_smart_scroll_to_edge(
                ctx.target_window_hwnd as isize,
                true,
                ctx.prefer_foreground_window,
            ),
            t3k_actions::smart_scroll::SmartScrollAction::BlockedSystemShell
        )
    });
    reg!(BuiltinCommand::ScrollToBottom, |_c, ctx| {
        !matches!(
            t3k_actions::smart_scroll::execute_smart_scroll_to_edge(
                ctx.target_window_hwnd as isize,
                false,
                ctx.prefer_foreground_window,
            ),
            t3k_actions::smart_scroll::SmartScrollAction::BlockedSystemShell
        )
    });

    // ── 媒体、音量（带 150ms 节流 / 25ms 延迟提示音）与多屏硬件亮度 ──────────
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
    reg!(BuiltinCommand::VolumeUp, |c, _ctx| {
        handle_system_volume_key_and_cue(c, 0xAF, true)
    });
    reg!(BuiltinCommand::VolumeDown, |c, _ctx| {
        handle_system_volume_key_and_cue(c, 0xAE, true)
    });
    reg!(BuiltinCommand::VolumeMute, |c, _ctx| {
        handle_system_volume_key_and_cue(c, 0xAD, false)
    });
    if !bus.has_handler(BuiltinCommand::AppVolumeUp) {
        reg!(BuiltinCommand::AppVolumeUp, |c, _ctx| {
            handle_system_volume_key_and_cue(c, 0xAF, true)
        });
    }
    if !bus.has_handler(BuiltinCommand::AppVolumeDown) {
        reg!(BuiltinCommand::AppVolumeDown, |c, _ctx| {
            handle_system_volume_key_and_cue(c, 0xAE, true)
        });
    }
    if !bus.has_handler(BuiltinCommand::AppVolumeMute) {
        reg!(BuiltinCommand::AppVolumeMute, |c, _ctx| {
            handle_system_volume_key_and_cue(c, 0xAD, false)
        });
    }
    reg!(BuiltinCommand::BrightnessUp, |c, ctx| {
        let pt = resolve_brightness_screen_point(ctx);
        let step = parse_brightness_step_param(&ctx.param, DEFAULT_BRIGHTNESS_STEP_PERCENT);
        let cw = Arc::downgrade(c);
        MonitorBrightnessController::global().adjust_at_point_async(
            pt,
            step,
            Some(Arc::new(move |pct| {
                if let Some(coord) = cw.upgrade() {
                    let label = format_brightness_osd_label(pct, is_zh_ui(&coord));
                    show_standalone_osd(&coord, &label, "brightness", 750);
                }
            })),
        )
    });
    reg!(BuiltinCommand::BrightnessDown, |c, ctx| {
        let pt = resolve_brightness_screen_point(ctx);
        let step = parse_brightness_step_param(&ctx.param, DEFAULT_BRIGHTNESS_STEP_PERCENT);
        let cw = Arc::downgrade(c);
        MonitorBrightnessController::global().adjust_at_point_async(
            pt,
            -step,
            Some(Arc::new(move |pct| {
                if let Some(coord) = cw.upgrade() {
                    let label = format_brightness_osd_label(pct, is_zh_ui(&coord));
                    show_standalone_osd(&coord, &label, "brightness", 750);
                }
            })),
        )
    });

    // ── 搜索与网页搜索（读取 /gesture/webSearchEngine + build_web_search_url） ──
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
        let engine = c
            .config_store()
            .get_or("/gesture/webSearchEngine", "bing".to_string());
        let url = t3k_actions::build_web_search_url(query.trim(), &engine);
        if url.is_empty() {
            return false;
        }
        crate::rpc_domains::open_whitelisted_url(&url).is_ok()
    });

    // ── 手势控制（1:1 对齐 v1.7.25 会话级暂停 + /gesture/scopeRules 幂等免打扰 + 居中 OSD） ──
    reg!(BuiltinCommand::PauseGestures, |c, _ctx| {
        let paused = c.gesture_shared().toggle_paused();
        c.sync_gesture_runtime_from_shared();
        let zh = is_zh_ui(c);
        let (msg, icon) = if paused {
            (
                if zh { "鼠标手势已暂停" } else { "Mouse gestures paused" },
                "blocked",
            )
        } else {
            (
                if zh { "鼠标手势已恢复" } else { "Mouse gestures resumed" },
                "check",
            )
        };
        show_standalone_osd(c, msg, icon, 1_200);
        true
    });
    reg!(BuiltinCommand::DisableGesturesForCurrentApp, |c, ctx| {
        let zh = is_zh_ui(c);
        let exe = if !ctx.target_process_exe.trim().is_empty() {
            ctx.target_process_exe.trim().to_string()
        } else {
            c.foreground_process_name()
        };
        let status = c.gesture_shared().disable_gestures_for_process(&exe);
        match status {
            t3k_gesture::QuickDisableAppStatus::Added
            | t3k_gesture::QuickDisableAppStatus::Updated => {
                c.sync_gesture_runtime_from_shared();
                let rules_json: Vec<Value> = c
                    .gesture_shared()
                    .scope_engine()
                    .get_rules()
                    .iter()
                    .map(t3k_gesture::ScopeRule::to_compat_json)
                    .collect();
                let _ = c.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &HostEnvelope::event("gesture", "scopeRulesChanged", Value::Array(rules_json)),
                    OutboundPriority::Normal,
                );
                let msg = if zh {
                    format!("已将 {exe} 加入手势免打扰")
                } else {
                    format!("Added {exe} to gesture do-not-disturb")
                };
                show_standalone_osd(c, &msg, "blocked", 1_500);
                true
            }
            t3k_gesture::QuickDisableAppStatus::AlreadyDisabled => {
                let msg = if zh {
                    format!("{exe} 已在手势免打扰列表中")
                } else {
                    format!("{exe} is already in gesture do-not-disturb")
                };
                show_standalone_osd(c, &msg, "info", 1_200);
                true
            }
            t3k_gesture::QuickDisableAppStatus::ProtectedWindow => {
                show_standalone_osd(
                    c,
                    if zh {
                        "当前系统窗口不可加入手势免打扰"
                    } else {
                        "System shell window cannot be added to gesture blacklist"
                    },
                    "blocked",
                    1_200,
                );
                false
            }
            t3k_gesture::QuickDisableAppStatus::UnknownWindow => {
                show_standalone_osd(
                    c,
                    if zh {
                        "未能识别当前应用窗口"
                    } else {
                        "Failed to identify current application window"
                    },
                    "blocked",
                    1_200,
                );
                false
            }
        }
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
        send_overlay_cmd(
            c,
            "capture",
            "startRecording",
            json!({ "source": "builtin" }),
            true,
        );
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
    reg!(
        BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds,
        |c, ctx| {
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
        }
    );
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

    // ── 翻译 / 简繁 / 超级面板 / 动作流 / To Do / 文件解锁 / 空格预览 ─────────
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
    reg!(BuiltinCommand::FileLocksmith, |c, ctx| {
        dispatch_file_locksmith_command(c, ctx)
    });
    reg!(BuiltinCommand::QuickLook, |c, ctx| {
        dispatch_quicklook_command(c, ctx)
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
    fn all_active_builtin_commands_are_registered_on_bus() {
        let root = make_test_root("AllActiveBuiltins");
        let coord = root.coordinator();
        let bus = coord.actions_bus();
        let active_cmds: Vec<_> = BUILTIN_COMMAND_CATALOG.iter().filter(|m| m.active).collect();
        assert_eq!(active_cmds.len(), 64);
        for meta in active_cmds {
            let cmd = BuiltinCommand::from_index(meta.index).expect("valid index");
            assert!(
                bus.has_handler(cmd),
                "BuiltinCommand {:?} ({}) must have a registered handler",
                cmd,
                meta.code
            );
        }
        assert!(bus.has_handler(BuiltinCommand::FileLocksmith));
        assert!(bus.has_handler(BuiltinCommand::QuickLook));
    }

    #[test]
    fn quicklook_adapter_settings_prefers_lowercase_quicklook_over_legacy() {
        let cfg = t3k_config::ConfigStore::new();
        let _ = cfg.set_value(
            "/quickLook",
            json!({
                "totalCommander": false,
                "coodesker": false,
                "adapters": { "xyplorer": false }
            }),
        );

        let fallback = build_quicklook_adapter_settings(&cfg);
        assert!(!fallback.total_commander);
        assert!(!fallback.coodesker);
        assert!(!fallback.xyplorer);
        assert!(fallback.file_dialog);

        let _ = cfg.set_value(
            "/quicklook",
            json!({
                "totalCommander": true,
                "adapters": { "xyplorer": true }
            }),
        );
        let overridden = build_quicklook_adapter_settings(&cfg);
        assert!(overridden.total_commander);
        assert!(overridden.xyplorer);
        // Unspecified keys in /quicklook still inherit legacy /quickLook fallback
        assert!(!overridden.coodesker);
    }

    #[test]
    fn pause_gestures_keeps_persisted_enabled_and_disable_app_writes_scope_rules() {
        let root = make_test_root("GestureControlBuiltins");
        let coord = root.coordinator();
        let bus = coord.actions_bus();
        let _ = coord.config_store().set_value("/gesture/enabled", json!(true));
        assert!(!coord.gesture_shared().is_paused_atomic());

        // 1. PauseGestures 只切换会话暂停态，绝不污染持久化 /gesture/enabled 主开关
        let r1 = bus.execute(BuiltinCommand::PauseGestures, &CommandExecutionContext::default());
        assert!(r1.dispatched);
        assert!(coord.gesture_shared().is_paused_atomic());
        assert_eq!(coord.config_store().get_value("/gesture/enabled"), Some(json!(true)));
        let r2 = bus.execute(BuiltinCommand::PauseGestures, &CommandExecutionContext::default());
        assert!(r2.dispatched);
        assert!(!coord.gesture_shared().is_paused_atomic());

        // 2. DisableGesturesForCurrentApp 写入 /gesture/scopeRules 并幂等保护系统壳/自身
        let ctx_app = CommandExecutionContext {
            target_process_exe: "demo_cad_app.exe".to_string(),
            ..Default::default()
        };
        let d1 = bus.execute(BuiltinCommand::DisableGesturesForCurrentApp, &ctx_app);
        assert!(d1.dispatched);
        assert!(
            coord.gesture_shared().scope_engine().get_rules().iter().any(|r| {
                r.process_name.eq_ignore_ascii_case("demo_cad_app.exe")
                    && r.effect == t3k_gesture::RuleEffect::Disable
            }),
            "DisableGesturesForCurrentApp 必须幂等写入 ScopeRule(Disable)"
        );
        // 重复加入不产生重复规则
        let before_len = coord.gesture_shared().scope_engine().get_rules().len();
        let _ = bus.execute(BuiltinCommand::DisableGesturesForCurrentApp, &ctx_app);
        assert_eq!(coord.gesture_shared().scope_engine().get_rules().len(), before_len);

        // 系统壳进程必须拒绝加入免打扰
        let ctx_shell = CommandExecutionContext {
            target_process_exe: "explorer.exe".to_string(),
            ..Default::default()
        };
        let d_shell = bus.execute(BuiltinCommand::DisableGesturesForCurrentApp, &ctx_shell);
        assert!(!d_shell.dispatched);
    }
}

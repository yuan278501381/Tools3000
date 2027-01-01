//! 托盘右键多屏锚点解析、`invokerDockHwnd` 透传、Shift+右键直通与 0ms 原生降级菜单
//! (`clipboard_ui_bridge/tray_native.rs`)。
//!
//! 1:1 复刻 `main:src/tray/TrayIcon.cpp:839-1099`：
//! - 使用 `t3k_tray::resolve_tray_menu_anchor` + `t3k_tray::resolve_monitor_for_tray_anchor_win32`
//!   纠正第三方 Dock 伪坐标（如 `(1, 0)`）与上下双屏交界线压边；
//! - 携带真实 `workLeft/workTop/workRight/workBottom/scale/invokerDockHwnd` 给 GPUI 托盘卡；
//! - 按住 `VK_SHIFT` 直通原生 `TrackPopupMenuEx`，GPUI 不可用/连接失败时 0ms 自动平滑降级原生菜单；
//! - 快捷动作触发前隐藏已展开 GPUI 托盘卡，并在模块禁用时弹出清晰 Toast 提示。

use std::ffi::c_void;
use std::sync::Arc;

use serde_json::{Value, json};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_info;
use t3k_tray::{
    ScreenPoint, TrayAnchorInput, TrayLeftClickFeature, resolve_tray_menu_anchor,
    should_tray_menu_open_downward,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, PostMessageW, SM_CXSCREEN, SM_CYSCREEN, SetForegroundWindow,
    WM_NULL, WindowFromPoint,
};

use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

const VK_SHIFT_CODE: i32 = 0x10;

/// 隐藏已展开的 GPUI 托盘菜单卡片（若 P2 正在运行）。
pub(crate) fn hide_gpui_tray_card_if_running(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_some()
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd("tray", "hide", json!({})),
            OutboundPriority::Normal,
        );
    }
}

/// 通过 P3 Toast（或托盘气泡兜底）向用户弹出简短状态提示。
pub(crate) fn show_host_toast_or_balloon(coord: &P1RuntimeCoordinator, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_some()
        || coord
            .registry()
            .ensure_resident(
                ResidentRole::OverlayHost,
                Some(Arc::clone(coord.bridge())),
                None,
                true,
                monotonic_ms(),
            )
            .is_ok()
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("toast", "show", json!({ "text": text })),
            OutboundPriority::ControlHigh,
        );
        return;
    }
    let _ = coord.tray().show_notification(
        "Tools3000",
        text,
        t3k_tray::TrayNotificationIcon::Info,
        3000,
    );
}

/// 检查托盘左键快捷功能所属模块是否被用户禁用；若已禁用则返回面向用户的提示文案。
pub(crate) fn disabled_notice_for_tray_feature(
    coord: &P1RuntimeCoordinator,
    feature: TrayLeftClickFeature,
) -> Option<&'static str> {
    let cfg = coord.config_store();
    let is_en = |plugin_key: &str, domain_key: &str, default_val: bool| -> bool {
        if let Some(v) = cfg.get_value(plugin_key).and_then(|v| v.as_bool()) {
            return v;
        }
        cfg.get_value(domain_key)
            .and_then(|v| v.as_bool())
            .unwrap_or(default_val)
    };
    let (enabled, label) = match feature {
        TrayLeftClickFeature::Clipboard => (
            is_en("/plugins/clipboard/enabled", "/clipboard/enabled", true),
            "历史剪贴板模块已禁用，请在设置中开启",
        ),
        TrayLeftClickFeature::Search => (
            is_en("/plugins/search/enabled", "/search/enabled", true),
            "全局搜索模块已禁用，请在设置中开启",
        ),
        TrayLeftClickFeature::Screenshot
        | TrayLeftClickFeature::Recording
        | TrayLeftClickFeature::PinPaste => (
            is_en("/plugins/capture/enabled", "/capture/enabled", true),
            "截屏录屏模块已禁用，请在设置中开启",
        ),
        TrayLeftClickFeature::Ocr => (
            is_en("/plugins/ocr/enabled", "/ocr/enabled", true),
            "OCR 识图模块已禁用，请在设置中开启",
        ),
        TrayLeftClickFeature::Translate => (
            is_en("/plugins/translate/enabled", "/translate/enabled", true),
            "快捷翻译模块已禁用，请在设置中开启",
        ),
        TrayLeftClickFeature::PauseGesture => (
            is_en("/plugins/gesture/enabled", "/gesture/enabled", true),
            "鼠标手势模块已禁用，请在设置中开启",
        ),
    };
    if enabled { None } else { Some(label) }
}

/// 完整解析托盘右键弹出锚点（调用 `t3k_tray::resolve_tray_menu_anchor` + `resolve_monitor_for_tray_anchor_win32`），
/// 并补传 `invokerDockHwnd`、工作区与准确显示器缩放比。
pub(crate) fn resolve_tray_anchor_and_payload(
    coord: &P1RuntimeCoordinator,
    requested_pt: Option<ScreenPoint>,
) -> (ScreenPoint, Value) {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct RectRaw {
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
        }
        #[repr(C)]
        struct MonitorInfoRaw {
            cb_size: u32,
            rc_monitor: RectRaw,
            rc_work: RectRaw,
            dw_flags: u32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MonitorFromPoint(pt: POINT, dw_flags: u32) -> *mut std::ffi::c_void;
            fn GetMonitorInfoW(
                hMonitor: *mut std::ffi::c_void,
                lpmi: *mut std::ffi::c_void,
            ) -> windows::core::BOOL;
        }
        #[link(name = "shcore")]
        unsafe extern "system" {
            fn GetDpiForMonitor(
                hmonitor: isize,
                dpi_type: i32,
                dpi_x: *mut u32,
                dpi_y: *mut u32,
            ) -> i32;
        }
        const MONITOR_DEFAULTTONULL: u32 = 0;

        let mut input = TrayAnchorInput {
            fallback_pt: ScreenPoint::new(
                unsafe { GetSystemMetrics(SM_CXSCREEN) }.saturating_sub(100),
                unsafe { GetSystemMetrics(SM_CYSCREEN) }.saturating_sub(100),
            ),
            ..Default::default()
        };

        if let Some(req) = requested_pt
            && (req.x != 0 || req.y != 0)
            && (req.x != -1 || req.y != -1)
        {
            let mon = unsafe { MonitorFromPoint(POINT { x: req.x, y: req.y }, MONITOR_DEFAULTTONULL) };
            if !mon.is_null() {
                input.requested_pt = req;
                input.has_requested_coords = true;
                input.requested_monitor_id = mon as usize;
            }
        }

        let mut cur = POINT::default();
        if unsafe { GetCursorPos(&mut cur) }.is_ok() {
            let cur_mon = unsafe { MonitorFromPoint(cur, MONITOR_DEFAULTTONULL) };
            if !cur_mon.is_null() {
                input.cursor_pt = ScreenPoint::new(cur.x, cur.y);
                input.has_cursor_pt = true;
                input.cursor_monitor_id = cur_mon as usize;
            }
        }

        if let Some(rc) = coord.tray().query_icon_rect() {
            let center = rc.center();
            let icon_mon = unsafe {
                MonitorFromPoint(
                    POINT {
                        x: center.x,
                        y: center.y,
                    },
                    MONITOR_DEFAULTTONULL,
                )
            };
            if !icon_mon.is_null() {
                input.icon_rect = rc;
                input.has_icon_rect = true;
                input.icon_monitor_id = icon_mon as usize;
            }
        }

        let resolved = resolve_tray_menu_anchor(&input);
        let anchor = resolved.anchor;
        let hmon = t3k_tray::resolve_monitor_for_tray_anchor_win32(anchor);
        let hmon_raw = hmon.0 as isize;
        let mut mi = MonitorInfoRaw {
            cb_size: std::mem::size_of::<MonitorInfoRaw>() as u32,
            rc_monitor: RectRaw {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            rc_work: RectRaw {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            dw_flags: 0,
        };
        if hmon_raw != 0 {
            let _ = unsafe {
                GetMonitorInfoW(
                    hmon.0,
                    (&mut mi as *mut MonitorInfoRaw).cast::<std::ffi::c_void>(),
                )
            };
        }
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        if hmon_raw != 0 {
            let _ = unsafe { GetDpiForMonitor(hmon_raw, 0, &mut dpi_x, &mut dpi_y) };
        }
        let scale = f64::from(dpi_x.max(96)) / 96.0;
        let invoker_dock = unsafe {
            WindowFromPoint(POINT {
                x: anchor.x,
                y: anchor.y,
            })
        };

        let payload = json!({
            "anchorX": anchor.x,
            "anchorY": anchor.y,
            "workLeft": mi.rc_work.left,
            "workTop": mi.rc_work.top,
            "workRight": mi.rc_work.right,
            "workBottom": mi.rc_work.bottom,
            "scale": scale,
            "invokerDockHwnd": invoker_dock.0 as isize as i64,
        });
        (anchor, payload)
    }
    #[cfg(not(windows))]
    {
        let pt = requested_pt.unwrap_or_default();
        let payload = super::build_tray_anchor_payload(pt.x, pt.y);
        (pt, payload)
    }
}

/// 统一处理托盘右键打开菜单：
/// 1. 按住 `VK_SHIFT` 直通原生 Win32 菜单；
/// 2. 否则尝试唤起 GPUI 托盘卡（附带完整 `invokerDockHwnd` 与工作区），失败则 0ms 平滑降级原生菜单。
pub(crate) fn handle_tray_context_menu_open(
    coord: &Arc<P1RuntimeCoordinator>,
    requested_pt: Option<ScreenPoint>,
) {
    let (anchor, payload) = resolve_tray_anchor_and_payload(coord, requested_pt);
    let shift_held = unsafe { (GetAsyncKeyState(VK_SHIFT_CODE) as u16 & 0x8000) != 0 };
    if shift_held {
        hide_gpui_tray_card_if_running(coord);
        show_native_tray_context_menu(coord, anchor);
        return;
    }

    let now = monotonic_ms();
    let _ = coord.check_and_recover_hung_resident(ResidentRole::GpuiHost, now);
    if coord
        .registry()
        .ensure_resident(
            ResidentRole::GpuiHost,
            Some(Arc::clone(coord.bridge())),
            None,
            false,
            now,
        )
        .is_ok()
    {
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
        if coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd("tray", "toggle", payload),
            OutboundPriority::ControlHigh,
        ) {
            let host_hwnd = coord.bound_hwnd_raw();
            if host_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(host_hwnd as *mut c_void)),
                        WM_NULL,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            return;
        }
    }

    // GPUI 不可用或管道未连通时 0ms 自动平滑降级 Windows 原生右键菜单
    show_native_tray_context_menu(coord, anchor);
}

fn is_zh_ui_language(coord: &P1RuntimeCoordinator) -> bool {
    let lang = coord
        .config_store()
        .get_value("/general/language")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "zh-CN".to_string());
    let low = lang.to_ascii_lowercase();
    low.is_empty() || low == "auto" || low.starts_with("zh")
}

/// 0ms 原生 Win32 `TrackPopupMenuEx` 托盘降级/Shift 直通菜单。
pub(crate) fn show_native_tray_context_menu(
    coord: &Arc<P1RuntimeCoordinator>,
    anchor: ScreenPoint,
) {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn CreatePopupMenu() -> *mut c_void;
            fn AppendMenuW(
                hmenu: *mut c_void,
                u_flags: u32,
                u_id_new_item: usize,
                lp_new_item: *const u16,
            ) -> i32;
            fn TrackPopupMenuEx(
                hmenu: *mut c_void,
                u_flags: u32,
                x: i32,
                y: i32,
                hwnd: *mut c_void,
                lptpm: *const c_void,
            ) -> u32;
            fn DestroyMenu(hmenu: *mut c_void) -> i32;
        }

        const MF_STRING: u32 = 0x0000_0000;
        const MF_SEPARATOR: u32 = 0x0000_0800;
        const TPM_LEFTALIGN: u32 = 0x0000;
        const TPM_TOPALIGN: u32 = 0x0000;
        const TPM_BOTTOMALIGN: u32 = 0x0020;
        const TPM_RIGHTBUTTON: u32 = 0x0002;
        const TPM_RETURNCMD: u32 = 0x0100;

        const ID_SETTINGS: usize = 1001;
        const ID_SCREENSHOT: usize = 1002;
        const ID_RECORDING: usize = 1003;
        const ID_SEARCH: usize = 1004;
        const ID_CLIPBOARD: usize = 1005;
        const ID_PAUSE_GESTURE: usize = 1006;
        const ID_RESTART_ELEVATED: usize = 1007;
        const ID_EXIT: usize = 1099;

        let hwnd_raw = coord.bound_hwnd_raw();
        if hwnd_raw == 0 {
            return;
        }
        let hmenu = unsafe { CreatePopupMenu() };
        if hmenu.is_null() {
            return;
        }

        let zh = is_zh_ui_language(coord);
        let tr = |cn: &str, en: &str| -> Vec<u16> {
            let s = if zh { cn } else { en };
            s.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let append_item = |id: usize, cn: &str, en: &str| {
            let label = tr(cn, en);
            unsafe {
                let _ = AppendMenuW(hmenu, MF_STRING, id, label.as_ptr());
            }
        };
        let append_sep = || unsafe {
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
        };

        append_item(ID_SETTINGS, "设置", "Settings");
        append_sep();
        append_item(ID_SCREENSHOT, "截图", "Capture");
        append_item(ID_RECORDING, "录屏", "Recording");
        append_item(ID_SEARCH, "文件搜索", "File Search");
        append_item(ID_CLIPBOARD, "历史剪贴板", "Clipboard History");
        append_sep();
        if coord.tray().is_gesture_paused() {
            append_item(ID_PAUSE_GESTURE, "恢复手势", "Resume Gesture");
        } else {
            append_item(ID_PAUSE_GESTURE, "暂停手势", "Pause Gesture");
        }
        if !crate::elevation::is_current_process_elevated() {
            append_sep();
            append_item(
                ID_RESTART_ELEVATED,
                "以管理员身份重启",
                "Restart as Administrator",
            );
        }
        append_sep();
        append_item(ID_EXIT, "退出 Tools3000", "Exit Tools3000");

        t3k_info!("呼出 Windows 原生托盘快捷菜单 (Shift直通/0ms自愈降级)");
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let (_, work_rect, _) = super::query_cursor_monitor_metrics();
        let open_down = should_tray_menu_open_downward(
            anchor,
            t3k_tray::ScreenRect::new(work_rect.0, work_rect.1, work_rect.2, work_rect.3),
        );
        let align_flag = if open_down {
            TPM_TOPALIGN
        } else {
            TPM_BOTTOMALIGN
        };
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let selected = unsafe {
            TrackPopupMenuEx(
                hmenu,
                TPM_LEFTALIGN | align_flag | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                anchor.x,
                anchor.y,
                hwnd.0,
                std::ptr::null(),
            )
        } as usize;
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);
        }

        let action = match selected {
            ID_SETTINGS => Some("openSettings"),
            ID_SCREENSHOT => Some("screenshot"),
            ID_RECORDING => Some("recording"),
            ID_SEARCH => Some("search"),
            ID_CLIPBOARD => Some("clipboard"),
            ID_PAUSE_GESTURE => Some("pauseGesture"),
            ID_RESTART_ELEVATED => Some("restartElevated"),
            ID_EXIT => Some("exit"),
            _ => None,
        };
        if let Some(act) = action {
            let _ = super::execute_tray_or_panel_action(coord, act, &json!({ "source": "nativeTrayMenu" }));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (coord, anchor);
    }
}

/// 统一处理托盘回调消息与 `TaskbarCreated` 重建事件：
/// - 双击判定采用系统真实 `GetDoubleClickTime()`（钳位 `[250, 800]ms`）；
/// - 触发设置或快捷功能前先隐藏已展开 GPUI 托盘卡，并在对应模块禁用时弹出提示 Toast；
/// - 右键按住 Shift 直通原生菜单，未按 Shift 时经多屏锚点解析下发 GPUI 并在不可用时 0ms 原生降级；
/// - 主题变化时同步重载托盘主题图标并广播视觉快照。
pub(crate) fn handle_tray_window_message_impl(
    coord: &Arc<P1RuntimeCoordinator>,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    let dbl_ms = t3k_tray::query_system_double_click_time_ms();
    let ev = coord
        .tray()
        .handle_window_message(msg, wparam, lparam, monotonic_ms(), dbl_ms);
    match ev {
        t3k_tray::TrayWindowEvent::Ignored => false,
        t3k_tray::TrayWindowEvent::TaskbarRecreated { .. } => {
            coord.refresh_tray_theme_icon();
            true
        }
        t3k_tray::TrayWindowEvent::Click(outcome) => {
            use t3k_tray::TrayClickOutcome;
            match outcome {
                TrayClickOutcome::OpenSettings => {
                    hide_gpui_tray_card_if_running(coord);
                    let _ = coord.registry().ensure_resident(
                        ResidentRole::GpuiHost,
                        Some(Arc::clone(coord.bridge())),
                        None,
                        false,
                        monotonic_ms(),
                    );
                    let _ = coord.registry().send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &HostEnvelope::cmd("settings", "show", json!({})),
                        OutboundPriority::ControlHigh,
                    );
                }
                TrayClickOutcome::TriggerQuickFeature(plan) => {
                    hide_gpui_tray_card_if_running(coord);
                    if let Some(disabled_msg) = disabled_notice_for_tray_feature(coord, plan.feature) {
                        show_host_toast_or_balloon(coord, disabled_msg);
                        return true;
                    }
                    let coord_bg = Arc::clone(coord);
                    let _ = coord.tray().dispatch_quick_feature_async(plan.feature, move |f| {
                        let action = match f {
                            TrayLeftClickFeature::Clipboard => "clipboard",
                            TrayLeftClickFeature::Search => "search",
                            TrayLeftClickFeature::Screenshot => "screenshot",
                            TrayLeftClickFeature::Recording => "recording",
                            TrayLeftClickFeature::Ocr => "ocr",
                            TrayLeftClickFeature::PinPaste => "pin_paste",
                            TrayLeftClickFeature::Translate => "translate",
                            TrayLeftClickFeature::PauseGesture => "pauseGesture",
                        };
                        let _ = super::execute_tray_or_panel_action(
                            &coord_bg,
                            action,
                            &json!({ "source": "trayLeftClick" }),
                        );
                    });
                }
                TrayClickOutcome::OpenContextMenu { requested_pt } => {
                    handle_tray_context_menu_open(coord, requested_pt);
                }
                TrayClickOutcome::RefreshTheme => {
                    coord.refresh_tray_theme_icon();
                    coord.publish_visual_snapshot_and_broadcast();
                }
                TrayClickOutcome::HideTrayCardOnly => {
                    hide_gpui_tray_card_if_running(coord);
                }
                TrayClickOutcome::None => {}
            }
            true
        }
    }
}

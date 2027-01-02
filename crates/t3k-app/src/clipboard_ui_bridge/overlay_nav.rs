//! 剪贴板原生悬浮面板纯策略、多屏混合 DPI 定位求解器、无焦点键盘导航 (`#560`)、
//! 无焦点悬停滚轮转发、窗外点击失焦守护与粘贴队列低级键盘钩子 (`overlay_nav.rs`)。
//!
//! 1:1 复刻 `main:src/ui/ClipboardPopupPolicy.h`、`main:src/ui/SlintClipboardWindow.cpp` 与
//! `main:src/clipboard/ClipboardManager.cpp::handlePasteQueueLowLevelKey`。

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::json;
use t3k_clipboard::ClipboardSettings;
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, TAG_INTERNAL_MOUSE,
    TAG_INTERNAL_PASTE_QUEUE, TAG_REMAPPER_OUTPUT,
};
use t3k_hooks::{
    KeyboardHookEvent, KeyboardSlotKind, MouseHookEvent, input_context_bits,
    suppress_alt_menu_activation,
};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GWL_EXSTYLE, GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowLongPtrW,
    GetWindowRect, IsChild, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SM_SWAPBUTTON,
    WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_EX_TRANSPARENT,
};

/// 与 GPUI `views/clipboard/win32_bridge.rs` 严格对齐的跨 UIPI 外部物理松手/取消/无焦修饰键唤醒消息（High-IL -> Medium-IL 放行）。
pub const WM_CLIP_EXTERNAL_POINTER_UP: u32 = WM_APP + 0x56;
pub const WM_CLIP_EXTERNAL_DRAG_CANCEL: u32 = WM_APP + 0x57;
pub const WM_CLIP_EXTERNAL_POINTER_MODS: u32 = WM_APP + 0x58;

const CLIP_EXT_MOD_SHIFT: usize = 0x0004;
const CLIP_EXT_MOD_CONTROL: usize = 0x0008;

#[inline]
fn sample_physical_pointer_mod_bits() -> usize {
    let mut bits = 0usize;
    unsafe {
        if (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0 {
            bits |= CLIP_EXT_MOD_SHIFT;
        }
        if (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0 {
            bits |= CLIP_EXT_MOD_CONTROL;
        }
    }
    bits
}

use super::{
    MonitorGeometry, bridge_ui_state, execute_paste_queue_next, hide_clipboard_window_and_mark,
    send_clipboard_cmd, stop_paste_queue_auto_fill, sync_paste_queue_state_everywhere,
};
use crate::clipboard_win32_focus::{
    active_clipboard_popup_hwnd, clear_no_activate_style_and_activate_foreground,
    is_clipboard_popup_hwnd, is_window_keyboard_focused, normalize_valid_target_hwnd,
    set_active_clipboard_popup_hwnd,
};
use crate::managed_registry::ResidentRole;
use crate::runtime_inbound::clipboard_toggle::find_clipboard_window_hwnd;
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

pub const MIN_WINDOW_WIDTH_DIP: i32 = 380;
pub const MIN_WINDOW_HEIGHT_DIP: i32 = 360;
pub const MAX_SINGLE_PANE_WIDTH_DIP: i32 = 1200;
pub const MIN_SPLIT_PANE_WIDTH_DIP: i32 = 560;
pub const NATIVE_DRAG_HIDE_GRACE_MS: u64 = 1200;
pub const PASTE_KEEP_OPEN_GRACE_MS: u64 = 1200;
pub const SHOW_DEACTIVATE_GUARD_MS: u64 = 200;
pub const INTERACTIVE_FOCUS_GRACE_MS: u64 = 350;

const MK_LBUTTON_FLAG: u16 = 0x0001;
const MK_SHIFT_FLAG: u16 = 0x0004;

// ── 1. 多屏混合 DPI 定位求解器 & 尺寸持久化策略 (#159 / #453 / #518 / #521 / #553) ──

#[inline]
pub const fn is_effective_single_pane_mode(show_preview_pane: bool, minimal_mode: bool) -> bool {
    !show_preview_pane || minimal_mode
}

#[inline]
pub fn effective_width_dip_for_mode(
    show_preview_pane: bool,
    minimal_mode: bool,
    single_pane_width_dip: i32,
    split_pane_width_dip: i32,
) -> i32 {
    if is_effective_single_pane_mode(show_preview_pane, minimal_mode) {
        single_pane_width_dip.clamp(MIN_WINDOW_WIDTH_DIP, MAX_SINGLE_PANE_WIDTH_DIP)
    } else {
        split_pane_width_dip.clamp(MIN_SPLIT_PANE_WIDTH_DIP, 2400)
    }
}

/// 1:1 复刻 `ClipboardPopupPolicy::resolveEffectiveWidthDip`（#159 + #518 + #553）。
pub fn resolve_effective_width_dip(cfg: &ClipboardSettings) -> i32 {
    let clamped_w = cfg.window_width_dip.clamp(MIN_WINDOW_WIDTH_DIP, 2400);
    if cfg.lock_window_bounds {
        return clamped_w;
    }
    let is_single = is_effective_single_pane_mode(cfg.show_preview_pane, cfg.minimal_mode);
    let mode_w = effective_width_dip_for_mode(
        cfg.show_preview_pane,
        cfg.minimal_mode,
        cfg.single_pane_width_dip,
        cfg.split_pane_width_dip,
    );
    if clamped_w == mode_w {
        return mode_w;
    }
    if is_single {
        if cfg.single_pane_width_dip == MAX_SINGLE_PANE_WIDTH_DIP
            && clamped_w > MAX_SINGLE_PANE_WIDTH_DIP
        {
            return clamped_w;
        }
        let other_split = cfg.split_pane_width_dip.clamp(MIN_SPLIT_PANE_WIDTH_DIP, 2400);
        if clamped_w == other_split && other_split != mode_w {
            return mode_w;
        }
        return clamped_w;
    }
    if cfg.split_pane_width_dip == MIN_SPLIT_PANE_WIDTH_DIP && clamped_w < MIN_SPLIT_PANE_WIDTH_DIP
    {
        return clamped_w;
    }
    let other_single = cfg
        .single_pane_width_dip
        .clamp(MIN_WINDOW_WIDTH_DIP, MAX_SINGLE_PANE_WIDTH_DIP);
    if clamped_w == other_single && other_single != mode_w {
        return mode_w;
    }
    clamped_w
}

/// 交互拖拽缩放尺寸持久化策略（选项 A：位置与尺寸正交解耦）：
/// 只要未勾选「锁定窗口位置与尺寸 (`lock_window_bounds`)」，无论弹出位置模式是
/// `follow_mouse` / `center` / `remember_last` / `fixed`，均自动记住用户亲手拉出的单/双栏宽高。
#[inline]
pub fn should_persist_interactive_resize(_window_position_mode: &str, lock_window_bounds: bool) -> bool {
    !lock_window_bounds
}

#[derive(Debug, Clone)]
pub struct PlacementInput {
    pub mode: String,
    pub width_dip: i32,
    pub height_dip: i32,
    pub has_anchor: bool,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_rel_x: f64,
    pub anchor_rel_y: f64,
    pub anchor_monitor_device: String,
    pub has_cursor_pos: bool,
    pub cursor_x: i32,
    pub cursor_y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPlacement {
    pub rect: (i32, i32, i32, i32),
    pub target_dpi: u32,
    pub target_monitor_device: String,
    pub used_fallback_monitor: bool,
}

fn scale_metric(dip: i32, scale: f32) -> i32 {
    ((dip as f32) * scale).round() as i32
}

fn dist_sq_to_rect(px: i32, py: i32, r: (i32, i32, i32, i32)) -> i64 {
    let dx = if px < r.0 {
        i64::from(r.0) - i64::from(px)
    } else if px >= r.2 {
        i64::from(px) - i64::from(r.2) + 1
    } else {
        0
    };
    let dy = if py < r.1 {
        i64::from(r.1) - i64::from(py)
    } else if py >= r.3 {
        i64::from(py) - i64::from(r.3) + 1
    } else {
        0
    };
    dx * dx + dy * dy
}

/// 1:1 复刻 `ClipboardPopupPolicy::resolveTargetPlacement`：
/// - `follow_mouse`：优先光标右下方 `(12, 16)` 展开，触边智能翻转并严密钳制于工作区；
/// - `center`：当前活动显示器黄金视区 `((workW-w)/2, (workH-h)*0.38)`；
/// - `remember_last` / `fixed`：优先匹配 `anchor_monitor_device`，拔副屏按 `relX`/`relY` 回退主屏；无设备名时按坐标反查最近屏。
pub fn resolve_target_placement(
    input: &PlacementInput,
    monitors: &[MonitorGeometry],
    active_monitor_device: &str,
) -> ResolvedPlacement {
    if monitors.is_empty() {
        let w = input.width_dip.clamp(MIN_WINDOW_WIDTH_DIP, 2400);
        let h = input.height_dip.clamp(MIN_WINDOW_HEIGHT_DIP, 1600);
        return ResolvedPlacement {
            rect: (100, 100, 100 + w, 100 + h),
            target_dpi: 96,
            target_monitor_device: String::new(),
            used_fallback_monitor: false,
        };
    }

    let find_by_device = |dev: &str| -> Option<&MonitorGeometry> {
        if dev.is_empty() {
            return None;
        }
        monitors
            .iter()
            .find(|m| m.device_name.eq_ignore_ascii_case(dev))
    };
    let find_primary = || -> &MonitorGeometry {
        monitors
            .iter()
            .find(|m| m.is_primary)
            .unwrap_or(&monitors[0])
    };
    let find_containing = |px: i32, py: i32| -> Option<&MonitorGeometry> {
        monitors
            .iter()
            .find(|m| px >= m.work_area.0 && px < m.work_area.2 && py >= m.work_area.1 && py < m.work_area.3)
    };
    let find_nearest = |px: i32, py: i32| -> &MonitorGeometry {
        monitors
            .iter()
            .min_by_key(|m| dist_sq_to_rect(px, py, m.work_area))
            .unwrap_or(&monitors[0])
    };

    let active_by_dev = find_by_device(active_monitor_device);
    let active_mon = active_by_dev.unwrap_or_else(find_primary);

    let is_follow_mouse = input.mode == "follow_mouse";
    let use_cursor_placement = is_follow_mouse && input.has_cursor_pos;
    let use_saved_anchor =
        (input.mode == "fixed" || input.mode == "remember_last") && input.has_anchor;

    let mut used_fallback_monitor = false;
    let mut exact_monitor_found = false;

    let target_mon: &MonitorGeometry = if use_cursor_placement {
        if let Some(hit) = find_containing(input.cursor_x, input.cursor_y) {
            hit
        } else if let Some(active) = active_by_dev
            && dist_sq_to_rect(input.cursor_x, input.cursor_y, active.work_area) <= 200 * 200
        {
            active
        } else {
            find_nearest(input.cursor_x, input.cursor_y)
        }
    } else if use_saved_anchor {
        if !input.anchor_monitor_device.is_empty() {
            if let Some(by_dev) = find_by_device(&input.anchor_monitor_device) {
                exact_monitor_found = true;
                by_dev
            } else {
                used_fallback_monitor = true;
                find_primary()
            }
        } else if let Some(hit) = find_containing(input.anchor_x, input.anchor_y) {
            exact_monitor_found = true;
            hit
        } else {
            exact_monitor_found = true;
            find_nearest(input.anchor_x, input.anchor_y)
        }
    } else {
        active_mon
    };

    let work = target_mon.work_area;
    let dpi = target_mon.dpi.max(72);
    let scale = (dpi as f32) / 96.0;
    let min_w = scale_metric(MIN_WINDOW_WIDTH_DIP, scale);
    let min_h = scale_metric(MIN_WINDOW_HEIGHT_DIP, scale);
    let work_w = (work.2 - work.0).max(min_w);
    let work_h = (work.3 - work.1).max(min_h);

    let desired_w = input.width_dip.clamp(MIN_WINDOW_WIDTH_DIP, 2400);
    let desired_h = input.height_dip.clamp(MIN_WINDOW_HEIGHT_DIP, 1600);
    let mut target_w = scale_metric(desired_w, scale).clamp(min_w, work_w);
    let mut target_h = scale_metric(desired_h, scale).clamp(min_h, work_h);

    let (x, y) = if use_cursor_placement {
        let pad = scale_metric(8, scale);
        let off_x = scale_metric(12, scale);
        let off_y = scale_metric(16, scale);
        let safe_l = if work_w > target_w + pad * 2 { work.0 + pad } else { work.0 };
        let safe_r = if work_w > target_w + pad * 2 { work.2 - pad } else { work.2 };
        let safe_t = if work_h > target_h + pad * 2 { work.1 + pad } else { work.1 };
        let safe_b = if work_h > target_h + pad * 2 { work.3 - pad } else { work.3 };
        let max_l = (safe_r - target_w).max(work.0);
        let max_t = (safe_b - target_h).max(work.1);

        let pref_x = input.cursor_x + off_x;
        let rx = if pref_x >= safe_l && pref_x + target_w <= safe_r {
            pref_x
        } else if input.cursor_x - off_x - target_w >= safe_l && input.cursor_x - off_x <= safe_r {
            input.cursor_x - off_x - target_w
        } else {
            pref_x.clamp(safe_l, max_l)
        };

        let pref_y = input.cursor_y + off_y;
        let ry = if pref_y >= safe_t && pref_y + target_h <= safe_b {
            pref_y
        } else if input.cursor_y - off_y - target_h >= safe_t && input.cursor_y - off_y <= safe_b {
            input.cursor_y - off_y - target_h
        } else {
            pref_y.clamp(safe_t, max_t)
        };

        (
            rx.clamp(work.0, (work.2 - target_w).max(work.0)),
            ry.clamp(work.1, (work.3 - target_h).max(work.1)),
        )
    } else if !use_saved_anchor {
        let max_cw = (work_w - 32).max(min_w);
        let max_ch = (work_h - 32).max(min_h);
        target_w = target_w.min(max_cw);
        target_h = target_h.min(max_ch);
        let cx = work.0 + (work_w - target_w) / 2;
        let cy = work.1 + (((work_h - target_h) as f64) * 0.38) as i32;
        (cx, cy)
    } else if exact_monitor_found {
        (
            input.anchor_x.clamp(work.0, (work.2 - target_w).max(work.0)),
            input.anchor_y.clamp(work.1, (work.3 - target_h).max(work.1)),
        )
    } else {
        let rel_x = input.anchor_rel_x.clamp(0.0, 1.0);
        let rel_y = input.anchor_rel_y.clamp(0.0, 1.0);
        let fx = work.0 + (((work_w - target_w) as f64) * rel_x).round() as i32;
        let fy = work.1 + (((work_h - target_h) as f64) * rel_y).round() as i32;
        (
            fx.clamp(work.0, (work.2 - target_w).max(work.0)),
            fy.clamp(work.1, (work.3 - target_h).max(work.1)),
        )
    };

    ResolvedPlacement {
        rect: (x, y, x + target_w, y + target_h),
        target_dpi: dpi,
        target_monitor_device: target_mon.device_name.clone(),
        used_fallback_monitor,
    }
}

// ── 2. 失焦隐藏 / 贴图隐藏 / 窗外点击隐藏纯策略 ──

#[allow(clippy::too_many_arguments)]
#[inline]
pub const fn should_auto_hide_on_deactivate(
    visible: bool,
    pending_reveal: bool,
    pinned: bool,
    in_size_move: bool,
    in_native_drag: bool,
    in_modal_dialog: bool,
    now_ms: u64,
    show_ms: u64,
    last_native_drag_end_ms: u64,
    drag_session_hold: bool,
    hide_on_blur_enabled: bool,
    last_paste_keep_open_ms: u64,
) -> bool {
    if !hide_on_blur_enabled
        || !visible
        || pending_reveal
        || pinned
        || in_size_move
        || in_native_drag
        || in_modal_dialog
        || drag_session_hold
    {
        return false;
    }
    if show_ms != 0 && now_ms >= show_ms && (now_ms - show_ms) <= SHOW_DEACTIVATE_GUARD_MS {
        return false;
    }
    if last_native_drag_end_ms != 0
        && now_ms >= last_native_drag_end_ms
        && (now_ms - last_native_drag_end_ms) < NATIVE_DRAG_HIDE_GRACE_MS
    {
        return false;
    }
    if last_paste_keep_open_ms != 0
        && now_ms >= last_paste_keep_open_ms
        && (now_ms - last_paste_keep_open_ms) < PASTE_KEEP_OPEN_GRACE_MS
    {
        return false;
    }
    true
}

/// 1:1 复刻 `ClipboardPopupPolicy::shouldHideClipboardAfterPin` (#472)。
#[inline]
pub const fn should_hide_clipboard_after_pin(
    hide_on_pin: bool,
    window_pinned: bool,
    auto_ocr: bool,
    auto_translate: bool,
) -> bool {
    if window_pinned {
        return false;
    }
    if auto_ocr || auto_translate {
        return true;
    }
    hide_on_pin
}

/// 1:1 复刻 `ClipboardPopupPolicy::shouldTriggerOutsideClickHideCheck` (#117)。
#[inline]
pub const fn should_trigger_outside_click_hide_check(
    visible: bool,
    is_mouse_button_down: bool,
    point_inside_window: bool,
    focus_activated: bool,
    foreground_matches_self: bool,
) -> bool {
    if !visible || !is_mouse_button_down || point_inside_window {
        return false;
    }
    !focus_activated || !foreground_matches_self
}

// ── 3. 无焦点悬浮态键盘导航 + #560 礼貌退让门闩 ──

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayNavCommand {
    pub nav_key: &'static str,
    pub digit: i32,
    pub need_interactive_focus: bool,
    pub suppress_alt_menu: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayNavKeyDownDecision {
    pub consume: bool,
    pub next_armed: bool,
    pub command: Option<OverlayNavCommand>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKeyboardNavArmTransition {
    Keep,
    Arm,
    Disarm,
}

const fn is_pure_modifier_or_lock_key(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0xA0 | 0xA1 | 0x11 | 0xA2 | 0xA3 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C | 0x14 | 0x90 | 0x91
    )
}

pub const fn should_disarm_overlay_keyboard_nav_on_key_down(
    vk: u32,
    ctrl: bool,
    alt: bool,
    win: bool,
) -> bool {
    if ctrl || alt || win || is_pure_modifier_or_lock_key(vk) {
        return false;
    }
    if (vk >= b'A' as u32 && vk <= b'Z' as u32) || (vk >= b'0' as u32 && vk <= b'9' as u32) {
        return true;
    }
    if vk >= 0x60 && vk <= 0x6F {
        return true;
    }
    if (vk >= 0xBA && vk <= 0xC0) || (vk >= 0xDB && vk <= 0xDF) || vk == 0xE2 {
        return true;
    }
    matches!(
        vk,
        0x20 | 0x08 | 0x09 | 0x25 | 0x27 | 0x2D | 0x2E | 0x24 | 0x23 | 0xE5 | 0xE7
    )
}

pub const fn resolve_overlay_nav_command(
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    pinned: bool,
) -> Option<OverlayNavCommand> {
    if win {
        return None;
    }
    if !ctrl && !alt && !shift && vk == 0x1B {
        return Some(OverlayNavCommand {
            nav_key: "Escape",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !ctrl && !alt && (vk == 0x26 || vk == 0x28) {
        return Some(OverlayNavCommand {
            nav_key: if vk == 0x26 { "ArrowUp" } else { "ArrowDown" },
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !ctrl && !alt && !shift && (vk == 0x21 || vk == 0x22) {
        return Some(OverlayNavCommand {
            nav_key: if vk == 0x21 { "PageUp" } else { "PageDown" },
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !ctrl && !alt && vk == 0x0D {
        return Some(OverlayNavCommand {
            nav_key: "Enter",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !ctrl && !alt && !shift && vk == 0x71 {
        return Some(OverlayNavCommand {
            nav_key: "EditNote",
            digit: 0,
            need_interactive_focus: true,
            suppress_alt_menu: false,
        });
    }
    if ctrl && !alt && !shift && vk == b'F' as u32 {
        return Some(OverlayNavCommand {
            nav_key: "FocusSearch",
            digit: 0,
            need_interactive_focus: true,
            suppress_alt_menu: false,
        });
    }
    if ctrl && !alt && !shift && vk == b'P' as u32 {
        return Some(OverlayNavCommand {
            nav_key: "TogglePin",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if alt && !ctrl && !shift && matches!(vk, 0x26 | 0x28 | 0x24) {
        let nav_key = match vk {
            0x26 => "PinMoveUp",
            0x28 => "PinMoveDown",
            _ => "PinMoveTop",
        };
        return Some(OverlayNavCommand {
            nav_key,
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: true,
        });
    }
    if alt && !ctrl && ((vk >= b'1' as u32 && vk <= b'9' as u32) || (vk >= 0x61 && vk <= 0x69)) {
        let digit = if vk >= b'1' as u32 && vk <= b'9' as u32 {
            (vk - b'0' as u32) as i32
        } else {
            (vk - 0x60) as i32
        };
        return Some(OverlayNavCommand {
            nav_key: "AltDigit",
            digit,
            need_interactive_focus: false,
            suppress_alt_menu: true,
        });
    }
    if !pinned && !ctrl && !alt && !shift && vk == 0x24 {
        return Some(OverlayNavCommand {
            nav_key: "Home",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !pinned && !ctrl && !alt && !shift && vk == 0x23 {
        return Some(OverlayNavCommand {
            nav_key: "End",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !pinned && !ctrl && !alt && !shift && vk == 0x2E {
        return Some(OverlayNavCommand {
            nav_key: "Delete",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if !pinned && ctrl && !alt && !shift && vk == b'A' as u32 {
        return Some(OverlayNavCommand {
            nav_key: "SelectAll",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub const fn evaluate_overlay_nav_key_down(
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    pinned: bool,
    undo_toast_active: bool,
    armed: bool,
    has_active_preview_image: bool,
) -> OverlayNavKeyDownDecision {
    if !armed {
        return OverlayNavKeyDownDecision {
            consume: false,
            next_armed: false,
            command: None,
        };
    }
    let mut cmd = resolve_overlay_nav_command(vk, ctrl, alt, shift, win, pinned);
    if cmd.is_none()
        && has_active_preview_image
        && !ctrl
        && !alt
        && !shift
        && !win
        && vk == 0x20
    {
        cmd = Some(OverlayNavCommand {
            nav_key: "Space",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if cmd.is_none() && undo_toast_active && ctrl && !alt && !shift && !win && vk == b'Z' as u32 {
        cmd = Some(OverlayNavCommand {
            nav_key: "UndoTrash",
            digit: 0,
            need_interactive_focus: false,
            suppress_alt_menu: false,
        });
    }
    if cmd.is_some() {
        return OverlayNavKeyDownDecision {
            consume: true,
            next_armed: true,
            command: cmd,
        };
    }
    let disarm = should_disarm_overlay_keyboard_nav_on_key_down(vk, ctrl, alt, win);
    OverlayNavKeyDownDecision {
        consume: false,
        next_armed: !disarm,
        command: None,
    }
}

pub const fn resolve_overlay_keyboard_nav_transition_on_mouse_down(
    visible: bool,
    is_mouse_button_down: bool,
    point_inside_window: bool,
    in_native_drag: bool,
    in_size_move: bool,
) -> OverlayKeyboardNavArmTransition {
    if !visible || !is_mouse_button_down || in_native_drag || in_size_move {
        return OverlayKeyboardNavArmTransition::Keep;
    }
    if point_inside_window {
        OverlayKeyboardNavArmTransition::Arm
    } else {
        OverlayKeyboardNavArmTransition::Disarm
    }
}

pub fn should_rearm_overlay_keyboard_nav_on_ui_action(action: &str) -> bool {
    // 注意：`requestFocus` / `requestInteractiveFocus` 明确表示进入交互打字态，
    // 绝不可重新武装无焦点导航钩子，否则会与搜索框/备注框/编辑框抢截按键。
    matches!(
        action,
        "pasteItem"
            | "pasteItemsBatch"
            | "pasteItems"
            | "mergePaste"
            | "togglePin"
            | "movePinnedItem"
            | "reorderPinnedItem"
            | "deleteItem"
            | "deleteItems"
            | "clearHistory"
            | "updateHidePinned"
            | "setListDensity"
            | "resolveDensityScopeHint"
            | "setShowPreviewPane"
            | "setMinimalMode"
            | "setWindowPinned"
            | "toggleMaximize"
            | "toggleFixedPlacement"
            | "splitRatioChanged"
            | "createGroup"
            | "renameGroup"
            | "deleteGroup"
            | "setItemsGroup"
            | "pinItem"
            | "pinScreen"
            | "setItemNote"
            | "updateItemText"
            | "copyRawText"
            | "queryTrash"
            | "exitTrashMode"
            | "restoreTrashItems"
            | "restoreAllTrash"
            | "purgeTrashItems"
            | "emptyTrash"
            | "queueToggleRecord"
            | "queueEnqueueIds"
            | "enqueueQueue"
            | "queue"
            | "queueEnqueueSplitLines"
            | "queueStepBack"
            | "queueSkipNext"
            | "queueJumpTo"
            | "queueRemoveItem"
            | "queueMoveItem"
            | "queueSetLoopMode"
            | "queueClear"
    )
}

/// 纯策略：在剪贴板窗内点击鼠标时，是否应重新武装无焦点键盘导航钩子。
/// 若面板已处于交互打字态、已位于前景或处于请求交互获焦的过渡宽限期内，必须保持解除武装。
#[inline]
pub const fn should_rearm_nav_on_inside_click(
    focused: bool,
    fg_matches_self: bool,
    interactive_focus_grace_active: bool,
) -> bool {
    !focused && !fg_matches_self && !interactive_focus_grace_active
}

/// 纯策略：在 `handle_overlay_nav_keyboard_event` 中是否应触发 `#317` `focused` 漂移自愈。
/// 在请求交互获焦的过渡宽限期内严禁误判漂移回退，确保首击字母/Esc 直接送达输入框。
#[inline]
pub const fn should_self_heal_focused_drift(
    focused: bool,
    fg_matches_self: bool,
    interactive_focus_grace_active: bool,
) -> bool {
    focused && !fg_matches_self && !interactive_focus_grace_active
}

/// 纯策略：首帧尚未收到 P2 `typingZonesChanged` 时，基于剪贴板物理宽高与 DPI 计算保守的顶栏搜索框热区，
/// 严密避开左侧图标标题与右侧置顶/最大化/关闭控制按钮，确保冷开首帧点击搜索框也能于 T=0ms 预触发高权限激活。
pub fn compute_fallback_search_rect_physical(
    win_w: i32,
    win_h: i32,
    dpi: u32,
) -> (i32, i32, i32, i32) {
    if win_w < 240 || win_h < 120 {
        return (0, 0, 0, 0);
    }
    let scale = (dpi.max(96) as f32) / 96.0;
    let l = ((92.0 * scale).round() as i32).min(win_w / 3);
    let r = (win_w - (248.0 * scale).round() as i32).max(l + (48.0 * scale).round() as i32);
    let t = (8.0 * scale).round() as i32;
    let b = (48.0 * scale).round() as i32;
    (l.max(0), t.max(0), r.min(win_w), b.min(win_h))
}

/// 纯策略：判定剪贴板客户区物理坐标 `(client_x, client_y)` 是否命中交互打字/划词热区
/// （顶栏搜索框 ±4px、右侧只读文本划词区 ±2px 或模态编辑态）。
#[allow(clippy::too_many_arguments)]
pub fn is_client_point_in_typing_zones(
    client_x: i32,
    client_y: i32,
    search_rect: (i32, i32, i32, i32),
    detail_rect: (i32, i32, i32, i32),
    modal_typing_active: bool,
    win_w: i32,
    win_h: i32,
    dpi: u32,
) -> bool {
    if modal_typing_active {
        return true;
    }
    let eff_search = if search_rect.2 > search_rect.0 && search_rect.3 > search_rect.1 {
        search_rect
    } else {
        compute_fallback_search_rect_physical(win_w, win_h, dpi)
    };
    if eff_search.2 > eff_search.0 && eff_search.3 > eff_search.1 {
        const TOL: i32 = 4;
        if client_x >= eff_search.0.saturating_sub(TOL)
            && client_x <= eff_search.2.saturating_add(TOL)
            && client_y >= eff_search.1.saturating_sub(TOL)
            && client_y <= eff_search.3.saturating_add(TOL)
        {
            return true;
        }
    }
    if detail_rect.2 > detail_rect.0 && detail_rect.3 > detail_rect.1 {
        const DETAIL_TOL: i32 = 2;
        if client_x >= detail_rect.0.saturating_sub(DETAIL_TOL)
            && client_x <= detail_rect.2.saturating_add(DETAIL_TOL)
            && client_y >= detail_rect.1.saturating_sub(DETAIL_TOL)
            && client_y <= detail_rect.3.saturating_add(DETAIL_TOL)
        {
            return true;
        }
    }
    false
}

/// 纯策略：Post-MouseUp 确定性焦点校验闭环终止判据：
/// - 只要尚未拿到 Win32 前台与键盘焦点 (`!focused_now`)，必须继续校验重试；
/// - 只要物理主键仍处于按下态 (`primary_mouse_down`)，严禁提前结束校验，防止左键松手 / `ReleaseCapture` 后焦点回弹至后台靶窗；
/// - 仅当鼠标已松开且至少在松手后完成一次确认 (`verified_after_release`) 时，才收敛退出。
#[inline]
pub const fn should_continue_focus_verification(
    focused_now: bool,
    primary_mouse_down: bool,
    verified_after_release: bool,
) -> bool {
    !focused_now || primary_mouse_down || !verified_after_release
}

// ── 4. 无焦点悬停滚轮纯策略 ──

#[allow(clippy::too_many_arguments)]
#[inline]
pub const fn should_forward_hover_wheel_to_popup(
    visible: bool,
    has_valid_hwnd: bool,
    in_size_move: bool,
    in_native_drag: bool,
    foreground_matches_self: bool,
    point_unoccluded_on_popup: bool,
    blocked_modifier_down: bool,
    mouse_gesture_button_down: bool,
) -> bool {
    if !visible || !has_valid_hwnd || in_size_move || in_native_drag {
        return false;
    }
    if foreground_matches_self || blocked_modifier_down || mouse_gesture_button_down {
        return false;
    }
    point_unoccluded_on_popup
}

#[inline]
pub const fn build_wheel_forward_wparam(
    mouse_data: u32,
    shift_down: bool,
    left_button_down: bool,
) -> usize {
    let delta_bits = (mouse_data >> 16) & 0xFFFF;
    let mut key_flags = 0u32;
    if shift_down {
        key_flags |= MK_SHIFT_FLAG as u32;
    }
    if left_button_down {
        key_flags |= MK_LBUTTON_FLAG as u32;
    }
    ((delta_bits << 16) | key_flags) as usize
}

#[inline]
pub const fn build_wheel_forward_lparam(x: i32, y: i32) -> isize {
    let lo = (x as i16 as u16) as u32;
    let hi = (y as i16 as u16) as u32;
    (lo | (hi << 16)) as i32 as isize
}

fn is_point_unoccluded_on_window(hwnd: HWND, pt: POINT) -> bool {
    let mut cur = unsafe { GetWindow(hwnd, GW_HWNDPREV) }.ok();
    for _ in 0..128 {
        let Some(prev) = cur else {
            break;
        };
        if prev != hwnd
            && !unsafe { IsChild(hwnd, prev).as_bool() }
            && unsafe { IsWindowVisible(prev).as_bool() && !IsIconic(prev).as_bool() }
        {
            let ex = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) } as u32;
            if (ex & WS_EX_TRANSPARENT.0) == 0 {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(prev, &mut rc) }.is_ok()
                    && (rc.right - rc.left) > 4
                    && (rc.bottom - rc.top) > 4
                    && pt.x >= rc.left
                    && pt.x < rc.right
                    && pt.y >= rc.top
                    && pt.y < rc.bottom
                {
                    return false;
                }
            }
        }
        cur = unsafe { GetWindow(prev, GW_HWNDPREV) }.ok();
    }
    true
}

// ── 5. 运行期原子状态 & 钩子接线（无焦点导航 + 粘贴队列 Ctrl+V/Esc + 悬停滚轮 + 窗外点击隐藏） ──

struct OverlayHookRuntime {
    keyboard_nav_armed: AtomicBool,
    undo_toast_deadline_ms: AtomicU64,
    interactive_focus_grace_until_ms: AtomicU64,
    focus_request_gen: AtomicU64,
    search_rect_left: AtomicI32,
    search_rect_top: AtomicI32,
    search_rect_right: AtomicI32,
    search_rect_bottom: AtomicI32,
    detail_rect_left: AtomicI32,
    detail_rect_top: AtomicI32,
    detail_rect_right: AtomicI32,
    detail_rect_bottom: AtomicI32,
    modal_typing_active: AtomicBool,
    consumed_nav_vks: Mutex<HashSet<u32>>,
    hijacked_ctrl_v_down: AtomicBool,
    hijacked_esc_down: AtomicBool,
}

fn overlay_hook_runtime() -> &'static OverlayHookRuntime {
    static RT: OnceLock<OverlayHookRuntime> = OnceLock::new();
    RT.get_or_init(|| OverlayHookRuntime {
        keyboard_nav_armed: AtomicBool::new(false),
        undo_toast_deadline_ms: AtomicU64::new(0),
        interactive_focus_grace_until_ms: AtomicU64::new(0),
        focus_request_gen: AtomicU64::new(0),
        search_rect_left: AtomicI32::new(0),
        search_rect_top: AtomicI32::new(0),
        search_rect_right: AtomicI32::new(0),
        search_rect_bottom: AtomicI32::new(0),
        detail_rect_left: AtomicI32::new(0),
        detail_rect_top: AtomicI32::new(0),
        detail_rect_right: AtomicI32::new(0),
        detail_rect_bottom: AtomicI32::new(0),
        modal_typing_active: AtomicBool::new(false),
        consumed_nav_vks: Mutex::new(HashSet::new()),
        hijacked_ctrl_v_down: AtomicBool::new(false),
        hijacked_esc_down: AtomicBool::new(false),
    })
}

/// 缓存 P2 上报的打字/划词物理热区，供 `WH_MOUSE_LL` 在 T=0ms 零阻塞预协同高权限激活。
pub fn update_cached_typing_zones(
    search_rect: (i32, i32, i32, i32),
    detail_rect: (i32, i32, i32, i32),
    modal_typing_active: bool,
) {
    let rt = overlay_hook_runtime();
    rt.search_rect_left.store(search_rect.0, Ordering::Release);
    rt.search_rect_top.store(search_rect.1, Ordering::Release);
    rt.search_rect_right.store(search_rect.2, Ordering::Release);
    rt.search_rect_bottom.store(search_rect.3, Ordering::Release);
    rt.detail_rect_left.store(detail_rect.0, Ordering::Release);
    rt.detail_rect_top.store(detail_rect.1, Ordering::Release);
    rt.detail_rect_right.store(detail_rect.2, Ordering::Release);
    rt.detail_rect_bottom.store(detail_rect.3, Ordering::Release);
    rt.modal_typing_active
        .store(modal_typing_active, Ordering::Release);
}

pub fn clear_cached_modal_typing() {
    overlay_hook_runtime()
        .modal_typing_active
        .store(false, Ordering::Release);
}

/// 推进焦点请求代际，立即作废所有尚未结束的后台焦点校验线程（隐藏或切回无焦悬浮态时调用）。
pub fn invalidate_pending_focus_requests() {
    overlay_hook_runtime()
        .focus_request_gen
        .fetch_add(1, Ordering::AcqRel);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedTypingZones {
    search_rect: (i32, i32, i32, i32),
    detail_rect: (i32, i32, i32, i32),
    modal_typing_active: bool,
}

fn read_cached_typing_zones() -> CachedTypingZones {
    let rt = overlay_hook_runtime();
    CachedTypingZones {
        search_rect: (
            rt.search_rect_left.load(Ordering::Acquire),
            rt.search_rect_top.load(Ordering::Acquire),
            rt.search_rect_right.load(Ordering::Acquire),
            rt.search_rect_bottom.load(Ordering::Acquire),
        ),
        detail_rect: (
            rt.detail_rect_left.load(Ordering::Acquire),
            rt.detail_rect_top.load(Ordering::Acquire),
            rt.detail_rect_right.load(Ordering::Acquire),
            rt.detail_rect_bottom.load(Ordering::Acquire),
        ),
        modal_typing_active: rt.modal_typing_active.load(Ordering::Acquire),
    }
}

#[inline]
fn is_primary_mouse_button_down_async() -> bool {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let primary_vk = if swapped { VK_RBUTTON } else { VK_LBUTTON };
    is_vk_down_async(primary_vk)
}

pub fn set_keyboard_nav_armed(armed: bool) {
    overlay_hook_runtime()
        .keyboard_nav_armed
        .store(armed, Ordering::Release);
}

pub fn is_keyboard_nav_armed() -> bool {
    overlay_hook_runtime()
        .keyboard_nav_armed
        .load(Ordering::Acquire)
}

pub fn arm_interactive_focus_grace(duration_ms: u64) {
    let deadline = if duration_ms == 0 {
        0
    } else {
        monotonic_ms().saturating_add(duration_ms)
    };
    overlay_hook_runtime()
        .interactive_focus_grace_until_ms
        .store(deadline, Ordering::Release);
}

pub fn is_interactive_focus_grace_active(now_ms: u64) -> bool {
    let deadline = overlay_hook_runtime()
        .interactive_focus_grace_until_ms
        .load(Ordering::Acquire);
    deadline > 0 && now_ms < deadline
}

pub fn interactive_focus_grace_remaining_ms(now_ms: u64) -> u64 {
    let deadline = overlay_hook_runtime()
        .interactive_focus_grace_until_ms
        .load(Ordering::Acquire);
    deadline.saturating_sub(now_ms)
}

pub fn clear_consumed_nav_vks() {
    if let Ok(mut set) = overlay_hook_runtime().consumed_nav_vks.lock() {
        set.clear();
    }
}

pub fn arm_undo_toast_deadline(duration_ms: u64) {
    let deadline = if duration_ms == 0 {
        0
    } else {
        monotonic_ms().saturating_add(duration_ms)
    };
    overlay_hook_runtime()
        .undo_toast_deadline_ms
        .store(deadline, Ordering::Release);
}

pub fn reset_paste_queue_hijack_flags() {
    let rt = overlay_hook_runtime();
    rt.hijacked_ctrl_v_down.store(false, Ordering::Release);
    rt.hijacked_esc_down.store(false, Ordering::Release);
}

/// 刷新缓存的剪贴板 HWND，并顺带将可见窗口外部前景切换同步到 `previous_foreground_hwnd` + `#560` 门闩。
pub fn poll_clipboard_foreground_sync(coord: &P1RuntimeCoordinator) {
    let gpui_pid = coord.registry().resident_pid(ResidentRole::GpuiHost);
    let clip_hwnd = find_clipboard_window_hwnd(gpui_pid);
    let clip_raw = clip_hwnd.map_or(0, |h| h.0 as isize);
    crate::clipboard_win32_focus::set_active_clipboard_popup_hwnd(clip_raw);

    let (visible, in_size_move, in_native_drag) = bridge_ui_state()
        .lock()
        .map(|g| (g.visible, g.in_size_move, g.in_native_drag))
        .unwrap_or((false, false, false));
    if !visible || in_size_move || in_native_drag {
        return;
    }

    let fg = unsafe { GetForegroundWindow() };
    if let Some(valid_root) = normalize_valid_target_hwnd(fg, clip_hwnd) {
        let new_raw = valid_root.0 as isize;
        if let Ok(mut g) = bridge_ui_state().lock() {
            if g.previous_foreground_hwnd != 0 && g.previous_foreground_hwnd != new_raw {
                // 用户主动切换到其他外部应用，礼貌退让无焦点键盘导航门闩 (#560)
                set_keyboard_nav_armed(false);
            }
            g.previous_foreground_hwnd = new_raw;
        }
    }
}

fn resolve_live_clipboard_hwnd(coord: &P1RuntimeCoordinator) -> Option<HWND> {
    let cached = active_clipboard_popup_hwnd();
    if cached != 0 {
        let h = HWND(cached as *mut c_void);
        if unsafe { IsWindow(Some(h)).as_bool() } {
            return Some(h);
        }
    }
    let found = find_clipboard_window_hwnd(coord.registry().resident_pid(ResidentRole::GpuiHost));
    crate::clipboard_win32_focus::set_active_clipboard_popup_hwnd(
        found.map_or(0, |h| h.0 as isize),
    );
    found
}

fn is_vk_down_async(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
}

#[inline]
fn is_any_ctrl_down() -> bool {
    is_vk_down_async(VK_CONTROL) || is_vk_down_async(VK_LCONTROL) || is_vk_down_async(VK_RCONTROL)
}

#[inline]
fn is_any_alt_down() -> bool {
    is_vk_down_async(VK_MENU) || is_vk_down_async(VK_LMENU) || is_vk_down_async(VK_RMENU)
}

#[inline]
fn is_any_shift_down() -> bool {
    is_vk_down_async(VK_SHIFT) || is_vk_down_async(VK_LSHIFT) || is_vk_down_async(VK_RSHIFT)
}

fn push_paste_queue_toast(coord: &Arc<P1RuntimeCoordinator>, zh: &str, en: &str) {
    let lang = coord
        .config_store()
        .get_value("/general/language")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "zh-CN".to_string());
    let is_zh = lang.eq_ignore_ascii_case("auto")
        || lang.to_ascii_lowercase().starts_with("zh");
    let text = if is_zh { zh } else { en };
    let coord_bg = Arc::clone(coord);
    let text_owned = text.to_string();
    let _ = thread::Builder::new()
        .name("t3k-pq-toast".to_string())
        .spawn(move || {
            if coord_bg.registry().resident_pid(ResidentRole::OverlayHost).is_some()
                || coord_bg
                    .registry()
                    .ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(Arc::clone(coord_bg.bridge())),
                        None,
                        true,
                        monotonic_ms(),
                    )
                    .is_ok()
            {
                let _ = coord_bg.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("toast", "show", json!({ "text": text_owned })),
                    OutboundPriority::ControlHigh,
                );
            }
        });
}

/// 1:1 复刻 `ClipboardManager::handlePasteQueueLowLevelKey`：
/// 1. 自动连填期间按 `Esc` 毫秒急停并弹 Toast；
/// 2. 开启 `pasteQueueHijackCtrlV` 且队列有待贴条目、前台非剪贴板自身时：
///    - 裸 `Esc` 解散队列并恢复普通 `Ctrl+V`；
///    - 纯 `Ctrl+V` 逐条消费队列串行粘贴。
fn handle_paste_queue_low_level_key(
    coord: &Arc<P1RuntimeCoordinator>,
    ev: &KeyboardHookEvent,
) -> bool {
    if ev.is_injected || ev.extra_info == TAG_INTERNAL_PASTE_QUEUE {
        return false;
    }
    let pq = coord.clipboard_mgr().paste_queue();
    if !pq.is_active_fast() {
        return false;
    }
    let rt = overlay_hook_runtime();
    let is_down = !ev.is_key_up;
    let is_up = ev.is_key_up;

    // 1. Auto-Tab 自动连填期间 Esc 急停
    if ev.vk_code == 0x1B && pq.is_auto_filling_fast() {
        if is_down {
            rt.hijacked_esc_down.store(true, Ordering::Release);
            let c = Arc::clone(coord);
            let _ = thread::Builder::new()
                .name("t3k-pq-esc-stop".to_string())
                .spawn(move || {
                    let _ = stop_paste_queue_auto_fill(&c);
                    push_paste_queue_toast(&c, "已停止自动连填", "Auto-Tab fill stopped");
                });
            return true;
        }
        if is_up && rt.hijacked_esc_down.swap(false, Ordering::AcqRel) {
            return true;
        }
        return false;
    }

    // 2. 接管 Ctrl+V 模式
    if !coord.clipboard_mgr().get_settings().paste_queue_hijack_ctrl_v || !pq.has_pending_fast() {
        return false;
    }

    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() && is_clipboard_popup_hwnd(fg) {
        return false;
    }

    let ctrl = (ev.live_logical_mod_mask & APP_MOD_MASK_CTRL) != 0 || is_any_ctrl_down();
    let alt = (ev.live_logical_mod_mask & APP_MOD_MASK_ALT) != 0 || is_any_alt_down();
    let shift = (ev.live_logical_mod_mask & APP_MOD_MASK_SHIFT) != 0 || is_any_shift_down();
    let win = (ev.live_logical_mod_mask & APP_MOD_MASK_WIN) != 0
        || is_vk_down_async(VK_LWIN)
        || is_vk_down_async(VK_RWIN);

    // 2a. 裸 Esc 解散队列
    if ev.vk_code == 0x1B && !ctrl && !alt && !shift && !win {
        if is_down {
            rt.hijacked_esc_down.store(true, Ordering::Release);
            let c = Arc::clone(coord);
            let _ = thread::Builder::new()
                .name("t3k-pq-esc-clear".to_string())
                .spawn(move || {
                    crate::clipboard_win32_focus::cancel_serial_queue_delivery(true);
                    c.clipboard_mgr().paste_queue().clear();
                    let _ = sync_paste_queue_state_everywhere(&c);
                    push_paste_queue_toast(
                        &c,
                        "已退出粘贴队列，恢复普通粘贴",
                        "Paste queue cleared; normal Ctrl+V restored",
                    );
                });
            return true;
        }
        if is_up && rt.hijacked_esc_down.swap(false, Ordering::AcqRel) {
            return true;
        }
        return false;
    }

    // 2b. 纯 Ctrl+V 逐条消费队列
    if ev.vk_code == b'V' as u32 {
        if is_down && ctrl && !alt && !shift && !win {
            rt.hijacked_ctrl_v_down.store(true, Ordering::Release);
            let c = Arc::clone(coord);
            let target_raw = fg.0 as isize;
            let _ = thread::Builder::new()
                .name("t3k-pq-ctrlv".to_string())
                .spawn(move || {
                    let _ = execute_paste_queue_next(
                        &c,
                        &json!({ "targetHwnd": target_raw, "hideAfter": false, "wasFocused": false }),
                    );
                });
            return true;
        }
        if is_up && rt.hijacked_ctrl_v_down.swap(false, Ordering::AcqRel) {
            return true;
        }
    }

    false
}

/// 在 `KeyboardSlotKind::OverlayNav` 上执行剪贴板无焦点键盘导航拦截 + 粘贴队列 `Ctrl+V`/`Esc` 接管。
fn handle_overlay_nav_keyboard_event(
    coord: &Arc<P1RuntimeCoordinator>,
    ev: &KeyboardHookEvent,
) -> bool {
    // 先查粘贴队列低级接管（队列未激活时 1ns 原子短路）
    if handle_paste_queue_low_level_key(coord, ev) {
        return true;
    }

    let (
        visible,
        focused,
        pinned,
        in_native_drag,
        in_size_move,
        show_epoch,
        active_preview_image_id,
        active_hover_preview_image_id,
    ) = bridge_ui_state()
        .try_lock()
        .map(|g| {
            (
                g.visible,
                g.focused,
                g.pinned,
                g.in_native_drag,
                g.in_size_move,
                g.current_show_epoch,
                g.active_preview_image_id,
                g.active_hover_preview_image_id,
            )
        })
        .unwrap_or((false, false, false, false, false, 0, 0, 0));

    if !visible {
        return false;
    }

    let rt = overlay_hook_runtime();
    if ev.is_key_up {
        return rt
            .consumed_nav_vks
            .try_lock()
            .map(|mut s| s.remove(&ev.vk_code))
            .unwrap_or(false);
    }

    if in_native_drag || in_size_move {
        // 跨 UIPI 场景下 High-IL 前景窗会屏蔽 Medium-IL P2 的 GetAsyncKeyState(VK_ESCAPE)；
        // 由高权限 P1 低级键盘钩子在按 Esc 时直接向下投递取消消息，零泄漏、零卡死。
        if ev.vk_code == 0x1B
            && let Some(clip_hwnd) = resolve_live_clipboard_hwnd(coord)
        {
            unsafe {
                let _ = PostMessageW(
                    Some(clip_hwnd),
                    WM_CLIP_EXTERNAL_DRAG_CANCEL,
                    WPARAM(0x1B),
                    LPARAM(0),
                );
            }
            if let Ok(mut set) = rt.consumed_nav_vks.lock() {
                set.insert(ev.vk_code);
            }
            return true;
        }
        return false;
    }

    let clip_hwnd = resolve_live_clipboard_hwnd(coord);
    let fg = unsafe { GetForegroundWindow() };
    let fg_matches_self = clip_hwnd.is_some_and(|h| {
        !fg.0.is_null() && (fg == h || unsafe { IsChild(h, fg).as_bool() })
    });

    let now_ms = monotonic_ms();
    let grace_active = is_interactive_focus_grace_active(now_ms);
    let mut self_healed_drift = false;
    if focused {
        if fg_matches_self || grace_active {
            return false;
        }
        // Issue #317：仅在过渡宽限期外且真实前台已不在本窗时，自愈回无焦点悬浮态
        if should_self_heal_focused_drift(focused, fg_matches_self, grace_active) {
            if let Ok(mut g) = bridge_ui_state().try_lock() {
                g.focused = false;
            }
            self_healed_drift = true;
        }
    } else if fg_matches_self || grace_active {
        return false;
    }

    let armed_now = rt.keyboard_nav_armed.load(Ordering::Acquire);
    if !armed_now {
        return false;
    }

    let ctrl = (ev.live_logical_mod_mask & APP_MOD_MASK_CTRL) != 0 || is_any_ctrl_down();
    let alt = (ev.live_logical_mod_mask & APP_MOD_MASK_ALT) != 0 || is_any_alt_down();
    let shift = (ev.live_logical_mod_mask & APP_MOD_MASK_SHIFT) != 0 || is_any_shift_down();
    let win = (ev.live_logical_mod_mask & APP_MOD_MASK_WIN) != 0
        || is_vk_down_async(VK_LWIN)
        || is_vk_down_async(VK_RWIN);

    let undo_deadline = rt.undo_toast_deadline_ms.load(Ordering::Acquire);
    let undo_active = undo_deadline > 0 && now_ms < undo_deadline;
    let has_preview_image = active_hover_preview_image_id != 0 || active_preview_image_id != 0;
    let dec = evaluate_overlay_nav_key_down(
        ev.vk_code,
        ctrl,
        alt,
        shift,
        win,
        pinned,
        undo_active,
        armed_now,
        has_preview_image,
    );
    if !dec.next_armed {
        rt.keyboard_nav_armed.store(false, Ordering::Release);
    }
    if !dec.consume {
        return false;
    }
    let Some(cmd) = dec.command else {
        return false;
    };

    if cmd.suppress_alt_menu {
        suppress_alt_menu_activation();
    }
    if let Ok(mut set) = rt.consumed_nav_vks.lock() {
        set.insert(ev.vk_code);
    }

    let c = Arc::clone(coord);
    if cmd.nav_key == "Space" && active_hover_preview_image_id != 0 {
        super::inbound_events::open_clipboard_image_item_async(&c, active_hover_preview_image_id);
        return true;
    }
    let payload = json!({
        "key": cmd.nav_key,
        "shift": shift,
        "digit": cmd.digit,
        "showEpoch": show_epoch,
    });
    let need_focus = cmd.need_interactive_focus;
    if need_focus {
        // 同步在钩子线程即时关闭无焦导航并开启过渡宽限，避免紧随 Ctrl+F / F2 后的首字被吞或误判漂移
        if let Ok(mut g) = bridge_ui_state().try_lock() {
            g.focused = true;
        }
        arm_interactive_focus_grace(INTERACTIVE_FOCUS_GRACE_MS);
        set_keyboard_nav_armed(false);
    }
    let _ = thread::Builder::new()
        .name("t3k-clip-nav".to_string())
        .spawn(move || {
            if need_focus {
                request_clipboard_interactive_focus_with_hwnd(&c, None);
            } else if self_healed_drift {
                send_clipboard_cmd(&c, "setNoActivate", json!({ "noActivate": true }));
            }
            send_clipboard_cmd(&c, "dispatchNavKey", payload);
        });
    true
}

fn prepare_interactive_focus_state(
    coord: &P1RuntimeCoordinator,
    explicit_hwnd: Option<isize>,
) -> (Option<HWND>, u64, u64) {
    let explicit_valid = explicit_hwnd.and_then(|raw| {
        if raw == 0 {
            return None;
        }
        let h = HWND(raw as *mut c_void);
        if unsafe { IsWindow(Some(h)).as_bool() } {
            set_active_clipboard_popup_hwnd(raw);
            Some(h)
        } else {
            None
        }
    });

    let show_epoch = if let Ok(mut g) = bridge_ui_state().lock() {
        g.focused = true;
        g.current_show_epoch
    } else {
        0
    };
    let focus_gen = overlay_hook_runtime()
        .focus_request_gen
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    arm_interactive_focus_grace(INTERACTIVE_FOCUS_GRACE_MS);
    // 进入交互打字态必须彻底解除无焦点导航钩子，严防拦截输入框首字或 Esc
    set_keyboard_nav_armed(false);
    clear_consumed_nav_vks();

    let _ = coord
        .registry()
        .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
    send_clipboard_cmd(coord, "setNoActivate", json!({ "noActivate": false }));

    let target_hwnd = explicit_valid.or_else(|| resolve_live_clipboard_hwnd(coord));
    (target_hwnd, show_epoch, focus_gen)
}

/// 协助 GPUI 剪贴板窗口进入交互获焦态（同步版本，供非 `Arc` 场景使用）。
#[allow(dead_code)]
pub fn request_clipboard_interactive_focus(coord: &P1RuntimeCoordinator) {
    let (target_hwnd, _, _) = prepare_interactive_focus_state(coord, None);
    if let Some(hwnd) = target_hwnd {
        let _ = clear_no_activate_style_and_activate_foreground(hwnd);
    }
}

/// 协助 GPUI 剪贴板窗口进入交互获焦态（全异步非阻塞 + 单代际合并 + Post-MouseUp 确定性闭环）：
/// 1. 调用线程（IPC 读线程 / `WH_MOUSE_LL` / 快捷键线程）仅做 O(1) 状态置位、授焦与下发 `setNoActivate(false)`，
///    绝不阻塞 Named Pipe 读循环或鼠标低级钩子；
/// 2. 独立工作线程立即执行高权限 3 级破前景锁 + `SetFocus`，并在左键释放后执行 Post-MouseUp 校验闭环
///    （彻底消除 High-IL 靶窗 + Medium-IL P2 + 左键按下 `SetCapture` 窗口期焦点回弹丢字）。
pub fn request_clipboard_interactive_focus_with_hwnd(
    coord: &Arc<P1RuntimeCoordinator>,
    explicit_hwnd: Option<isize>,
) {
    let (target_hwnd, show_epoch, my_gen) = prepare_interactive_focus_state(coord, explicit_hwnd);
    let c = Arc::clone(coord);
    let hint_raw = target_hwnd.map_or(0, |h| h.0 as isize);
    let _ = thread::Builder::new()
        .name("t3k-clip-focus".to_string())
        .spawn(move || {
            let resolve_target = || -> Option<HWND> {
                if hint_raw != 0 {
                    let h = HWND(hint_raw as *mut c_void);
                    if unsafe { IsWindow(Some(h)).as_bool() } {
                        return Some(h);
                    }
                }
                resolve_live_clipboard_hwnd(&c)
            };
            let is_still_current = || -> bool {
                if overlay_hook_runtime()
                    .focus_request_gen
                    .load(Ordering::Acquire)
                    != my_gen
                {
                    return false;
                }
                bridge_ui_state()
                    .lock()
                    .map(|g| {
                        g.visible
                            && g.focused
                            && (show_epoch == 0 || g.current_show_epoch == show_epoch)
                    })
                    .unwrap_or(false)
            };

            let mut verified_after_release = false;
            // T=0ms 立即首次落焦，随后覆盖 20 / 55 / 110 / 180ms（跨越 28ms E2E 点击与 40..120ms 真人点击松手期）
            for delay_ms in [0u64, 20u64, 35u64, 55u64, 70u64] {
                if delay_ms > 0 {
                    thread::sleep(Duration::from_millis(delay_ms));
                }
                if !is_still_current() {
                    return;
                }
                let Some(hwnd) = resolve_target() else {
                    continue;
                };
                let primary_down = is_primary_mouse_button_down_async();
                let mut focused_now = is_window_keyboard_focused(hwnd);
                if !focused_now {
                    let _ = clear_no_activate_style_and_activate_foreground(hwnd);
                    focused_now = is_window_keyboard_focused(hwnd);
                }
                if focused_now && !primary_down && delay_ms > 0 {
                    verified_after_release = true;
                }
                if !should_continue_focus_verification(
                    focused_now,
                    primary_down,
                    verified_after_release,
                ) {
                    return;
                }
            }
        });
}

/// 鼠标无焦点悬停滚轮拦截器（挂载在 `mouse_hook.set_overlay_wheel_interceptor`）。
fn handle_overlay_hover_wheel(coord: &P1RuntimeCoordinator, ev: &MouseHookEvent) -> bool {
    if ev.msg != WM_MOUSEWHEEL && ev.msg != WM_MOUSEHWHEEL {
        return false;
    }
    let (visible, in_size_move, in_native_drag) = bridge_ui_state()
        .try_lock()
        .map(|g| (g.visible, g.in_size_move, g.in_native_drag))
        .unwrap_or((false, false, false));
    if !visible || in_size_move || in_native_drag {
        return false;
    }
    let Some(hwnd) = resolve_live_clipboard_hwnd(coord) else {
        return false;
    };
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
        return false;
    }
    if ev.x < rc.left || ev.x >= rc.right || ev.y < rc.top || ev.y >= rc.bottom {
        return false;
    }

    let fg = unsafe { GetForegroundWindow() };
    let fg_matches_self =
        !fg.0.is_null() && (fg == hwnd || unsafe { IsChild(hwnd, fg).as_bool() });
    let blocked_mod = is_any_ctrl_down()
        || is_any_alt_down()
        || is_vk_down_async(VK_LWIN)
        || is_vk_down_async(VK_RWIN);

    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let primary_vk = if swapped { VK_RBUTTON } else { VK_LBUTTON };
    let secondary_vk = if swapped { VK_LBUTTON } else { VK_RBUTTON };
    let primary_down = is_vk_down_async(primary_vk);
    let gesture_btn_down = is_vk_down_async(secondary_vk)
        || is_vk_down_async(VK_MBUTTON)
        || is_vk_down_async(VK_XBUTTON1)
        || is_vk_down_async(VK_XBUTTON2);

    let pt = POINT { x: ev.x, y: ev.y };
    let unoccluded = is_point_unoccluded_on_window(hwnd, pt);
    if !should_forward_hover_wheel_to_popup(
        visible,
        true,
        in_size_move,
        in_native_drag,
        fg_matches_self,
        unoccluded,
        blocked_mod,
        gesture_btn_down,
    ) {
        return false;
    }

    let shift_down = is_vk_down_async(VK_SHIFT);
    let wparam = WPARAM(build_wheel_forward_wparam(ev.mouse_data, shift_down, primary_down));
    let lparam = LPARAM(build_wheel_forward_lparam(ev.x, ev.y));
    unsafe { PostMessageW(Some(hwnd), ev.msg, wparam, lparam) }.is_ok()
}

/// 剪贴板面板可见时的窗外点击自动隐藏守护 + `#560` 鼠标按下重新武装/礼貌退让。
/// 注意：绝不阻塞 `WH_MOUSE_LL` 热路径，仅对鼠标按键按下做 O(1) 判定并后台异步发隐藏指令。
pub fn on_clipboard_low_level_mouse_click(coord: &Arc<P1RuntimeCoordinator>, ev: &MouseHookEvent) {
    // 严格放行内部合成点击（第二引擎落点单击/改键输出），杜绝反咬自身引发失焦/清导航/隐藏竞态
    if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
        return;
    }
    let is_pointer_up = matches!(ev.msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP);
    let is_pointer_down = matches!(ev.msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
    if !is_pointer_up && !is_pointer_down {
        return;
    }
    let (visible, focused, in_native_drag, in_size_move, show_epoch, last_dpi) = bridge_ui_state()
        .try_lock()
        .map(|g| {
            (
                g.visible,
                g.focused,
                g.in_native_drag,
                g.in_size_move,
                g.current_show_epoch,
                g.last_window_dpi,
            )
        })
        .unwrap_or((false, false, false, false, 0, 96));
    if !visible {
        return;
    }
    let Some(hwnd) = resolve_live_clipboard_hwnd(coord) else {
        return;
    };

    // 跨 UIPI 零失联协同（High-IL P1 -> Medium-IL P2）：
    // 当任意 High-IL 窗口（如 Antigravity / 管理员终端）处于前景或剪贴板处于无焦态时，
    // Medium-IL 剪贴板进程既无法通过 GetAsyncKeyState 感知物理松手/修饰键，线程队列内
    // GetKeyState/wParam 也收不到外部前景窗按下的 Ctrl/Shift；由高权限 WH_MOUSE_LL 在鼠标消息
    // 入队前 O(1) 投递物理修饰键位图与松手/取消唤醒消息，确保 Ctrl+Click/Shift+Click 多选与拖放 0 失联。
    let mod_bits = sample_physical_pointer_mod_bits();
    if is_pointer_up {
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_CLIP_EXTERNAL_POINTER_UP,
                WPARAM(ev.msg as usize),
                LPARAM(mod_bits as isize),
            );
        }
        return;
    }
    if ev.msg == WM_RBUTTONDOWN && (in_size_move || in_native_drag) {
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_CLIP_EXTERNAL_DRAG_CANCEL,
                WPARAM(ev.msg as usize),
                LPARAM(0),
            );
        }
        return;
    }
    let mut rc = RECT::default();
    let point_inside = unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok()
        && ev.x >= rc.left
        && ev.x < rc.right
        && ev.y >= rc.top
        && ev.y < rc.bottom;
    if point_inside && is_pointer_down {
        unsafe {
            let _ = PostMessageW(
                Some(hwnd),
                WM_CLIP_EXTERNAL_POINTER_MODS,
                WPARAM(mod_bits),
                LPARAM(0),
            );
        }
    }

    let fg = unsafe { GetForegroundWindow() };
    let fg_matches_self =
        !fg.0.is_null() && (fg == hwnd || unsafe { IsChild(hwnd, fg).as_bool() });
    let grace_active = is_interactive_focus_grace_active(monotonic_ms());

    // T=0ms 高权限预协同：当无焦态点击精准落入剪贴板打字/划词热区（搜索框 / 右侧只读正文 / 模态编辑），
    // 在 Windows 分发鼠标消息到 Medium-IL P2 之前即刻解除无焦导航钩子、武装宽限并异步拉起高权限前景破锁，
    // 让首击搜索框享有与 Ctrl+F 完全同等的零延迟高权限获焦优先级！
    let hit_typing_zone = point_inside
        && !in_native_drag
        && !in_size_move
        && matches!(ev.msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN)
        && {
            let zones = read_cached_typing_zones();
            is_client_point_in_typing_zones(
                ev.x - rc.left,
                ev.y - rc.top,
                zones.search_rect,
                zones.detail_rect,
                zones.modal_typing_active,
                rc.right - rc.left,
                rc.bottom - rc.top,
                last_dpi.max(96),
            )
        };

    if hit_typing_zone {
        if !fg_matches_self || !focused {
            if let Ok(mut g) = bridge_ui_state().try_lock() {
                g.focused = true;
            }
            arm_interactive_focus_grace(INTERACTIVE_FOCUS_GRACE_MS);
            set_keyboard_nav_armed(false);
            clear_consumed_nav_vks();
            request_clipboard_interactive_focus_with_hwnd(coord, Some(hwnd.0 as isize));
        } else {
            set_keyboard_nav_armed(false);
        }
        return;
    }

    let trans = resolve_overlay_keyboard_nav_transition_on_mouse_down(
        visible,
        true,
        point_inside,
        in_native_drag,
        in_size_move,
    );
    match trans {
        OverlayKeyboardNavArmTransition::Arm => {
            if should_rearm_nav_on_inside_click(focused, fg_matches_self, grace_active) {
                set_keyboard_nav_armed(true);
            }
        }
        OverlayKeyboardNavArmTransition::Disarm => {
            // 用户明确点击剪贴板窗外：立即结束交互获焦宽限、作废在途聚焦任务并退让无焦导航
            invalidate_pending_focus_requests();
            arm_interactive_focus_grace(0);
            set_keyboard_nav_armed(false);
        }
        OverlayKeyboardNavArmTransition::Keep => {}
    }

    if !should_trigger_outside_click_hide_check(
        visible,
        true,
        point_inside,
        focused,
        fg_matches_self,
    ) {
        return;
    }

    let c = Arc::clone(coord);
    let _ = thread::Builder::new()
        .name("t3k-clip-outclick".to_string())
        .spawn(move || {
            let now = monotonic_ms();
            let hide_on_blur = c.clipboard_mgr().get_settings().hide_on_blur;
            let should_hide = bridge_ui_state()
                .lock()
                .map(|g| {
                    g.current_show_epoch == show_epoch
                        && should_auto_hide_on_deactivate(
                            g.visible,
                            g.pending_reveal,
                            g.pinned,
                            g.in_size_move,
                            g.in_native_drag,
                            g.in_modal_dialog,
                            now,
                            g.show_time_ms,
                            g.last_native_drag_end_ms,
                            g.drag_session_hold,
                            hide_on_blur,
                            g.last_paste_keep_open_ms,
                        )
                })
                .unwrap_or(false);
            if should_hide {
                hide_clipboard_window_and_mark(&c, "outsideClick");
            }
        });
}

/// 将剪贴板无焦点键盘导航 + 粘贴队列 `Ctrl+V`/`Esc` 拦截器挂载到 `KeyboardSlotKind::OverlayNav`，
/// 并将无焦点悬停滚轮转发器挂载到 `mouse_hook.set_overlay_wheel_interceptor`。
pub fn wire_clipboard_overlay_interceptors(coord: &Arc<P1RuntimeCoordinator>) {
    let c_kb = Arc::clone(coord);
    coord.arbitrator().set_keyboard_slot(
        KeyboardSlotKind::OverlayNav,
        input_context_bits::SENSITIVE_PASSWORD_FIELD
            | input_context_bits::SESSION_LOCKED
            | input_context_bits::POWER_SUSPENDED
            | input_context_bits::UI_RECORDING_HOTKEY
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY,
        Some(Arc::new(move |ev| handle_overlay_nav_keyboard_event(&c_kb, ev))),
    );

    let c_wheel = Arc::clone(coord);
    coord
        .mouse_hook()
        .set_overlay_wheel_interceptor(Some(Arc::new(move |ev| {
            handle_overlay_hover_wheel(&c_wheel, ev)
        })));
}

/// 延迟 45ms 二次校验前台后决定是否因 `windowDeactivated` 隐藏（防中文 IME 候选窗抢焦与
/// 无焦切交互获焦瞬态抖动造成面板闪关）。
pub fn schedule_deferred_deactivate_hide_check(coord: &Arc<P1RuntimeCoordinator>, event_epoch: u64) {
    let c = Arc::clone(coord);
    let _ = thread::Builder::new()
        .name("t3k-clip-deact".to_string())
        .spawn(move || {
            let mut wait_ms = 45u64;
            let rem = interactive_focus_grace_remaining_ms(monotonic_ms());
            if rem > 0 {
                wait_ms = rem.saturating_add(30).min(INTERACTIVE_FOCUS_GRACE_MS + 60);
            }
            thread::sleep(Duration::from_millis(wait_ms));
            let now = monotonic_ms();
            if is_interactive_focus_grace_active(now) {
                return;
            }
            let clip_hwnd = resolve_live_clipboard_hwnd(&c);
            let fg = unsafe { GetForegroundWindow() };
            let fg_is_self = clip_hwnd.is_some_and(|h| {
                !fg.0.is_null() && (fg == h || unsafe { IsChild(h, fg).as_bool() })
            });
            if fg_is_self {
                return;
            }
            let hide_on_blur = c.clipboard_mgr().get_settings().hide_on_blur;
            let should_hide = bridge_ui_state()
                .lock()
                .map(|mut g| {
                    let epoch_fresh = event_epoch == 0
                        || g.current_show_epoch == 0
                        || event_epoch >= g.current_show_epoch;
                    if !epoch_fresh {
                        return false;
                    }
                    // 过渡宽限已过且前景确实已不在本窗，收口残留 focused 态并按失焦策略判定隐藏
                    g.focused = false;
                    should_auto_hide_on_deactivate(
                        g.visible,
                        g.pending_reveal,
                        g.pinned,
                        g.in_size_move,
                        g.in_native_drag,
                        g.in_modal_dialog,
                        now,
                        g.show_time_ms,
                        g.last_native_drag_end_ms,
                        g.drag_session_hold,
                        hide_on_blur,
                        g.last_paste_keep_open_ms,
                    )
                })
                .unwrap_or(false);
            if should_hide {
                hide_clipboard_window_and_mark(&c, "blur");
            }
        });
}

#[cfg(test)]
pub(crate) fn test_global_focus_state_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_monitors() -> Vec<MonitorGeometry> {
        vec![
            MonitorGeometry {
                device_name: "\\\\.\\DISPLAY1".to_string(),
                rect: (0, 0, 1920, 1080),
                work_area: (0, 0, 1920, 1040),
                dpi: 96,
                is_primary: true,
            },
            MonitorGeometry {
                device_name: "\\\\.\\DISPLAY2".to_string(),
                rect: (1920, 0, 4480, 1440),
                work_area: (1920, 0, 4480, 1400),
                dpi: 144,
                is_primary: false,
            },
        ]
    }

    #[test]
    fn resolve_target_placement_supports_follow_mouse_flip_center_golden_and_fallback_rel() {
        let mons = two_monitors();

        // 1. follow_mouse 右下偏移 (12, 16) 且近右边时向左智能翻转
        let near_right = resolve_target_placement(
            &PlacementInput {
                mode: "follow_mouse".to_string(),
                width_dip: 760,
                height_dip: 560,
                has_anchor: false,
                anchor_x: 0,
                anchor_y: 0,
                anchor_rel_x: 0.5,
                anchor_rel_y: 0.38,
                anchor_monitor_device: String::new(),
                has_cursor_pos: true,
                cursor_x: 1850,
                cursor_y: 200,
            },
            &mons,
            "\\\\.\\DISPLAY1",
        );
        assert_eq!(near_right.rect.0, 1850 - 12 - 760);
        assert_eq!(near_right.rect.1, 200 + 16);

        // 2. center 黄金视区 0.38
        let centered = resolve_target_placement(
            &PlacementInput {
                mode: "center".to_string(),
                width_dip: 760,
                height_dip: 560,
                has_anchor: false,
                anchor_x: 0,
                anchor_y: 0,
                anchor_rel_x: 0.5,
                anchor_rel_y: 0.38,
                anchor_monitor_device: String::new(),
                has_cursor_pos: true,
                cursor_x: 100,
                cursor_y: 100,
            },
            &mons,
            "\\\\.\\DISPLAY1",
        );
        assert_eq!(centered.rect.0, (1920 - 760) / 2);
        assert_eq!(centered.rect.1, (((1040 - 560) as f64) * 0.38) as i32);

        // 3. fixed 精准匹配副屏设备并按副屏 144 DPI 缩放；拔掉副屏后按 relX/relY 回退主屏
        let on_secondary = resolve_target_placement(
            &PlacementInput {
                mode: "fixed".to_string(),
                width_dip: 760,
                height_dip: 560,
                has_anchor: true,
                anchor_x: 2200,
                anchor_y: 120,
                anchor_rel_x: 0.25,
                anchor_rel_y: 0.20,
                anchor_monitor_device: "\\\\.\\DISPLAY2".to_string(),
                has_cursor_pos: false,
                cursor_x: 0,
                cursor_y: 0,
            },
            &mons,
            "\\\\.\\DISPLAY1",
        );
        assert_eq!(on_secondary.target_dpi, 144);
        assert!(!on_secondary.used_fallback_monitor);
        assert_eq!(on_secondary.rect.0, 2200);
        assert_eq!(on_secondary.rect.2 - on_secondary.rect.0, 1140);

        let detached = resolve_target_placement(
            &PlacementInput {
                mode: "fixed".to_string(),
                width_dip: 760,
                height_dip: 560,
                has_anchor: true,
                anchor_x: 2200,
                anchor_y: 120,
                anchor_rel_x: 0.25,
                anchor_rel_y: 0.20,
                anchor_monitor_device: "\\\\.\\DISPLAY2".to_string(),
                has_cursor_pos: false,
                cursor_x: 0,
                cursor_y: 0,
            },
            &mons[..1],
            "\\\\.\\DISPLAY1",
        );
        assert!(detached.used_fallback_monitor);
        assert_eq!(detached.target_dpi, 96);
        assert_eq!(detached.rect.0, (((1920 - 760) as f64) * 0.25).round() as i32);
    }

    #[test]
    fn overlay_nav_polite_disarm_and_alt_digit_suppress_alt_menu_match_main_policy() {
        // Alt+1 速贴消费并中和 Alt 菜单
        let d1 = evaluate_overlay_nav_key_down(b'1' as u32, false, true, false, false, false, false, true, false);
        assert!(d1.consume && d1.next_armed);
        assert_eq!(d1.command.unwrap().nav_key, "AltDigit");
        assert_eq!(d1.command.unwrap().digit, 1);
        assert!(d1.command.unwrap().suppress_alt_menu);

        // 普通打字 'A' 不消费且触发 #560 礼貌退让
        let d2 = evaluate_overlay_nav_key_down(b'A' as u32, false, false, false, false, false, false, true, false);
        assert!(!d2.consume && !d2.next_armed);

        // 退让后连 Enter 也 100% 放行给外部前台应用
        let d3 = evaluate_overlay_nav_key_down(0x0D, false, false, false, false, false, false, false, true);
        assert!(!d3.consume && !d3.next_armed);

        // 撤销条存活期间 Ctrl+Z 消费 UndoTrash
        let d4 = evaluate_overlay_nav_key_down(b'Z' as u32, true, false, false, false, false, true, true, false);
        assert!(d4.consume && d4.command.unwrap().nav_key == "UndoTrash");

        // 无焦点悬浮态：当前选中/悬停图片时按 Space 一键消费看图；非图片时礼貌退让放行空格
        let d_space_img = evaluate_overlay_nav_key_down(0x20, false, false, false, false, false, false, true, true);
        assert!(d_space_img.consume && d_space_img.next_armed);
        assert_eq!(d_space_img.command.unwrap().nav_key, "Space");
        let d_space_txt = evaluate_overlay_nav_key_down(0x20, false, false, false, false, false, false, true, false);
        assert!(!d_space_txt.consume && !d_space_txt.next_armed);

        // 贴图后隐藏策略 (#472)
        assert!(!should_hide_clipboard_after_pin(true, true, true, true));
        assert!(should_hide_clipboard_after_pin(false, false, true, false));
        assert!(!should_hide_clipboard_after_pin(false, false, false, false));
        assert!(should_hide_clipboard_after_pin(true, false, false, false));

        // 缩放持久化策略（选项 A：只要未锁定窗口尺寸，各位置模式均自动记住手动拉出的宽高）
        assert!(should_persist_interactive_resize("remember_last", false));
        assert!(!should_persist_interactive_resize("remember_last", true));
        assert!(should_persist_interactive_resize("follow_mouse", false));
        assert!(!should_persist_interactive_resize("follow_mouse", true));
        assert!(should_persist_interactive_resize("center", false));
        assert!(!should_persist_interactive_resize("center", true));
        assert!(should_persist_interactive_resize("fixed", false));
        assert!(!should_persist_interactive_resize("fixed", true));
    }

    #[test]
    fn interactive_focus_request_disarms_overlay_nav_and_guards_focus_transition() {
        let _guard = test_global_focus_state_lock();
        // 1. requestFocus / requestInteractiveFocus 绝不重新武装无焦点导航钩子
        assert!(!should_rearm_overlay_keyboard_nav_on_ui_action("requestFocus"));
        assert!(!should_rearm_overlay_keyboard_nav_on_ui_action("requestInteractiveFocus"));
        assert!(should_rearm_overlay_keyboard_nav_on_ui_action("pasteItem"));

        // 2. 交互获焦态 / 前景态 / 过渡宽限期内，窗内点击严禁重新武装无焦点导航
        assert!(should_rearm_nav_on_inside_click(false, false, false));
        assert!(!should_rearm_nav_on_inside_click(true, false, false));
        assert!(!should_rearm_nav_on_inside_click(false, true, false));
        assert!(!should_rearm_nav_on_inside_click(false, false, true));

        // 3. 过渡宽限期内禁止 #317 漂移自愈，宽限结束后才允许自愈
        assert!(!should_self_heal_focused_drift(true, false, true));
        assert!(!should_self_heal_focused_drift(true, true, false));
        assert!(should_self_heal_focused_drift(true, false, false));
        assert!(!should_self_heal_focused_drift(false, false, false));

        // 4. 宽限期生命周期与清理
        arm_interactive_focus_grace(INTERACTIVE_FOCUS_GRACE_MS);
        let now = monotonic_ms();
        assert!(is_interactive_focus_grace_active(now));
        assert!(interactive_focus_grace_remaining_ms(now) > 0);
        arm_interactive_focus_grace(0);
        assert!(!is_interactive_focus_grace_active(monotonic_ms()));

        // 5. 150% DPI 打字/划词热区命中与首帧兜底策略（搜索框、只读正文区命中，列表与窗控按钮绝不误激活）
        let fallback_150 = compute_fallback_search_rect_physical(1140, 840, 144);
        assert!(is_client_point_in_typing_zones(
            456, 42, (0, 0, 0, 0), (0, 0, 0, 0), false, 1140, 840, 144
        ));
        assert!(is_client_point_in_typing_zones(
            456, 42, fallback_150, (0, 0, 0, 0), false, 1140, 840, 144
        ));
        // 顶栏右侧置顶按钮 (1008, 42) 与列表卡片 (210, 192) 必须维持无焦悬浮
        assert!(!is_client_point_in_typing_zones(
            1008, 42, fallback_150, (660, 255, 1120, 710), false, 1140, 840, 144
        ));
        assert!(!is_client_point_in_typing_zones(
            210, 192, fallback_150, (660, 255, 1120, 710), false, 1140, 840, 144
        ));
        // 右侧只读正文预览区 (821, 270) 必须命中，底部动作栏 (821, 760) 必须维持无焦
        assert!(is_client_point_in_typing_zones(
            821, 270, fallback_150, (660, 255, 1120, 710), false, 1140, 840, 144
        ));
        assert!(!is_client_point_in_typing_zones(
            821, 760, fallback_150, (660, 255, 1120, 710), false, 1140, 840, 144
        ));
        // 模态编辑态任意点击放行
        assert!(is_client_point_in_typing_zones(
            210, 192, fallback_150, (0, 0, 0, 0), true, 1140, 840, 144
        ));

        // 6. Post-MouseUp 确定性焦点校验收敛判据：左键按下期间严禁提前退出，松手确认获焦后才退出
        assert!(should_continue_focus_verification(false, true, false));
        assert!(should_continue_focus_verification(true, true, false));
        assert!(should_continue_focus_verification(true, false, false));
        assert!(should_continue_focus_verification(false, false, true));
        assert!(!should_continue_focus_verification(true, false, true));
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// win32_policy.rs — 零 HWND / 零 UI 框架的 Win32 快捷键、Enter 回退、焦点隔离、
//                   无边框样式剥离与坐标几何纯策略模块
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_REMOVE};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::WindowsAndMessaging::{
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_WINDOWEDGE,
    WS_MAXIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

pub const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
pub const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
pub const HID_USAGE_GENERIC_KEYBOARD: u16 = 0x06;

pub const MIN_WINDOW_WIDTH_DIP: i32 = 380;
pub const MIN_SPLIT_PANE_WIDTH_DIP: i32 = 560;
pub const MIN_WINDOW_HEIGHT_DIP: i32 = 360;
/// 原生 Win32 非客户区 8 向缩放热区基准厚度（逻辑 DIP）：
/// 6 DIP 边宽与 10 DIP 角宽在 150% DPI 下为 9px/15px，兼顾顺手抓取且零侵入顶栏 pad_x=10px 右上关闭按钮。
pub const RESIZE_EDGE_DIP: f32 = 6.0;
pub const RESIZE_CORNER_DIP: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateWindowHints {
    pub active: bool,
    pub skip_taskbar: bool,
    /// 可选目标初始物理矩形 (x, y, width, height)：用于冷启或闲置重建时在首个 HWND 出生瞬间精准落位。
    pub initial_rect: Option<(i32, i32, u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalWin32Event {
    FocusChanged(bool),
    ImeChanged(bool),
    MaximizedChanged(bool),
    DpiChanged(u32),
    /// 模态循环（DoDragDrop / SC_MOVE / SC_SIZE）吞掉 WM_LBUTTONUP 后的原子指针捕获复位通知
    PointerGrabCancel,
    /// Win32 硬件 VK 级窗内快捷键（绕过中文 IME 字符变换与 WM_SYSKEYDOWN 差异，0 双重触发）
    KeyCommand {
        key: &'static str,
        digit: i32,
        alt: bool,
        ctrl: bool,
        shift: bool,
    },
    /// Win32 事后分组切换兜底（经序列号防双触 + 焦点策略二次核验）
    GroupNavFallback {
        step: i32,
        is_bare_arrow: bool,
    },
    /// Win32 事后回车粘贴兜底（支持 Shift+Enter 纯文本粘贴）
    EnterFallback {
        shift: bool,
    },
    /// 系统辅助功能或外观设置变更（WM_SETTINGCHANGE / WM_THEMECHANGED / WM_SYSCOLORCHANGE / WM_DWMCOMPOSITIONCHANGED）
    SystemCapabilitiesChanged,
    /// 鼠标光标离开窗口客户区（WM_MOUSELEAVE，0ms 撤销残留的悬停高亮与悬停大图预览）
    MouseLeave,
}

/// 嵌套安全 RAII 原子布尔守卫（用于本地隐藏抑制伪 `windowDeactivated` 等作用域保护）
pub struct ScopedAtomicBoolGuard<'a> {
    flag: &'a AtomicBool,
    prev: bool,
}

impl<'a> ScopedAtomicBoolGuard<'a> {
    pub fn enter(flag: &'a AtomicBool) -> Self {
        let prev = flag.swap(true, Ordering::AcqRel);
        Self { flag, prev }
    }
}

impl Drop for ScopedAtomicBoolGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(self.prev, Ordering::Release);
    }
}

#[inline]
pub const fn should_notify_capabilities_refresh(prev_rev: u64, next_rev: u64) -> bool {
    next_rev != 0 && prev_rev != next_rev
}

/// 构造移除同进程通用鼠标/键盘 Raw Input 监听的 Win32 描述符
pub fn build_winit_raw_input_remove_devices() -> [RAWINPUTDEVICE; 2] {
    [
        RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: HID_USAGE_GENERIC_MOUSE,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND(std::ptr::null_mut()),
        },
        RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: HID_USAGE_GENERIC_KEYBOARD,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND(std::ptr::null_mut()),
        },
    ]
}

#[inline]
pub fn make_client_lparam(x: i32, y: i32) -> LPARAM {
    let lx = (x as i16) as u16 as isize;
    let ly = (y as i16) as u16 as isize;
    LPARAM((ly << 16) | lx)
}

/// 从 Win32 LPARAM 有符号解包 16 位屏幕/客户区坐标（完整支持副屏负坐标）
#[inline]
pub fn unpack_signed_lparam_point(lparam: LPARAM) -> (i32, i32) {
    let x = ((lparam.0 & 0xFFFF) as u16 as i16) as i32;
    let y = (((lparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
    (x, y)
}

/// 判定客户区坐标是否落在有效客户矩形内
#[inline]
pub fn client_point_inside_rect(x: i32, y: i32, rc: &RECT) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

#[inline]
pub fn should_auto_heal_pointer_grab_on_mousemove(
    wparam_has_mk_lbutton: bool,
    primary_down: bool,
    tracked_lbutton_down: bool,
    in_size_move: bool,
) -> bool {
    !in_size_move && !wparam_has_mk_lbutton && !primary_down && tracked_lbutton_down
}

#[inline]
pub fn should_force_closed_grab_cursor(
    dragging_window: bool,
    in_size_move: bool,
    primary_down: bool,
) -> bool {
    dragging_window && in_size_move && primary_down
}

/// 判定 Win32 WM_ACTIVATE 是否应向本地状态与 C++ 宿主上报「窗口已交互激活」(#117)
#[inline]
pub fn should_emit_window_activated(active: bool, no_activate_mode: bool) -> bool {
    active && !no_activate_mode
}

/// 判定 Win32 WM_ACTIVATE(WA_INACTIVE) 是否应向 C++ 宿主上报 windowDeactivated
#[inline]
pub fn should_emit_window_deactivated(active: bool, suppress_local_hide: bool) -> bool {
    !active && !suppress_local_hide
}

/// 纯函数：将 Win32 硬件 VK 码 + 修饰键状态解析为与输入法/键盘布局无关的窗内快捷命令。
/// 支持主键盘 1-9 与小键盘 Num1-Num9 的 Alt / Alt+Shift 速贴，Alt+↑/↓/Home 置顶调序，F2 备注，以及 Ctrl+F / Ctrl+P。
#[inline]
pub fn resolve_win32_shortcut_command(
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win_down: bool,
) -> Option<(&'static str, i32)> {
    if win_down {
        return None;
    }
    if alt && !ctrl {
        if (0x31..=0x39).contains(&vk) {
            return Some(("AltDigit", (vk - 0x30) as i32));
        }
        if (0x61..=0x69).contains(&vk) {
            return Some(("AltDigit", (vk - 0x60) as i32));
        }
        if !shift {
            match vk {
                0x26 => return Some(("PinMoveUp", 0)),
                0x28 => return Some(("PinMoveDown", 0)),
                0x24 => return Some(("PinMoveTop", 0)),
                _ => {}
            }
        }
    }
    if !ctrl && !alt && !shift && vk == 0x71 {
        return Some(("EditNote", 0));
    }
    if ctrl && !alt && !shift {
        match vk {
            0x46 => return Some(("FocusSearch", 0)),
            0x50 => return Some(("TogglePin", 0)),
            _ => {}
        }
    }
    None
}

/// 纯函数：解析 Win32 硬件 VK 码的分组切换候选意图，返回 `(step, is_bare_arrow)`：
/// - `step`: `-1` 上一分组 / `+1` 下一分组；
/// - `is_bare_arrow`: `true` 表示裸 `VK_LEFT`/`VK_RIGHT`（须在搜索框失焦或为空时生效）；
///   `false` 表示 `Ctrl+Left/Right`、`Alt+Left/Right`、`Ctrl+Tab` / `Ctrl+Shift+Tab`。
#[inline]
pub fn resolve_win32_group_nav_command(
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win_down: bool,
) -> Option<(i32, bool)> {
    if win_down {
        return None;
    }
    match vk {
        0x25 => {
            if shift || (ctrl && alt) {
                return None;
            }
            Some((-1, !ctrl && !alt))
        }
        0x27 => {
            if shift || (ctrl && alt) {
                return None;
            }
            Some((1, !ctrl && !alt))
        }
        0x09 => {
            if ctrl && !alt {
                Some((if shift { -1 } else { 1 }, false))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[inline]
pub const fn pack_group_nav_wparam(step: i32, is_bare_arrow: bool) -> usize {
    let dir_bit: usize = if step < 0 { 0 } else { 1 };
    let bare_bit: usize = if is_bare_arrow { 2 } else { 0 };
    dir_bit | bare_bit
}

#[inline]
pub const fn unpack_group_nav_wparam(raw: usize) -> (i32, bool) {
    let step = if (raw & 1) == 0 { -1 } else { 1 };
    let is_bare_arrow = (raw & 2) != 0;
    (step, is_bare_arrow)
}

/// 纯函数：解析 Win32 硬件 VK_RETURN 是否属于回车粘贴兜底候选键（仅裸 Enter 与 Shift+Enter，屏蔽 Ctrl/Alt/Win 组合）。
#[inline]
pub fn resolve_win32_enter_fallback_key(
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win_down: bool,
) -> Option<bool> {
    if vk == VK_RETURN.0 && !ctrl && !alt && !win_down {
        Some(shift)
    } else {
        None
    }
}

/// 纯函数：判定 Win32 事后回车兜底是否应执行粘贴（SSOT，杜绝双重粘贴与编辑/弹窗态误贴）
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn should_dispatch_enter_fallback(
    window_visible: bool,
    ime_composing: bool,
    handled_by_ui: bool,
    detail_is_editing: bool,
    creating_group: bool,
    renaming_group: bool,
    group_picker_open: bool,
    ctx_menu_open: bool,
) -> bool {
    window_visible
        && !ime_composing
        && !handled_by_ui
        && !detail_is_editing
        && !creating_group
        && !renaming_group
        && !group_picker_open
        && !ctx_menu_open
}

/// 纯函数：与背景色令牌严格对齐的 Win32 COLORREF (BGR 顺序)，供 WM_ERASEBKGND 首帧零白闪兜底
#[inline]
pub const fn theme_background_colorref(dark: bool) -> u32 {
    if dark {
        // #111216 -> BGR 0x00161211
        0x0016_1211
    } else {
        // #FAFAFA -> BGR 0x00FAFAFA
        0x00FA_FAFA
    }
}

/// 纯函数：支持高对比度模式的 Win32 COLORREF (BGR 顺序)，常规态严格复用 `theme_background_colorref`
#[inline]
pub const fn theme_background_colorref_for_contrast(dark: bool, high_contrast: bool) -> u32 {
    if high_contrast {
        if dark {
            0x0000_0000
        } else {
            0x00FF_FFFF
        }
    } else {
        theme_background_colorref(dark)
    }
}

/// 纯函数：剥离无边框顶层窗多余标题栏/经典边框位（WS_CAPTION | WS_DLGFRAME | WS_BORDER），
/// 同时完整保留 WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX：
/// Windows 内核 `DefWindowProcW` 依赖 `WS_SYSMENU | WS_THICKFRAME` 驱动原生 8 向 `SC_SIZE`、
/// `SC_MOVE`、Aero Snap、双击边沿垂直拉伸与 `Win+方向键` 分屏，严禁剥除 `WS_SYSMENU`。
#[inline]
pub const fn strip_frameless_caption_style(style: u32) -> u32 {
    style & !(WS_CAPTION.0 | WS_DLGFRAME.0 | WS_BORDER.0)
}

/// 纯函数：确保可调无边框剪贴板应用窗具备完整原生缩放/系统菜单样式位（防外部框架剥离）。
#[inline]
pub const fn ensure_resizable_frameless_style(style: u32) -> u32 {
    strip_frameless_caption_style(style) | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0
}

/// 纯函数：按当前分栏模式求解历史剪贴板动态最小逻辑宽度（单栏 380 DIP / 双栏预览 560 DIP）。
#[inline]
pub const fn resolve_clipboard_min_width_dip(show_preview_pane: bool, minimal_mode: bool) -> i32 {
    if !show_preview_pane || minimal_mode {
        MIN_WINDOW_WIDTH_DIP
    } else {
        MIN_SPLIT_PANE_WIDTH_DIP
    }
}

/// 纯函数：判定 Win32 `WM_NCHITTEST` 返回码是否属于 8 向缩放边/角热区。
#[inline]
pub const fn is_clipboard_resize_hit_test(ht: u32) -> bool {
    matches!(
        ht,
        HTLEFT
            | HTRIGHT
            | HTTOP
            | HTTOPLEFT
            | HTTOPRIGHT
            | HTBOTTOM
            | HTBOTTOMLEFT
            | HTBOTTOMRIGHT
    )
}

/// 纯函数：原生 Win32 8 向缩放热区命中计算（支持负坐标副屏与边/角独立抓手厚度）。
#[inline]
pub const fn hit_test_clipboard_resize_8way(
    cursor_x: i32,
    cursor_y: i32,
    rect: &RECT,
    edge_px: i32,
    corner_px: i32,
) -> u32 {
    if edge_px <= 0 || rect.right <= rect.left || rect.bottom <= rect.top {
        return HTCLIENT;
    }
    if cursor_x < rect.left
        || cursor_x >= rect.right
        || cursor_y < rect.top
        || cursor_y >= rect.bottom
    {
        return HTCLIENT;
    }
    let eff_corner = if corner_px > edge_px { corner_px } else { edge_px };
    let dx_l = cursor_x - rect.left;
    let dx_r = rect.right - 1 - cursor_x;
    let dy_t = cursor_y - rect.top;
    let dy_b = rect.bottom - 1 - cursor_y;

    let on_left_edge = dx_l < edge_px;
    let on_right_edge = dx_r < edge_px;
    let on_top_edge = dy_t < edge_px;
    let on_bottom_edge = dy_b < edge_px;

    let in_left_corner = dx_l < eff_corner;
    let in_right_corner = dx_r < eff_corner;
    let in_top_corner = dy_t < eff_corner;
    let in_bottom_corner = dy_b < eff_corner;

    if (on_left_edge && in_top_corner) || (on_top_edge && in_left_corner) {
        HTTOPLEFT
    } else if (on_right_edge && in_top_corner) || (on_top_edge && in_right_corner) {
        HTTOPRIGHT
    } else if (on_left_edge && in_bottom_corner) || (on_bottom_edge && in_left_corner) {
        HTBOTTOMLEFT
    } else if (on_right_edge && in_bottom_corner) || (on_bottom_edge && in_right_corner) {
        HTBOTTOMRIGHT
    } else if on_left_edge {
        HTLEFT
    } else if on_right_edge {
        HTRIGHT
    } else if on_top_edge {
        HTTOP
    } else if on_bottom_edge {
        HTBOTTOM
    } else {
        HTCLIENT
    }
}

/// 纯函数：剥离经典 3D 边框扩展样式位（WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME | WS_EX_CLIENTEDGE）
#[inline]
pub const fn strip_frameless_ex_style(ex_style: u32) -> u32 {
    ex_style & !(WS_EX_WINDOWEDGE.0 | WS_EX_DLGMODALFRAME.0 | WS_EX_CLIENTEDGE.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_CLIPSIBLINGS, WS_EX_ACCEPTFILES, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SIZEBOX, WS_VISIBLE,
    };

    #[test]
    fn auto_heal_triggers_only_when_button_released_and_grab_leaked() {
        assert!(should_auto_heal_pointer_grab_on_mousemove(
            false, false, true, false
        ));
        assert!(!should_auto_heal_pointer_grab_on_mousemove(
            true, true, true, false
        ));
        assert!(!should_auto_heal_pointer_grab_on_mousemove(
            false, true, true, false
        ));
        assert!(!should_auto_heal_pointer_grab_on_mousemove(
            false, false, false, false
        ));
        assert!(!should_auto_heal_pointer_grab_on_mousemove(
            false, false, true, true
        ));
    }

    #[test]
    fn closed_grab_cursor_never_locks_outside_active_sizemove_drag() {
        assert!(should_force_closed_grab_cursor(true, true, true));
        assert!(!should_force_closed_grab_cursor(true, false, true));
        assert!(!should_force_closed_grab_cursor(true, true, false));
        assert!(!should_force_closed_grab_cursor(false, true, true));
    }

    #[test]
    fn window_activated_suppressed_while_in_no_activate_mode() {
        assert!(should_emit_window_activated(true, false));
        assert!(!should_emit_window_activated(true, true));
        assert!(!should_emit_window_activated(false, false));
        assert!(!should_emit_window_activated(false, true));
    }

    #[test]
    fn client_lparam_roundtrips_negative_offscreen_coordinates() {
        let lp = make_client_lparam(-10000, -10000);
        let x = (lp.0 as u16) as i16;
        let y = ((lp.0 >> 16) as u16) as i16;
        assert_eq!(x, -10000);
        assert_eq!(y, -10000);
    }

    #[test]
    fn frameless_style_sanitizer_strips_caption_while_preserving_resize_and_max() {
        let winit_default = WS_CAPTION.0
            | WS_BORDER.0
            | WS_DLGFRAME.0
            | WS_SYSMENU.0
            | WS_CLIPSIBLINGS.0
            | WS_SIZEBOX.0
            | WS_MAXIMIZEBOX.0
            | WS_MINIMIZEBOX.0
            | WS_VISIBLE.0;
        let clean = strip_frameless_caption_style(winit_default);
        assert_eq!(clean & WS_CAPTION.0, 0);
        assert_eq!(clean & WS_BORDER.0, 0);
        assert_eq!(clean & WS_DLGFRAME.0, 0);
        // 必须保留 WS_SYSMENU | WS_SIZEBOX | WS_MAXIMIZEBOX 保障原生 8 向缩放与 Aero Snap
        assert_ne!(clean & WS_SYSMENU.0, 0);
        assert_ne!(clean & WS_SIZEBOX.0, 0);
        assert_ne!(clean & WS_MAXIMIZEBOX.0, 0);
        assert_ne!(clean & WS_MINIMIZEBOX.0, 0);
        assert_ne!(clean & WS_CLIPSIBLINGS.0, 0);
        assert_ne!(clean & WS_VISIBLE.0, 0);

        let ensured = ensure_resizable_frameless_style(WS_VISIBLE.0 | WS_CAPTION.0);
        assert_eq!(ensured & WS_CAPTION.0, 0);
        assert_ne!(ensured & WS_SYSMENU.0, 0);
        assert_ne!(ensured & WS_THICKFRAME.0, 0);
        assert_ne!(ensured & WS_MAXIMIZEBOX.0, 0);

        let winit_ex = WS_EX_WINDOWEDGE.0
            | WS_EX_DLGMODALFRAME.0
            | WS_EX_CLIENTEDGE.0
            | WS_EX_TOOLWINDOW.0
            | WS_EX_NOACTIVATE.0
            | WS_EX_TOPMOST.0
            | WS_EX_ACCEPTFILES.0;
        let clean_ex = strip_frameless_ex_style(winit_ex);
        assert_eq!(clean_ex & WS_EX_WINDOWEDGE.0, 0);
        assert_eq!(clean_ex & WS_EX_DLGMODALFRAME.0, 0);
        assert_eq!(clean_ex & WS_EX_CLIENTEDGE.0, 0);
        assert_ne!(clean_ex & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(clean_ex & WS_EX_NOACTIVATE.0, 0);
        assert_ne!(clean_ex & WS_EX_TOPMOST.0, 0);
        assert_ne!(clean_ex & WS_EX_ACCEPTFILES.0, 0);
    }

    #[test]
    fn theme_background_colorref_matches_tokens_bgr_order() {
        assert_eq!(theme_background_colorref(true), 0x0016_1211);
        assert_eq!(theme_background_colorref(false), 0x00FA_FAFA);
        assert_eq!(theme_background_colorref_for_contrast(true, true), 0x0000_0000);
        assert_eq!(
            theme_background_colorref_for_contrast(false, true),
            0x00FF_FFFF
        );
    }

    #[test]
    fn raw_input_remove_descriptor_targets_generic_mouse_and_keyboard_with_null_hwnd() {
        let devs = build_winit_raw_input_remove_devices();
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].usUsagePage, 0x01);
        assert_eq!(devs[0].usUsage, 0x02);
        assert_eq!(devs[0].dwFlags, RIDEV_REMOVE);
        assert!(devs[0].hwndTarget.0.is_null());

        assert_eq!(devs[1].usUsagePage, 0x01);
        assert_eq!(devs[1].usUsage, 0x06);
        assert_eq!(devs[1].dwFlags, RIDEV_REMOVE);
        assert!(devs[1].hwndTarget.0.is_null());
    }

    #[test]
    fn min_window_dimensions_match_compact_narrow_mode_contract() {
        assert_eq!(MIN_WINDOW_WIDTH_DIP, 380);
        assert_eq!(MIN_WINDOW_HEIGHT_DIP, 360);
    }

    #[test]
    fn win32_hardware_vk_shortcut_resolver_supports_main_numpad_and_ime_safe_combos() {
        assert_eq!(
            resolve_win32_shortcut_command(0x31, false, true, false, false),
            Some(("AltDigit", 1))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x39, false, true, true, false),
            Some(("AltDigit", 9))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x61, false, true, false, false),
            Some(("AltDigit", 1))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x69, false, true, true, false),
            Some(("AltDigit", 9))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x46, true, false, false, false),
            Some(("FocusSearch", 0))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x50, true, false, false, false),
            Some(("TogglePin", 0))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x71, false, false, false, false),
            Some(("EditNote", 0))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x71, true, false, false, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x71, false, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x71, false, false, true, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x31, true, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x31, false, true, false, true),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x46, true, false, true, false),
            None
        );
    }

    #[test]
    fn win32_group_nav_resolver_covers_arrows_chords_rocker_gestures_and_exclusions() {
        assert_eq!(
            resolve_win32_group_nav_command(0x25, false, false, false, false),
            Some((-1, true))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x27, false, false, false, false),
            Some((1, true))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x25, true, false, false, false),
            Some((-1, false))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x27, true, false, false, false),
            Some((1, false))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x25, false, true, false, false),
            Some((-1, false))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x27, false, true, false, false),
            Some((1, false))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, true, false, false, false),
            Some((1, false))
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, true, false, true, false),
            Some((-1, false))
        );

        assert_eq!(
            resolve_win32_group_nav_command(0x25, false, false, true, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x27, true, false, true, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x25, true, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x25, false, false, false, true),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, false, false, false, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, false, false, true, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, false, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, true, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_group_nav_command(0x09, true, false, false, true),
            None
        );

        for &(step, bare) in &[(-1, true), (1, true), (-1, false), (1, false)] {
            assert_eq!(
                unpack_group_nav_wparam(pack_group_nav_wparam(step, bare)),
                (step, bare)
            );
        }
    }

    #[test]
    fn scoped_local_hide_guard_suppresses_spurious_window_deactivated_and_restores_nested_state() {
        assert!(should_emit_window_deactivated(false, false));
        assert!(!should_emit_window_deactivated(true, false));
        assert!(!should_emit_window_deactivated(false, true));
        assert!(!should_emit_window_deactivated(true, true));

        let suppress = AtomicBool::new(false);
        assert!(!suppress.load(Ordering::Acquire));
        {
            let _outer = ScopedAtomicBoolGuard::enter(&suppress);
            assert!(suppress.load(Ordering::Acquire));
            assert!(!should_emit_window_deactivated(
                false,
                suppress.load(Ordering::Acquire)
            ));
            {
                let _inner = ScopedAtomicBoolGuard::enter(&suppress);
                assert!(suppress.load(Ordering::Acquire));
            }
            assert!(suppress.load(Ordering::Acquire));
        }
        assert!(!suppress.load(Ordering::Acquire));
        assert!(should_emit_window_deactivated(
            false,
            suppress.load(Ordering::Acquire)
        ));
    }

    #[test]
    fn wheel_lparam_unpack_and_client_rect_check_handle_negative_multi_monitor_coords() {
        let lp_neg = make_client_lparam(-1280, -360);
        assert_eq!(unpack_signed_lparam_point(lp_neg), (-1280, -360));

        let lp_pos = make_client_lparam(1920, 1080);
        assert_eq!(unpack_signed_lparam_point(lp_pos), (1920, 1080));

        let rc = RECT {
            left: 0,
            top: 0,
            right: 760,
            bottom: 560,
        };
        assert!(client_point_inside_rect(0, 0, &rc));
        assert!(client_point_inside_rect(759, 559, &rc));
        assert!(!client_point_inside_rect(-1, 100, &rc));
        assert!(!client_point_inside_rect(760, 100, &rc));
        assert!(!client_point_inside_rect(100, 560, &rc));
    }

    #[test]
    fn enter_fallback_policy_and_key_resolver_guard_paste_shift_editors_modals_and_ime() {
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_RETURN.0, false, false, false, false),
            Some(false)
        );
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_RETURN.0, false, false, true, false),
            Some(true)
        );
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_RETURN.0, true, false, false, false),
            None
        );
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_RETURN.0, true, false, true, false),
            None
        );
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_RETURN.0, false, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_RETURN.0, false, false, false, true),
            None
        );
        assert_eq!(
            resolve_win32_enter_fallback_key(VK_ESCAPE.0, false, false, false, false),
            None
        );

        assert!(should_dispatch_enter_fallback(
            true, false, false, false, false, false, false, false
        ));

        assert!(!should_dispatch_enter_fallback(
            false, false, false, false, false, false, false, false
        ));
        assert!(!should_dispatch_enter_fallback(
            true, true, false, false, false, false, false, false
        ));
        assert!(!should_dispatch_enter_fallback(
            true, false, true, false, false, false, false, false
        ));

        assert!(!should_dispatch_enter_fallback(
            true, false, false, true, false, false, false, false
        ));
        assert!(!should_dispatch_enter_fallback(
            true, false, false, false, true, false, false, false
        ));
        assert!(!should_dispatch_enter_fallback(
            true, false, false, false, false, true, false, false
        ));
        assert!(!should_dispatch_enter_fallback(
            true, false, false, false, false, false, true, false
        ));
        assert!(!should_dispatch_enter_fallback(
            true, false, false, false, false, false, false, true
        ));
    }

    #[test]
    fn win32_shortcut_resolver_maps_alt_arrow_and_alt_home_for_pin_reorder_without_beep() {
        assert_eq!(
            resolve_win32_shortcut_command(0x26, false, true, false, false),
            Some(("PinMoveUp", 0))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x28, false, true, false, false),
            Some(("PinMoveDown", 0))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x24, false, true, false, false),
            Some(("PinMoveTop", 0))
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x26, true, true, false, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x26, false, true, true, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x24, false, true, false, true),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x26, false, false, false, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x28, false, false, false, false),
            None
        );
        assert_eq!(
            resolve_win32_shortcut_command(0x24, false, false, false, false),
            None
        );
    }

    #[test]
    fn native_8way_resize_hit_test_covers_all_edges_corners_and_negative_monitors() {
        let rc = RECT {
            left: -1200,
            top: 100,
            right: -400,
            bottom: 700,
        };
        let edge = 9;
        let corner = 15;
        // 4 个角点（四角优先扩展至 corner，且支持负坐标副屏）
        assert_eq!(hit_test_clipboard_resize_8way(-1199, 102, &rc, edge, corner), HTTOPLEFT);
        assert_eq!(hit_test_clipboard_resize_8way(-1188, 104, &rc, edge, corner), HTTOPLEFT);
        assert_eq!(hit_test_clipboard_resize_8way(-402, 103, &rc, edge, corner), HTTOPRIGHT);
        assert_eq!(hit_test_clipboard_resize_8way(-1196, 698, &rc, edge, corner), HTBOTTOMLEFT);
        assert_eq!(hit_test_clipboard_resize_8way(-404, 696, &rc, edge, corner), HTBOTTOMRIGHT);
        // 4 条边
        assert_eq!(hit_test_clipboard_resize_8way(-1196, 400, &rc, edge, corner), HTLEFT);
        assert_eq!(hit_test_clipboard_resize_8way(-404, 400, &rc, edge, corner), HTRIGHT);
        assert_eq!(hit_test_clipboard_resize_8way(-800, 104, &rc, edge, corner), HTTOP);
        assert_eq!(hit_test_clipboard_resize_8way(-800, 695, &rc, edge, corner), HTBOTTOM);
        // 客户区内部及右上角关闭按钮中心（距右边 24px、距顶 22px）严禁误判为缩放
        assert_eq!(hit_test_clipboard_resize_8way(-800, 400, &rc, edge, corner), HTCLIENT);
        assert_eq!(hit_test_clipboard_resize_8way(-424, 122, &rc, edge, corner), HTCLIENT);
        // 窗口外部严格回退 HTCLIENT
        assert_eq!(hit_test_clipboard_resize_8way(-1201, 400, &rc, edge, corner), HTCLIENT);
        assert_eq!(hit_test_clipboard_resize_8way(-400, 400, &rc, edge, corner), HTCLIENT);
        // 命中判定辅助与单双栏动态最小宽度
        for ht in [
            HTLEFT,
            HTRIGHT,
            HTTOP,
            HTTOPLEFT,
            HTTOPRIGHT,
            HTBOTTOM,
            HTBOTTOMLEFT,
            HTBOTTOMRIGHT,
        ] {
            assert!(is_clipboard_resize_hit_test(ht));
        }
        assert!(!is_clipboard_resize_hit_test(HTCLIENT));
        assert_eq!(resolve_clipboard_min_width_dip(false, false), MIN_WINDOW_WIDTH_DIP);
        assert_eq!(resolve_clipboard_min_width_dip(true, true), MIN_WINDOW_WIDTH_DIP);
        assert_eq!(resolve_clipboard_min_width_dip(true, false), MIN_SPLIT_PANE_WIDTH_DIP);
    }
}

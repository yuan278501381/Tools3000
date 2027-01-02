// ─────────────────────────────────────────────────────────────────────────────
// resize.rs — 跨 UI 引擎无边框窗口原生 8 向缩放与无焦就地摘除通用原语
//
// 通用层红线：
//   - 零业务依赖、零 UI 框架依赖，供 GPUI / Slint / 原生 Win32 窗口统一复用；
//   - `strip_no_activate_style_in_place` 与 `ensure_resizable_frameless_style_in_place`
//     在 `WM_MOUSEACTIVATE` / `WM_NCLBUTTONDOWN` 临界区内严禁调用
//     `SetWindowPos(..., SWP_FRAMECHANGED)`，彻底杜绝同步重入非客户区消息打断
//     Windows 内核原生 `SC_SIZE` 拖拽启动（根治无焦态首次拖边缘 `dw=0`）。
// ─────────────────────────────────────────────────────────────────────────────

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, IsWindow, SetWindowLongPtrW, GWL_EXSTYLE, GWL_STYLE, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_NOACTIVATE, WS_MAXIMIZEBOX, WS_SYSMENU,
    WS_THICKFRAME,
};

/// 通用无边框可调窗口非客户区 8 向缩放基准厚度（逻辑 DIP）：
/// 6 DIP 边宽 + 10 DIP 角宽在 100%~200% DPI 下顺手易抓且不侵占顶栏右上角按钮区；
/// 带顶部专有拖窗手柄带的浮窗（如剪贴板）顶边缩窄至 4 DIP，避免 `HTTOP` 吞噬顶栏拖动手柄。
pub const DEFAULT_RESIZE_EDGE_DIP: f32 = 6.0;
pub const DEFAULT_TOP_RESIZE_EDGE_WITH_DRAG_STRIP_DIP: f32 = 4.0;
pub const DEFAULT_RESIZE_CORNER_DIP: f32 = 10.0;

/// 纯函数：判定 Win32 `WM_NCHITTEST` 返回码是否属于 8 向缩放边/角热区。
#[inline]
pub const fn is_resize_hit_test(ht: u32) -> bool {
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

/// 纯函数：将 `WM_NCHITTEST` 8 向缩放命中码映射为对应的 `WM_SYSCOMMAND` `SC_SIZE + WMSZ_*` 指令码。
#[inline]
pub const fn sc_size_wparam_for_hit_test(ht: u32) -> Option<usize> {
    match ht {
        HTLEFT => Some(0xF001),        // SC_SIZE + WMSZ_LEFT
        HTRIGHT => Some(0xF002),       // SC_SIZE + WMSZ_RIGHT
        HTTOP => Some(0xF003),         // SC_SIZE + WMSZ_TOP
        HTTOPLEFT => Some(0xF004),     // SC_SIZE + WMSZ_TOPLEFT
        HTTOPRIGHT => Some(0xF005),    // SC_SIZE + WMSZ_TOPRIGHT
        HTBOTTOM => Some(0xF006),      // SC_SIZE + WMSZ_BOTTOM
        HTBOTTOMLEFT => Some(0xF007),  // SC_SIZE + WMSZ_BOTTOMLEFT
        HTBOTTOMRIGHT => Some(0xF008), // SC_SIZE + WMSZ_BOTTOMRIGHT
        _ => None,
    }
}

/// 纯函数：计算无边框窗口 8 向缩放热区命中码（支持顶边独立厚度，防止 `HTTOP` 吞噬顶部拖窗手柄带）。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn hit_test_8way_with_top_edge(
    cursor_x: i32,
    cursor_y: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    edge_px: i32,
    top_edge_px: i32,
    corner_px: i32,
) -> u32 {
    if edge_px <= 0 || right <= left || bottom <= top {
        return HTCLIENT;
    }
    if cursor_x < left || cursor_x >= right || cursor_y < top || cursor_y >= bottom {
        return HTCLIENT;
    }
    let eff_top_edge = if top_edge_px > 0 { top_edge_px } else { edge_px };
    let eff_corner = if corner_px > edge_px {
        corner_px
    } else {
        edge_px
    };
    let dx_l = cursor_x - left;
    let dx_r = right - 1 - cursor_x;
    let dy_t = cursor_y - top;
    let dy_b = bottom - 1 - cursor_y;

    let on_left_edge = dx_l < edge_px;
    let on_right_edge = dx_r < edge_px;
    let on_top_edge = dy_t < eff_top_edge;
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

/// 纯函数：计算无边框窗口 8 向缩放热区命中码（支持副屏负坐标与边/角独立抓手厚度）。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn hit_test_8way_with_corner(
    cursor_x: i32,
    cursor_y: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    edge_px: i32,
    corner_px: i32,
) -> u32 {
    hit_test_8way_with_top_edge(
        cursor_x, cursor_y, left, top, right, bottom, edge_px, edge_px, corner_px,
    )
}

/// 纯函数：剥离无边框窗口多余标题栏与经典边框位（`WS_CAPTION | WS_DLGFRAME | WS_BORDER`），
/// 完整保留 `WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX` 以保障内核原生缩放。
#[inline]
pub const fn strip_frameless_caption_style_bits(style: u32) -> u32 {
    style & !(WS_CAPTION.0 | WS_DLGFRAME.0 | WS_BORDER.0)
}

/// 纯函数：确保可调无边框窗口具备完整原生 8 向缩放与系统菜单样式位。
#[inline]
pub const fn ensure_resizable_frameless_style_bits(style: u32) -> u32 {
    strip_frameless_caption_style_bits(style) | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0
}

/// 临界区安全原语：仅通过 `SetWindowLongPtrW` 就地摘除 `WS_EX_NOACTIVATE`，
/// **严禁调用 `SetWindowPos(..., SWP_FRAMECHANGED)`**，避免在 `WM_MOUSEACTIVATE` /
/// `WM_NCLBUTTONDOWN` 内部同步重发非客户区重算消息打断内核 `SC_SIZE` 启动。
/// 返回本次是否实际修改了扩展样式位。
pub fn strip_no_activate_style_in_place(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mask = WS_EX_NOACTIVATE.0 as isize;
        if (ex & mask) != 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !mask);
            return true;
        }
    }
    false
}

/// 临界区安全原语：仅通过 `SetWindowLongPtrW` 就地补齐可调无边框窗口所需 `GWL_STYLE` 位，
/// **不触发 `SWP_FRAMECHANGED`**，专供 `WM_NCLBUTTONDOWN` 启动缩放前零中断兜底。
/// 返回本次是否实际修改了样式位。
pub fn ensure_resizable_frameless_style_in_place(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        let cur = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let next = ensure_resizable_frameless_style_bits(cur);
        if next != cur {
            SetWindowLongPtrW(hwnd, GWL_STYLE, next as isize);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WS_MINIMIZEBOX, WS_VISIBLE};

    #[test]
    fn hit_test_8way_with_corner_supports_negative_monitors_and_corner_zone() {
        let (l, t, r, b) = (-1920, -200, -1120, 400);
        // 8 个边/角全部精准命中
        assert_eq!(hit_test_8way_with_corner(l, t + 100, l, t, r, b, 6, 10), HTLEFT);
        assert_eq!(hit_test_8way_with_corner(r - 1, t + 100, l, t, r, b, 6, 10), HTRIGHT);
        assert_eq!(hit_test_8way_with_corner(l + 200, t, l, t, r, b, 6, 10), HTTOP);
        assert_eq!(hit_test_8way_with_corner(l + 200, b - 1, l, t, r, b, 6, 10), HTBOTTOM);
        // 角热区宽于边热区：距左 8px、距顶 2px 命中 HTTOPLEFT
        assert_eq!(hit_test_8way_with_corner(l + 8, t + 2, l, t, r, b, 6, 10), HTTOPLEFT);
        assert_eq!(hit_test_8way_with_corner(r - 9, t + 2, l, t, r, b, 6, 10), HTTOPRIGHT);
        assert_eq!(hit_test_8way_with_corner(l + 8, b - 2, l, t, r, b, 6, 10), HTBOTTOMLEFT);
        assert_eq!(hit_test_8way_with_corner(r - 9, b - 2, l, t, r, b, 6, 10), HTBOTTOMRIGHT);
        // 内区与窗外均返回 HTCLIENT
        assert_eq!(hit_test_8way_with_corner(l + 20, t + 20, l, t, r, b, 6, 10), HTCLIENT);
        assert_eq!(hit_test_8way_with_corner(l - 1, t + 20, l, t, r, b, 6, 10), HTCLIENT);
        assert_eq!(hit_test_8way_with_corner(r, t + 20, l, t, r, b, 6, 10), HTCLIENT);
    }

    #[test]
    fn resize_hit_test_classifier_and_sc_size_mapping_are_complete() {
        let cases = [
            (HTLEFT, 0xF001),
            (HTRIGHT, 0xF002),
            (HTTOP, 0xF003),
            (HTTOPLEFT, 0xF004),
            (HTTOPRIGHT, 0xF005),
            (HTBOTTOM, 0xF006),
            (HTBOTTOMLEFT, 0xF007),
            (HTBOTTOMRIGHT, 0xF008),
        ];
        for (ht, sc) in cases {
            assert!(is_resize_hit_test(ht));
            assert_eq!(sc_size_wparam_for_hit_test(ht), Some(sc));
        }
        assert!(!is_resize_hit_test(HTCLIENT));
        assert_eq!(sc_size_wparam_for_hit_test(HTCLIENT), None);
    }

    #[test]
    fn frameless_style_bits_preserve_sysmenu_and_thickframe() {
        let raw = WS_VISIBLE.0 | WS_CAPTION.0 | WS_BORDER.0 | WS_DLGFRAME.0 | WS_MINIMIZEBOX.0;
        let ensured = ensure_resizable_frameless_style_bits(raw);
        assert_eq!(ensured & WS_CAPTION.0, 0);
        assert_eq!(ensured & WS_BORDER.0, 0);
        assert_eq!(ensured & WS_DLGFRAME.0, 0);
        assert_ne!(ensured & WS_SYSMENU.0, 0);
        assert_ne!(ensured & WS_THICKFRAME.0, 0);
        assert_ne!(ensured & WS_MAXIMIZEBOX.0, 0);
        assert_ne!(ensured & WS_MINIMIZEBOX.0, 0);
        assert_ne!(ensured & WS_VISIBLE.0, 0);
    }

    #[test]
    fn hit_test_8way_with_top_edge_keeps_top_drag_strip_grabbable() {
        let (l, t, r, b) = (100, 100, 900, 700);
        // 150% DPI: side edge=9px, top edge=6px (4 DIP), corner=15px
        // 顶部 0..5px 仍支持 HTTOP 上下缩放，而 6..14px 的拖动手柄带必须返回 HTCLIENT 交给无焦直拖
        assert_eq!(hit_test_8way_with_top_edge(l + 200, t + 5, l, t, r, b, 9, 6, 15), HTTOP);
        assert_eq!(hit_test_8way_with_top_edge(l + 200, t + 6, l, t, r, b, 9, 6, 15), HTCLIENT);
        assert_eq!(hit_test_8way_with_top_edge(l + 200, t + 10, l, t, r, b, 9, 6, 15), HTCLIENT);
        // 左右下三边维持 9px 顺手厚度
        assert_eq!(hit_test_8way_with_top_edge(l + 8, t + 200, l, t, r, b, 9, 6, 15), HTLEFT);
        assert_eq!(hit_test_8way_with_top_edge(r - 9, t + 200, l, t, r, b, 9, 6, 15), HTRIGHT);
        assert_eq!(hit_test_8way_with_top_edge(l + 200, b - 9, l, t, r, b, 9, 6, 15), HTBOTTOM);
        // 四角维持 15px 顺手角抓手
        assert_eq!(hit_test_8way_with_top_edge(l + 12, t + 2, l, t, r, b, 9, 6, 15), HTTOPLEFT);
        assert_eq!(hit_test_8way_with_top_edge(r - 13, t + 2, l, t, r, b, 9, 6, 15), HTTOPRIGHT);
    }
}

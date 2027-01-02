//! `Tools3000_ScrollCaptureDock` — 自适应避让 4 边全景预览胶片舱。
//!
//! 1:1 对齐 `main:src/capture/{ScrollCaptureOverlayDock.cpp,ScrollFilmstripDockPolicy.h}`：
//! - 实时视口雷达高亮框（含四角 L 型精密角标与反向扩展翠绿脉冲）；
//! - 4 向越界回跳微胶囊（`JumpToTopCrop` / `JumpToBottomCrop` / `JumpToLeftCrop` / `JumpToRightCrop`）；
//! - 拖拽裁切柄贴近视口边缘自动二次阻尼滚卷 (`TIMER_DOCK_AUTO_SCROLL`, 16ms)；
//! - `WM_MOUSEWHEEL` + `WM_MOUSEHWHEEL` 双向滚轮卷动；
//! - `Shift` 线性 `1/5` 虚拟坐标微调（彻底消除指数阻尼齿轮失真，松开无缝 1:1 跟手）；
//! - 基于 `stitched_revision` 的缩略图纹理缓存（无增量变化时 0 CPU 重缩放）；
//! - 所在显示器工作区停靠 + `WM_CAPTURECHANGED` 清理 + `SC_KEYMENU`/`SC_CONTEXTHELP`/`WM_HELP` 拦截。

use std::cell::RefCell;
use std::ffi::c_void;

use t3k_capture_scroll::PAN_DEFAULT_BUDGET_BYTES;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, RectF, RectI, SharedGpuContext,
    ThemePalette, draw_glass_panel,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::{D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{HIMC, ImmAssociateContextEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_DOWN, VK_LEFT, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, IDC_HAND, IDC_SIZEALL, IDC_SIZENS, IDC_SIZEWE,
    KillTimer, LoadCursorW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SetCursor, SetTimer,
    WM_CAPTURECHANGED, WM_CLOSE, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR,
    WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCOMMAND,
    WM_TIMER,
};
use windows_numerics::Vector2;

use crate::dcomp_surface::{
    OverlaySurfaceTier, ensure_dcomp_popup_window, present_dcomp_or_layered_glass_window,
};
use crate::native_win::{
    TextDrawOptions, apply_display_affinity, color_to_d2d, draw_image_buf_d2d,
    draw_themed_text_d2d, draw_themed_text_with_options_d2d, hide_native_window,
    make_backdrop_query, now_epoch_ms,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::bitmap_cache::{D2dBitmapCache, compute_image_buf_cache_key};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::render::frame_pacer::coalesce_pending_mouse_moves;
use crate::theme_sync::OverlayThemeHub;

thread_local! {
    static DOCK_BITMAP_CACHE: RefCell<D2dBitmapCache> =
        RefCell::new(D2dBitmapCache::new(4, 16 * 1024 * 1024));
}

/// 释放长截图预览胶片舱缩略图 GPU 纹理缓存（冷路径关闭/退场联动调用）。
pub fn release_dock_bitmap_cache() {
    DOCK_BITMAP_CACHE.with(|c| c.borrow_mut().clear());
}

use super::auto_scroll::{ScrollViewportRadar, query_work_area_for_rect};
use super::editor_overlay::{MIN_CROP_DIMENSION_PX, clamp_scroll_crop_range};
use super::{
    CLASS_SCROLL_DOCK, ScrollCaptureOverlay, ScrollCropRange, ScrollOverlayMode,
    ScrollRuntimeState, loupe, stop_scroll_capture_live,
};

pub const TIMER_DOCK_AUTO_SCROLL: usize = 2;
const DOCK_AUTO_SCROLL_INTERVAL_MS: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollDockHitTarget {
    #[default]
    None,
    UndoSegment,
    ResetCrop,
    CropTopHandle,
    CropBottomHandle,
    CropLeftHandle,
    CropRightHandle,
    JumpToTopCrop,
    JumpToBottomCrop,
    JumpToLeftCrop,
    JumpToRightCrop,
    Viewport,
}

#[derive(Debug, Clone, Default)]
pub struct ScrollDockLayout {
    pub panel_w: f32,
    pub panel_h: f32,
    pub dock_orientation: u8,
    pub enable_v_crop: bool,
    pub enable_h_crop: bool,
    pub header_rect: RectF,
    pub undo_btn_rect: RectF,
    pub reset_btn_rect: RectF,
    pub show_reset_btn: bool,
    pub undo_enabled: bool,
    pub badge_rect: RectF,
    pub viewport_rect: RectF,
    pub inner_pad_x: f32,
    pub inner_pad_y: f32,
    pub image_rect: RectF,
    pub max_scroll_x: f32,
    pub max_scroll_y: f32,
    pub clamped_scroll_x: f32,
    pub clamped_scroll_y: f32,
    pub top_crop_y: f32,
    pub bottom_crop_y: f32,
    pub left_crop_x: f32,
    pub right_crop_x: f32,
    pub top_handle_rect: RectF,
    pub bottom_handle_rect: RectF,
    pub left_handle_rect: RectF,
    pub right_handle_rect: RectF,
    pub top_crop_out_of_view: bool,
    pub bottom_crop_out_of_view: bool,
    pub left_crop_out_of_view: bool,
    pub right_crop_out_of_view: bool,
    pub jump_to_top_rect: RectF,
    pub jump_to_bottom_rect: RectF,
    pub jump_to_left_rect: RectF,
    pub jump_to_right_rect: RectF,
}

/// 纯函数：`Shift` 线性 `1/5` 虚拟坐标步进（1:1 对齐 `main:ScrollCaptureOverlayDock.cpp:958-961`，彻底消除齿轮失真）。
#[inline]
pub fn advance_dock_crop_drag_virtual(virtual_pos: f32, raw_delta: f32, shift_fine: bool) -> f32 {
    let gain = if shift_fine { 0.20 } else { 1.0 };
    virtual_pos + raw_delta * gain
}

/// 纯函数：将实时视口雷达像素矩形精确映射到胶片舱内容坐标。
pub fn compute_dock_viewport_radar_rect(
    layout: &ScrollDockLayout,
    radar: ScrollViewportRadar,
    now_ms: u64,
) -> Option<(RectF, bool)> {
    if !radar.valid
        || radar.canvas_w <= 0
        || radar.canvas_h <= 0
        || radar.view_w <= 0
        || radar.view_h <= 0
    {
        return None;
    }
    let content_w = layout.image_rect.width();
    let content_h = layout.image_rect.height();
    if content_w <= 1.0 || content_h <= 1.0 {
        return None;
    }
    let sx = content_w / (radar.canvas_w as f32);
    let sy = content_h / (radar.canvas_h as f32);
    let rw = ((radar.view_w as f32) * sx).max(6.0).min(content_w);
    let rh = ((radar.view_h as f32) * sy).max(6.0).min(content_h);
    let rx0 = (layout.image_rect.left + (radar.view_x as f32) * sx)
        .clamp(layout.image_rect.left, (layout.image_rect.right - rw).max(layout.image_rect.left));
    let ry0 = (layout.image_rect.top + (radar.view_y as f32) * sy)
        .clamp(layout.image_rect.top, (layout.image_rect.bottom - rh).max(layout.image_rect.top));
    Some((
        RectF::new(rx0, ry0, rx0 + rw, ry0 + rh),
        radar.is_edge_flash_active(now_ms),
    ))
}

/// 纯函数：拖拽裁切柄靠近视口上下边缘时的二次阻尼自动滚卷步长（px/16ms）。
pub fn compute_dock_auto_scroll_step_y(pointer_y: f32, viewport_rect: RectF, dpi_scale: f32) -> f32 {
    let s = dpi_scale.max(1.0);
    let vp_h = viewport_rect.height();
    if vp_h <= 4.0 {
        return 0.0;
    }
    let edge_zone = (26.0 * s).min(vp_h * 0.25);
    let top_th = viewport_rect.top + edge_zone;
    let bot_th = viewport_rect.bottom - edge_zone;
    let speed = |depth: f32| {
        let norm = (depth / (edge_zone * 2.2)).clamp(0.0, 1.0);
        (2.8 + 22.0 * norm * norm) * s
    };
    if pointer_y < top_th {
        -speed(top_th - pointer_y)
    } else if pointer_y > bot_th {
        speed(pointer_y - bot_th)
    } else {
        0.0
    }
}

/// 纯函数：拖拽裁切柄靠近视口左右边缘时的二次阻尼自动滚卷步长（px/16ms）。
pub fn compute_dock_auto_scroll_step_x(pointer_x: f32, viewport_rect: RectF, dpi_scale: f32) -> f32 {
    let s = dpi_scale.max(1.0);
    let vp_w = viewport_rect.width();
    if vp_w <= 4.0 {
        return 0.0;
    }
    let edge_zone = (28.0 * s).min(vp_w * 0.25);
    let left_th = viewport_rect.left + edge_zone;
    let right_th = viewport_rect.right - edge_zone;
    let speed = |depth: f32| {
        let norm = (depth / (edge_zone * 2.2)).clamp(0.0, 1.0);
        (2.8 + 22.0 * norm * norm) * s
    };
    if pointer_x < left_th {
        -speed(left_th - pointer_x)
    } else if pointer_x > right_th {
        speed(pointer_x - right_th)
    } else {
        0.0
    }
}

/// 纯函数：计算使目标原图行在 Dock 视口中清晰可见的 `scroll_y` 偏移。
pub fn compute_dock_scroll_to_reveal_row(
    target_row: i32,
    full_h: i32,
    layout: &ScrollDockLayout,
    align_head: bool,
    align_tail: bool,
) -> f32 {
    if layout.max_scroll_y <= 0.5 || full_h <= 0 || layout.image_rect.height() <= 0.5 {
        return 0.0;
    }
    if align_head && target_row <= 0 {
        return 0.0;
    }
    if align_tail && target_row >= full_h {
        return layout.max_scroll_y;
    }
    let frac = (target_row as f32 / full_h as f32).clamp(0.0, 1.0);
    let pos = frac * layout.image_rect.height();
    let usable_h = (layout.viewport_rect.height() - layout.inner_pad_y * 2.0).max(16.0);
    let anchor = if align_head {
        0.28
    } else if align_tail {
        0.72
    } else {
        0.50
    };
    (pos - usable_h * anchor).clamp(0.0, layout.max_scroll_y)
}

/// 纯函数：计算使目标原图列在 Dock 视口中清晰可见的 `scroll_x` 偏移。
pub fn compute_dock_scroll_to_reveal_col(
    target_col: i32,
    full_w: i32,
    layout: &ScrollDockLayout,
    align_head: bool,
    align_tail: bool,
) -> f32 {
    if layout.max_scroll_x <= 0.5 || full_w <= 0 || layout.image_rect.width() <= 0.5 {
        return 0.0;
    }
    if align_head && target_col <= 0 {
        return 0.0;
    }
    if align_tail && target_col >= full_w {
        return layout.max_scroll_x;
    }
    let frac = (target_col as f32 / full_w as f32).clamp(0.0, 1.0);
    let pos = frac * layout.image_rect.width();
    let usable_w = (layout.viewport_rect.width() - layout.inner_pad_x * 2.0).max(16.0);
    let anchor = if align_head {
        0.28
    } else if align_tail {
        0.72
    } else {
        0.50
    };
    (pos - usable_w * anchor).clamp(0.0, layout.max_scroll_x)
}

pub fn compute_dock_target_size(
    full_w: i32,
    full_h: i32,
    work: RectI,
    dpi_scale: f32,
    orientation: u8,
) -> (i32, i32) {
    let s = dpi_scale.max(1.0);
    let max_work_w = (work.width() - (24.0 * s).round() as i32).max(200);
    let max_work_h = (work.height() - (24.0 * s).round() as i32).max(200);
    match orientation {
        1 => {
            let w = ((work.width() as f32 * 0.56).clamp(320.0 * s, 680.0 * s)).round() as i32;
            let aspect = (full_h.max(1) as f32) / (full_w.max(1) as f32);
            let h = ((w as f32 * aspect + 68.0 * s).clamp(150.0 * s, 260.0 * s)).round() as i32;
            (w.min(max_work_w), h.min(max_work_h))
        }
        2 => {
            let w = (280.0 * s).round() as i32;
            let h = (340.0 * s).round() as i32;
            (w.min(max_work_w), h.min(max_work_h))
        }
        _ => {
            let w = (244.0 * s).round() as i32;
            let aspect = (full_h.max(1) as f32) / (full_w.max(1) as f32);
            let ideal_h = ((w as f32 - 20.0 * s) * aspect + 72.0 * s).round() as i32;
            let h = ideal_h.clamp((260.0 * s).round() as i32, (work.height() as f32 * 0.78).round() as i32);
            (w.min(max_work_w), h.min(max_work_h))
        }
    }
}

pub fn compute_dock_placement(
    capture_rect: RectI,
    work: RectI,
    ctrl_rect: RectI,
    dock_w: i32,
    dock_h: i32,
    dpi_scale: f32,
    orientation: u8,
) -> RectI {
    let s = dpi_scale.max(1.0);
    let gap = (12.0 * s).round() as i32;
    let margin = (8.0 * s).round() as i32;

    let clamp_work = |x: i32, y: i32| -> RectI {
        let cx = x.clamp(work.left + margin, (work.right - dock_w - margin).max(work.left + margin));
        let cy = y.clamp(work.top + margin, (work.bottom - dock_h - margin).max(work.top + margin));
        RectI::from_xywh(cx, cy, dock_w, dock_h)
    };
    let overlaps = |a: RectI, b: RectI| -> bool {
        b.width() > 0
            && b.height() > 0
            && a.left < b.right
            && a.right > b.left
            && a.top < b.bottom
            && a.bottom > b.top
    };

    let candidates = if orientation == 1 {
        let cx = (capture_rect.left + capture_rect.right - dock_w) / 2;
        vec![
            clamp_work(cx, capture_rect.bottom + gap),
            clamp_work(cx, capture_rect.top - dock_h - gap),
            clamp_work(capture_rect.right + gap, capture_rect.top),
            clamp_work(capture_rect.left - dock_w - gap, capture_rect.top),
        ]
    } else {
        vec![
            clamp_work(capture_rect.right + gap, capture_rect.top),
            clamp_work(capture_rect.left - dock_w - gap, capture_rect.top),
            clamp_work(work.right - dock_w - margin, capture_rect.top),
            clamp_work(work.left + margin, capture_rect.top),
        ]
    };

    for c in &candidates {
        if !overlaps(*c, capture_rect) && !overlaps(*c, ctrl_rect) {
            return *c;
        }
    }
    for c in &candidates {
        if !overlaps(*c, capture_rect) {
            return *c;
        }
    }
    candidates[0]
}

#[allow(clippy::too_many_arguments)]
pub fn compute_scroll_dock_layout(
    panel_w: f32,
    panel_h: f32,
    full_w: i32,
    full_h: i32,
    crop: ScrollCropRange,
    scroll_x: f32,
    scroll_y: f32,
    crop_modified: bool,
    dpi_scale: f32,
    undo_enabled: bool,
    orientation: u8,
    auto_follow: bool,
) -> ScrollDockLayout {
    let s = dpi_scale.max(1.0);
    let pad = 8.0 * s;
    let header_h = 34.0 * s;
    let footer_h = 24.0 * s;
    let header_rect = RectF::new(pad, 6.0 * s, (panel_w - pad).max(pad + 40.0), 6.0 * s + header_h);
    let btn_sz = 24.0 * s;
    let btn_y = header_rect.top + (header_h - btn_sz) * 0.5;
    let undo_btn_rect = RectF::new(header_rect.right - btn_sz, btn_y, header_rect.right, btn_y + btn_sz);
    let reset_btn_rect = RectF::new(
        undo_btn_rect.left - 4.0 * s - btn_sz,
        btn_y,
        undo_btn_rect.left - 4.0 * s,
        btn_y + btn_sz,
    );

    let badge_rect = RectF::new(
        pad,
        (panel_h - pad - footer_h).max(header_rect.bottom + 24.0),
        (panel_w - pad).max(pad + 40.0),
        (panel_h - pad).max(header_rect.bottom + 24.0 + footer_h),
    );
    let vp_top = header_rect.bottom + 4.0 * s;
    let vp_bot = (badge_rect.top - 4.0 * s).max(vp_top + 40.0);
    let viewport_rect = RectF::new(pad, vp_top, (panel_w - pad).max(pad + 40.0), vp_bot);

    let enable_v_crop = orientation == 0 || orientation == 2;
    let enable_h_crop = orientation == 1 || orientation == 2;
    let inner_pad_x = if enable_h_crop { 14.0 * s } else { 10.0 * s };
    let inner_pad_y = if enable_v_crop { 14.0 * s } else { 10.0 * s };
    let avail_w = (viewport_rect.width() - inner_pad_x * 2.0).max(16.0);
    let avail_h = (viewport_rect.height() - inner_pad_y * 2.0).max(16.0);
    let fw = full_w.max(1) as f32;
    let fh = full_h.max(1) as f32;

    let (disp_w, disp_h) = match orientation {
        1 => {
            let aspect = fw / fh;
            let dh = avail_h;
            let dw = (dh * aspect).max(24.0 * s).min((avail_w * 5.0).max(2200.0 * s));
            (dw, dh)
        }
        2 => {
            let scale_fit = (avail_w / fw).min(avail_h / fh);
            let min_read = scale_fit.max((avail_w.min(avail_h) / fw.min(fh).max(1.0)) * 0.42).min(1.0);
            let eff = scale_fit.max(min_read);
            let mut dw = (fw * eff).max(24.0 * s);
            let mut dh = (fh * eff).max(24.0 * s);
            let max_dim = (avail_w.max(avail_h) * 4.0).max(1800.0 * s);
            if dw > max_dim {
                dh *= max_dim / dw;
                dw = max_dim;
            }
            if dh > max_dim {
                dw *= max_dim / dh;
                dh = max_dim;
            }
            (dw, dh)
        }
        _ => {
            let scale = avail_w / fw;
            let dh = (fh * scale).max(24.0 * s).min((avail_h * 5.0).max(2200.0 * s));
            (avail_w, dh)
        }
    };

    let max_scroll_x = (disp_w - avail_w).max(0.0);
    let max_scroll_y = (disp_h - avail_h).max(0.0);
    let clamped_x = if auto_follow { max_scroll_x } else { scroll_x.clamp(0.0, max_scroll_x) };
    let clamped_y = if auto_follow { max_scroll_y } else { scroll_y.clamp(0.0, max_scroll_y) };

    let content_x = viewport_rect.left + inner_pad_x + (avail_w - disp_w).max(0.0) * 0.5 - clamped_x;
    let content_y = viewport_rect.top + inner_pad_y + (avail_h - disp_h).max(0.0) * 0.5 - clamped_y;
    let image_rect = RectF::new(content_x, content_y, content_x + disp_w, content_y + disp_h);

    let eff_top = crop.top_row.clamp(0, full_h.max(1) - 1);
    let eff_bot = if crop.bottom_row > eff_top && crop.bottom_row <= full_h {
        crop.bottom_row
    } else {
        full_h.max(1)
    };
    let eff_left = crop.left_col.clamp(0, full_w.max(1) - 1);
    let eff_right = if crop.right_col > eff_left && crop.right_col <= full_w {
        crop.right_col
    } else {
        full_w.max(1)
    };

    let top_crop_y = image_rect.top + (eff_top as f32 / fh) * disp_h;
    let bottom_crop_y = image_rect.top + (eff_bot as f32 / fh) * disp_h;
    let left_crop_x = image_rect.left + (eff_left as f32 / fw) * disp_w;
    let right_crop_x = image_rect.left + (eff_right as f32 / fw) * disp_w;

    let h_pill_w = (44.0 * s).min(disp_w * 0.44);
    let h_pill_h = 11.0 * s;
    let v_pill_w = 11.0 * s;
    let v_pill_h = (42.0 * s).min(disp_h * 0.44);
    let mid_x = ((left_crop_x + right_crop_x) * 0.5).clamp(
        viewport_rect.left + h_pill_w * 0.5 + 4.0 * s,
        (viewport_rect.right - h_pill_w * 0.5 - 4.0 * s).max(viewport_rect.left + h_pill_w * 0.5 + 4.0 * s),
    );
    let mid_y = ((top_crop_y + bottom_crop_y) * 0.5).clamp(
        viewport_rect.top + v_pill_h * 0.5 + 4.0 * s,
        (viewport_rect.bottom - v_pill_h * 0.5 - 4.0 * s).max(viewport_rect.top + v_pill_h * 0.5 + 4.0 * s),
    );

    let top_crop_out_of_view = enable_v_crop && top_crop_y < viewport_rect.top + 4.0 * s;
    let bottom_crop_out_of_view = enable_v_crop && bottom_crop_y > viewport_rect.bottom - 4.0 * s;
    let left_crop_out_of_view = enable_h_crop && left_crop_x < viewport_rect.left + 4.0 * s;
    let right_crop_out_of_view = enable_h_crop && right_crop_x > viewport_rect.right - 4.0 * s;

    let vp_mid_x = (viewport_rect.left + viewport_rect.right) * 0.5;
    let vp_mid_y = (viewport_rect.top + viewport_rect.bottom) * 0.5;
    let jump_w = (viewport_rect.width() - 18.0 * s).min(176.0 * s).max(80.0 * s);
    let jump_h = 22.0 * s;
    let jump_to_top_rect = RectF::new(
        vp_mid_x - jump_w * 0.5,
        viewport_rect.top + 6.0 * s,
        vp_mid_x + jump_w * 0.5,
        viewport_rect.top + 6.0 * s + jump_h,
    );
    let jump_to_bottom_rect = RectF::new(
        vp_mid_x - jump_w * 0.5,
        viewport_rect.bottom - 6.0 * s - jump_h,
        vp_mid_x + jump_w * 0.5,
        viewport_rect.bottom - 6.0 * s,
    );
    let h_jump_w = 24.0 * s;
    let h_jump_h = (viewport_rect.height() - 20.0 * s).min(64.0 * s).max(28.0 * s);
    let jump_to_left_rect = RectF::new(
        viewport_rect.left + 5.0 * s,
        vp_mid_y - h_jump_h * 0.5,
        viewport_rect.left + 5.0 * s + h_jump_w,
        vp_mid_y + h_jump_h * 0.5,
    );
    let jump_to_right_rect = RectF::new(
        viewport_rect.right - 5.0 * s - h_jump_w,
        vp_mid_y - h_jump_h * 0.5,
        viewport_rect.right - 5.0 * s,
        vp_mid_y + h_jump_h * 0.5,
    );

    ScrollDockLayout {
        panel_w,
        panel_h,
        dock_orientation: orientation,
        enable_v_crop,
        enable_h_crop,
        header_rect,
        undo_btn_rect,
        reset_btn_rect,
        show_reset_btn: crop_modified,
        undo_enabled,
        badge_rect,
        viewport_rect,
        inner_pad_x,
        inner_pad_y,
        image_rect,
        max_scroll_x,
        max_scroll_y,
        clamped_scroll_x: clamped_x,
        clamped_scroll_y: clamped_y,
        top_crop_y,
        bottom_crop_y,
        left_crop_x,
        right_crop_x,
        top_handle_rect: RectF::new(mid_x - h_pill_w * 0.5, top_crop_y - h_pill_h, mid_x + h_pill_w * 0.5, top_crop_y),
        bottom_handle_rect: RectF::new(mid_x - h_pill_w * 0.5, bottom_crop_y, mid_x + h_pill_w * 0.5, bottom_crop_y + h_pill_h),
        left_handle_rect: RectF::new(left_crop_x - v_pill_w, mid_y - v_pill_h * 0.5, left_crop_x, mid_y + v_pill_h * 0.5),
        right_handle_rect: RectF::new(right_crop_x, mid_y - v_pill_h * 0.5, right_crop_x + v_pill_w, mid_y + v_pill_h * 0.5),
        top_crop_out_of_view,
        bottom_crop_out_of_view,
        left_crop_out_of_view,
        right_crop_out_of_view,
        jump_to_top_rect,
        jump_to_bottom_rect,
        jump_to_left_rect,
        jump_to_right_rect,
    }
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn pt_in(r: RectF, x: f32, y: f32, pad: f32) -> bool {
    r.width() > 0.0
        && r.height() > 0.0
        && x >= r.left - pad
        && x <= r.right + pad
        && y >= r.top - pad
        && y <= r.bottom + pad
}

pub fn hit_test_dock(layout: &ScrollDockLayout, x: f32, y: f32, dpi_scale: f32) -> ScrollDockHitTarget {
    let s = dpi_scale.max(1.0);
    if layout.undo_enabled && pt_in(layout.undo_btn_rect, x, y, 2.0 * s) {
        return ScrollDockHitTarget::UndoSegment;
    }
    if layout.show_reset_btn && pt_in(layout.reset_btn_rect, x, y, 2.0 * s) {
        return ScrollDockHitTarget::ResetCrop;
    }
    if pt_in(layout.viewport_rect, x, y, 6.0 * s) {
        if layout.top_crop_out_of_view && pt_in(layout.jump_to_top_rect, x, y, 2.0 * s) {
            return ScrollDockHitTarget::JumpToTopCrop;
        }
        if layout.bottom_crop_out_of_view && pt_in(layout.jump_to_bottom_rect, x, y, 2.0 * s) {
            return ScrollDockHitTarget::JumpToBottomCrop;
        }
        if layout.left_crop_out_of_view && pt_in(layout.jump_to_left_rect, x, y, 2.0 * s) {
            return ScrollDockHitTarget::JumpToLeftCrop;
        }
        if layout.right_crop_out_of_view && pt_in(layout.jump_to_right_rect, x, y, 2.0 * s) {
            return ScrollDockHitTarget::JumpToRightCrop;
        }

        let hit_pad = 5.0 * s;
        if layout.enable_v_crop {
            if !layout.top_crop_out_of_view
                && (pt_in(layout.top_handle_rect, x, y, hit_pad) || (y - layout.top_crop_y).abs() <= 8.0 * s)
            {
                return ScrollDockHitTarget::CropTopHandle;
            }
            if !layout.bottom_crop_out_of_view
                && (pt_in(layout.bottom_handle_rect, x, y, hit_pad) || (y - layout.bottom_crop_y).abs() <= 8.0 * s)
            {
                return ScrollDockHitTarget::CropBottomHandle;
            }
        }
        if layout.enable_h_crop {
            if !layout.left_crop_out_of_view
                && (pt_in(layout.left_handle_rect, x, y, hit_pad) || (x - layout.left_crop_x).abs() <= 8.0 * s)
            {
                return ScrollDockHitTarget::CropLeftHandle;
            }
            if !layout.right_crop_out_of_view
                && (pt_in(layout.right_handle_rect, x, y, hit_pad) || (x - layout.right_crop_x).abs() <= 8.0 * s)
            {
                return ScrollDockHitTarget::CropRightHandle;
            }
        }
        return ScrollDockHitTarget::Viewport;
    }
    ScrollDockHitTarget::None
}

#[allow(clippy::too_many_arguments)]
pub fn draw_scroll_dock_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_x: f32,
    origin_y: f32,
    layout: &ScrollDockLayout,
    preview_img: Option<&ImageBuf>,
    frame_count: usize,
    out_w: i32,
    out_h: i32,
    est_bytes: usize,
    active_edge: u8,
    hovered: ScrollDockHitTarget,
    dpi_scale: f32,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
) {
    draw_scroll_dock_scene_d2d_ex(
        gfx,
        rt,
        origin_x,
        origin_y,
        layout,
        preview_img,
        frame_count,
        out_w,
        out_h,
        est_bytes,
        active_edge,
        hovered,
        None,
        dpi_scale,
        palette,
        style,
        backdrop,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_scroll_dock_scene_d2d_ex(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_x: f32,
    origin_y: f32,
    layout: &ScrollDockLayout,
    preview_img: Option<&ImageBuf>,
    frame_count: usize,
    out_w: i32,
    out_h: i32,
    est_bytes: usize,
    active_edge: u8,
    hovered: ScrollDockHitTarget,
    radar_overlay: Option<(RectF, bool)>,
    dpi_scale: f32,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
) {
    let s = dpi_scale.max(1.0);
    let snap = OverlayThemeHub::global().snapshot();
    let gp_style = t3k_graphics::GlassPanelStyle {
        overlay_style: style,
        material: crate::theme_sync::to_graphics_material(snap.surface_material),
        is_dark: palette.is_dark,
        shadow_scale: 1.0,
        fast_interactive_mode: false,
    };
    draw_glass_panel(
        rt,
        RectF::new(origin_x, origin_y, origin_x + layout.panel_w, origin_y + layout.panel_h),
        12.0 * s,
        &gp_style,
        palette,
        backdrop,
        snap.capabilities.transparency_enabled,
    );

    let sh = |r: RectF| RectF::new(r.left + origin_x, r.top + origin_y, r.right + origin_x, r.bottom + origin_y);
    let hdr = sh(layout.header_rect);
    let title = OverlayI18n::global().tr_fmt(
        "预览 · {0} 帧",
        "Preview · {0}",
        &[&frame_count.to_string()],
    );
    let title_right = if layout.show_reset_btn {
        sh(layout.reset_btn_rect).left - 6.0 * s
    } else {
        sh(layout.undo_btn_rect).left - 6.0 * s
    };
    draw_themed_text_d2d(
        gfx,
        rt,
        &title,
        RectF::new(hdr.left + 4.0 * s, hdr.top, title_right.max(hdr.left + 32.0), hdr.bottom),
        palette.primary_text,
        12.2 * s,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
    );

    let stroke = gfx.get_or_create_round_stroke_style();
    let undo_rc = sh(layout.undo_btn_rect);
    let undo_bg = if hovered == ScrollDockHitTarget::UndoSegment && layout.undo_enabled {
        palette.hover_bg
    } else {
        palette.chip_bg
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(undo_bg), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f(undo_rc.left, undo_rc.top, undo_rc.right, undo_rc.bottom), 6.0 * s), &br);
        }
    }
    let undo_fg = if layout.undo_enabled {
        palette.primary_text
    } else {
        ColorF::rgba(palette.muted_text.r, palette.muted_text.g, palette.muted_text.b, 0.4)
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(undo_fg), None) } {
        let cx = (undo_rc.left + undo_rc.right) * 0.5;
        let cy = (undo_rc.top + undo_rc.bottom) * 0.5;
        let r = 5.0 * s;
        let tip = pt(cx - r * 0.9, cy - r * 0.22);
        unsafe {
            rt.DrawLine(tip, pt(tip.x + r * 0.52, tip.y - r * 0.48), &br, 1.35 * s, stroke.as_ref());
            rt.DrawLine(tip, pt(tip.x + r * 0.52, tip.y + r * 0.45), &br, 1.35 * s, stroke.as_ref());
            rt.DrawLine(tip, pt(cx + r * 0.42, tip.y), &br, 1.35 * s, stroke.as_ref());
            rt.DrawLine(pt(cx + r * 0.42, tip.y), pt(cx + r * 0.85, cy + r * 0.28), &br, 1.35 * s, stroke.as_ref());
            rt.DrawLine(pt(cx + r * 0.85, cy + r * 0.28), pt(cx + r * 0.35, cy + r * 0.76), &br, 1.35 * s, stroke.as_ref());
            rt.DrawLine(pt(cx + r * 0.35, cy + r * 0.76), pt(cx - r * 0.32, cy + r * 0.76), &br, 1.35 * s, stroke.as_ref());
        }
    }

    if layout.show_reset_btn {
        let rst_rc = sh(layout.reset_btn_rect);
        let rst_bg = if hovered == ScrollDockHitTarget::ResetCrop {
            palette.hover_bg
        } else {
            palette.chip_bg
        };
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rst_bg), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(rst_rc.left, rst_rc.top, rst_rc.right, rst_rc.bottom), 6.0 * s), &br);
            }
        }
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
            let cx = (rst_rc.left + rst_rc.right) * 0.5;
            let cy = (rst_rc.top + rst_rc.bottom) * 0.5;
            let r = 4.6 * s;
            let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: r,
                radiusY: r,
            };
            unsafe {
                rt.DrawEllipse(&ell, &br, 1.35 * s, stroke.as_ref());
            }
        }
    }

    let vp = sh(layout.viewport_rect);
    let vp_bg = if palette.is_dark {
        ColorF::rgba(0.06, 0.07, 0.10, 0.92)
    } else {
        ColorF::rgba(0.94, 0.96, 0.98, 0.92)
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(vp_bg), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f(vp.left, vp.top, vp.right, vp.bottom), 8.0 * s), &br);
        }
    }

    let img_rc = sh(layout.image_rect);
    unsafe {
        rt.PushAxisAlignedClip(
            &rect_f(vp.left, vp.top, vp.right, vp.bottom),
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
    }
    if let Some(img) = preview_img {
        let drawn = DOCK_BITMAP_CACHE.with(|cache| {
            let epoch = SharedGpuContext::global().device_generation();
            let key = compute_image_buf_cache_key(img);
            cache
                .borrow_mut()
                .draw_image_cached(rt, epoch, key, img, img_rc, 0.0, 0, 1.0)
        });
        if !drawn {
            draw_image_buf_d2d(rt, img, img_rc, 1.0);
        }
    }

    // 裁剪暗幕遮罩
    let scrim = ColorF::rgba(0.03, 0.05, 0.09, 0.45);
    if let Ok(sc_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(scrim), None) } {
        let top_y = origin_y + layout.top_crop_y;
        let bot_y = origin_y + layout.bottom_crop_y;
        let left_x = origin_x + layout.left_crop_x;
        let right_x = origin_x + layout.right_crop_x;
        unsafe {
            if layout.enable_v_crop && top_y > img_rc.top + 0.5 {
                rt.FillRectangle(&rect_f(img_rc.left, img_rc.top, img_rc.right, top_y), &sc_br);
            }
            if layout.enable_v_crop && bot_y < img_rc.bottom - 0.5 {
                rt.FillRectangle(&rect_f(img_rc.left, bot_y, img_rc.right, img_rc.bottom), &sc_br);
            }
            if layout.enable_h_crop && left_x > img_rc.left + 0.5 {
                rt.FillRectangle(&rect_f(img_rc.left, top_y, left_x, bot_y), &sc_br);
            }
            if layout.enable_h_crop && right_x < img_rc.right - 0.5 {
                rt.FillRectangle(&rect_f(right_x, top_y, img_rc.right, bot_y), &sc_br);
            }
        }
    }

    // 实时视口雷达高亮框（含四角 L 型精密角标与反向扩展翠绿脉冲）
    if let Some((radar_rc_local, edge_flash)) = radar_overlay {
        let rr = sh(radar_rc_local);
        let fill_col = if edge_flash {
            ColorF::rgba(0.13, 0.80, 0.44, if palette.is_dark { 0.19 } else { 0.14 })
        } else {
            ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, if palette.is_dark { 0.14 } else { 0.11 })
        };
        let stroke_col = if edge_flash {
            ColorF::rgba(0.13, 0.80, 0.44, 0.94)
        } else {
            ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.88)
        };
        if let Ok(fbr) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fill_col), None) }
            && let Ok(sbr) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(stroke_col), None) }
        {
            unsafe {
                rt.FillRectangle(&rect_f(rr.left, rr.top, rr.right, rr.bottom), &fbr);
                rt.DrawRectangle(&rect_f(rr.left, rr.top, rr.right, rr.bottom), &sbr, 1.1 * s, None);
                let arm = (7.5 * s).min(rr.width() * 0.28).min(rr.height() * 0.28);
                if arm >= 2.0 {
                    let cs = 2.0 * s;
                    rt.DrawLine(pt(rr.left, rr.top), pt(rr.left + arm, rr.top), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.left, rr.top), pt(rr.left, rr.top + arm), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.right, rr.top), pt(rr.right - arm, rr.top), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.right, rr.top), pt(rr.right, rr.top + arm), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.left, rr.bottom), pt(rr.left + arm, rr.bottom), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.left, rr.bottom), pt(rr.left, rr.bottom - arm), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.right, rr.bottom), pt(rr.right - arm, rr.bottom), &sbr, cs, stroke.as_ref());
                    rt.DrawLine(pt(rr.right, rr.bottom), pt(rr.right, rr.bottom - arm), &sbr, cs, stroke.as_ref());
                }
            }
        }
    }

    // 4 边精工裁切线与外凸手捏柄
    if let Ok(acc_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
        && let Ok(fill_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
        && let Ok(on_acc_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_text), None) }
    {
        let draw_handle = |line_a: Vector2, line_b: Vector2, hrc: RectF, is_active: bool, horiz: bool| {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect_f(hrc.left, hrc.top, hrc.right, hrc.bottom),
                radiusX: 4.5 * s,
                radiusY: 4.5 * s,
            };
            unsafe {
                rt.DrawLine(line_a, line_b, &acc_br, if is_active { 1.6 * s } else { 1.1 * s }, None);
                rt.FillRoundedRectangle(&rr, if is_active { &acc_br } else { &fill_br });
                rt.DrawRoundedRectangle(&rr, &acc_br, 1.0, None);
                let mx = (hrc.left + hrc.right) * 0.5;
                let my = (hrc.top + hrc.bottom) * 0.5;
                let grip_br = if is_active { &on_acc_br } else { &acc_br };
                if horiz {
                    rt.DrawLine(pt(mx - 7.0 * s, my - 1.5 * s), pt(mx + 7.0 * s, my - 1.5 * s), grip_br, 1.2 * s, stroke.as_ref());
                    rt.DrawLine(pt(mx - 7.0 * s, my + 1.5 * s), pt(mx + 7.0 * s, my + 1.5 * s), grip_br, 1.2 * s, stroke.as_ref());
                } else {
                    rt.DrawLine(pt(mx - 1.5 * s, my - 7.0 * s), pt(mx - 1.5 * s, my + 7.0 * s), grip_br, 1.2 * s, stroke.as_ref());
                    rt.DrawLine(pt(mx + 1.5 * s, my - 7.0 * s), pt(mx + 1.5 * s, my + 7.0 * s), grip_br, 1.2 * s, stroke.as_ref());
                }
            }
        };

        if layout.enable_v_crop {
            if !layout.top_crop_out_of_view {
                let ty = origin_y + layout.top_crop_y;
                draw_handle(
                    pt(img_rc.left, ty),
                    pt(img_rc.right, ty),
                    sh(layout.top_handle_rect),
                    active_edge == 1 || hovered == ScrollDockHitTarget::CropTopHandle,
                    true,
                );
            }
            if !layout.bottom_crop_out_of_view {
                let by = origin_y + layout.bottom_crop_y;
                draw_handle(
                    pt(img_rc.left, by),
                    pt(img_rc.right, by),
                    sh(layout.bottom_handle_rect),
                    active_edge == 2 || hovered == ScrollDockHitTarget::CropBottomHandle,
                    true,
                );
            }
        }
        if layout.enable_h_crop {
            if !layout.left_crop_out_of_view {
                let lx = origin_x + layout.left_crop_x;
                draw_handle(
                    pt(lx, img_rc.top),
                    pt(lx, img_rc.bottom),
                    sh(layout.left_handle_rect),
                    active_edge == 3 || hovered == ScrollDockHitTarget::CropLeftHandle,
                    false,
                );
            }
            if !layout.right_crop_out_of_view {
                let rx = origin_x + layout.right_crop_x;
                draw_handle(
                    pt(rx, img_rc.top),
                    pt(rx, img_rc.bottom),
                    sh(layout.right_handle_rect),
                    active_edge == 4 || hovered == ScrollDockHitTarget::CropRightHandle,
                    false,
                );
            }
        }
    }

    // 越界回跳微胶囊
    let i18n = OverlayI18n::global();
    let draw_jump_pill = |pill_local: RectF, label: &str, is_hov: bool| {
        let rc = sh(pill_local);
        let bg = if is_hov { palette.hover_bg } else { palette.panel_bg };
        if let Ok(bg_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) }
            && let Ok(bd_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
        {
            let rr = rounded_rect(rect_f(rc.left, rc.top, rc.right, rc.bottom), 10.0 * s);
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg_br);
                rt.DrawRoundedRectangle(&rr, &bd_br, 1.0, None);
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            label,
            rc,
            palette.primary_text,
            11.8 * s,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    };
    if layout.top_crop_out_of_view {
        draw_jump_pill(
            layout.jump_to_top_rect,
            &i18n.tr("回到顶部裁切", "Jump to top"),
            hovered == ScrollDockHitTarget::JumpToTopCrop,
        );
    }
    if layout.bottom_crop_out_of_view {
        draw_jump_pill(
            layout.jump_to_bottom_rect,
            &i18n.tr("回到底部裁切", "Jump to bottom"),
            hovered == ScrollDockHitTarget::JumpToBottomCrop,
        );
    }
    if layout.left_crop_out_of_view {
        draw_jump_pill(
            layout.jump_to_left_rect,
            "<",
            hovered == ScrollDockHitTarget::JumpToLeftCrop,
        );
    }
    if layout.right_crop_out_of_view {
        draw_jump_pill(
            layout.jump_to_right_rect,
            ">",
            hovered == ScrollDockHitTarget::JumpToRightCrop,
        );
    }

    unsafe {
        rt.PopAxisAlignedClip();
    }

    // 底部内存预算 & 输出尺寸徽标
    let bdg = sh(layout.badge_rect);
    let mb = (est_bytes as f64) / (1024.0 * 1024.0);
    let budget_mb = (PAN_DEFAULT_BUDGET_BYTES as f64) / (1024.0 * 1024.0);
    let badge_txt = format!("{out_w}×{out_h}  ·  {mb:.1}/{budget_mb:.0} MB");
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &badge_txt,
        bdg,
        palette.muted_text,
        11.8 * s,
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            font_family: Some("Consolas"),
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
}

pub fn render_dock_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    if ov.stitched_frames == 0 {
        if ov.dock_hwnd_raw != 0 {
            hide_native_window("scroll_capture_dock", ov.dock_hwnd_raw);
        }
        return Ok(());
    }
    let s = ov.dpi_scale.max(1.0);
    let orient = match ov.mode {
        ScrollOverlayMode::Vertical1D => 0,
        ScrollOverlayMode::Horizontal1D => 1,
        ScrollOverlayMode::PanCanvas2D => 2,
    };
    ov.dock_orientation = orient;
    let (full_w, full_h) = ov.stitched_dimensions().unwrap_or((
        ov.capture_frame_rect.width().max(1),
        ov.capture_frame_rect.height().max(1),
    ));
    let est_bytes = ov.stitched_estimated_bytes();

    let work = query_work_area_for_rect(ov.capture_frame_rect);
    let (dw, dh) = compute_dock_target_size(full_w, full_h, work, s, orient);
    let dock_rect = compute_dock_placement(
        ov.capture_frame_rect,
        work,
        ov.control_bar_rect,
        dw,
        dh,
        s,
        orient,
    );
    ov.thumbnail_rect = dock_rect;

    let was_created = ov.dock_hwnd_raw == 0;
    let dock_hwnd = ensure_dcomp_popup_window(
        &mut ov.dock_hwnd_raw,
        CLASS_SCROLL_DOCK,
        "Tools3000 Scroll Dock",
        Some(scroll_dock_wnd_proc),
        IDC_ARROW,
        dock_rect,
        false,
        true,
        true,
        0,
    )?;
    if was_created {
        unsafe {
            let _ = ImmAssociateContextEx(dock_hwnd, HIMC::default(), 0);
        }
    }
    apply_display_affinity(dock_hwnd, true);

    let layout = compute_scroll_dock_layout(
        dock_rect.width().max(1) as f32,
        dock_rect.height().max(1) as f32,
        full_w,
        full_h,
        ov.crop,
        ov.dock_scroll_x,
        ov.dock_scroll_y,
        ov.crop_modified,
        s,
        ov.can_undo_last_segment(),
        orient,
        ov.dock_auto_follow,
    );
    ov.dock_scroll_x = layout.clamped_scroll_x;
    ov.dock_scroll_y = layout.clamped_scroll_y;
    ov.dock_layout = layout.clone();

    // 基于 `stitched_revision` 缓存缩略图：`Vertical1D` 走 O(dst_w*dst_h) 跨段直采，彻底消除每步整图重建与全图重缩放
    let tw = (layout.image_rect.width().round() as u32).clamp(32, 640);
    let th = (layout.image_rect.height().round() as u32).clamp(32, 1600);
    if ov.dock_thumb_cache.is_none()
        || ov.dock_thumb_cache_rev != ov.stitched_revision
        || ov.dock_thumb_cache_size != (tw, th)
    {
        ov.dock_thumb_cache = if ov.mode == ScrollOverlayMode::Vertical1D
            && ov.vertical_session.stitched_dimensions().is_some()
        {
            ov.vertical_session.build_preview_thumbnail(tw, th)
        } else {
            ov.cached_stitched_full
                .as_ref()
                .and_then(|img| t3k_capture_scroll::resize_image_high_quality(img, tw, th))
        };
        ov.dock_thumb_cache_rev = ov.stitched_revision;
        ov.dock_thumb_cache_size = (tw, th);
    }

    let now_ms = now_epoch_ms();
    let radar = ov.current_viewport_radar(now_ms);
    let radar_overlay = compute_dock_viewport_radar_rect(&layout, radar, now_ms);

    let frames = ov.stitched_frames;
    let (out_w, out_h) = ov.effective_cropped_output_dimensions();
    let active_edge = ov.active_crop_edge;
    let hovered = ov.dock_hovered;
    let thumb_ref = ov.dock_thumb_cache.as_ref();

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(dock_rect, &snap);
    present_dcomp_or_layered_glass_window(
        OverlaySurfaceTier::DynamicSwapChain,
        "scroll_capture_dock",
        dock_hwnd,
        dock_rect,
        12,
        250,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_scroll_dock_scene_d2d_ex(
                gfx,
                rt,
                0.0,
                0.0,
                &layout,
                thumb_ref,
                frames,
                out_w,
                out_h,
                est_bytes,
                active_edge,
                hovered,
                radar_overlay,
                s,
                palette,
                style,
                bg_ctx,
            );
        },
    )?;
    super::enforce_scroll_z_order(ov);
    Ok(())
}

pub fn start_dock_auto_scroll_timer(ov: &mut ScrollCaptureOverlay) {
    if ov.dock_hwnd_raw != 0 && !ov.dock_auto_scroll_timer_active {
        let hwnd = HWND(ov.dock_hwnd_raw as *mut c_void);
        if unsafe { SetTimer(Some(hwnd), TIMER_DOCK_AUTO_SCROLL, DOCK_AUTO_SCROLL_INTERVAL_MS, None) }
            != 0
        {
            ov.dock_auto_scroll_timer_active = true;
        }
    }
}

pub fn stop_dock_auto_scroll_timer(ov: &mut ScrollCaptureOverlay) {
    if ov.dock_hwnd_raw != 0 && ov.dock_auto_scroll_timer_active {
        let hwnd = HWND(ov.dock_hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_DOCK_AUTO_SCROLL);
        }
    }
    ov.dock_auto_scroll_timer_active = false;
}

fn apply_dock_crop_at_virtual(ov: &mut ScrollCaptureOverlay, vx: f32, vy: f32) {
    let Some((fw, fh)) = ov.stitched_dimensions() else {
        return;
    };
    let eff_bot = ov.effective_bottom(fh);
    let eff_right = ov.effective_right(fw);
    let active_layout = compute_scroll_dock_layout(
        ov.dock_layout.panel_w.max(1.0),
        ov.dock_layout.panel_h.max(1.0),
        fw,
        fh,
        ScrollCropRange {
            top_row: ov.crop.top_row,
            bottom_row: eff_bot,
            left_col: ov.crop.left_col,
            right_col: eff_right,
        },
        ov.dock_scroll_x,
        ov.dock_scroll_y,
        ov.crop_modified,
        ov.dpi_scale,
        ov.can_undo_last_segment(),
        ov.dock_orientation,
        false,
    );
    let irc = active_layout.image_rect;
    let mut cand = ScrollCropRange {
        top_row: ov.crop.top_row,
        bottom_row: eff_bot,
        left_col: ov.crop.left_col,
        right_col: eff_right,
    };
    match ov.dock_dragging_handle {
        1 => {
            let frac = ((vy - irc.top) / irc.height().max(1.0)).clamp(0.0, 1.0);
            cand.top_row = (frac * fh as f32).round() as i32;
        }
        2 => {
            let frac = ((vy - irc.top) / irc.height().max(1.0)).clamp(0.0, 1.0);
            cand.bottom_row = (frac * fh as f32).round() as i32;
        }
        3 => {
            let frac = ((vx - irc.left) / irc.width().max(1.0)).clamp(0.0, 1.0);
            cand.left_col = (frac * fw as f32).round() as i32;
        }
        4 => {
            let frac = ((vx - irc.left) / irc.width().max(1.0)).clamp(0.0, 1.0);
            cand.right_col = (frac * fw as f32).round() as i32;
        }
        _ => return,
    }
    let clamped = clamp_scroll_crop_range(cand, fw, fh, MIN_CROP_DIMENSION_PX, ov.dock_dragging_handle);
    ov.crop = clamped;
    ov.crop_modified = ov.is_crop_modified(fw, fh);
    ov.active_crop_edge = ov.dock_dragging_handle;
    let _ = render_dock_window(ov);
    let _ = super::control_bar::render_control_bar_window(ov);
    let _ = loupe::show_crop_loupe(ov, false);
}

fn handle_dock_auto_scroll_tick(ov: &mut ScrollCaptureOverlay) {
    if ov.dock_dragging_handle == 0 || ov.dock_hwnd_raw == 0 {
        stop_dock_auto_scroll_timer(ov);
        return;
    }
    let hwnd = HWND(ov.dock_hwnd_raw as *mut c_void);
    let mut cur_x = ov.dock_drag_last_raw_x;
    let mut cur_y = ov.dock_drag_last_raw_y;
    let mut pt_cur = POINT::default();
    if unsafe { GetCursorPos(&mut pt_cur).is_ok() && ScreenToClient(hwnd, &mut pt_cur).as_bool() } {
        cur_x = pt_cur.x as f32;
        cur_y = pt_cur.y as f32;
        ov.dock_drag_last_raw_x = cur_x;
        ov.dock_drag_last_raw_y = cur_y;
    }
    let is_vert_edge = ov.dock_dragging_handle == 3 || ov.dock_dragging_handle == 4;
    if is_vert_edge {
        let step_x = compute_dock_auto_scroll_step_x(cur_x, ov.dock_layout.viewport_rect, ov.dpi_scale);
        if step_x.abs() < 0.01 {
            stop_dock_auto_scroll_timer(ov);
            return;
        }
        let prev = ov.dock_scroll_x;
        ov.dock_scroll_x = (ov.dock_scroll_x + step_x).clamp(0.0, ov.dock_layout.max_scroll_x);
        ov.dock_auto_follow = false;
        if (ov.dock_scroll_x - prev).abs() < 0.01 {
            stop_dock_auto_scroll_timer(ov);
            return;
        }
        ov.dock_drag_virtual_x = cur_x;
    } else {
        let step_y = compute_dock_auto_scroll_step_y(cur_y, ov.dock_layout.viewport_rect, ov.dpi_scale);
        if step_y.abs() < 0.01 {
            stop_dock_auto_scroll_timer(ov);
            return;
        }
        let prev = ov.dock_scroll_y;
        ov.dock_scroll_y = (ov.dock_scroll_y + step_y).clamp(0.0, ov.dock_layout.max_scroll_y);
        ov.dock_auto_follow = false;
        if (ov.dock_scroll_y - prev).abs() < 0.01 {
            stop_dock_auto_scroll_timer(ov);
            return;
        }
        ov.dock_drag_virtual_y = cur_y;
    }
    let vx = ov.dock_drag_virtual_x;
    let vy = ov.dock_drag_virtual_y;
    apply_dock_crop_at_virtual(ov, vx, vy);
}

fn execute_dock_action(ov: &mut ScrollCaptureOverlay, target: ScrollDockHitTarget) {
    let (fw, fh) = ov.stitched_dimensions().unwrap_or((1, 1));
    match target {
        ScrollDockHitTarget::UndoSegment => {
            let _ = ov.undo_last_segment();
        }
        ScrollDockHitTarget::ResetCrop => ov.reset_crop(),
        ScrollDockHitTarget::JumpToTopCrop => {
            ov.dock_auto_follow = false;
            ov.dock_scroll_y =
                compute_dock_scroll_to_reveal_row(ov.crop.top_row, fh, &ov.dock_layout, true, false);
            let _ = render_dock_window(ov);
        }
        ScrollDockHitTarget::JumpToBottomCrop => {
            ov.dock_auto_follow = false;
            let eff_b = ov.effective_bottom(fh);
            ov.dock_scroll_y =
                compute_dock_scroll_to_reveal_row(eff_b, fh, &ov.dock_layout, false, true);
            let _ = render_dock_window(ov);
        }
        ScrollDockHitTarget::JumpToLeftCrop => {
            ov.dock_auto_follow = false;
            ov.dock_scroll_x =
                compute_dock_scroll_to_reveal_col(ov.crop.left_col, fw, &ov.dock_layout, true, false);
            let _ = render_dock_window(ov);
        }
        ScrollDockHitTarget::JumpToRightCrop => {
            ov.dock_auto_follow = false;
            let eff_r = ov.effective_right(fw);
            ov.dock_scroll_x =
                compute_dock_scroll_to_reveal_col(eff_r, fw, &ov.dock_layout, false, true);
            let _ = render_dock_window(ov);
        }
        _ => {}
    }
}

pub fn nudge_active_crop_edge(ov: &mut ScrollCaptureOverlay, vk: u16, shift: bool) -> bool {
    if ov.active_crop_edge == 0 {
        return false;
    }
    let Some((fw, fh)) = ov.stitched_dimensions() else {
        return false;
    };
    let step = if shift { 10 } else { 1 };
    let mut cand = ScrollCropRange {
        top_row: ov.crop.top_row,
        bottom_row: ov.effective_bottom(fh),
        left_col: ov.crop.left_col,
        right_col: ov.effective_right(fw),
    };
    let mut changed = false;
    match ov.active_crop_edge {
        1 if vk == VK_UP.0 || vk == VK_DOWN.0 => {
            cand.top_row += if vk == VK_UP.0 { -step } else { step };
            changed = true;
        }
        2 if vk == VK_UP.0 || vk == VK_DOWN.0 => {
            cand.bottom_row += if vk == VK_UP.0 { -step } else { step };
            changed = true;
        }
        3 if vk == VK_LEFT.0 || vk == VK_RIGHT.0 => {
            cand.left_col += if vk == VK_LEFT.0 { -step } else { step };
            changed = true;
        }
        4 if vk == VK_LEFT.0 || vk == VK_RIGHT.0 => {
            cand.right_col += if vk == VK_LEFT.0 { -step } else { step };
            changed = true;
        }
        _ => {}
    }
    if changed {
        ov.crop = clamp_scroll_crop_range(cand, fw, fh, MIN_CROP_DIMENSION_PX, ov.active_crop_edge);
        ov.crop_modified = ov.is_crop_modified(fw, fh);
        let _ = render_dock_window(ov);
        let _ = super::control_bar::render_control_bar_window(ov);
        let _ = loupe::show_crop_loupe(ov, true);
    }
    changed
}

pub fn resolve_scroll_dock_cursor(
    ov: &ScrollCaptureOverlay,
    cx: f32,
    cy: f32,
) -> windows::core::PCWSTR {
    match ov.dock_dragging_handle {
        1 | 2 => return IDC_SIZENS,
        3 | 4 => return IDC_SIZEWE,
        _ => {}
    }
    if ov.dock_dragging_scroll {
        return IDC_SIZEALL;
    }
    let hit = hit_test_dock(&ov.dock_layout, cx, cy, ov.dpi_scale);
    match hit {
        ScrollDockHitTarget::CropTopHandle | ScrollDockHitTarget::CropBottomHandle => IDC_SIZENS,
        ScrollDockHitTarget::CropLeftHandle | ScrollDockHitTarget::CropRightHandle => IDC_SIZEWE,
        ScrollDockHitTarget::Viewport
            if ov.dock_layout.max_scroll_x > 1.0 || ov.dock_layout.max_scroll_y > 1.0 =>
        {
            IDC_SIZEALL
        }
        ScrollDockHitTarget::UndoSegment
        | ScrollDockHitTarget::ResetCrop
        | ScrollDockHitTarget::JumpToTopCrop
        | ScrollDockHitTarget::JumpToBottomCrop
        | ScrollDockHitTarget::JumpToLeftCrop
        | ScrollDockHitTarget::JumpToRightCrop => IDC_HAND,
        _ => IDC_ARROW,
    }
}

pub unsafe extern "system" fn scroll_dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(3),
        WM_TIMER if wparam.0 == TIMER_DOCK_AUTO_SCROLL => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                handle_dock_auto_scroll_tick(&mut g);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = ScrollCaptureOverlay::global().try_lock()
            {
                let cid = resolve_scroll_dock_cursor(&g, pt.x as f32, pt.y as f32);
                if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let need_capture = if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                let hit = hit_test_dock(&g.dock_layout, x, y, g.dpi_scale);
                g.dock_pressed = hit;
                match hit {
                    ScrollDockHitTarget::CropTopHandle => g.dock_dragging_handle = 1,
                    ScrollDockHitTarget::CropBottomHandle => g.dock_dragging_handle = 2,
                    ScrollDockHitTarget::CropLeftHandle => g.dock_dragging_handle = 3,
                    ScrollDockHitTarget::CropRightHandle => g.dock_dragging_handle = 4,
                    ScrollDockHitTarget::Viewport => {
                        g.dock_dragging_scroll = true;
                        g.dock_drag_start_x = x;
                        g.dock_drag_start_y = y;
                        g.dock_drag_start_scroll_x = g.dock_scroll_x;
                        g.dock_drag_start_scroll_y = g.dock_scroll_y;
                        g.dock_auto_follow = false;
                    }
                    _ => {}
                }
                if g.dock_dragging_handle != 0 {
                    if g.runtime_state == ScrollRuntimeState::AutoScrolling {
                        g.paused = true;
                        g.runtime_state = ScrollRuntimeState::PausedManual;
                    }
                    g.active_crop_edge = g.dock_dragging_handle;
                    g.dock_auto_follow = false;
                    g.dock_drag_last_raw_x = x;
                    g.dock_drag_last_raw_y = y;
                    g.dock_drag_virtual_x = match g.dock_dragging_handle {
                        3 => g.dock_layout.left_crop_x,
                        4 => g.dock_layout.right_crop_x,
                        _ => x,
                    };
                    g.dock_drag_virtual_y = match g.dock_dragging_handle {
                        1 => g.dock_layout.top_crop_y,
                        2 => g.dock_layout.bottom_crop_y,
                        _ => y,
                    };
                    g.loupe_locked_cross_offset = None;
                    let _ = render_dock_window(&mut g);
                    let _ = loupe::show_crop_loupe(&mut g, false);
                    true
                } else {
                    g.dock_dragging_scroll
                        || matches!(
                            hit,
                            ScrollDockHitTarget::UndoSegment
                                | ScrollDockHitTarget::ResetCrop
                                | ScrollDockHitTarget::JumpToTopCrop
                                | ScrollDockHitTarget::JumpToBottomCrop
                                | ScrollDockHitTarget::JumpToLeftCrop
                                | ScrollDockHitTarget::JumpToRightCrop
                        )
                }
            } else {
                false
            };
            if need_capture {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (_, lparam) = coalesce_pending_mouse_moves(hwnd, wparam, lparam, 32);
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                if g.dock_dragging_handle != 0 {
                    let raw_dx = x - g.dock_drag_last_raw_x;
                    let raw_dy = y - g.dock_drag_last_raw_y;
                    g.dock_drag_last_raw_x = x;
                    g.dock_drag_last_raw_y = y;
                    let shift_fine = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
                    g.dock_drag_virtual_x =
                        advance_dock_crop_drag_virtual(g.dock_drag_virtual_x, raw_dx, shift_fine);
                    g.dock_drag_virtual_y =
                        advance_dock_crop_drag_virtual(g.dock_drag_virtual_y, raw_dy, shift_fine);

                    // 拖拽接近视口边缘时启动 16ms 边缘自动滚卷定时器
                    let is_vert_edge = g.dock_dragging_handle == 3 || g.dock_dragging_handle == 4;
                    let can_auto_scroll = if is_vert_edge {
                        let sx = compute_dock_auto_scroll_step_x(x, g.dock_layout.viewport_rect, g.dpi_scale);
                        (sx < -0.01 && g.dock_scroll_x > 0.0) || (sx > 0.01 && g.dock_scroll_x < g.dock_layout.max_scroll_x)
                    } else {
                        let sy = compute_dock_auto_scroll_step_y(y, g.dock_layout.viewport_rect, g.dpi_scale);
                        (sy < -0.01 && g.dock_scroll_y > 0.0) || (sy > 0.01 && g.dock_scroll_y < g.dock_layout.max_scroll_y)
                    };
                    if can_auto_scroll {
                        start_dock_auto_scroll_timer(&mut g);
                    } else {
                        stop_dock_auto_scroll_timer(&mut g);
                    }

                    let vx = g.dock_drag_virtual_x;
                    let vy = g.dock_drag_virtual_y;
                    apply_dock_crop_at_virtual(&mut g, vx, vy);
                    return LRESULT(0);
                }
                if g.dock_dragging_scroll {
                    g.dock_scroll_x = (g.dock_drag_start_scroll_x - (x - g.dock_drag_start_x))
                        .clamp(0.0, g.dock_layout.max_scroll_x);
                    g.dock_scroll_y = (g.dock_drag_start_scroll_y - (y - g.dock_drag_start_y))
                        .clamp(0.0, g.dock_layout.max_scroll_y);
                    let _ = render_dock_window(&mut g);
                    return LRESULT(0);
                }
                let hov = hit_test_dock(&g.dock_layout, x, y, g.dpi_scale);
                if hov != g.dock_hovered {
                    g.dock_hovered = hov;
                    let _ = render_dock_window(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                if g.dock_hovered != ScrollDockHitTarget::None {
                    g.dock_hovered = ScrollDockHitTarget::None;
                    let _ = render_dock_window(&mut g);
                }
                if g.dock_dragging_handle == 0 && g.loupe_auto_hide_at_ms == 0 {
                    loupe::hide_loupe(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().try_lock()
                && (g.dock_dragging_handle != 0
                    || g.dock_dragging_scroll
                    || g.dock_pressed != ScrollDockHitTarget::None)
            {
                stop_dock_auto_scroll_timer(&mut g);
                loupe::hide_loupe(&mut g);
                g.dock_dragging_handle = 0;
                g.dock_dragging_scroll = false;
                g.dock_pressed = ScrollDockHitTarget::None;
                let _ = render_dock_window(&mut g);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            // 先消费按压/拖拽态并释锁再调 ReleaseCapture()，避免同步 WM_CAPTURECHANGED 抢先清空 dock_pressed
            let release_state = ScrollCaptureOverlay::global().lock().ok().map(|mut g| {
                let was_handle = g.dock_dragging_handle != 0;
                let was_scroll = g.dock_dragging_scroll;
                stop_dock_auto_scroll_timer(&mut g);
                g.dock_dragging_handle = 0;
                g.dock_dragging_scroll = false;
                if was_handle {
                    // 松手立即隐藏放大镜（1:1 对齐 main:ScrollCaptureOverlayDock.cpp:1138）
                    loupe::hide_loupe(&mut g);
                }
                let pressed = g.dock_pressed;
                g.dock_pressed = ScrollDockHitTarget::None;
                let released = hit_test_dock(&g.dock_layout, x, y, g.dpi_scale);
                (was_handle, was_scroll, pressed, released)
            });
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some((was_handle, was_scroll, pressed, released)) = release_state
                && let Ok(mut g) = ScrollCaptureOverlay::global().lock()
            {
                if was_handle || was_scroll {
                    let _ = render_dock_window(&mut g);
                    return LRESULT(0);
                }
                if pressed == released {
                    execute_dock_action(&mut g, released);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.dock_auto_follow = false;
                let step = -(delta / 120.0) * 56.0 * g.dpi_scale.max(1.0);
                if g.dock_orientation == 1 && g.dock_layout.max_scroll_x > 1.0 {
                    g.dock_scroll_x = (g.dock_scroll_x + step).clamp(0.0, g.dock_layout.max_scroll_x);
                } else {
                    g.dock_scroll_y = (g.dock_scroll_y + step).clamp(0.0, g.dock_layout.max_scroll_y);
                }
                let _ = render_dock_window(&mut g);
            }
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock()
                && g.dock_layout.max_scroll_x > 1.0
            {
                g.dock_auto_follow = false;
                let step = (delta / 120.0) * 56.0 * g.dpi_scale.max(1.0);
                g.dock_scroll_x = (g.dock_scroll_x + step).clamp(0.0, g.dock_layout.max_scroll_x);
                let _ = render_dock_window(&mut g);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if super::handle_scroll_transient_keydown(wparam.0 as u16) {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            stop_scroll_capture_live();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_cursor_matches_main_handles_scrollable_viewport_and_buttons() {
        let mut ov = ScrollCaptureOverlay {
            dock_layout: compute_scroll_dock_layout(
                240.0,
                340.0,
                400,
                2400,
                ScrollCropRange::default(),
                0.0,
                0.0,
                true,
                1.0,
                true,
                0,
                false,
            ),
            ..Default::default()
        };
        let vp_c = ov.dock_layout.viewport_rect.center();
        assert_eq!(resolve_scroll_dock_cursor(&ov, vp_c.x, vp_c.y), IDC_SIZEALL);

        let top_h = ov.dock_layout.top_handle_rect.center();
        assert_eq!(resolve_scroll_dock_cursor(&ov, top_h.x, top_h.y), IDC_SIZENS);

        let undo_c = ov.dock_layout.undo_btn_rect.center();
        assert_eq!(resolve_scroll_dock_cursor(&ov, undo_c.x, undo_c.y), IDC_HAND);

        ov.dock_dragging_handle = 3;
        assert_eq!(resolve_scroll_dock_cursor(&ov, vp_c.x, vp_c.y), IDC_SIZEWE);
    }

    #[test]
    fn dock_shift_fine_drag_is_strictly_linear_one_fifth_without_gear_distortion() {
        let start = 100.0f32;
        // 连续 10 次各移动 +5px（总原始位移 +50px），按住 Shift 后应精准推进 +10px（严格 1/5 线性）
        let mut v = start;
        for _ in 0..10 {
            v = advance_dock_crop_drag_virtual(v, 5.0, true);
        }
        assert!((v - 110.0).abs() < 1e-4, "expected 110.0, got {v}");
        // 松开 Shift 后移动 +20px，无缝 1:1 推进到 130.0，0 跳变
        v = advance_dock_crop_drag_virtual(v, 20.0, false);
        assert!((v - 130.0).abs() < 1e-4, "expected 130.0, got {v}");
    }

    #[test]
    fn dock_jump_pills_auto_scroll_and_radar_rect_work_accurately() {
        let lay = compute_scroll_dock_layout(
            240.0,
            340.0,
            400,
            3600,
            ScrollCropRange {
                top_row: 0,
                bottom_row: 3600,
                left_col: 0,
                right_col: 400,
            },
            0.0,
            600.0,
            false,
            1.0,
            true,
            0,
            false,
        );
        assert!(lay.top_crop_out_of_view);
        let jump_top_c = lay.jump_to_top_rect.center();
        assert_eq!(
            hit_test_dock(&lay, jump_top_c.x, jump_top_c.y, 1.0),
            ScrollDockHitTarget::JumpToTopCrop
        );

        // 拖拽靠近顶部/底部边缘触发双向阻尼滚卷，中央不触发
        let step_top = compute_dock_auto_scroll_step_y(lay.viewport_rect.top + 2.0, lay.viewport_rect, 1.0);
        let step_mid = compute_dock_auto_scroll_step_y(lay.viewport_rect.center().y, lay.viewport_rect, 1.0);
        let step_bot = compute_dock_auto_scroll_step_y(lay.viewport_rect.bottom - 2.0, lay.viewport_rect, 1.0);
        assert!(step_top < -2.0);
        assert_eq!(step_mid, 0.0);
        assert!(step_bot > 2.0);

        // 视口雷达框映射验证
        let radar = ScrollViewportRadar {
            canvas_w: 400,
            canvas_h: 3600,
            view_x: 0,
            view_y: 1800,
            view_w: 400,
            view_h: 600,
            valid: true,
            extended_edge_flash: true,
            edge_flash_until_ms: 5000,
        };
        let (rc, flash) = compute_dock_viewport_radar_rect(&lay, radar, 1000).expect("radar rect");
        assert!(flash);
        assert!(rc.height() >= 6.0 && rc.top >= lay.image_rect.top && rc.bottom <= lay.image_rect.bottom);
    }
}

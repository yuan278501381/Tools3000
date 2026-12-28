//! `Tools3000_ScrollCaptureDock` — 自适应避让全景预览胶片舱。
//!
//! 职责：
//! - `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`；
//! - 禁用输入法 (`ImmAssociateContextEx(hwnd, None, 0)`) 并启用 `apply_display_affinity(hwnd, true)` 防自拍；
//! - 顶栏：标题 (`Preview · {0}`)、撤回上段钮 (`Ctrl+Z`)、重置裁切钮、内存预算/尺寸徽标；
//! - 可滚动全景缩略图视口 + 视口雷达框 + 4 边柔和裁剪遮罩与外凸裁切柄（支持鼠标拖拽 `Shift` 1/5 精细微调与激活边方向键 `1px`/`10px` 精调）。

use t3k_capture_scroll::PAN_DEFAULT_BUDGET_BYTES;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, RectF, RectI, ThemePalette,
    draw_glass_panel,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::{D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{HIMC, ImmAssociateContextEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, IDC_HAND, IDC_SIZEALL, IDC_SIZENS, IDC_SIZEWE,
    LoadCursorW, SetCursor, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR,
};
use windows_numerics::Vector2;

use crate::native_win::{
    TextDrawOptions, apply_display_affinity, color_to_d2d, draw_image_buf_d2d,
    draw_themed_text_d2d, draw_themed_text_with_options_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, present_layered_glass_d2d_window,
    query_primary_work_area,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

use super::{
    CLASS_SCROLL_DOCK, ScrollCaptureOverlay, ScrollCropRange, ScrollFinishAction,
    ScrollOverlayMode, loupe, stop_scroll_capture_live,
};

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
            // 横向长图：宽幅胶片舱
            let w = ((work.width() as f32 * 0.56).clamp(320.0 * s, 680.0 * s)).round() as i32;
            let aspect = (full_h.max(1) as f32) / (full_w.max(1) as f32);
            let h = ((w as f32 * aspect + 68.0 * s).clamp(150.0 * s, 260.0 * s)).round() as i32;
            (w.min(max_work_w), h.min(max_work_h))
        }
        2 => {
            // 全向 2D 平衡舱
            let w = (280.0 * s).round() as i32;
            let h = (340.0 * s).round() as i32;
            (w.min(max_work_w), h.min(max_work_h))
        }
        _ => {
            // 纵向长图：右侧纤长胶片舱
            let w = (224.0 * s).round() as i32;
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
        b.width() > 0 && b.height() > 0 && a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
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

    let inner_pad = 10.0 * s;
    let avail_w = (viewport_rect.width() - inner_pad * 2.0).max(16.0);
    let avail_h = (viewport_rect.height() - inner_pad * 2.0).max(16.0);
    let fw = full_w.max(1) as f32;
    let fh = full_h.max(1) as f32;

    let (disp_w, disp_h) = match orientation {
        1 => {
            let scale = (avail_h / fh).min(1.5 * s);
            ((fw * scale).max(avail_w.min(fw * scale)), avail_h.min(fh * scale).max(24.0))
        }
        2 => {
            let scale = (avail_w / fw).min(avail_h / fh);
            ((fw * scale).max(24.0), (fh * scale).max(24.0))
        }
        _ => {
            let scale = avail_w / fw;
            (avail_w, (fh * scale).max(24.0))
        }
    };

    let max_scroll_x = (disp_w - avail_w).max(0.0);
    let max_scroll_y = (disp_h - avail_h).max(0.0);
    let clamped_x = if auto_follow { max_scroll_x } else { scroll_x.clamp(0.0, max_scroll_x) };
    let clamped_y = if auto_follow { max_scroll_y } else { scroll_y.clamp(0.0, max_scroll_y) };

    let content_x = viewport_rect.left + inner_pad + (avail_w - disp_w).max(0.0) * 0.5 - clamped_x;
    let content_y = viewport_rect.top + inner_pad + (avail_h - disp_h).max(0.0) * 0.5 - clamped_y;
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

    let h_pill_w = 34.0 * s;
    let h_pill_h = 10.0 * s;
    let v_pill_w = 10.0 * s;
    let v_pill_h = 30.0 * s;
    let mid_x = (image_rect.left + image_rect.right) * 0.5;
    let mid_y = (image_rect.top + image_rect.bottom) * 0.5;

    let enable_v_crop = orientation == 0 || orientation == 2;
    let enable_h_crop = orientation == 1 || orientation == 2;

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
        let hit_pad = 5.0 * s;
        if layout.enable_v_crop {
            if pt_in(layout.top_handle_rect, x, y, hit_pad) || (y - layout.top_crop_y).abs() <= 7.0 * s {
                return ScrollDockHitTarget::CropTopHandle;
            }
            if pt_in(layout.bottom_handle_rect, x, y, hit_pad) || (y - layout.bottom_crop_y).abs() <= 7.0 * s {
                return ScrollDockHitTarget::CropBottomHandle;
            }
        }
        if layout.enable_h_crop {
            if pt_in(layout.left_handle_rect, x, y, hit_pad) || (x - layout.left_crop_x).abs() <= 7.0 * s {
                return ScrollDockHitTarget::CropLeftHandle;
            }
            if pt_in(layout.right_handle_rect, x, y, hit_pad) || (x - layout.right_crop_x).abs() <= 7.0 * s {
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
        12.2,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
    );

    let stroke = gfx.get_or_create_round_stroke_style();
    // 撤回上段按钮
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

    // 重置裁切微钮（仅裁切后出现）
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

    // 2. 视口底板与缩略图绘制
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
        rt.PushAxisAlignedClip(&rect_f(vp.left, vp.top, vp.right, vp.bottom), windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    if let Some(img) = preview_img {
        draw_image_buf_d2d(rt, img, img_rc, 1.0);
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
            let ty = origin_y + layout.top_crop_y;
            let by = origin_y + layout.bottom_crop_y;
            draw_handle(
                pt(img_rc.left, ty),
                pt(img_rc.right, ty),
                sh(layout.top_handle_rect),
                active_edge == 1 || hovered == ScrollDockHitTarget::CropTopHandle,
                true,
            );
            draw_handle(
                pt(img_rc.left, by),
                pt(img_rc.right, by),
                sh(layout.bottom_handle_rect),
                active_edge == 2 || hovered == ScrollDockHitTarget::CropBottomHandle,
                true,
            );
        }
        if layout.enable_h_crop {
            let lx = origin_x + layout.left_crop_x;
            let rx = origin_x + layout.right_crop_x;
            draw_handle(
                pt(lx, img_rc.top),
                pt(lx, img_rc.bottom),
                sh(layout.left_handle_rect),
                active_edge == 3 || hovered == ScrollDockHitTarget::CropLeftHandle,
                false,
            );
            draw_handle(
                pt(rx, img_rc.top),
                pt(rx, img_rc.bottom),
                sh(layout.right_handle_rect),
                active_edge == 4 || hovered == ScrollDockHitTarget::CropRightHandle,
                false,
            );
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }

    // 3. 底部内存预算 & 输出尺寸徽标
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
        11.8,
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
    let full_img = ov.cached_stitched_full.clone();
    let (full_w, full_h) = full_img
        .as_ref()
        .map(|i| (i.width() as i32, i.height() as i32))
        .unwrap_or((ov.capture_frame_rect.width().max(1), ov.capture_frame_rect.height().max(1)));

    let work = query_primary_work_area();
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
    let dock_hwnd = ensure_layered_popup_window(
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
    // 防抓帧器自拍：必须显式启用显示亲和性 WDA_EXCLUDEFROMCAPTURE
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

    let thumb = full_img.as_ref().and_then(|img| {
        let tw = (layout.image_rect.width().round() as u32).clamp(32, 640);
        let th = (layout.image_rect.height().round() as u32).clamp(32, 1600);
        t3k_capture_scroll::resize_image_high_quality(img, tw, th)
    });
    let frames = ov.stitched_frames;
    let (out_w, out_h) = ov.effective_cropped_output_dimensions();
    let est_bytes = full_img.as_ref().map(|i| i.as_bytes().len()).unwrap_or(0);
    let active_edge = ov.active_crop_edge;
    let hovered = ov.dock_hovered;

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(dock_rect, &snap);
    present_layered_glass_d2d_window(
        "scroll_capture_dock",
        dock_hwnd,
        dock_rect,
        12,
        250,
        true,
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_scroll_dock_scene_d2d(
                gfx,
                rt,
                0.0,
                0.0,
                &layout,
                thumb.as_ref(),
                frames,
                out_w,
                out_h,
                est_bytes,
                active_edge,
                hovered,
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

fn apply_dock_crop_drag(ov: &mut ScrollCaptureOverlay, cx: f32, cy: f32) {
    let Some(ref img) = ov.cached_stitched_full else {
        return;
    };
    let fw = img.width() as i32;
    let fh = img.height() as i32;
    let irc = ov.dock_layout.image_rect;
    let shift_fine = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    let scale_factor = if shift_fine { 0.2 } else { 1.0 };

    match ov.dock_dragging_handle {
        1 => {
            let frac = ((cy - irc.top) / irc.height().max(1.0)).clamp(0.0, 1.0);
            let target = (frac * fh as f32).round() as i32;
            let cur = ov.crop.top_row;
            let next = cur + ((target - cur) as f32 * scale_factor).round() as i32;
            let max_top = (ov.effective_bottom(fh) - 24).max(0);
            ov.crop.top_row = next.clamp(0, max_top);
        }
        2 => {
            let frac = ((cy - irc.top) / irc.height().max(1.0)).clamp(0.0, 1.0);
            let target = (frac * fh as f32).round() as i32;
            let cur = ov.effective_bottom(fh);
            let next = cur + ((target - cur) as f32 * scale_factor).round() as i32;
            let min_bot = (ov.crop.top_row + 24).min(fh);
            ov.crop.bottom_row = next.clamp(min_bot, fh);
        }
        3 => {
            let frac = ((cx - irc.left) / irc.width().max(1.0)).clamp(0.0, 1.0);
            let target = (frac * fw as f32).round() as i32;
            let cur = ov.crop.left_col;
            let next = cur + ((target - cur) as f32 * scale_factor).round() as i32;
            let max_left = (ov.effective_right(fw) - 24).max(0);
            ov.crop.left_col = next.clamp(0, max_left);
        }
        4 => {
            let frac = ((cx - irc.left) / irc.width().max(1.0)).clamp(0.0, 1.0);
            let target = (frac * fw as f32).round() as i32;
            let cur = ov.effective_right(fw);
            let next = cur + ((target - cur) as f32 * scale_factor).round() as i32;
            let min_right = (ov.crop.left_col + 24).min(fw);
            ov.crop.right_col = next.clamp(min_right, fw);
        }
        _ => return,
    }
    ov.crop_modified = ov.is_crop_modified(fw, fh);
    ov.active_crop_edge = ov.dock_dragging_handle;
    let _ = render_dock_window(ov);
    let _ = super::control_bar::render_control_bar_window(ov);
    let _ = loupe::show_crop_loupe(ov, false);
}

pub fn nudge_active_crop_edge(ov: &mut ScrollCaptureOverlay, vk: u16, shift: bool) -> bool {
    if ov.active_crop_edge == 0 {
        return false;
    }
    let Some(ref img) = ov.cached_stitched_full else {
        return false;
    };
    let fw = img.width() as i32;
    let fh = img.height() as i32;
    let step = if shift { 10 } else { 1 };
    let mut changed = false;
    match ov.active_crop_edge {
        1 if vk == VK_UP.0 || vk == VK_DOWN.0 => {
            let delta = if vk == VK_UP.0 { -step } else { step };
            let max_top = (ov.effective_bottom(fh) - 24).max(0);
            ov.crop.top_row = (ov.crop.top_row + delta).clamp(0, max_top);
            changed = true;
        }
        2 if vk == VK_UP.0 || vk == VK_DOWN.0 => {
            let delta = if vk == VK_UP.0 { -step } else { step };
            let min_bot = (ov.crop.top_row + 24).min(fh);
            ov.crop.bottom_row = (ov.effective_bottom(fh) + delta).clamp(min_bot, fh);
            changed = true;
        }
        3 if vk == VK_LEFT.0 || vk == VK_RIGHT.0 => {
            let delta = if vk == VK_LEFT.0 { -step } else { step };
            let max_left = (ov.effective_right(fw) - 24).max(0);
            ov.crop.left_col = (ov.crop.left_col + delta).clamp(0, max_left);
            changed = true;
        }
        4 if vk == VK_LEFT.0 || vk == VK_RIGHT.0 => {
            let delta = if vk == VK_LEFT.0 { -step } else { step };
            let min_right = (ov.crop.left_col + 24).min(fw);
            ov.crop.right_col = (ov.effective_right(fw) + delta).clamp(min_right, fw);
            changed = true;
        }
        _ => {}
    }
    if changed {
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
        ScrollDockHitTarget::UndoSegment | ScrollDockHitTarget::ResetCrop => IDC_HAND,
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
        WM_MOUSEACTIVATE => LRESULT(3),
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
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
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
                if g.dock_dragging_handle != 0 || g.dock_dragging_scroll {
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    if g.dock_dragging_handle != 0 {
                        g.active_crop_edge = g.dock_dragging_handle;
                        g.loupe_locked_cross_offset = None;
                        let _ = loupe::show_crop_loupe(&mut g, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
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
                    apply_dock_crop_drag(&mut g, x, y);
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
                if g.dock_dragging_handle == 0 {
                    loupe::hide_loupe(&mut g);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                let was_handle = g.dock_dragging_handle != 0;
                g.dock_dragging_handle = 0;
                g.dock_dragging_scroll = false;
                if was_handle {
                    loupe::schedule_loupe_auto_hide(&mut g);
                }
                let pressed = g.dock_pressed;
                g.dock_pressed = ScrollDockHitTarget::None;
                let released = hit_test_dock(&g.dock_layout, x, y, g.dpi_scale);
                if pressed == released {
                    match released {
                        ScrollDockHitTarget::UndoSegment => {
                            let _ = g.undo_last_segment();
                        }
                        ScrollDockHitTarget::ResetCrop => g.reset_crop(),
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.dock_auto_follow = false;
                let step = -(delta / 120.0) * 44.0 * g.dpi_scale.max(1.0);
                if g.dock_orientation == 1 {
                    g.dock_scroll_x = (g.dock_scroll_x + step).clamp(0.0, g.dock_layout.max_scroll_x);
                } else {
                    g.dock_scroll_y = (g.dock_scroll_y + step).clamp(0.0, g.dock_layout.max_scroll_y);
                }
                let _ = render_dock_window(&mut g);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            if vk == VK_ESCAPE.0 {
                stop_scroll_capture_live();
            } else if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                if vk == VK_RETURN.0 {
                    g.finish_with_action(ScrollFinishAction::Confirm);
                } else if ctrl && vk == b'Z' as u16 {
                    let _ = g.undo_last_segment();
                } else {
                    let _ = nudge_active_crop_edge(&mut g, vk, shift);
                }
            }
            LRESULT(0)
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
}

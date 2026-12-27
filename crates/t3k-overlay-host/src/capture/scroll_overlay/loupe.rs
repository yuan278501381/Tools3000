//! `Tools3000_ScrollCutLoupe` — 1:1 高清边缘裁切与 `ManualResyncGuard` 接缝重叠放大镜。
//!
//! 职责：
//! - `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`；
//! - 1:1 裁切放大镜：锁定跨轴采样偏移，1px 刀锋标尺线 + 柔和裁切暗幕 + `24*s` 底部元信息栏；
//! - 接缝重叠告警预览：展示拼接尾段与新帧前段的 1:1 重叠比对，引导用户回拉/微调，950ms 自动隐藏。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PixelFormat, RectF, RectI,
    ThemePalette, draw_glass_panel,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, WM_CLOSE, WM_MOUSEACTIVATE,
};
use windows_numerics::Vector2;

use crate::native_win::{
    TextDrawOptions, apply_display_affinity, color_to_d2d, crop_image_buf, draw_image_buf_d2d,
    draw_themed_text_d2d, draw_themed_text_with_options_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, now_epoch_ms, present_layered_glass_d2d_window,
    query_primary_work_area,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;

use super::{CLASS_SCROLL_LOUPE, ScrollCaptureOverlay};

pub const LOUPE_AUTO_HIDE_MS: u64 = 950;

pub fn schedule_loupe_auto_hide(ov: &mut ScrollCaptureOverlay) {
    ov.loupe_auto_hide_at_ms = now_epoch_ms() + LOUPE_AUTO_HIDE_MS;
}

pub fn hide_loupe(ov: &mut ScrollCaptureOverlay) {
    ov.loupe_visible = false;
    ov.loupe_rect = None;
    ov.loupe_auto_hide_at_ms = 0;
    ov.loupe_is_seam_warning = false;
    if ov.loupe_hwnd_raw != 0 {
        hide_native_window("scroll_cut_loupe", ov.loupe_hwnd_raw);
    }
}

pub fn show_seam_warning_loupe(ov: &mut ScrollCaptureOverlay, msg: String) -> Result<(), String> {
    ov.loupe_is_seam_warning = true;
    ov.loupe_warning_msg = msg;
    ov.loupe_visible = true;
    ov.loupe_auto_hide_at_ms = now_epoch_ms() + LOUPE_AUTO_HIDE_MS * 2;
    render_loupe_window(ov)
}

pub fn show_crop_loupe(ov: &mut ScrollCaptureOverlay, auto_hide: bool) -> Result<(), String> {
    if ov.active_crop_edge == 0 || ov.cached_stitched_full.is_none() {
        hide_loupe(ov);
        return Ok(());
    }
    ov.loupe_is_seam_warning = false;
    ov.loupe_visible = true;
    ov.loupe_auto_hide_at_ms = if auto_hide {
        now_epoch_ms() + LOUPE_AUTO_HIDE_MS
    } else {
        0
    };
    render_loupe_window(ov)
}

fn build_crop_slice_image(ov: &mut ScrollCaptureOverlay, win_w: i32, img_h: i32) -> Option<(ImageBuf, f32, bool)> {
    let full = ov.cached_stitched_full.as_ref()?;
    let fw = full.width() as i32;
    let fh = full.height() as i32;
    if fw <= 0 || fh <= 0 {
        return None;
    }
    let edge = ov.active_crop_edge;
    let is_vertical_edge = edge == 1 || edge == 2;
    if is_vertical_edge {
        let cut_y = if edge == 1 {
            ov.crop.top_row
        } else {
            ov.effective_bottom(fh)
        };
        let half_h = (img_h / 2).max(20);
        let y0 = (cut_y - half_h).clamp(0, (fh - img_h).max(0));
        let y1 = (y0 + img_h).min(fh);
        let x0 = *ov.loupe_locked_cross_offset.get_or_insert_with(|| ((fw - win_w) / 2).max(0));
        let x0 = x0.clamp(0, (fw - win_w).max(0));
        let x1 = (x0 + win_w).min(fw);
        let slice = crop_image_buf(full, RectI::new(x0, y0, x1, y1))?;
        let cut_local = (cut_y - y0).clamp(0, y1 - y0) as f32;
        Some((slice, cut_local, true))
    } else {
        let cut_x = if edge == 3 {
            ov.crop.left_col
        } else {
            ov.effective_right(fw)
        };
        let half_w = (win_w / 2).max(24);
        let x0 = (cut_x - half_w).clamp(0, (fw - win_w).max(0));
        let x1 = (x0 + win_w).min(fw);
        let y0 = *ov.loupe_locked_cross_offset.get_or_insert_with(|| ((fh - img_h) / 2).max(0));
        let y0 = y0.clamp(0, (fh - img_h).max(0));
        let y1 = (y0 + img_h).min(fh);
        let slice = crop_image_buf(full, RectI::new(x0, y0, x1, y1))?;
        let cut_local = (cut_x - x0).clamp(0, x1 - x0) as f32;
        Some((slice, cut_local, false))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_scroll_loupe_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_x: f32,
    origin_y: f32,
    w: f32,
    h: f32,
    slice: Option<&ImageBuf>,
    cut_pos_local: f32,
    is_vertical_edge: bool,
    active_edge: u8,
    is_seam_warning: bool,
    meta_left: &str,
    hint_right: &str,
    shift_fine: bool,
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
        RectF::new(origin_x, origin_y, origin_x + w, origin_y + h),
        10.5 * s,
        &gp_style,
        palette,
        backdrop,
        snap.capabilities.transparency_enabled,
    );

    let footer_h = (24.0 * s).round();
    let img_vp = RectF::new(
        origin_x + 2.0 * s,
        origin_y + 2.0 * s,
        origin_x + w - 2.0 * s,
        (origin_y + h - footer_h).max(origin_y + 24.0),
    );
    let footer_rc = RectF::new(origin_x, origin_y + h - footer_h, origin_x + w, origin_y + h);

    unsafe {
        rt.PushAxisAlignedClip(
            &rect_f(img_vp.left, img_vp.top, img_vp.right, img_vp.bottom),
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
    }
    if let Some(img) = slice {
        draw_image_buf_d2d(rt, img, img_vp, 1.0);
    }

    // 裁切/接缝暗幕 + 1px 刀锋标尺线
    let dim_col = if is_seam_warning {
        ColorF::rgba(0.96, 0.62, 0.04, 0.16)
    } else {
        ColorF::rgba(0.02, 0.04, 0.08, 0.44)
    };
    let line_col = if is_seam_warning {
        ColorF::rgba(0.96, 0.62, 0.04, 1.0)
    } else {
        palette.accent
    };
    let halo_col = ColorF::rgba(1.0, 1.0, 1.0, 0.72);
    if let Ok(dim_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dim_col), None) }
        && let Ok(line_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(line_col), None) }
        && let Ok(halo_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(halo_col), None) }
    {
        let p = |x: f32, y: f32| Vector2 { x, y };
        let tick = 8.0 * s;
        unsafe {
            if is_vertical_edge {
                let y_line = (img_vp.top + cut_pos_local).clamp(img_vp.top, img_vp.bottom).floor() + 0.5;
                if active_edge == 1 {
                    rt.FillRectangle(&rect_f(img_vp.left, img_vp.top, img_vp.right, y_line), &dim_br);
                } else {
                    rt.FillRectangle(&rect_f(img_vp.left, y_line, img_vp.right, img_vp.bottom), &dim_br);
                }
                rt.DrawLine(p(img_vp.left, y_line), p(img_vp.right, y_line), &halo_br, 2.2 * s, None);
                rt.DrawLine(p(img_vp.left, y_line), p(img_vp.right, y_line), &line_br, 1.15 * s, None);
                rt.DrawLine(p(img_vp.left + 1.0, y_line - tick * 0.5), p(img_vp.left + 1.0, y_line + tick * 0.5), &line_br, 1.5 * s, None);
                rt.DrawLine(p(img_vp.right - 1.0, y_line - tick * 0.5), p(img_vp.right - 1.0, y_line + tick * 0.5), &line_br, 1.5 * s, None);
            } else {
                let x_line = (img_vp.left + cut_pos_local).clamp(img_vp.left, img_vp.right).floor() + 0.5;
                if active_edge == 3 {
                    rt.FillRectangle(&rect_f(img_vp.left, img_vp.top, x_line, img_vp.bottom), &dim_br);
                } else {
                    rt.FillRectangle(&rect_f(x_line, img_vp.top, img_vp.right, img_vp.bottom), &dim_br);
                }
                rt.DrawLine(p(x_line, img_vp.top), p(x_line, img_vp.bottom), &halo_br, 2.2 * s, None);
                rt.DrawLine(p(x_line, img_vp.top), p(x_line, img_vp.bottom), &line_br, 1.15 * s, None);
                rt.DrawLine(p(x_line - tick * 0.5, img_vp.top + 1.0), p(x_line + tick * 0.5, img_vp.top + 1.0), &line_br, 1.5 * s, None);
                rt.DrawLine(p(x_line - tick * 0.5, img_vp.bottom - 1.0), p(x_line + tick * 0.5, img_vp.bottom - 1.0), &line_br, 1.5 * s, None);
            }
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }

    // 底部独立 24px 元信息栏
    if let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) } {
        unsafe {
            rt.DrawLine(
                Vector2 {
                    x: footer_rc.left + 2.0,
                    y: footer_rc.top,
                },
                Vector2 {
                    x: footer_rc.right - 2.0,
                    y: footer_rc.top,
                },
                &div_br,
                1.0,
                None,
            );
        }
    }

    let pad_x = 8.0 * s;
    let hint_w = if hint_right.is_empty() { 0.0 } else { 78.0 * s };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        meta_left,
        RectF::new(
            footer_rc.left + pad_x,
            footer_rc.top,
            (footer_rc.right - pad_x - hint_w).max(footer_rc.left + pad_x + 24.0),
            footer_rc.bottom,
        ),
        palette.primary_text,
        11.8,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            font_family: Some("Consolas"),
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
    if !hint_right.is_empty() {
        draw_themed_text_d2d(
            gfx,
            rt,
            hint_right,
            RectF::new(
                footer_rc.right - pad_x - hint_w,
                footer_rc.top,
                footer_rc.right - pad_x,
                footer_rc.bottom,
            ),
            if shift_fine {
                palette.accent
            } else {
                palette.muted_text
            },
            11.8,
            TextWeight::Medium,
            TextAlign::Trailing,
            TextParaAlign::Center,
        );
    }
}

pub fn build_seam_overlap_loupe_image(
    ov: &ScrollCaptureOverlay,
    target_w: i32,
    target_h: i32,
) -> Option<(ImageBuf, f32)> {
    let prev_src = ov.cached_stitched_full.as_ref().or(ov.seam_warning_curr_frame.as_ref())?;
    let curr_src = ov.seam_warning_curr_frame.as_ref().or(ov.cached_stitched_full.as_ref())?;
    let slice_w = target_w.max(1);
    let slice_h = target_h.max(2);
    let top_h = slice_h / 2;
    let bot_h = slice_h - top_h;

    let prev = prev_src.convert_to(PixelFormat::Bgra8Straight);
    let curr = curr_src.convert_to(PixelFormat::Bgra8Straight);
    let mut out = ImageBuf::new_zeroed(slice_w as u32, slice_h as u32, PixelFormat::Bgra8Straight)?;

    let copy_strip = |dst: &mut ImageBuf, dst_y0: i32, src: &ImageBuf, src_y0: i32, rows: i32| {
        let sw = src.width() as i32;
        let sh = src.height() as i32;
        if sw <= 0 || sh <= 0 || rows <= 0 {
            return;
        }
        let copy_w = sw.min(slice_w);
        let src_x0 = ((sw - copy_w) / 2).max(0);
        let dst_x0 = ((slice_w - copy_w) / 2).max(0);
        let byte_len = (copy_w as usize) * 4;
        for r in 0..rows {
            let sy = src_y0 + r;
            let dy = dst_y0 + r;
            if sy < 0 || sy >= sh || dy < 0 || dy >= slice_h {
                continue;
            }
            let s_row = src.row(sy as u32);
            let d_row = dst.row_mut(dy as u32);
            let s_off = (src_x0 as usize) * 4;
            let d_off = (dst_x0 as usize) * 4;
            if s_off + byte_len <= s_row.len() && d_off + byte_len <= d_row.len() {
                d_row[d_off..d_off + byte_len].copy_from_slice(&s_row[s_off..s_off + byte_len]);
            }
        }
    };

    // 上半区：上一帧/已拼接尾段（剥离底部固定栏，紧贴接缝线上沿 1:1 采样）
    let ph = prev.height() as i32;
    let sticky_bot = (ov.stitcher.sticky_bottom_rows() as i32).clamp(0, (ph - 1).max(0));
    let prev_end = (ph - sticky_bot).max(1);
    let prev_rows = top_h.min(prev_end);
    let prev_y0 = prev_end - prev_rows;
    copy_strip(&mut out, top_h - prev_rows, &prev, prev_y0, prev_rows);

    // 下半区：当前新帧头部（剥离顶部固定页眉，紧贴接缝线下沿 1:1 采样）
    let ch = curr.height() as i32;
    let sticky_top = (ov.stitcher.sticky_top_rows() as i32).clamp(0, (ch - 1).max(0));
    let curr_rows = bot_h.min((ch - sticky_top).max(0));
    copy_strip(&mut out, top_h, &curr, sticky_top, curr_rows);

    Some((out, top_h as f32))
}

pub fn render_loupe_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    if !ov.loupe_visible {
        return Ok(());
    }
    let s = ov.dpi_scale.max(1.0);
    let win_w = (264.0 * s).round() as i32;
    let footer_h = (24.0 * s).round() as i32;
    let img_h = (108.0 * s).round() as i32;
    let win_h = img_h + footer_h;

    let work = query_primary_work_area();
    let dock = ov.thumbnail_rect;
    let gap = (10.0 * s).round() as i32;
    let mut lx = dock.left - win_w - gap;
    if lx < work.left + 8 {
        lx = dock.right + gap;
    }
    lx = lx.clamp(work.left + 8, (work.right - win_w - 8).max(work.left + 8));
    let mut ly = dock.top + (dock.height() - win_h) / 2;
    ly = ly.clamp(work.top + 8, (work.bottom - win_h - 8).max(work.top + 8));
    let rect = RectI::from_xywh(lx, ly, win_w, win_h);
    ov.loupe_rect = Some(rect);

    let (slice_opt, cut_pos, is_v_edge) = if ov.loupe_is_seam_warning {
        match build_seam_overlap_loupe_image(ov, (win_w - 4).max(1), (img_h - 4).max(1)) {
            Some((img, cp)) => (Some(img), cp, true),
            None => (None, ((img_h - 4).max(2) as f32) * 0.5, true),
        }
    } else {
        match build_crop_slice_image(ov, win_w - 4, img_h - 4) {
            Some((img, cp, v)) => (Some(img), cp, v),
            None => {
                hide_loupe(ov);
                return Ok(());
            }
        }
    };

    let (out_w, out_h) = ov.effective_cropped_output_dimensions();
    let (fw, fh) = ov
        .cached_stitched_full
        .as_ref()
        .map(|i| (i.width() as i32, i.height() as i32))
        .unwrap_or((out_w, out_h));
    let trimmed = match ov.active_crop_edge {
        1 => ov.crop.top_row.max(0),
        2 => (fh - ov.effective_bottom(fh)).max(0),
        3 => ov.crop.left_col.max(0),
        4 => (fw - ov.effective_right(fw)).max(0),
        _ => 0,
    };

    let i18n = OverlayI18n::global();
    let meta_left = if ov.loupe_is_seam_warning {
        ov.loupe_warning_msg.clone()
    } else {
        i18n.tr_fmt(
            "裁切 -{0} px · 成品 {1} × {2}",
            "Trim -{0} px · {1} × {2}",
            &[&trimmed.to_string(), &out_w.to_string(), &out_h.to_string()],
        )
    };
    let shift_fine = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    let hint_right = if ov.loupe_is_seam_warning {
        String::new()
    } else if shift_fine {
        i18n.tr("精细 1/5×", "Fine 1/5×")
    } else {
        i18n.tr("Shift 微调", "Shift fine")
    };

    let hwnd = ensure_layered_popup_window(
        &mut ov.loupe_hwnd_raw,
        CLASS_SCROLL_LOUPE,
        "Tools3000 Scroll Loupe",
        Some(scroll_loupe_wnd_proc),
        IDC_ARROW,
        rect,
        true,
        true,
        true,
        0,
    )?;
    apply_display_affinity(hwnd, true);
    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let active_edge = ov.active_crop_edge;
    let seam_warn = ov.loupe_is_seam_warning;

    present_layered_glass_d2d_window(
        "scroll_cut_loupe",
        hwnd,
        rect,
        10,
        250,
        true,
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_scroll_loupe_scene_d2d(
                gfx,
                rt,
                0.0,
                0.0,
                win_w as f32,
                win_h as f32,
                slice_opt.as_ref(),
                cut_pos,
                is_v_edge,
                active_edge,
                seam_warn,
                &meta_left,
                &hint_right,
                shift_fine,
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

unsafe extern "system" fn scroll_loupe_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

//! `Tools3000_ScrollCutLoupe` — 横/纵双态 1:1 高清边缘裁切与接缝重叠放大镜。
//!
//! 1:1 对齐 `main:src/capture/{ScrollCaptureOverlayLoupe.cpp,ScrollFilmstripDockPolicy.h}`：
//! - 顶/底裁切边 (`edge == 1 | 2`) 采用横向宽条放大镜 (`388*s × 142*s`)，紧贴胶片舱左/右侧实时跟随裁切线；
//! - 左/右裁切边 (`edge == 3 | 4`) 采用纵向高条放大镜 (`148*s × 310*s`)，优先贴于胶片舱正上/正下方实时跟随裁切线；
//! - 严格保持均匀 1:1 真实像素比例（裁切线恒居视口正中，边界处留白绝不拉伸变形）；
//! - 拖拽起点锁定跨轴采样偏移，松手立即隐藏；仅键盘方向键微调时 950ms 自动收起。

use std::cell::RefCell;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PixelFormat, RectF, RectI,
    SharedGpuContext, ThemePalette, draw_glass_panel,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, WM_CLOSE, WM_HELP,
    HTTRANSPARENT, WM_MENUCHAR, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_SYSCOMMAND,
};
use windows_numerics::Vector2;

use crate::dcomp_surface::{
    OverlaySurfaceTier, ensure_dcomp_popup_window, present_dcomp_or_layered_glass_window,
};
use crate::native_win::{
    TextDrawOptions, apply_display_affinity, color_to_d2d, crop_image_buf, draw_image_buf_d2d,
    draw_themed_text_d2d, draw_themed_text_with_options_d2d, hide_native_window,
    make_backdrop_query, now_epoch_ms,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::bitmap_cache::{D2dBitmapCache, compute_image_buf_cache_key};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;

use super::auto_scroll::query_work_area_for_rect;
use super::{CLASS_SCROLL_LOUPE, ScrollCaptureOverlay, ScrollOverlayMode};

thread_local! {
    static LOUPE_BITMAP_CACHE: RefCell<D2dBitmapCache> =
        RefCell::new(D2dBitmapCache::new(4, 16 * 1024 * 1024));
}

/// 释放长截图 1:1 裁切/接缝放大镜 GPU 纹理缓存。
pub fn release_loupe_bitmap_cache() {
    LOUPE_BITMAP_CACHE.with(|c| c.borrow_mut().clear());
}

pub const LOUPE_AUTO_HIDE_MS: u64 = 950;

/// 1:1 裁切放大镜绘制几何（保持 `scale_x == scale_y`，彻底消除边界拉伸变形）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoupeSliceDrawSpec {
    /// 切片在放大镜视口内的目标绘制矩形（严格等比，边界外留白）。
    pub dst_rect: RectF,
    /// 裁切刀锋线相对于视口左上角的局部位置（顶/底边为 Y，左/右边为 X；恒居视口正中）。
    pub cut_pos_local: f32,
    /// 等比缩放因子（窄图 1.0，宽图 >= 0.55 或 0.68，`scale_x == scale_y`）。
    pub uniform_scale: f32,
}

/// 纯函数：计算顶/底裁切边（横向宽条放大镜）的屏幕停靠位置，垂直跟随裁切线且防出所在显示器工作区。
pub fn compute_cut_loupe_placement_horizontal(
    dock_screen: RectI,
    cut_line_client_y: f32,
    work: RectI,
    loupe_w: i32,
    loupe_h: i32,
    dpi_scale: f32,
) -> RectI {
    let s = dpi_scale.max(1.0);
    let gap = (12.0 * s).round() as i32;
    let margin = (10.0 * s).round() as i32;
    let w = loupe_w.max(60);
    let h = loupe_h.max(40);

    let dock_mid_x = (dock_screen.left + dock_screen.right) / 2;
    let work_mid_x = (work.left + work.right) / 2;
    let prefer_left = dock_mid_x >= work_mid_x;

    let left_cand_x = dock_screen.left - gap - w;
    let right_cand_x = dock_screen.right + gap;
    let left_fits = left_cand_x >= work.left + margin;
    let right_fits = right_cand_x + w <= work.right - margin;
    let min_x = work.left + margin;
    let max_x = (work.right - w - margin).max(min_x);

    let chosen_x = if prefer_left {
        if left_fits {
            left_cand_x
        } else if right_fits {
            right_cand_x
        } else {
            left_cand_x.clamp(min_x, max_x)
        }
    } else if right_fits {
        right_cand_x
    } else if left_fits {
        left_cand_x
    } else {
        right_cand_x.clamp(min_x, max_x)
    };

    let cut_screen_y = dock_screen.top + cut_line_client_y.round() as i32;
    let min_y = work.top + margin;
    let max_y = (work.bottom - h - margin).max(min_y);
    let chosen_y = (cut_screen_y - h / 2).clamp(min_y, max_y);
    RectI::from_xywh(chosen_x, chosen_y, w, h)
}

/// 纯函数：计算左/右裁切边（纵向高条放大镜）的屏幕停靠位置，优先贴于胶片舱正上方/正下方跟随裁切线。
pub fn compute_cut_loupe_placement_vertical_edge(
    dock_screen: RectI,
    cut_line_client_x: f32,
    work: RectI,
    loupe_w: i32,
    loupe_h: i32,
    dpi_scale: f32,
) -> RectI {
    let s = dpi_scale.max(1.0);
    let gap = (12.0 * s).round() as i32;
    let margin = (10.0 * s).round() as i32;
    let w = loupe_w.max(80);
    let h = loupe_h.max(120);

    let cut_screen_x = dock_screen.left + cut_line_client_x.round() as i32;
    let min_x = work.left + margin;
    let max_x = (work.right - w - margin).max(min_x);
    let chosen_x = (cut_screen_x - w / 2).clamp(min_x, max_x);

    let above_y = dock_screen.top - gap - h;
    let below_y = dock_screen.bottom + gap;
    if above_y >= work.top + margin {
        return RectI::from_xywh(chosen_x, above_y, w, h);
    }
    if below_y + h <= work.bottom - margin {
        return RectI::from_xywh(chosen_x, below_y, w, h);
    }
    let dock_mid_client_y = (dock_screen.height() as f32) * 0.5;
    compute_cut_loupe_placement_horizontal(dock_screen, dock_mid_client_y, work, w, h, dpi_scale)
}

/// 纯函数：依据视口尺寸与原图切片计算严格等比（1:1 真实像素比例）绘制几何。
///
/// - `is_horizontal_cut = true`：顶/底裁切线（横线居中于 `mid_y`）；
/// - `is_horizontal_cut = false`：左/右裁切线（竖线居中于 `mid_x`）。
pub fn compute_loupe_slice_draw_spec(
    img_vp: RectF,
    slice_w: u32,
    slice_h: u32,
    slice_start_px: i32,
    cut_pos_px: i32,
    uniform_scale: f32,
    is_horizontal_cut: bool,
) -> LoupeSliceDrawSpec {
    let sc = uniform_scale.clamp(0.25, 2.0);
    let vp_w = img_vp.width().max(1.0);
    let vp_h = img_vp.height().max(1.0);
    let mid_x = (img_vp.left + img_vp.right) * 0.5;
    let mid_y = (img_vp.top + img_vp.bottom) * 0.5;
    let draw_w = (slice_w as f32) * sc;
    let draw_h = (slice_h as f32) * sc;

    if is_horizontal_cut {
        let draw_x = img_vp.left + (vp_w - draw_w) * 0.5;
        let draw_top = mid_y + ((slice_start_px - cut_pos_px) as f32) * sc;
        LoupeSliceDrawSpec {
            dst_rect: RectF::new(draw_x, draw_top, draw_x + draw_w, draw_top + draw_h),
            cut_pos_local: vp_h * 0.5,
            uniform_scale: sc,
        }
    } else {
        let draw_y = img_vp.top + (vp_h - draw_h) * 0.5;
        let draw_left = mid_x + ((slice_start_px - cut_pos_px) as f32) * sc;
        LoupeSliceDrawSpec {
            dst_rect: RectF::new(draw_left, draw_y, draw_left + draw_w, draw_y + draw_h),
            cut_pos_local: vp_w * 0.5,
            uniform_scale: sc,
        }
    }
}

/// 计算放大镜双态窗口物理尺寸 `(width, height)`。
pub fn compute_loupe_window_size(is_vertical_edge: bool, dpi_scale: f32) -> (i32, i32) {
    let s = dpi_scale.max(1.0);
    if is_vertical_edge {
        // 左/右裁切边 -> 纵向高条放大镜
        (
            (148.0 * s).round().max(132.0) as i32,
            (310.0 * s).round().max(230.0) as i32,
        )
    } else {
        // 顶/底裁切边或接缝告警 -> 横向宽条放大镜
        (
            (388.0 * s).round().max(280.0) as i32,
            (142.0 * s).round().max(118.0) as i32,
        )
    }
}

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
    if ov.active_crop_edge == 0 || ov.stitched_dimensions().is_none() {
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

fn pick_high_info_horiz_center(img: &ImageBuf, start_row: i32, rows: i32, window_w: i32) -> i32 {
    let cols = img.width() as i32;
    let total_h = img.height() as i32;
    if cols <= window_w || rows <= 0 || total_h <= 0 {
        return cols / 2;
    }
    const BINS: usize = 32;
    let mut energy = [0.0f64; BINS];
    let bpp = img.format().bytes_per_pixel();
    let y0 = start_row.clamp(0, total_h - 1);
    let y1 = (start_row + rows).clamp(y0 + 1, total_h);
    let row_step = ((y1 - y0) / 24).max(1);
    let col_step = (cols / 256).max(1);
    let mut y = y0;
    while y < y1 {
        let row = img.row(y as u32);
        let mut x = col_step;
        while x < cols {
            let c_off = (x as usize) * bpp;
            let p_off = ((x - col_step) as usize) * bpp;
            let diff = row[c_off].abs_diff(row[p_off]) as f64
                + row[c_off + 1].abs_diff(row[p_off + 1]) as f64
                + row[c_off + 2].abs_diff(row[p_off + 2]) as f64;
            let b = ((x * BINS as i32) / cols).clamp(0, (BINS - 1) as i32) as usize;
            energy[b] += diff;
            x += col_step;
        }
        y += row_step;
    }
    let win_bins = ((window_w as f64 * BINS as f64 / cols as f64).round() as usize).clamp(1, BINS);
    let center_bin = (BINS - win_bins) as f64 * 0.5;
    let mut best_score = -1.0f64;
    let mut best_start = (BINS - win_bins) / 2;
    for start in 0..=(BINS - win_bins) {
        let sum: f64 = energy[start..start + win_bins].iter().sum();
        let bias = 1.0 - 0.08 * ((start as f64 - center_bin).abs() / (center_bin + 1.0).max(1.0));
        let score = sum * bias;
        if score > best_score {
            best_score = score;
            best_start = start;
        }
    }
    if best_score <= 10.0 {
        return cols / 2;
    }
    let left_x = ((best_start as i32) * cols / BINS as i32).clamp(0, (cols - window_w).max(0));
    left_x + window_w / 2
}

struct BuiltLoupeSlice {
    image: ImageBuf,
    slice_start_px: i32,
    cut_pos_px: i32,
    uniform_scale: f32,
    is_horizontal_cut: bool,
}

fn build_crop_slice_1to1(
    ov: &mut ScrollCaptureOverlay,
    vp_w: f32,
    vp_h: f32,
) -> Option<BuiltLoupeSlice> {
    let (fw, fh) = ov.stitched_dimensions()?;
    if fw <= 0 || fh <= 0 {
        return None;
    }
    let use_vertical_segments = ov.mode == ScrollOverlayMode::Vertical1D
        && ov.vertical_session.stitched_dimensions().is_some();
    let edge = ov.active_crop_edge;
    let is_horizontal_cut = edge == 1 || edge == 2;
    if is_horizontal_cut {
        let cut_row = if edge == 1 {
            ov.crop.top_row.clamp(0, fh)
        } else {
            ov.effective_bottom(fh).clamp(0, fh)
        };
        let fit_scale = vp_w / (fw as f32);
        let eff_scale = if fw <= vp_w.round() as i32 {
            1.0
        } else if fit_scale >= 0.55 {
            fit_scale
        } else {
            0.68
        };
        let half_rows = ((vp_h * 0.5 / eff_scale).ceil() as i32 + 2).clamp(24, 160);
        let y0 = (cut_row - half_rows).clamp(0, fh);
        let y1 = (cut_row + half_rows).clamp(y0, fh);
        if y1 <= y0 {
            return None;
        }
        let crop_src_w = ((vp_w / eff_scale).round() as i32).clamp(1, fw);
        let slice = if use_vertical_segments {
            if let Some(locked_cx) = ov.loupe_locked_cross_offset {
                let x0 = (locked_cx - crop_src_w / 2).clamp(0, (fw - crop_src_w).max(0));
                let x1 = (x0 + crop_src_w).min(fw);
                ov.vertical_session
                    .extract_band_bgra(RectI::new(x0, y0, x1, y1))?
            } else {
                // 仅按需提取 ~120 行薄条带计算高信息量中心，0 整图重建
                let band = ov
                    .vertical_session
                    .extract_band_bgra(RectI::new(0, y0, fw, y1))?;
                let locked_cx =
                    pick_high_info_horiz_center(&band, 0, band.height() as i32, crop_src_w);
                ov.loupe_locked_cross_offset = Some(locked_cx);
                let x0 = (locked_cx - crop_src_w / 2).clamp(0, (fw - crop_src_w).max(0));
                let x1 = (x0 + crop_src_w).min(fw);
                if x0 == 0 && x1 == fw {
                    band
                } else {
                    crop_image_buf(&band, RectI::new(x0, 0, x1, band.height() as i32))?
                }
            }
        } else {
            let full = ov.cached_stitched_full.as_ref()?;
            let locked_cx = *ov.loupe_locked_cross_offset.get_or_insert_with(|| {
                pick_high_info_horiz_center(full, y0, y1 - y0, crop_src_w)
            });
            let x0 = (locked_cx - crop_src_w / 2).clamp(0, (fw - crop_src_w).max(0));
            let x1 = (x0 + crop_src_w).min(fw);
            crop_image_buf(full, RectI::new(x0, y0, x1, y1))?
        };
        Some(BuiltLoupeSlice {
            image: slice,
            slice_start_px: y0,
            cut_pos_px: cut_row,
            uniform_scale: eff_scale,
            is_horizontal_cut: true,
        })
    } else {
        let cut_col = if edge == 3 {
            ov.crop.left_col.clamp(0, fw)
        } else {
            ov.effective_right(fw).clamp(0, fw)
        };
        let fit_scale = vp_h / (fh as f32);
        let eff_scale = if fh <= vp_h.round() as i32 {
            1.0
        } else if fit_scale >= 0.55 {
            fit_scale
        } else {
            0.68
        };
        let half_cols = ((vp_w * 0.5 / eff_scale).ceil() as i32 + 2).clamp(24, 160);
        let x0 = (cut_col - half_cols).clamp(0, fw);
        let x1 = (cut_col + half_cols).clamp(x0, fw);
        if x1 <= x0 {
            return None;
        }
        let crop_src_h = ((vp_h / eff_scale).round() as i32).clamp(1, fh);
        let locked_cy = *ov.loupe_locked_cross_offset.get_or_insert(fh / 2);
        let y0 = (locked_cy - crop_src_h / 2).clamp(0, (fh - crop_src_h).max(0));
        let y1 = (y0 + crop_src_h).min(fh);
        let slice = if use_vertical_segments {
            ov.vertical_session
                .extract_band_bgra(RectI::new(x0, y0, x1, y1))?
        } else {
            let full = ov.cached_stitched_full.as_ref()?;
            crop_image_buf(full, RectI::new(x0, y0, x1, y1))?
        };
        Some(BuiltLoupeSlice {
            image: slice,
            slice_start_px: x0,
            cut_pos_px: cut_col,
            uniform_scale: eff_scale,
            is_horizontal_cut: false,
        })
    }
}

/// 保持向后兼容的 D2D 场景绘制入口（被 `render_scroll_capture_snapshot_to_d2d` 与实时渲染共用）。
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
    draw_scroll_loupe_scene_d2d_ex(
        gfx,
        rt,
        origin_x,
        origin_y,
        w,
        h,
        slice,
        None,
        cut_pos_local,
        is_vertical_edge,
        active_edge,
        is_seam_warning,
        meta_left,
        hint_right,
        shift_fine,
        dpi_scale,
        palette,
        style,
        backdrop,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_scroll_loupe_scene_d2d_ex(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_x: f32,
    origin_y: f32,
    w: f32,
    h: f32,
    slice: Option<&ImageBuf>,
    explicit_dst: Option<RectF>,
    cut_pos_local: f32,
    is_horizontal_cut: bool,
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
    let pad = 4.0 * s;
    let img_vp = RectF::new(
        origin_x + pad,
        origin_y + pad,
        (origin_x + w - pad).max(origin_x + pad + 16.0),
        (origin_y + h - footer_h).max(origin_y + pad + 24.0),
    );
    let footer_rc = RectF::new(origin_x, origin_y + h - footer_h, origin_x + w, origin_y + h);

    unsafe {
        rt.PushAxisAlignedClip(
            &rect_f(img_vp.left, img_vp.top, img_vp.right, img_vp.bottom),
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
    }
    if let Some(img) = slice {
        let dst = explicit_dst.unwrap_or_else(|| {
            // 即使未传 explicit_dst 也保持 1:1 真实像素比例居中绘制，绝不等比拉伸畸变
            let iw = img.width().max(1) as f32;
            let ih = img.height().max(1) as f32;
            let sc = (img_vp.width() / iw).min(img_vp.height() / ih).min(1.0);
            let dw = iw * sc;
            let dh = ih * sc;
            let dx = img_vp.left + (img_vp.width() - dw) * 0.5;
            let dy = img_vp.top + (img_vp.height() - dh) * 0.5;
            RectF::new(dx, dy, dx + dw, dy + dh)
        });
        let drawn = LOUPE_BITMAP_CACHE.with(|cache| {
            let epoch = SharedGpuContext::global().device_generation();
            let key = compute_image_buf_cache_key(img);
            cache
                .borrow_mut()
                .draw_image_cached(rt, epoch, key, img, dst, 0.0, 0, 1.0)
        });
        if !drawn {
            draw_image_buf_d2d(rt, img, dst, 1.0);
        }
    }

    // 柔和被裁侧暗幕 + 1px 珊瑚红/琥珀金标尺线 + 两端微刻痕
    let dim_col = if is_seam_warning {
        ColorF::rgba(0.96, 0.62, 0.04, 0.16)
    } else if palette.is_dark {
        ColorF::rgba(0.02, 0.04, 0.08, 0.42)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.34)
    };
    let line_col = if is_seam_warning {
        ColorF::rgba(0.96, 0.62, 0.04, 1.0)
    } else {
        ColorF::rgba(244.0 / 255.0, 63.0 / 255.0, 94.0 / 255.0, 1.0)
    };
    let halo_col = if palette.is_dark {
        ColorF::rgba(0.0, 0.0, 0.0, 0.52)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.72)
    };
    if let Ok(dim_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dim_col), None) }
        && let Ok(line_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(line_col), None) }
        && let Ok(halo_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(halo_col), None) }
    {
        let p = |x: f32, y: f32| Vector2 { x, y };
        let tick = 6.0 * s;
        unsafe {
            if is_horizontal_cut {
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
        11.8 * s,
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
            11.8 * s,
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
    let slice_w = target_w.max(1);
    let slice_h = target_h.max(2);
    let top_h = slice_h / 2;
    let bot_h = slice_h - top_h;

    // 优先在 Vertical1D 模式直接从分段尾端抽取 top_h 条带（0 整图重建）
    let prev_band_owned = if ov.mode == ScrollOverlayMode::Vertical1D
        && let Some((pw, ph)) = ov.vertical_session.stitched_dimensions()
    {
        let sticky_bot =
            (ov.vertical_session.sticky_bottom_rows() as i32).clamp(0, (ph - 1).max(0));
        let prev_end = (ph - sticky_bot).max(1);
        let prev_rows = top_h.min(prev_end);
        let prev_y0 = prev_end - prev_rows;
        ov.vertical_session
            .extract_band_bgra(RectI::new(0, prev_y0, pw, prev_end))
    } else {
        None
    };

    let prev_is_prebuilt_band = prev_band_owned.is_some();
    let prev_src = prev_band_owned
        .as_ref()
        .or(ov.cached_stitched_full.as_ref())
        .or(ov.seam_warning_curr_frame.as_ref())?;
    let curr_src = ov
        .seam_warning_curr_frame
        .as_ref()
        .or(ov.cached_stitched_full.as_ref())
        .or(prev_band_owned.as_ref())?;

    let prev = if prev_src.format() == PixelFormat::Bgra8Premul {
        None
    } else {
        Some(prev_src.convert_to(PixelFormat::Bgra8Premul))
    };
    let prev_ref = prev.as_ref().unwrap_or(prev_src);
    let curr = if curr_src.format() == PixelFormat::Bgra8Premul {
        None
    } else {
        Some(curr_src.convert_to(PixelFormat::Bgra8Premul))
    };
    let curr_ref = curr.as_ref().unwrap_or(curr_src);
    let mut out = ImageBuf::new_zeroed(slice_w as u32, slice_h as u32, PixelFormat::Bgra8Premul)?;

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

    if prev_is_prebuilt_band {
        let prev_rows = (prev_ref.height() as i32).min(top_h);
        copy_strip(&mut out, top_h - prev_rows, prev_ref, 0, prev_rows);
    } else {
        let ph = prev_ref.height() as i32;
        let sticky_bot =
            (ov.vertical_session.sticky_bottom_rows() as i32).clamp(0, (ph - 1).max(0));
        let prev_end = (ph - sticky_bot).max(1);
        let prev_rows = top_h.min(prev_end);
        let prev_y0 = prev_end - prev_rows;
        copy_strip(&mut out, top_h - prev_rows, prev_ref, prev_y0, prev_rows);
    }

    let ch = curr_ref.height() as i32;
    let sticky_top = (ov.vertical_session.sticky_top_rows() as i32).clamp(0, (ch - 1).max(0));
    let curr_rows = bot_h.min((ch - sticky_top).max(0));
    copy_strip(&mut out, top_h, curr_ref, sticky_top, curr_rows);

    Some((out, top_h as f32))
}

pub fn render_loupe_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    if !ov.loupe_visible {
        return Ok(());
    }
    let s = ov.dpi_scale.max(1.0);
    let is_vertical_edge = !ov.loupe_is_seam_warning && (ov.active_crop_edge == 3 || ov.active_crop_edge == 4);
    let (win_w, win_h) = compute_loupe_window_size(is_vertical_edge, s);
    let footer_h = (24.0 * s).round();
    let pad = 4.0 * s;
    let img_vp = RectF::new(
        pad,
        pad,
        (win_w as f32 - pad).max(pad + 16.0),
        (win_h as f32 - footer_h).max(pad + 24.0),
    );

    let dock = ov.thumbnail_rect;
    let work = query_work_area_for_rect(if dock.width() > 0 { dock } else { ov.capture_frame_rect });
    let rect = if is_vertical_edge {
        let raw_x = if ov.active_crop_edge == 3 {
            ov.dock_layout.left_crop_x
        } else {
            ov.dock_layout.right_crop_x
        };
        let clamped_x = raw_x.clamp(ov.dock_layout.viewport_rect.left, ov.dock_layout.viewport_rect.right);
        compute_cut_loupe_placement_vertical_edge(dock, clamped_x, work, win_w, win_h, s)
    } else {
        let raw_y = if ov.loupe_is_seam_warning {
            (ov.dock_layout.viewport_rect.top + ov.dock_layout.viewport_rect.bottom) * 0.5
        } else if ov.active_crop_edge == 1 {
            ov.dock_layout.top_crop_y
        } else {
            ov.dock_layout.bottom_crop_y
        };
        let clamped_y = raw_y.clamp(ov.dock_layout.viewport_rect.top, ov.dock_layout.viewport_rect.bottom);
        compute_cut_loupe_placement_horizontal(dock, clamped_y, work, win_w, win_h, s)
    };
    ov.loupe_rect = Some(rect);

    let (slice_opt, explicit_dst, cut_pos, is_horiz_cut) = if ov.loupe_is_seam_warning {
        let tw = img_vp.width().round().max(1.0) as i32;
        let th = img_vp.height().round().max(2.0) as i32;
        match build_seam_overlap_loupe_image(ov, tw, th) {
            Some((img, cp)) => (Some(img), Some(img_vp), cp, true),
            None => (None, None, img_vp.height() * 0.5, true),
        }
    } else {
        match build_crop_slice_1to1(ov, img_vp.width(), img_vp.height()) {
            Some(built) => {
                let spec = compute_loupe_slice_draw_spec(
                    img_vp,
                    built.image.width(),
                    built.image.height(),
                    built.slice_start_px,
                    built.cut_pos_px,
                    built.uniform_scale,
                    built.is_horizontal_cut,
                );
                (
                    Some(built.image),
                    Some(spec.dst_rect),
                    spec.cut_pos_local,
                    built.is_horizontal_cut,
                )
            }
            None => {
                hide_loupe(ov);
                return Ok(());
            }
        }
    };

    let (out_w, out_h) = ov.effective_cropped_output_dimensions();
    let (fw, fh) = ov.stitched_dimensions().unwrap_or((out_w, out_h));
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
    } else if is_vertical_edge {
        format!("-{trimmed} px · {out_w}×{out_h}")
    } else {
        i18n.tr_fmt(
            "裁切 -{0} px · 成品 {1} × {2}",
            "Trim -{0} px · {1} × {2}",
            &[&trimmed.to_string(), &out_w.to_string(), &out_h.to_string()],
        )
    };
    let shift_fine = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    let hint_right = if ov.loupe_is_seam_warning || is_vertical_edge {
        String::new()
    } else if shift_fine {
        i18n.tr("精细 1/5×", "Fine 1/5×")
    } else {
        i18n.tr("Shift 微调", "Shift fine")
    };

    let hwnd = ensure_dcomp_popup_window(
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

    present_dcomp_or_layered_glass_window(
        OverlaySurfaceTier::DynamicSwapChain,
        "scroll_cut_loupe",
        hwnd,
        rect,
        10,
        250,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_scroll_loupe_scene_d2d_ex(
                gfx,
                rt,
                0.0,
                0.0,
                win_w as f32,
                win_h as f32,
                slice_opt.as_ref(),
                explicit_dst,
                cut_pos,
                is_horiz_cut,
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
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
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
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

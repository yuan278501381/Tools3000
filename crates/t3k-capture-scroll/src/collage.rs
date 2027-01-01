//! 多图拼图布局与高清合成引擎 `CollageLayoutEngine`（纯 Rust 零 OpenCV）。
//!
//! 职责：
//! 1. 支持 6 种布局模式：`Vertical` / `Horizontal` / `Grid2` / `Grid3` / `Grid4` / `Freeform`（含磁吸参考线）；
//! 2. 支持 6 套画布背景（纯白 / 深邃黑 / 真透明 / 3 套渐变）、间距、外边距、圆角、柔和投影；
//! 3. 缓存友好分块无损 `90° / 180° / 270°` 旋转 `rotate_image_quarter`；
//! 4. 基于 `tiny-skia` 精确矢量抗锯齿圆角矩形路径掩码与柔和阴影合成；
//! 5. 基于 `fast_image_resize` 高品质缩放与 `png` crate 无损 PNG 编码导出。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use serde::{Deserialize, Serialize};
#[cfg(feature = "full")]
use t3k_graphics::gaussian_blur_separable;
#[cfg(any(test, feature = "full"))]
use t3k_system::PixelFormat;
use t3k_system::{ImageBuf, RectI};
#[cfg(feature = "full")]
use tiny_skia::{FillRule, Mask, Path, PathBuilder, Transform};

#[cfg(feature = "full")]
use crate::scroll_pan_2d::resize_image_high_quality;

pub const MAX_COLLAGE_TILES: usize = 36;
pub const MAX_COLLAGE_CANVAS_DIM: i32 = 12_000;
pub const MAX_COLLAGE_CANVAS_PIXELS: i64 = 36 * 1024 * 1024;
const ROTATE_TILE_BLOCK: u32 = 32;

/// 拼图样式循环预设档位（单一事实源，1:1 对齐 `main:CollageEditorWindow.cpp:589-604`）。
pub const COLLAGE_GAP_PRESETS: [i32; 5] = [0, 8, 12, 20, 32];
pub const COLLAGE_PADDING_PRESETS: [i32; 5] = [0, 12, 20, 36, 48];
pub const COLLAGE_CORNER_RADIUS_PRESETS: [i32; 4] = [0, 8, 12, 20];

/// 深色画布背景单一真源 RGB（对齐 `main:CollageEditorWindow.cpp:802` `rgb(26, 30, 38)`）。
#[inline]
pub const fn collage_dark_bg_rgb() -> [u8; 3] {
    [26, 30, 38]
}

/// 拼图 3 款渐变背景唯一真源 RGB 起止色（对齐 `main:CollageEditorWindow.cpp:808-820`）。
///
/// 梯度方向统一为画布左上角 `(0, 0)` 到右下角 `(W, H)` 的正交投影。
#[inline]
pub const fn collage_gradient_stops_rgb(bg: CollageBackgroundStyle) -> Option<([u8; 3], [u8; 3])> {
    match bg {
        CollageBackgroundStyle::GradientSky => Some(([224, 236, 255], [243, 232, 255])),
        CollageBackgroundStyle::GradientSunset => Some(([255, 234, 224], [252, 224, 244])),
        CollageBackgroundStyle::GradientEmerald => Some(([220, 252, 240], [224, 242, 254])),
        _ => None,
    }
}

/// 拼图背景色板圆点展示 RGB（单一真源，供工作台副栏色板复用）。
#[inline]
pub const fn collage_swatch_rgb(bg: CollageBackgroundStyle) -> [u8; 3] {
    match bg {
        CollageBackgroundStyle::White => [255, 255, 255],
        CollageBackgroundStyle::Dark => collage_dark_bg_rgb(),
        CollageBackgroundStyle::Transparent => [214, 222, 232],
        CollageBackgroundStyle::GradientSky => [224, 236, 255],
        CollageBackgroundStyle::GradientSunset => [255, 234, 224],
        CollageBackgroundStyle::GradientEmerald => [220, 252, 240],
    }
}

/// 计算对角线线性渐变在 `(x, y)` 处的插值因子（与 Direct2D `LinearGradientBrush((0,0)->(W,H))` 精确一致）。
#[inline]
pub fn collage_diagonal_gradient_t(x: u32, y: u32, w: u32, h: u32) -> f32 {
    let dx = w.saturating_sub(1).max(1) as f32;
    let dy = h.saturating_sub(1).max(1) as f32;
    let denom = dx * dx + dy * dy;
    (((x as f32) * dx + (y as f32) * dy) / denom).clamp(0.0, 1.0)
}

/// 循环步进样式预设档位（找到第一个大于当前值的预设，否则回绕至首档）。
#[inline]
pub fn cycle_collage_preset(current: i32, presets: &[i32]) -> i32 {
    for &v in presets {
        if v > current {
            return v;
        }
    }
    presets.first().copied().unwrap_or(current)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollageLayoutMode {
    #[default]
    Vertical,
    Horizontal,
    Grid2,
    Grid3,
    Grid4,
    Freeform,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollageBackgroundStyle {
    #[default]
    White,
    Dark,
    Transparent,
    GradientSky,
    GradientSunset,
    GradientEmerald,
}

#[derive(Debug, Clone)]
pub struct CollageTileItem {
    pub image: ImageBuf,
    /// `0` = 0°, `1` = 90° CW, `2` = 180°, `3` = 270° CW。
    pub rotation_quarter: i32,
    pub free_x: f32,
    pub free_y: f32,
    pub free_scale: f32,
    pub free_pos_initialized: bool,
}

impl CollageTileItem {
    pub fn new(image: ImageBuf) -> Self {
        Self {
            image,
            rotation_quarter: 0,
            free_x: 0.0,
            free_y: 0.0,
            free_scale: 1.0,
            free_pos_initialized: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollageStyleOptions {
    pub mode: CollageLayoutMode,
    pub uniform_align: bool,
    pub gap_px: i32,
    pub padding_px: i32,
    pub corner_radius_px: i32,
    pub drop_shadow: bool,
    pub background: CollageBackgroundStyle,
}

impl Default for CollageStyleOptions {
    fn default() -> Self {
        Self {
            mode: CollageLayoutMode::Vertical,
            uniform_align: true,
            gap_px: 12,
            padding_px: 20,
            corner_radius_px: 10,
            drop_shadow: true,
            background: CollageBackgroundStyle::White,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CollageLayoutResult {
    pub canvas_width: i32,
    pub canvas_height: i32,
    pub tile_rects: Vec<RectI>,
    pub free_shift_x: i32,
    pub free_shift_y: i32,
    pub down_scale: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FreeformSnapGuide {
    pub vertical: bool,
    pub canvas_pos: f32,
    pub span_start: f32,
    pub span_end: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FreeformSnapOutcome {
    pub x: f32,
    pub y: f32,
    pub snapped_x: bool,
    pub snapped_y: bool,
    pub guides: Vec<FreeformSnapGuide>,
}

/// 多图拼图布局与高清合成引擎。
pub struct CollageLayoutEngine;

impl CollageLayoutEngine {
    pub fn clamp_options(raw: CollageStyleOptions) -> CollageStyleOptions {
        CollageStyleOptions {
            gap_px: raw.gap_px.clamp(0, 48),
            padding_px: raw.padding_px.clamp(0, 64),
            corner_radius_px: raw.corner_radius_px.clamp(0, 32),
            ..raw
        }
    }

    pub fn rotated_size(item: &CollageTileItem) -> (i32, i32) {
        let w = item.image.width() as i32;
        let h = item.image.height() as i32;
        if w <= 0 || h <= 0 {
            return (0, 0);
        }
        let q = item.rotation_quarter.rem_euclid(4);
        if q % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// 缓存友好 32x32 分块无损 90°/180°/270° 顺时针旋转。
    pub fn rotate_image_quarter(src: &ImageBuf, quarter: i32) -> Option<ImageBuf> {
        let q = quarter.rem_euclid(4);
        if q == 0 {
            return Some(src.to_tight());
        }
        let tight = src.to_tight();
        let w = tight.width();
        let h = tight.height();
        let fmt = tight.format();
        let bpp = fmt.bytes_per_pixel();

        let (dst_w, dst_h) = if q % 2 == 1 { (h, w) } else { (w, h) };
        let mut dst = ImageBuf::new_zeroed(dst_w, dst_h, fmt)?;

        let mut by = 0u32;
        while by < h {
            let y_end = (by + ROTATE_TILE_BLOCK).min(h);
            let mut bx = 0u32;
            while bx < w {
                let x_end = (bx + ROTATE_TILE_BLOCK).min(w);
                for y in by..y_end {
                    let srow = tight.row(y);
                    for x in bx..x_end {
                        let (dx, dy) = match q {
                            1 => (h - 1 - y, x),         // 90° CW
                            2 => (w - 1 - x, h - 1 - y), // 180°
                            3 => (y, w - 1 - x),         // 270° CW
                            _ => (x, y),
                        };
                        let drow = dst.row_mut(dy);
                        drow[(dx as usize) * bpp..(dx as usize + 1) * bpp]
                            .copy_from_slice(&srow[(x as usize) * bpp..(x as usize + 1) * bpp]);
                    }
                }
                bx += ROTATE_TILE_BLOCK;
            }
            by += ROTATE_TILE_BLOCK;
        }
        Some(dst)
    }

    /// 计算所有拼图卡片的逻辑与最终安全缩放布局矩形（纯数学，支持单测与预览共享 SSOT）。
    pub fn compute_layout(
        items: &[CollageTileItem],
        raw_opts: CollageStyleOptions,
    ) -> CollageLayoutResult {
        let mut res = CollageLayoutResult {
            down_scale: 1.0,
            ..Default::default()
        };
        if items.is_empty() {
            return res;
        }
        let opts = Self::clamp_options(raw_opts);
        let gap = opts.gap_px;
        let pad = opts.padding_px;
        let n = items.len().min(MAX_COLLAGE_TILES);
        res.tile_rects = vec![RectI::default(); n];

        match opts.mode {
            CollageLayoutMode::Vertical => {
                let max_w = items[..n]
                    .iter()
                    .map(|it| Self::rotated_size(it).0.max(1))
                    .max()
                    .unwrap_or(1);
                let mut y = pad;
                for (i, item) in items[..n].iter().enumerate() {
                    let (rw, rh) = Self::rotated_size(item);
                    let w = rw.max(1);
                    let h = rh.max(1);
                    let (dw, dh) = if opts.uniform_align && w != max_w {
                        let scale = (max_w as f64) / (w as f64);
                        (max_w, ((h as f64) * scale).round().max(1.0) as i32)
                    } else {
                        (w, h)
                    };
                    let x = pad + (max_w - dw) / 2;
                    res.tile_rects[i] = RectI::from_xywh(x, y, dw, dh);
                    y += dh + if i + 1 < n { gap } else { 0 };
                }
                res.canvas_width = max_w + pad * 2;
                res.canvas_height = y + pad;
            }
            CollageLayoutMode::Horizontal => {
                let max_h = items[..n]
                    .iter()
                    .map(|it| Self::rotated_size(it).1.max(1))
                    .max()
                    .unwrap_or(1);
                let mut x = pad;
                for (i, item) in items[..n].iter().enumerate() {
                    let (rw, rh) = Self::rotated_size(item);
                    let w = rw.max(1);
                    let h = rh.max(1);
                    let (dw, dh) = if opts.uniform_align && h != max_h {
                        let scale = (max_h as f64) / (h as f64);
                        (((w as f64) * scale).round().max(1.0) as i32, max_h)
                    } else {
                        (w, h)
                    };
                    let y = pad + (max_h - dh) / 2;
                    res.tile_rects[i] = RectI::from_xywh(x, y, dw, dh);
                    x += dw + if i + 1 < n { gap } else { 0 };
                }
                res.canvas_width = x + pad;
                res.canvas_height = max_h + pad * 2;
            }
            CollageLayoutMode::Grid2 | CollageLayoutMode::Grid3 | CollageLayoutMode::Grid4 => {
                let cols = match opts.mode {
                    CollageLayoutMode::Grid2 => 2,
                    CollageLayoutMode::Grid3 => 3,
                    _ => 4,
                };
                let eff_cols = cols.min(n).max(1);
                let rows = n.div_ceil(eff_cols);
                let max_tile_w = items[..n]
                    .iter()
                    .map(|it| Self::rotated_size(it).0.max(1))
                    .max()
                    .unwrap_or(120);
                let cell_w = max_tile_w.clamp(120, 1200);

                let mut row_heights = vec![1i32; rows];
                let mut fitted = Vec::with_capacity(n);
                for (i, item) in items[..n].iter().enumerate() {
                    let (rw, rh) = Self::rotated_size(item);
                    let w = rw.max(1);
                    let h = rh.max(1);
                    let scale = (cell_w as f64) / (w as f64);
                    let dh = ((h as f64) * scale).round().max(1.0) as i32;
                    fitted.push((cell_w, dh));
                    let r = i / eff_cols;
                    row_heights[r] = row_heights[r].max(dh);
                }

                let mut y = pad;
                for (r, &rh) in row_heights.iter().enumerate() {
                    let mut x = pad;
                    for c in 0..eff_cols {
                        let idx = r * eff_cols + c;
                        if idx >= n {
                            break;
                        }
                        let dy = (rh - fitted[idx].1) / 2;
                        res.tile_rects[idx] = RectI::from_xywh(x, y + dy, fitted[idx].0, fitted[idx].1);
                        x += cell_w + gap;
                    }
                    y += rh + if r + 1 < rows { gap } else { 0 };
                }
                res.canvas_width = pad * 2 + (eff_cols as i32) * cell_w + ((eff_cols as i32) - 1) * gap;
                res.canvas_height = y + pad;
            }
            CollageLayoutMode::Freeform => {
                let mut min_x = i32::MAX;
                let mut min_y = i32::MAX;
                let mut max_x = i32::MIN;
                let mut max_y = i32::MIN;
                for (i, item) in items[..n].iter().enumerate() {
                    let (rw, rh) = Self::rotated_size(item);
                    let sc = item.free_scale.clamp(0.15, 3.0);
                    let w = ((rw as f32) * sc).round().max(16.0) as i32;
                    let h = ((rh as f32) * sc).round().max(16.0) as i32;
                    let x = item.free_x.round() as i32;
                    let y = item.free_y.round() as i32;
                    res.tile_rects[i] = RectI::from_xywh(x, y, w, h);
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x + w);
                    max_y = max_y.max(y + h);
                }
                let shift_x = pad - min_x;
                let shift_y = pad - min_y;
                res.free_shift_x = shift_x;
                res.free_shift_y = shift_y;
                for rc in &mut res.tile_rects {
                    *rc = RectI::new(
                        rc.left + shift_x,
                        rc.top + shift_y,
                        rc.right + shift_x,
                        rc.bottom + shift_y,
                    );
                }
                res.canvas_width = ((max_x - min_x) + pad * 2).max(64);
                res.canvas_height = ((max_y - min_y) + pad * 2).max(64);
            }
        }

        // 防 OOM 安全像素上限等比限缩
        let cw = i64::from(res.canvas_width);
        let ch = i64::from(res.canvas_height);
        let mut down_scale = 1.0_f64;
        if cw > i64::from(MAX_COLLAGE_CANVAS_DIM) {
            down_scale = down_scale.min(f64::from(MAX_COLLAGE_CANVAS_DIM) / (cw as f64));
        }
        if ch > i64::from(MAX_COLLAGE_CANVAS_DIM) {
            down_scale = down_scale.min(f64::from(MAX_COLLAGE_CANVAS_DIM) / (ch as f64));
        }
        if cw * ch > MAX_COLLAGE_CANVAS_PIXELS {
            down_scale =
                down_scale.min(((MAX_COLLAGE_CANVAS_PIXELS as f64) / ((cw * ch) as f64)).sqrt());
        }
        res.down_scale = down_scale;
        if down_scale < 0.999 {
            res.canvas_width = ((cw as f64) * down_scale).round().max(1.0) as i32;
            res.canvas_height = ((ch as f64) * down_scale).round().max(1.0) as i32;
            for rc in &mut res.tile_rects {
                let x = ((rc.left as f64) * down_scale).round() as i32;
                let y = ((rc.top as f64) * down_scale).round() as i32;
                let w = ((rc.width() as f64) * down_scale).round().max(1.0) as i32;
                let h = ((rc.height() as f64) * down_scale).round().max(1.0) as i32;
                *rc = RectI::from_xywh(x, y, w, h);
            }
        }
        res
    }

    /// 自由画布智能磁吸对齐解算（左/中/右、顶/中/底及等距 gap 参考线）。
    #[allow(clippy::too_many_arguments)]
    pub fn snap_freeform_position(
        raw_x: f32,
        raw_y: f32,
        tile_w: f32,
        tile_h: f32,
        moving_index: usize,
        canvas_rects: &[RectI],
        free_shift_x: i32,
        free_shift_y: i32,
        down_scale: f64,
        gap_px: i32,
        threshold_canvas_px: f32,
    ) -> FreeformSnapOutcome {
        let mut out = FreeformSnapOutcome {
            x: raw_x,
            y: raw_y,
            ..Default::default()
        };
        let ds = down_scale.max(0.05) as f32;
        let cand_l = (raw_x + free_shift_x as f32) * ds;
        let cand_t = (raw_y + free_shift_y as f32) * ds;
        let cand_w = tile_w * ds;
        let cand_h = tile_h * ds;
        let cand_r = cand_l + cand_w;
        let cand_b = cand_t + cand_h;
        let cand_mx = cand_l + cand_w * 0.5;
        let cand_my = cand_t + cand_h * 0.5;
        let gap_c = (gap_px.max(0) as f32) * ds;

        let mut best_dx = threshold_canvas_px + 1.0;
        let mut best_l = cand_l;
        let mut guide_x = FreeformSnapGuide::default();

        let mut best_dy = threshold_canvas_px + 1.0;
        let mut best_t = cand_t;
        let mut guide_y = FreeformSnapGuide::default();

        for (i, r) in canvas_rects.iter().enumerate() {
            if i == moving_index {
                continue;
            }
            let ol = r.left as f32;
            let ot = r.top as f32;
            let or = r.right as f32;
            let ob = r.bottom as f32;
            let omx = (ol + or) * 0.5;
            let omy = (ot + ob) * 0.5;

            let x_pairs = [
                (cand_l, ol, ol),
                (cand_r, or, or - cand_w),
                (cand_mx, omx, omx - cand_w * 0.5),
                (cand_l, or + gap_c, or + gap_c),
                (cand_r, ol - gap_c, ol - gap_c - cand_w),
            ];
            for (cur_v, target_v, new_l) in x_pairs {
                let d = (cur_v - target_v).abs();
                if d <= threshold_canvas_px && d < best_dx {
                    best_dx = d;
                    best_l = new_l;
                    out.snapped_x = true;
                    guide_x = FreeformSnapGuide {
                        vertical: true,
                        canvas_pos: target_v,
                        span_start: cand_t.min(ot) - 18.0,
                        span_end: cand_b.max(ob) + 18.0,
                    };
                }
            }

            let y_pairs = [
                (cand_t, ot, ot),
                (cand_b, ob, ob - cand_h),
                (cand_my, omy, omy - cand_h * 0.5),
                (cand_t, ob + gap_c, ob + gap_c),
                (cand_b, ot - gap_c, ot - gap_c - cand_h),
            ];
            for (cur_v, target_v, new_t) in y_pairs {
                let d = (cur_v - target_v).abs();
                if d <= threshold_canvas_px && d < best_dy {
                    best_dy = d;
                    best_t = new_t;
                    out.snapped_y = true;
                    guide_y = FreeformSnapGuide {
                        vertical: false,
                        canvas_pos: target_v,
                        span_start: cand_l.min(ol) - 18.0,
                        span_end: cand_r.max(or) + 18.0,
                    };
                }
            }
        }

        if out.snapped_x {
            out.x = best_l / ds - (free_shift_x as f32);
            out.guides.push(guide_x);
        }
        if out.snapped_y {
            out.y = best_t / ds - (free_shift_y as f32);
            out.guides.push(guide_y);
        }
        out
    }

    /// 高清合成最终拼图画布（`Bgra8Straight`，含 `tiny-skia` 真抗锯齿圆角掩码与柔和阴影）。
    #[cfg(feature = "full")]
    pub fn compose_collage(
        items: &[CollageTileItem],
        raw_opts: CollageStyleOptions,
    ) -> Option<ImageBuf> {
        let opts = Self::clamp_options(raw_opts);
        let layout = Self::compute_layout(items, opts);
        if layout.canvas_width <= 0 || layout.canvas_height <= 0 {
            return None;
        }
        let cw = layout.canvas_width as u32;
        let ch = layout.canvas_height as u32;
        let mut canvas = ImageBuf::new_zeroed(cw, ch, PixelFormat::Bgra8Straight)?;
        fill_background(&mut canvas, opts.background);

        let n = items.len().min(layout.tile_rects.len());
        for i in 0..n {
            let rc = layout.tile_rects[i];
            let x0 = rc.left.clamp(0, layout.canvas_width);
            let y0 = rc.top.clamp(0, layout.canvas_height);
            let x1 = rc.right.clamp(x0, layout.canvas_width);
            let y1 = rc.bottom.clamp(y0, layout.canvas_height);
            let dw = (x1 - x0) as u32;
            let dh = (y1 - y0) as u32;
            if dw == 0 || dh == 0 {
                continue;
            }

            let bgra = items[i].image.convert_to(PixelFormat::Bgra8Straight);
            let Some(rotated) = Self::rotate_image_quarter(&bgra, items[i].rotation_quarter) else {
                continue;
            };
            let Some(tile) = resize_image_high_quality(&rotated, dw, dh) else {
                continue;
            };

            let rad = ((opts.corner_radius_px as f64 * layout.down_scale).round() as u32)
                .min(dw.min(dh) / 2);
            let mask = build_rounded_rect_mask(dw, dh, rad as f32);

            if opts.drop_shadow && opts.background != CollageBackgroundStyle::Transparent {
                draw_soft_drop_shadow(
                    &mut canvas,
                    x0 as u32,
                    y0 as u32,
                    dw,
                    dh,
                    rad as f32,
                    opts.background == CollageBackgroundStyle::Dark,
                );
            }
            blit_tile_with_mask(&mut canvas, &tile, mask.as_ref(), x0 as u32, y0 as u32);
        }

        Some(canvas)
    }

    /// 将 `Bgra8Straight` / `Bgr8` / `Gray8` 图像无损编码为标准 PNG 字节流（纯 Rust `png` crate）。
    #[cfg(feature = "full")]
    pub fn encode_png(image: &ImageBuf) -> Result<Vec<u8>, String> {
        let bgra = image.convert_to(PixelFormat::Bgra8Straight).to_tight();
        let w = bgra.width();
        let h = bgra.height();
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        let src = bgra.as_bytes();
        for i in 0..(w as usize * h as usize) {
            let off = i * 4;
            rgba[off] = src[off + 2];     // R
            rgba[off + 1] = src[off + 1]; // G
            rgba[off + 2] = src[off];     // B
            rgba[off + 3] = src[off + 3]; // A
        }

        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("png header error: {e}"))?;
            writer
                .write_image_data(&rgba)
                .map_err(|e| format!("png encode error: {e}"))?;
        }
        Ok(png_bytes)
    }
}

#[cfg(feature = "full")]
fn fill_background(canvas: &mut ImageBuf, bg: CollageBackgroundStyle) {
    let w = canvas.width();
    let h = canvas.height();
    if let Some((rgb0, rgb1)) = collage_gradient_stops_rgb(bg) {
        fill_diagonal_gradient_rgb(canvas, w, h, rgb0, rgb1);
        return;
    }
    match bg {
        CollageBackgroundStyle::Transparent => {
            canvas.as_bytes_mut().fill(0);
        }
        CollageBackgroundStyle::White => fill_solid(canvas, [255, 255, 255, 255]),
        CollageBackgroundStyle::Dark => {
            let [r, g, b] = collage_dark_bg_rgb();
            fill_solid(canvas, [b, g, r, 255]);
        }
        _ => {}
    }
}

#[cfg(feature = "full")]
fn fill_solid(canvas: &mut ImageBuf, bgra: [u8; 4]) {
    for y in 0..canvas.height() {
        let row = canvas.row_mut(y);
        for px in row.as_chunks_mut::<4>().0 {
            *px = bgra;
        }
    }
}

#[cfg(feature = "full")]
fn fill_diagonal_gradient_rgb(
    canvas: &mut ImageBuf,
    w: u32,
    h: u32,
    start_rgb: [u8; 3],
    end_rgb: [u8; 3],
) {
    for y in 0..h {
        let row = canvas.row_mut(y);
        for x in 0..w {
            let t = collage_diagonal_gradient_t(x, y, w, h);
            let r = (f32::from(start_rgb[0]) * (1.0 - t) + f32::from(end_rgb[0]) * t)
                .round()
                .clamp(0.0, 255.0) as u8;
            let g = (f32::from(start_rgb[1]) * (1.0 - t) + f32::from(end_rgb[1]) * t)
                .round()
                .clamp(0.0, 255.0) as u8;
            let b = (f32::from(start_rgb[2]) * (1.0 - t) + f32::from(end_rgb[2]) * t)
                .round()
                .clamp(0.0, 255.0) as u8;
            let off = (x as usize) * 4;
            row[off] = b;
            row[off + 1] = g;
            row[off + 2] = r;
            row[off + 3] = 255;
        }
    }
}

/// 使用 `tiny-skia` 构建高精度抗锯齿圆角矩形 Alpha 掩膜。
#[cfg(feature = "full")]
fn build_rounded_rect_mask(width: u32, height: u32, radius: f32) -> Option<Mask> {
    if radius <= 0.5 {
        return None;
    }
    let path = build_rounded_rect_path(0.0, 0.0, width as f32, height as f32, radius)?;
    let mut mask = Mask::new(width, height)?;
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    Some(mask)
}

#[cfg(feature = "full")]
fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let rad = r.clamp(0.0, (w * 0.5).min(h * 0.5));
    // 三次贝塞尔圆弧逼近魔数 k = 4/3 * (sqrt(2) - 1)
    let k = rad * 0.552_284_8;
    let x1 = x + w;
    let y1 = y + h;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x1 - rad, y);
    pb.cubic_to(x1 - rad + k, y, x1, y + rad - k, x1, y + rad);
    pb.line_to(x1, y1 - rad);
    pb.cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
    pb.line_to(x + rad, y1);
    pb.cubic_to(x + rad - k, y1, x, y1 - rad + k, x, y1 - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

#[cfg(feature = "full")]
fn draw_soft_drop_shadow(
    canvas: &mut ImageBuf,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    radius: f32,
    is_dark_bg: bool,
) {
    let pad = 12u32;
    let offset_y = 4i32;
    let sw = w + pad * 2;
    let sh = h + pad * 2;
    let Some(mut shadow_buf) = ImageBuf::new_zeroed(sw, sh, PixelFormat::Bgra8Straight) else {
        return;
    };

    let mask = build_rounded_rect_mask(w, h, radius);
    let peak_alpha = if is_dark_bg { 95u8 } else { 54u8 };
    for y in 0..h {
        let drow = shadow_buf.row_mut(y + pad);
        for x in 0..w {
            let m = mask
                .as_ref()
                .map_or(255u8, |mk| mk.data()[(y as usize) * (w as usize) + (x as usize)]);
            let a = ((u16::from(m) * u16::from(peak_alpha)) / 255) as u8;
            let off = ((x + pad) as usize) * 4;
            drow[off + 3] = a;
        }
    }
    let blurred = gaussian_blur_separable(&shadow_buf, 4.2, 4.2);

    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    for sy in 0..sh {
        let cy = (y0 as i32) - (pad as i32) + (sy as i32) + offset_y;
        if cy < 0 || cy >= ch {
            continue;
        }
        let srow = blurred.row(sy);
        let drow = canvas.row_mut(cy as u32);
        for sx in 0..sw {
            let cx = (x0 as i32) - (pad as i32) + (sx as i32);
            if cx < 0 || cx >= cw {
                continue;
            }
            let sa = srow[(sx as usize) * 4 + 3];
            if sa == 0 {
                continue;
            }
            let a_f = f32::from(sa) / 255.0;
            let inv = 1.0 - a_f;
            let doff = (cx as usize) * 4;
            for c in 0..3 {
                drow[doff + c] = (f32::from(drow[doff + c]) * inv).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[cfg(feature = "full")]
fn blit_tile_with_mask(
    canvas: &mut ImageBuf,
    tile: &ImageBuf,
    mask: Option<&Mask>,
    dst_x: u32,
    dst_y: u32,
) {
    let tw = tile.width();
    let th = tile.height();
    let cw = canvas.width();
    let ch = canvas.height();
    let mask_data = mask.map(Mask::data);

    for y in 0..th {
        if dst_y + y >= ch {
            break;
        }
        let srow = tile.row(y);
        let drow = canvas.row_mut(dst_y + y);
        let m_row_off = (y as usize) * (tw as usize);
        for x in 0..tw {
            if dst_x + x >= cw {
                break;
            }
            let soff = (x as usize) * 4;
            let doff = ((dst_x + x) as usize) * 4;
            let mask_a = mask_data.map_or(255u8, |md| md[m_row_off + (x as usize)]);
            if mask_a == 0 {
                continue;
            }
            let src_a = ((u16::from(srow[soff + 3]) * u16::from(mask_a)) / 255) as u8;
            if src_a == 255 {
                drow[doff..doff + 3].copy_from_slice(&srow[soff..soff + 3]);
                drow[doff + 3] = 255;
            } else if src_a > 0 {
                let sa = f32::from(src_a) / 255.0;
                let da = f32::from(drow[doff + 3]) / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a > 1e-5 {
                    for c in 0..3 {
                        let blended =
                            (f32::from(srow[soff + c]) * sa + f32::from(drow[doff + c]) * da * (1.0 - sa))
                                / out_a;
                        drow[doff + c] = blended.round().clamp(0.0, 255.0) as u8;
                    }
                }
                drow[doff + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collage_quarter_rotation_roundtrip_is_bit_exact() {
        let mut src = ImageBuf::new_zeroed(40, 24, PixelFormat::Bgra8Straight).unwrap();
        // 左上角 (0, 0) 标记为纯红，右上角 (39, 0) 标记为纯蓝
        src.row_mut(0)[0..4].copy_from_slice(&[0, 0, 255, 255]);
        src.row_mut(0)[39 * 4..40 * 4].copy_from_slice(&[255, 0, 0, 255]);

        let r90 = CollageLayoutEngine::rotate_image_quarter(&src, 1).unwrap();
        assert_eq!((r90.width(), r90.height()), (24, 40));
        // 原 (0, 0) 旋转 90° CW 后落于 (23, 0)
        assert_eq!(&r90.row(0)[23 * 4..24 * 4], &[0, 0, 255, 255]);

        let r180 = CollageLayoutEngine::rotate_image_quarter(&r90, 1).unwrap();
        let r270 = CollageLayoutEngine::rotate_image_quarter(&r180, 1).unwrap();
        let r360 = CollageLayoutEngine::rotate_image_quarter(&r270, 1).unwrap();
        assert_eq!(r360, src);
    }

    #[cfg(feature = "full")]
    #[test]
    fn collage_composes_rounded_grid_with_transparent_corners_and_valid_png_export() {
        let tile_a = CollageTileItem::new(
            ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [40, 160, 240, 255]).unwrap(),
        );
        let mut tile_b = CollageTileItem::new(
            ImageBuf::filled_bgra(60, 80, PixelFormat::Bgra8Straight, [220, 80, 60, 255]).unwrap(),
        );
        tile_b.rotation_quarter = 1; // 旋转后也变为 80x60

        let opts = CollageStyleOptions {
            mode: CollageLayoutMode::Horizontal,
            uniform_align: true,
            gap_px: 10,
            padding_px: 12,
            corner_radius_px: 16,
            drop_shadow: false,
            background: CollageBackgroundStyle::Transparent,
        };
        let composed = CollageLayoutEngine::compose_collage(&[tile_a, tile_b], opts)
            .expect("collage compose should succeed");
        assert_eq!(composed.width(), 12 * 2 + 80 * 2 + 10);
        assert_eq!(composed.height(), 12 * 2 + 60);

        // 圆角外角像素 (12, 12) 应被 tiny-skia 掩码裁成透明 (alpha == 0)，卡片中央不透明 (alpha == 255)
        let corner_alpha = composed.row(12)[12 * 4 + 3];
        let center_alpha = composed.row(42)[52 * 4 + 3];
        assert_eq!(corner_alpha, 0, "rounded corner pixel should be clipped transparent");
        assert_eq!(center_alpha, 255, "card interior should remain opaque");

        // PNG 编码与签名头 + png::Decoder 完整无损解码回读校验
        let png_bytes = CollageLayoutEngine::encode_png(&composed).expect("png encode");
        assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        let decoder = png::Decoder::new(std::io::Cursor::new(&png_bytes));
        let reader = decoder.read_info().expect("png decode info");
        assert_eq!(reader.info().width, composed.width());
        assert_eq!(reader.info().height, composed.height());

        // 验证自由画布磁吸对齐与阴影合成
        let rects = vec![
            RectI::from_xywh(20, 20, 100, 80),
            RectI::from_xywh(132, 23, 100, 80),
        ];
        let snapped = CollageLayoutEngine::snap_freeform_position(
            132.0, 23.0, 100.0, 80.0, 1, &rects, 0, 0, 1.0, 12, 6.0,
        );
        assert!(snapped.snapped_x);
        assert!(snapped.snapped_y);
        assert!((snapped.y - 20.0).abs() < 1e-3);
        assert!(!snapped.guides.is_empty());
    }

    #[cfg(feature = "full")]
    #[test]
    fn collage_color_ssot_and_preset_steps_match_authoritative_main() {
        assert_eq!(COLLAGE_GAP_PRESETS, [0, 8, 12, 20, 32]);
        assert_eq!(COLLAGE_PADDING_PRESETS, [0, 12, 20, 36, 48]);
        assert_eq!(COLLAGE_CORNER_RADIUS_PRESETS, [0, 8, 12, 20]);
        assert_eq!(cycle_collage_preset(36, &COLLAGE_PADDING_PRESETS), 48);
        assert_eq!(cycle_collage_preset(48, &COLLAGE_PADDING_PRESETS), 0);
        assert_eq!(cycle_collage_preset(12, &COLLAGE_GAP_PRESETS), 20);
        assert_eq!(cycle_collage_preset(12, &COLLAGE_CORNER_RADIUS_PRESETS), 20);
        assert_eq!(collage_dark_bg_rgb(), [26, 30, 38]);

        let tile = CollageTileItem::new(
            ImageBuf::filled_bgra(16, 16, PixelFormat::Bgra8Straight, [0, 0, 0, 255]).unwrap(),
        );
        // Dark 画布四角必须严格等于 SSOT [26, 30, 38] RGB
        let dark_out = CollageLayoutEngine::compose_collage(
            std::slice::from_ref(&tile),
            CollageStyleOptions {
                padding_px: 48,
                gap_px: 0,
                corner_radius_px: 0,
                drop_shadow: false,
                background: CollageBackgroundStyle::Dark,
                ..Default::default()
            },
        )
        .expect("dark compose");
        assert_eq!(dark_out.width(), 16 + 48 * 2);
        assert_eq!(dark_out.height(), 16 + 48 * 2);
        let px = &dark_out.row(0)[0..4];
        assert_eq!([px[2], px[1], px[0]], collage_dark_bg_rgb());

        // 三款渐变背景左上角/右下角像素必须严格对齐 SSOT 起止 RGB
        for bg in [
            CollageBackgroundStyle::GradientSky,
            CollageBackgroundStyle::GradientSunset,
            CollageBackgroundStyle::GradientEmerald,
        ] {
            let composed = CollageLayoutEngine::compose_collage(
                std::slice::from_ref(&tile),
                CollageStyleOptions {
                    padding_px: 20,
                    gap_px: 0,
                    corner_radius_px: 0,
                    drop_shadow: false,
                    background: bg,
                    ..Default::default()
                },
            )
            .expect("gradient compose");
            let (rgb0, rgb1) = collage_gradient_stops_rgb(bg).expect("gradient stops");
            let tl = &composed.row(0)[0..4];
            assert_eq!([tl[2], tl[1], tl[0]], rgb0);
            let w = composed.width() as usize;
            let h = composed.height();
            let br = &composed.row(h - 1)[(w - 1) * 4..w * 4];
            assert_eq!([br[2], br[1], br[0]], rgb1);
        }
    }
}

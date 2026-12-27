//! 贴图折叠内容感知智能显著性取景引擎（100% 零 OpenCV）。
//!
//! 完整替代原 C++ `PinFoldSaliency.h` 的 10 处 OpenCV 调用：
//! 1. 纯 Rust 3x3 Sobel 水平/垂直卷积算子计算梯度幅值 $\sqrt{G_x^2 + G_y^2}$；
//! 2. 纯 Rust 2D 积分图 (`IntegralImage`) $O(1)$ 滑窗求和定位最优显著性内容带；
//! 3. 完整复刻 `PinFoldThumbnailPolicy` 三模式（`Smart` / `Full` / `Corner`）、
//!    自适应缩略卡片几何、锚点收起与零漂移展开、反过度裁切护栏（常规照片/界面零裁切，
//!    仅大片纯色/透明留白 `< 52%` 前景才柔和收紧 `+15%` 呼吸边距，极端长图/宽图锁短边取最显著带）。

use serde::{Deserialize, Serialize};
use t3k_capture_markup::PointI;
use t3k_graphics::{ImageBuf, PixelFormat, RectI, resize_area, rgb_to_luma_u8};

use crate::constants::{
    FOLD_CORNER_SAMPLE_FACTOR, FOLD_CORNER_THUMB_SIDE_DIP, FOLD_EXTREME_ASPECT_THRESHOLD,
    FOLD_EXTREME_BAND_ASPECT_FACTOR, FOLD_SALIENCY_MAX_ANALYSIS_DIM_PX, FOLD_SMART_ASPECT_MAX,
    FOLD_SMART_ASPECT_MIN, FOLD_SMART_LONG_SIDE_DIP, FOLD_SMART_MIN_SHORT_SIDE_DIP,
    FOLD_TIGHTEN_BREATHING_MARGIN_RATIO, FOLD_UNIFORM_MARGIN_FG_AREA_MAX,
    FOLD_UNIFORM_MARGIN_FG_AREA_MIN,
};
use crate::policy::PinZoomAnchorMode;

/// 折叠贴图缩略图模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinFoldThumbnailMode {
    #[default]
    Smart,
    Full,
    Corner,
}

impl PinFoldThumbnailMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "full" => Self::Full,
            "corner" => Self::Corner,
            _ => Self::Smart,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Full => "full",
            Self::Corner => "corner",
        }
    }
}

/// 折叠缩略图源裁切计划。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinFoldCropPlan {
    pub src_rect: RectI,
    pub centered_fit: bool,
    pub contain_fit: bool,
}

/// 折叠显著性计算选项。
#[derive(Debug, Clone, Copy)]
pub struct PinFoldSaliencyOptions {
    pub mode: PinFoldThumbnailMode,
    pub display_scale: f32,
    pub thumb_px: i32,
    pub trigger_client_pt: Option<PointI>,
    pub is_text_card: bool,
    pub non_transparent_bounds: Option<RectI>,
}

impl Default for PinFoldSaliencyOptions {
    fn default() -> Self {
        Self {
            mode: PinFoldThumbnailMode::Smart,
            display_scale: 1.0,
            thumb_px: 56,
            trigger_client_pt: None,
            is_text_card: false,
            non_transparent_bounds: None,
        }
    }
}

/// 折叠显著性计算结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinFoldSaliencyResult {
    pub plan: PinFoldCropPlan,
    pub used_saliency_band: bool,
    pub tightened_uniform_margins: bool,
}

/// 折叠缩略窗口尺寸与锚点策略 (`PinFoldThumbnailPolicy`)。
pub struct PinFoldThumbnailPolicy;

impl PinFoldThumbnailPolicy {
    /// 计算折叠后缩略窗口物理尺寸 `(w, h)`。
    pub fn compute_thumb_window_size(
        dpi_scale: f32,
        img_w: i32,
        img_h: i32,
        mode: PinFoldThumbnailMode,
    ) -> (i32, i32) {
        let safe_dpi = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale.clamp(0.5, 6.0)
        } else {
            1.0
        };
        if mode == PinFoldThumbnailMode::Corner || img_w <= 0 || img_h <= 0 {
            let side = ((FOLD_CORNER_THUMB_SIDE_DIP * safe_dpi).round() as i32).max(36);
            return (side, side);
        }
        let raw_aspect = img_w as f32 / img_h as f32;
        let aspect = raw_aspect.clamp(FOLD_SMART_ASPECT_MIN, FOLD_SMART_ASPECT_MAX);
        let (w_dip, h_dip) = if aspect >= 1.0 {
            (
                FOLD_SMART_LONG_SIDE_DIP,
                (FOLD_SMART_LONG_SIDE_DIP / aspect).max(FOLD_SMART_MIN_SHORT_SIDE_DIP),
            )
        } else {
            (
                (FOLD_SMART_LONG_SIDE_DIP * aspect).max(FOLD_SMART_MIN_SHORT_SIDE_DIP),
                FOLD_SMART_LONG_SIDE_DIP,
            )
        };
        (
            ((w_dip * safe_dpi).round() as i32).max(36),
            ((h_dip * safe_dpi).round() as i32).max(36),
        )
    }

    /// 计算收起为缩略块时的屏幕左上角原点（共享 `PinZoomAnchorMode` 偏好）。
    pub fn compute_fold_window_origin(
        unfolded_rect: RectI,
        fold_size: (i32, i32),
        trigger_client_pt: Option<PointI>,
        work_area: RectI,
        mode: PinZoomAnchorMode,
    ) -> PointI {
        let uw = unfolded_rect.width().max(0);
        let uh = unfolded_rect.height().max(0);
        let (fw, fh) = fold_size;

        let center_in_unfolded = || -> (i32, i32) {
            let mut px = unfolded_rect.left + uw / 2 - fw / 2;
            let mut py = unfolded_rect.top + uh / 2 - fh / 2;
            if uw >= fw {
                px = px.clamp(unfolded_rect.left, unfolded_rect.right - fw);
            }
            if uh >= fh {
                py = py.clamp(unfolded_rect.top, unfolded_rect.bottom - fh);
            }
            (px, py)
        };

        let (mut pos_x, mut pos_y) = match mode {
            PinZoomAnchorMode::TopLeft => (unfolded_rect.left, unfolded_rect.top),
            PinZoomAnchorMode::Center => center_in_unfolded(),
            PinZoomAnchorMode::Cursor => {
                if let Some(pt) = trigger_client_pt
                    && pt.x >= 0
                    && pt.x <= uw
                    && pt.y >= 0
                    && pt.y <= uh
                {
                    let mut px = unfolded_rect.left + pt.x - fw / 2;
                    let mut py = unfolded_rect.top + pt.y - fh / 2;
                    if uw >= fw {
                        px = px.clamp(unfolded_rect.left, unfolded_rect.right - fw);
                    } else {
                        px = unfolded_rect.left + uw / 2 - fw / 2;
                    }
                    if uh >= fh {
                        py = py.clamp(unfolded_rect.top, unfolded_rect.bottom - fh);
                    } else {
                        py = unfolded_rect.top + uh / 2 - fh / 2;
                    }
                    (px, py)
                } else {
                    center_in_unfolded()
                }
            }
        };

        if work_area.width() >= fw && work_area.height() >= fh {
            pos_x = pos_x.clamp(work_area.left, work_area.right - fw);
            pos_y = pos_y.clamp(work_area.top, work_area.bottom - fh);
        }
        PointI::new(pos_x, pos_y)
    }

    /// 计算从折叠态展开回完整贴图时的屏幕矩形（未拖动时零漂移恢复原位，拖动后按中心展开并钳制工作区）。
    pub fn compute_unfold_window_rect(
        current_fold_rect: RectI,
        saved_unfolded_rect: RectI,
        folded_moved: bool,
        target_size: (i32, i32),
        work_area: RectI,
    ) -> RectI {
        let tw = target_size.0.max(1);
        let th = target_size.1.max(1);
        let (mut px, mut py) = if !folded_moved && saved_unfolded_rect.is_valid() {
            (saved_unfolded_rect.left, saved_unfolded_rect.top)
        } else {
            let cx = current_fold_rect.left + current_fold_rect.width().max(0) / 2;
            let cy = current_fold_rect.top + current_fold_rect.height().max(0) / 2;
            (cx - tw / 2, cy - th / 2)
        };
        if work_area.is_valid() {
            px = if work_area.width() >= tw {
                px.clamp(work_area.left, work_area.right - tw)
            } else {
                work_area.left
            };
            py = if work_area.height() >= th {
                py.clamp(work_area.top, work_area.bottom - th)
            } else {
                work_area.top
            };
        }
        RectI::from_xywh(px, py, tw, th)
    }

    /// Corner 模式纯几何局部一角裁切（兼容 `#368`）。
    pub fn compute_corner_crop_plan(
        img_w: i32,
        img_h: i32,
        display_scale: f32,
        thumb_px: i32,
        trigger_client_pt: Option<PointI>,
        is_text_card: bool,
        non_transparent_bounds: Option<RectI>,
    ) -> PinFoldCropPlan {
        if img_w <= 0 || img_h <= 0 {
            return PinFoldCropPlan::default();
        }
        let safe_thumb = thumb_px.max(36);
        if img_w <= safe_thumb && img_h <= safe_thumb {
            return PinFoldCropPlan {
                src_rect: RectI::from_xywh(0, 0, img_w, img_h),
                centered_fit: true,
                contain_fit: false,
            };
        }
        let ideal_span = ((safe_thumb as f32 * FOLD_CORNER_SAMPLE_FACTOR).round() as i32)
            .clamp(safe_thumb, 256);
        let crop_w = img_w.min(ideal_span);
        let crop_h = img_h.min(ideal_span);
        let max_x = (img_w - crop_w).max(0);
        let max_y = (img_h - crop_h).max(0);

        let (mut src_x, mut src_y) = if let Some(pt) = trigger_client_pt {
            let safe_scale = if display_scale.is_finite() && display_scale > 0.05 {
                display_scale.clamp(0.05, 8.0)
            } else {
                1.0
            };
            let cx = (pt.x as f32 / safe_scale).round() as i32;
            let cy = (pt.y as f32 / safe_scale).round() as i32;
            ((cx - crop_w / 2).clamp(0, max_x), (cy - crop_h / 2).clamp(0, max_y))
        } else if is_text_card {
            (
                14.min(img_w / 10).clamp(0, max_x),
                10.min(img_h / 10).clamp(0, max_y),
            )
        } else {
            (0, 0)
        };

        if let Some(bb) = non_transparent_bounds
            && bb.is_valid()
        {
            let il = src_x.max(bb.left);
            let it = src_y.max(bb.top);
            let ir = (src_x + crop_w).min(bb.right);
            let ib = (src_y + crop_h).min(bb.bottom);
            let inter_area = if ir > il && ib > it {
                (ir - il) as i64 * (ib - it) as i64
            } else {
                0
            };
            let crop_area = crop_w as i64 * crop_h as i64;
            if crop_area > 0 && inter_area * 100 < crop_area * 15 {
                if bb.width() <= crop_w && bb.height() <= crop_h {
                    src_x = (bb.left + bb.width() / 2 - crop_w / 2).clamp(0, max_x);
                    src_y = (bb.top + bb.height() / 2 - crop_h / 2).clamp(0, max_y);
                } else {
                    src_x = bb.left.clamp(0, max_x);
                    src_y = bb.top.clamp(0, max_y);
                }
            }
        }

        PinFoldCropPlan {
            src_rect: RectI::from_xywh(src_x, src_y, crop_w, crop_h),
            centered_fit: false,
            contain_fit: false,
        }
    }
}

// ── 纯 Rust 3x3 Sobel 梯度幅值 + 2D 积分图 ────────────────────────────────────

/// 纯 Rust 3x3 Sobel 梯度幅值图（输出与输入等宽高的 `f32` 行优先切片）。
///
/// 卷积核：
/// - `Gx = [[-1, 0, +1], [-2, 0, +2], [-1, 0, +1]]`
/// - `Gy = [[-1, -2, -1], [0, 0, 0], [+1, +2, +1]]`
/// - 边界采用 replicate-border 镜像钳制，梯度幅值 $\sqrt{G_x^2 + G_y^2}$。
pub fn sobel_3x3_magnitude(gray: &[u8], w: usize, h: usize) -> Vec<f32> {
    if w == 0 || h == 0 || gray.len() < w * h {
        return Vec::new();
    }
    let at = |x: isize, y: isize| -> f32 {
        let cx = x.clamp(0, w as isize - 1) as usize;
        let cy = y.clamp(0, h as isize - 1) as usize;
        gray[cy * w + cx] as f32
    };
    let mut mag = vec![0.0f32; w * h];
    for y in 0..h {
        let yi = y as isize;
        let row_off = y * w;
        for x in 0..w {
            let xi = x as isize;
            let tl = at(xi - 1, yi - 1);
            let tc = at(xi, yi - 1);
            let tr = at(xi + 1, yi - 1);
            let ml = at(xi - 1, yi);
            let mr = at(xi + 1, yi);
            let bl = at(xi - 1, yi + 1);
            let bc = at(xi, yi + 1);
            let br = at(xi + 1, yi + 1);

            let gx = -tl + tr - 2.0 * ml + 2.0 * mr - bl + br;
            let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
            mag[row_off + x] = gx.hypot(gy);
        }
    }
    mag
}

/// 纯 Rust 2D 双精度积分图（`(w + 1) x (h + 1)`，支持 $O(1)$ 任意子矩形求和）。
#[derive(Debug, Clone)]
pub struct IntegralImage {
    width: usize,
    height: usize,
    stride: usize,
    data: Vec<f64>,
}

impl IntegralImage {
    pub fn from_f32_grid(grid: &[f32], w: usize, h: usize) -> Self {
        let stride = w + 1;
        let mut data = vec![0.0f64; stride * (h + 1)];
        for y in 0..h {
            let mut row_sum = 0.0f64;
            let src_row = y * w;
            let cur_row = (y + 1) * stride;
            let prev_row = y * stride;
            for x in 0..w {
                row_sum += grid[src_row + x] as f64;
                data[cur_row + x + 1] = data[prev_row + x + 1] + row_sum;
            }
        }
        Self {
            width: w,
            height: h,
            stride,
            data,
        }
    }

    /// $O(1)$ 计算半开矩形 `[x0, x1) x [y0, y1)` 内全部元素之和。
    #[inline]
    pub fn rect_sum(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> f64 {
        let x0 = x0.min(self.width);
        let x1 = x1.min(self.width);
        let y0 = y0.min(self.height);
        let y1 = y1.min(self.height);
        if x1 <= x0 || y1 <= y0 {
            return 0.0;
        }
        let s = self.stride;
        self.data[y1 * s + x1] - self.data[y0 * s + x1] - self.data[y1 * s + x0]
            + self.data[y0 * s + x0]
    }
}

struct BorderBackgroundModel {
    b: u8,
    g: u8,
    r: u8,
    mostly_transparent: bool,
    uniform_border_ratio: f32,
}

fn median_u8(values: &mut [u8]) -> u8 {
    if values.is_empty() {
        return 0;
    }
    let mid = values.len() / 2;
    values.select_nth_unstable(mid);
    values[mid]
}

fn analyze_four_edge_background(small_bgra: &ImageBuf) -> BorderBackgroundModel {
    let w = small_bgra.width() as usize;
    let h = small_bgra.height() as usize;
    let mut bs = Vec::with_capacity(2 * (w + h));
    let mut gs = Vec::with_capacity(2 * (w + h));
    let mut rs = Vec::with_capacity(2 * (w + h));
    let mut total_border = 0usize;
    let mut transparent_border = 0usize;

    let mut sample = |r: usize, c: usize| {
        total_border += 1;
        let row = small_bgra.row(r as u32);
        let o = c * 4;
        if row[o + 3] < 16 {
            transparent_border += 1;
            return;
        }
        bs.push(row[o]);
        gs.push(row[o + 1]);
        rs.push(row[o + 2]);
    };

    for c in 0..w {
        sample(0, c);
        if h > 1 {
            sample(h - 1, c);
        }
    }
    for r in 1..h.saturating_sub(1) {
        sample(r, 0);
        if w > 1 {
            sample(r, w - 1);
        }
    }

    if total_border == 0 {
        return BorderBackgroundModel {
            b: 0,
            g: 0,
            r: 0,
            mostly_transparent: false,
            uniform_border_ratio: 0.0,
        };
    }

    let mostly_transparent = transparent_border * 100 >= total_border * 65;
    let med_b = median_u8(&mut bs);
    let med_g = median_u8(&mut gs);
    let med_r = median_u8(&mut rs);

    let uniform_border_ratio = if mostly_transparent {
        transparent_border as f32 / total_border as f32
    } else {
        let mut uniform_cnt = 0usize;
        let mut check = |r: usize, c: usize| {
            let row = small_bgra.row(r as u32);
            let o = c * 4;
            if row[o + 3] < 16 {
                uniform_cnt += 1;
                return;
            }
            let l1 = (row[o] as i32 - med_b as i32).abs()
                + (row[o + 1] as i32 - med_g as i32).abs()
                + (row[o + 2] as i32 - med_r as i32).abs();
            if l1 <= 36 {
                uniform_cnt += 1;
            }
        };
        for c in 0..w {
            check(0, c);
            if h > 1 {
                check(h - 1, c);
            }
        }
        for r in 1..h.saturating_sub(1) {
            check(r, 0);
            if w > 1 {
                check(r, w - 1);
            }
        }
        uniform_cnt as f32 / total_border as f32
    };

    BorderBackgroundModel {
        b: med_b,
        g: med_g,
        r: med_r,
        mostly_transparent,
        uniform_border_ratio,
    }
}

/// 纯 Rust 贴图折叠内容感知智能显著性取景主入口（零 OpenCV、零外部模型）。
pub fn compute_smart_fold_crop_plan(
    src: &ImageBuf,
    opts: &PinFoldSaliencyOptions,
) -> PinFoldSaliencyResult {
    let img_w = src.width() as i32;
    let img_h = src.height() as i32;
    if img_w <= 0 || img_h <= 0 {
        return PinFoldSaliencyResult::default();
    }
    let safe_thumb = opts.thumb_px.max(36);

    // 1. Corner 模式
    if opts.mode == PinFoldThumbnailMode::Corner {
        return PinFoldSaliencyResult {
            plan: PinFoldThumbnailPolicy::compute_corner_crop_plan(
                img_w,
                img_h,
                opts.display_scale,
                safe_thumb,
                opts.trigger_client_pt,
                opts.is_text_card,
                opts.non_transparent_bounds,
            ),
            used_saliency_band: false,
            tightened_uniform_margins: false,
        };
    }

    // 2. Full 模式
    if opts.mode == PinFoldThumbnailMode::Full {
        return PinFoldSaliencyResult {
            plan: PinFoldCropPlan {
                src_rect: RectI::from_xywh(0, 0, img_w, img_h),
                centered_fit: img_w <= safe_thumb && img_h <= safe_thumb,
                contain_fit: true,
            },
            used_saliency_band: false,
            tightened_uniform_margins: false,
        };
    }

    // 3. Smart 模式
    if img_w <= 48 && img_h <= 48 {
        return PinFoldSaliencyResult {
            plan: PinFoldCropPlan {
                src_rect: RectI::from_xywh(0, 0, img_w, img_h),
                centered_fit: true,
                contain_fit: true,
            },
            used_saliency_band: false,
            tightened_uniform_margins: false,
        };
    }

    let aspect = img_w as f32 / img_h as f32;
    let inv_aspect = img_h as f32 / img_w as f32;

    // 3a. 文本卡片：跳过四周卡片留白内边距，展示顶部标题与首屏正文
    if opts.is_text_card {
        let pad_x = if img_w > 64 { 14.min(img_w / 12) } else { 0 };
        let pad_y = if img_h > 64 { 10.min(img_h / 12) } else { 0 };
        let inner_w = (img_w - pad_x * 2).max(1);
        let inner_h = (img_h - pad_y * 2).max(1);
        let rect = if inv_aspect > FOLD_EXTREME_ASPECT_THRESHOLD {
            let crop_h = ((inner_w as f64) * FOLD_EXTREME_BAND_ASPECT_FACTOR as f64)
                .round()
                .clamp(1.0, inner_h as f64) as i32;
            RectI::from_xywh(pad_x, pad_y, inner_w, crop_h)
        } else {
            RectI::from_xywh(pad_x, pad_y, inner_w, inner_h)
        };
        return PinFoldSaliencyResult {
            plan: PinFoldCropPlan {
                src_rect: rect,
                centered_fit: false,
                contain_fit: true,
            },
            used_saliency_band: false,
            tightened_uniform_margins: false,
        };
    }

    // 构造 <= 96px 轻量降采样分析图
    let bgra = src.convert_to(PixelFormat::Bgra8Straight);
    let max_dim = src.width().max(src.height());
    let ds = if max_dim > FOLD_SALIENCY_MAX_ANALYSIS_DIM_PX {
        FOLD_SALIENCY_MAX_ANALYSIS_DIM_PX as f64 / max_dim as f64
    } else {
        1.0
    };
    let small_w = ((src.width() as f64 * ds).round() as u32)
        .clamp(4, FOLD_SALIENCY_MAX_ANALYSIS_DIM_PX);
    let small_h = ((src.height() as f64 * ds).round() as u32)
        .clamp(4, FOLD_SALIENCY_MAX_ANALYSIS_DIM_PX);
    let Some(small_bgra) = resize_area(&bgra, small_w, small_h) else {
        return PinFoldSaliencyResult {
            plan: PinFoldCropPlan {
                src_rect: RectI::from_xywh(0, 0, img_w, img_h),
                centered_fit: false,
                contain_fit: true,
            },
            used_saliency_band: false,
            tightened_uniform_margins: false,
        };
    };

    let bg = analyze_four_edge_background(&small_bgra);
    let sw = small_w as usize;
    let sh = small_h as usize;

    let mut gray = vec![0u8; sw * sh];
    for r in 0..sh {
        let row = small_bgra.row(r as u32);
        for c in 0..sw {
            let o = c * 4;
            let mut luma = rgb_to_luma_u8(row[o + 2], row[o + 1], row[o]);
            if bg.mostly_transparent {
                luma = ((luma as u32 * row[o + 3] as u32) / 255) as u8;
            }
            gray[r * sw + c] = luma;
        }
    }

    let grad_mag = sobel_3x3_magnitude(&gray, sw, sh);
    let mut sal = vec![0.0f32; sw * sh];
    for r in 0..sh {
        let row = small_bgra.row(r as u32);
        for c in 0..sw {
            let o = c * 4;
            let alpha = row[o + 3];
            if alpha < 16 {
                continue;
            }
            let b = row[o] as i32;
            let g = row[o + 1] as i32;
            let r_ch = row[o + 2] as i32;
            let mut color_dist = ((b - bg.b as i32).abs()
                + (g - bg.g as i32).abs()
                + (r_ch - bg.r as i32).abs()) as f32
                / (3.0 * 255.0);
            if bg.mostly_transparent {
                color_dist = color_dist.max(alpha as f32 / 255.0);
            }
            let grad_energy = (grad_mag[r * sw + c] / 180.0).min(1.0);
            let c_max = r_ch.max(g).max(b);
            let c_min = r_ch.min(g).min(b);
            let sat = if c_max > 0 {
                (c_max - c_min) as f32 / c_max as f32
            } else {
                0.0
            };
            let warm_skin = r_ch > 95
                && g > 40
                && b > 20
                && (c_max - c_min) > 15
                && (r_ch - g).abs() > 15
                && r_ch > g
                && r_ch > b;
            let sat_skin = (sat * 0.65 + if warm_skin { 0.35 } else { 0.0 }).min(1.0);
            sal[r * sw + c] = 0.45 * color_dist + 0.40 * grad_energy + 0.15 * sat_skin;
        }
    }

    // 3b. 极端纵长图：锁全宽，温和上三分线肖像先验 + O(1) 积分图找最优水平内容带
    if inv_aspect > FOLD_EXTREME_ASPECT_THRESHOLD {
        let crop_w = img_w;
        let crop_h = ((img_w as f64) * FOLD_EXTREME_BAND_ASPECT_FACTOR as f64)
            .round()
            .clamp(1.0, img_h as f64) as i32;

        let mut weighted = vec![0.0f32; sw * sh];
        for r in 0..sh {
            let y_norm = (r as f32 + 0.5) / sh as f32;
            let dy = (y_norm - 0.30) / 0.25;
            let prior = 1.0 + 0.14 * (-dy * dy).exp();
            for c in 0..sw {
                weighted[r * sw + c] = sal[r * sw + c] * prior;
            }
        }
        let integral = IntegralImage::from_f32_grid(&weighted, sw, sh);
        let win_h = ((crop_h as f64 * sh as f64 / img_h as f64).round() as usize).clamp(1, sh);
        let mut best_r0 = 0usize;
        let mut best_score = -1.0f64;
        for r0 in 0..=(sh - win_h) {
            let score = integral.rect_sum(0, r0, sw, r0 + win_h);
            if score > best_score {
                best_score = score;
                best_r0 = r0;
            }
        }
        if best_score <= 1e-6 {
            best_r0 = 0;
        }
        let src_y = ((best_r0 as f64 * img_h as f64 / sh as f64).round() as i32)
            .clamp(0, (img_h - crop_h).max(0));
        return PinFoldSaliencyResult {
            plan: PinFoldCropPlan {
                src_rect: RectI::from_xywh(0, src_y, crop_w, crop_h),
                centered_fit: false,
                contain_fit: true,
            },
            used_saliency_band: true,
            tightened_uniform_margins: false,
        };
    }

    // 3c. 极端宽条图：锁全高 + O(1) 积分图找最优垂直内容带
    if aspect > FOLD_EXTREME_ASPECT_THRESHOLD {
        let crop_h = img_h;
        let crop_w = ((img_h as f64) * FOLD_EXTREME_BAND_ASPECT_FACTOR as f64)
            .round()
            .clamp(1.0, img_w as f64) as i32;
        let integral = IntegralImage::from_f32_grid(&sal, sw, sh);
        let win_w = ((crop_w as f64 * sw as f64 / img_w as f64).round() as usize).clamp(1, sw);
        let mut best_c0 = 0usize;
        let mut best_score = -1.0f64;
        for c0 in 0..=(sw - win_w) {
            let score = integral.rect_sum(c0, 0, c0 + win_w, sh);
            if score > best_score {
                best_score = score;
                best_c0 = c0;
            }
        }
        if best_score <= 1e-6 {
            best_c0 = 0;
        }
        let src_x = ((best_c0 as f64 * img_w as f64 / sw as f64).round() as i32)
            .clamp(0, (img_w - crop_w).max(0));
        return PinFoldSaliencyResult {
            plan: PinFoldCropPlan {
                src_rect: RectI::from_xywh(src_x, 0, crop_w, crop_h),
                centered_fit: false,
                contain_fit: true,
            },
            used_saliency_band: true,
            tightened_uniform_margins: false,
        };
    }

    // 3d. 常规纵横比（反过度裁切护栏）：仅大片均匀纯色/透明留白且前景面积 < 52% 时才柔和收紧
    if bg.mostly_transparent || bg.uniform_border_ratio >= 0.80 {
        let mut fg = vec![0u8; sw * sh];
        for r in 0..sh {
            let row = small_bgra.row(r as u32);
            for c in 0..sw {
                let o = c * 4;
                if bg.mostly_transparent {
                    if row[o + 3] >= 16 {
                        fg[r * sw + c] = 1;
                    }
                } else {
                    if row[o + 3] < 16 {
                        continue;
                    }
                    let l1 = (row[o] as i32 - bg.b as i32).abs()
                        + (row[o + 1] as i32 - bg.g as i32).abs()
                        + (row[o + 2] as i32 - bg.r as i32).abs();
                    if l1 > 42 || grad_mag[r * sw + c] > 36.0 {
                        fg[r * sw + c] = 1;
                    }
                }
            }
        }

        // 过滤孤立 1px 噪点（至少有 1 个 8-邻域前景邻居）
        let mut min_c = sw;
        let mut min_r = sh;
        let mut max_c: isize = -1;
        let mut max_r: isize = -1;
        for r in 0..sh {
            for c in 0..sw {
                if fg[r * sw + c] == 0 {
                    continue;
                }
                let mut has_neighbor = false;
                for dr in -1isize..=1 {
                    let nr = r as isize + dr;
                    if nr < 0 || nr >= sh as isize {
                        continue;
                    }
                    for dc in -1isize..=1 {
                        if dr == 0 && dc == 0 {
                            continue;
                        }
                        let nc = c as isize + dc;
                        if nc >= 0 && nc < sw as isize && fg[nr as usize * sw + nc as usize] != 0 {
                            has_neighbor = true;
                            break;
                        }
                    }
                    if has_neighbor {
                        break;
                    }
                }
                if has_neighbor {
                    min_c = min_c.min(c);
                    max_c = max_c.max(c as isize);
                    min_r = min_r.min(r);
                    max_r = max_r.max(r as isize);
                }
            }
        }

        if max_c >= min_c as isize && max_r >= min_r as isize {
            let fg_area = ((max_c - min_c as isize + 1) * (max_r - min_r as isize + 1)) as f64
                / (sw * sh) as f64;
            if (FOLD_UNIFORM_MARGIN_FG_AREA_MIN..FOLD_UNIFORM_MARGIN_FG_AREA_MAX).contains(&fg_area)
            {
                let mut fx0 = ((min_c as f64 * img_w as f64) / sw as f64).floor() as i32;
                let mut fy0 = ((min_r as f64 * img_h as f64) / sh as f64).floor() as i32;
                let mut fx1 = (((max_c + 1) as f64 * img_w as f64) / sw as f64).ceil() as i32;
                let mut fy1 = (((max_r + 1) as f64 * img_h as f64) / sh as f64).ceil() as i32;

                if bg.mostly_transparent
                    && let Some(bb) = opts.non_transparent_bounds
                    && bb.is_valid()
                {
                    fx0 = fx0.min(bb.left);
                    fy0 = fy0.min(bb.top);
                    fx1 = fx1.max(bb.right);
                    fy1 = fy1.max(bb.bottom);
                }

                fx0 = fx0.clamp(0, img_w - 1);
                fy0 = fy0.clamp(0, img_h - 1);
                fx1 = fx1.clamp(fx0 + 1, img_w);
                fy1 = fy1.clamp(fy0 + 1, img_h);

                let fw = fx1 - fx0;
                let fh = fy1 - fy0;
                let pad_x = ((fw as f64 * FOLD_TIGHTEN_BREATHING_MARGIN_RATIO).round() as i32).max(4);
                let pad_y = ((fh as f64 * FOLD_TIGHTEN_BREATHING_MARGIN_RATIO).round() as i32).max(4);
                let cx0 = (fx0 - pad_x).clamp(0, fx0);
                let cy0 = (fy0 - pad_y).clamp(0, fy0);
                let cx1 = (fx1 + pad_x).clamp(fx1, img_w);
                let cy1 = (fy1 + pad_y).clamp(fy1, img_h);
                let cw = cx1 - cx0;
                let ch = cy1 - cy0;
                if cw > 0 && ch > 0 && (cw < img_w || ch < img_h) {
                    return PinFoldSaliencyResult {
                        plan: PinFoldCropPlan {
                            src_rect: RectI::from_xywh(cx0, cy0, cw, ch),
                            centered_fit: false,
                            contain_fit: true,
                        },
                        used_saliency_band: false,
                        tightened_uniform_margins: true,
                    };
                }
            }
        }
    }

    // 反过度裁切护栏默认回落：100% 完整原图零裁切
    PinFoldSaliencyResult {
        plan: PinFoldCropPlan {
            src_rect: RectI::from_xywh(0, 0, img_w, img_h),
            centered_fit: false,
            contain_fit: true,
        },
        used_saliency_band: false,
        tightened_uniform_margins: false,
    }
}

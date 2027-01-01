//! 1D 垂直长截图拼接引擎与计算机视觉守卫加固（纯 Rust 零 OpenCV）。
//!
//! 完整实现：
//! - 静止帧 `absdiff` / `meanStdDev` 检测与低纹理门禁；
//! - 非对称内容水平 ROI（剥离右侧滚动条轨道）、逐行纹理活性与双轨全重叠评估；
//! - 动态光标/局部视频区孤立异常块自动屏蔽；
//! - 顶部固定页眉 / 底部固定页脚自动检测与防重影裁剪（含双帧原地静止实证锁）；
//! - `ManualResyncGuard` 失配恢复门禁与 `AutoScrollStallGuard` 触底/超调双轨状态机；
//! - 多频带 ZNCC 共识位移估计 + 增量拼接器 `VerticalScrollStitcher`（支持撤回最后一段）。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

#[cfg(feature = "full")]
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
#[cfg(feature = "full")]
use t3k_graphics::{ImageBuf, PixelFormat, RectI, rgb_to_luma_u8};

#[cfg(feature = "full")]
use crate::sidebar::{
    STATIC_LEFT_MIN_COLS, STATIC_RIGHT_MIN_COLS, SidebarSuppressionConfig,
    detect_static_horizontal_margins, sample_dominant_region_color, suppress_sidebars_in_patch,
};
#[cfg(feature = "full")]
use crate::spill_store::{ScrollDiskSpillStore, ScrollSpillImageHandle};
#[cfg(feature = "full")]
pub use crate::stitch_guards::{
    StickyBottomVerifyResult, is_duplicate_segment_in_tail, is_short_duplicate_segment_in_tail,
    verify_and_clamp_sticky_bottom_trim,
};
#[cfg(feature = "full")]
use crate::zncc_match::zncc_match_gray_u8;

pub const MIN_SHORT_DUP_SEGMENT_ROWS: i32 = 24;
pub const LONG_DUP_SEGMENT_ROWS: i32 = 56;
pub const MIN_TEXTURE_STD_SUM: f64 = 6.0;
pub const STATIC_FRAME_MEAN_DIFF_MAX: f64 = 0.85;
pub const STATIC_FRAME_CHANGED_RATIO_MAX: f64 = 0.0025;
pub const SEAM_FEATHER_ROWS: usize = 3;

/// 两帧绝对差分与均值/标准差统计（替代 `cv::absdiff` + `cv::meanStdDev`）。
#[cfg(feature = "full")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameAbsDiffStats {
    pub mean_abs_diff: f64,
    pub std_abs_diff: f64,
    pub changed_pixel_ratio: f64,
    pub is_static: bool,
}

/// 全重叠区双轨一致性评估结果。
#[cfg(feature = "full")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct OverlapVerification {
    pub refined_delta: i32,
    pub overlap_rows: i32,
    pub active_rows: i32,
    pub inlier_ratio: f64,
    pub trimmed_mad: f64,
    pub mean_mad: f64,
    pub active_inlier_ratio: f64,
    pub active_trimmed_mad: f64,
    pub active_ncc: f64,
    pub valid: bool,
}

/// 纵向相邻两帧过渡分析结果。
#[cfg(feature = "full")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScrollFrameTransition {
    pub is_unchanged: bool,
    pub is_low_texture: bool,
    pub is_backward_scroll: bool,
    pub matched: bool,
    pub scroll_delta: i32,
    pub signed_scroll_delta: i32,
    pub sticky_top_rows: i32,
    pub sticky_bottom_rows: i32,
    pub trim_prev_bottom_rows: i32,
    pub lower_start_row: i32,
    pub confidence: f64,
}

/// 手动模式失配恢复门禁策略（永久禁止仅凭静止样本数触发无条件断档重锚）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ManualResyncPolicy {
    pub required_forward_hits: i32,
    pub min_forward_distance_floor_px: i32,
    pub min_forward_distance_dyn_frac: f64,
    pub min_backtrack_grace_ms: u64,
    pub allow_settle_only_resync: bool,
    pub max_chain_frames: i32,
}

impl ManualResyncPolicy {
    pub const fn production() -> Self {
        Self {
            required_forward_hits: 3,
            min_forward_distance_floor_px: 80,
            min_forward_distance_dyn_frac: 1.0 / 3.0,
            min_backtrack_grace_ms: 1200,
            allow_settle_only_resync: false,
            max_chain_frames: 8,
        }
    }

    pub fn required_distance_px(&self, dyn_height: i32) -> i32 {
        let scaled = ((dyn_height.max(0) as f64) * self.min_forward_distance_dyn_frac).round() as i32;
        self.min_forward_distance_floor_px.max(scaled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManualResyncDecision {
    TrackContinue,
    ResetChainToCurrent,
    ReadyToResync,
}

/// 手动滚动失配恢复门禁状态机。
#[derive(Debug, Clone)]
pub struct ManualResyncGuard {
    policy: ManualResyncPolicy,
    active: bool,
    loss_start_tick_ms: u64,
    forward_hits: i32,
    accumulated_forward_px: i32,
    stable_samples: i32,
}

impl ManualResyncGuard {
    pub const fn new(policy: ManualResyncPolicy) -> Self {
        Self {
            policy,
            active: false,
            loss_start_tick_ms: 0,
            forward_hits: 0,
            accumulated_forward_px: 0,
            stable_samples: 0,
        }
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.loss_start_tick_ms = 0;
        self.forward_hits = 0;
        self.accumulated_forward_px = 0;
        self.stable_samples = 0;
    }

    pub fn begin_tracking(&mut self, now_ms: u64) {
        self.active = true;
        self.loss_start_tick_ms = now_ms;
        self.forward_hits = 0;
        self.accumulated_forward_px = 0;
        self.stable_samples = 0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_step(
        &mut self,
        is_unchanged: bool,
        is_backward_scroll: bool,
        forward_matched: bool,
        forward_delta_px: i32,
        dyn_height_px: i32,
        min_delta_px: i32,
        now_ms: u64,
    ) -> ManualResyncDecision {
        if !self.active {
            self.begin_tracking(now_ms);
            return ManualResyncDecision::ResetChainToCurrent;
        }
        if is_unchanged {
            // 永久禁止仅靠静止样本触发无条件断档重锚
            self.stable_samples += 1;
            return ManualResyncDecision::TrackContinue;
        }
        if is_backward_scroll {
            self.loss_start_tick_ms = now_ms;
            self.forward_hits = 0;
            self.accumulated_forward_px = 0;
            self.stable_samples = 0;
            return ManualResyncDecision::ResetChainToCurrent;
        }
        if forward_matched && forward_delta_px >= min_delta_px {
            self.forward_hits += 1;
            self.accumulated_forward_px += forward_delta_px;
            self.stable_samples = 0;
            let need_dist = self.policy.required_distance_px(dyn_height_px);
            let elapsed = now_ms.saturating_sub(self.loss_start_tick_ms);
            if self.forward_hits >= self.policy.required_forward_hits
                && self.accumulated_forward_px >= need_dist
                && elapsed >= self.policy.min_backtrack_grace_ms
            {
                return ManualResyncDecision::ReadyToResync;
            }
            return ManualResyncDecision::TrackContinue;
        }
        self.forward_hits = 0;
        self.accumulated_forward_px = 0;
        self.stable_samples = 0;
        ManualResyncDecision::ResetChainToCurrent
    }

    pub const fn forward_hits(&self) -> i32 {
        self.forward_hits
    }

    pub const fn stable_samples(&self) -> i32 {
        self.stable_samples
    }
}

#[cfg(feature = "full")]
mod full_impl {
    use super::*;

/// 计算非对称水平内容 ROI（右侧额外剥离滚动条轨道）。
pub fn compute_content_horiz_roi(total_cols: u32) -> (u32, u32) {
    if total_cols <= 80 {
        return (0, total_cols.max(1));
    }
    let left_margin = (total_cols / 14).min(20);
    let right_margin = (total_cols / 6).min(32);
    let width = total_cols.saturating_sub(left_margin + right_margin).max(8);
    (left_margin, width)
}

/// 计算整帧三通道纹理标准差之和（低纹理门禁基准）。
pub fn compute_frame_texture_std(img: &ImageBuf) -> f64 {
    let bgr = to_tight_bgr8(img);
    let w = bgr.width() as usize;
    let h = bgr.height() as usize;
    if w == 0 || h == 0 {
        return 0.0;
    }
    let step_x = (w / 160).max(1);
    let step_y = (h / 160).max(1);
    let mut sum = [0.0_f64; 3];
    let mut sq = [0.0_f64; 3];
    let mut n = 0.0_f64;

    let mut y = 0usize;
    while y < h {
        let row = bgr.row(y as u32);
        let mut x = 0usize;
        while x < w {
            let off = x * 3;
            for c in 0..3 {
                let v = f64::from(row[off + c]);
                sum[c] += v;
                sq[c] += v * v;
            }
            n += 1.0;
            x += step_x;
        }
        y += step_y;
    }
    if n <= 1.0 {
        return 0.0;
    }
    let mut std_sum = 0.0_f64;
    for c in 0..3 {
        let mean = sum[c] / n;
        let var = (sq[c] / n - mean * mean).max(0.0);
        std_sum += var.sqrt();
    }
    std_sum
}

/// 纯 Rust `absdiff` + `meanStdDev` 静止帧检测。
pub fn compute_absdiff_stats(a: &ImageBuf, b: &ImageBuf) -> FrameAbsDiffStats {
    if a.width() != b.width() || a.height() != b.height() || a.width() == 0 || a.height() == 0 {
        return FrameAbsDiffStats::default();
    }
    let ga = a.convert_to(PixelFormat::Gray8).to_tight();
    let gb = b.convert_to(PixelFormat::Gray8).to_tight();
    let (roi_x, roi_w) = compute_content_horiz_roi(ga.width());
    let h = ga.height();
    let step_x = (roi_w / 240).max(1) as usize;
    let step_y = (h / 240).max(1) as usize;

    let mut sum = 0.0_f64;
    let mut sq = 0.0_f64;
    let mut changed = 0u64;
    let mut count = 0u64;

    let mut y = 0usize;
    let x_begin = roi_x as usize;
    let x_end = (roi_x + roi_w) as usize;
    while y < h as usize {
        let ra = ga.row(y as u32);
        let rb = gb.row(y as u32);
        if step_x == 1 {
            let (r_sum, r_sq, r_changed) = t3k_graphics::ops::absdiff_gray_row_stats_simd(
                &ra[x_begin..x_end],
                &rb[x_begin..x_end],
                10,
            );
            sum += r_sum as f64;
            sq += r_sq as f64;
            changed += r_changed;
            count += (x_end - x_begin) as u64;
        } else {
            let mut x = x_begin;
            while x < x_end {
                let d = (i32::from(ra[x]) - i32::from(rb[x])).abs();
                let df = f64::from(d);
                sum += df;
                sq += df * df;
                if d >= 10 {
                    changed += 1;
                }
                count += 1;
                x += step_x;
            }
        }
        y += step_y;
    }
    if count == 0 {
        return FrameAbsDiffStats::default();
    }
    let n = count as f64;
    let mean = sum / n;
    let std = (sq / n - mean * mean).max(0.0).sqrt();
    let changed_ratio = (changed as f64) / n;
    let is_static =
        mean <= STATIC_FRAME_MEAN_DIFF_MAX && changed_ratio <= STATIC_FRAME_CHANGED_RATIO_MAX;
    FrameAbsDiffStats {
        mean_abs_diff: mean,
        std_abs_diff: std,
        changed_pixel_ratio: changed_ratio,
        is_static,
    }
}

/// 逐行计算有效纹理活性标记（区分含文字/边框/图形的有效行与大面积纯色空行）。
pub fn compute_row_activity(img: &ImageBuf) -> Vec<u8> {
    let bgr = to_tight_bgr8(img);
    let rows = bgr.height() as usize;
    let cols = bgr.width() as usize;
    let mut active = vec![0u8; rows];
    if rows == 0 || cols <= 2 {
        return active;
    }
    let step_x = (cols / 360).max(1);
    for (y, active_slot) in active.iter_mut().enumerate().take(rows) {
        let cur = bgr.row(y as u32);
        let prev = bgr.row(y.saturating_sub(1) as u32);
        let mut sum_gx = 0.0_f64;
        let mut sum_gy = 0.0_f64;
        let mut sum_luma = 0.0_f64;
        let mut samples = 0usize;

        let mut x = step_x;
        while x < cols {
            let co = x * 3;
            let lo = (x - step_x) * 3;
            sum_gx += ((i32::from(cur[co]) - i32::from(cur[lo])).abs()
                + (i32::from(cur[co + 1]) - i32::from(cur[lo + 1])).abs()
                + (i32::from(cur[co + 2]) - i32::from(cur[lo + 2])).abs()) as f64
                / 3.0;
            sum_gy += ((i32::from(cur[co]) - i32::from(prev[co])).abs()
                + (i32::from(cur[co + 1]) - i32::from(prev[co + 1])).abs()
                + (i32::from(cur[co + 2]) - i32::from(prev[co + 2])).abs()) as f64
                / 3.0;
            sum_luma += f64::from(rgb_to_luma_u8(cur[co + 2], cur[co + 1], cur[co]));
            samples += 1;
            x += step_x;
        }
        if samples == 0 {
            continue;
        }
        if sum_gx / (samples as f64) >= 1.35 || sum_gy / (samples as f64) >= 2.2 {
            *active_slot = 1;
            continue;
        }
        let mean_luma = sum_luma / (samples as f64);
        let mut mad = 0.0_f64;
        let mut x2 = step_x;
        while x2 < cols {
            let co = x2 * 3;
            let lum = f64::from(rgb_to_luma_u8(cur[co + 2], cur[co + 1], cur[co]));
            mad += (lum - mean_luma).abs();
            x2 += step_x;
        }
        if mad / (samples as f64) >= 4.8 {
            *active_slot = 1;
        }
    }
    active
}

/// 动态光标/局部视频区屏蔽检测：识别相邻两帧配准后仅存在于极少数局部小块的孤立异动矩形，
/// 供后续重叠评估屏蔽防误杀。
pub fn detect_dynamic_anomaly_regions(
    upper: &ImageBuf,
    lower: &ImageBuf,
    delta_y: i32,
    dyn_top: usize,
    dyn_bottom: usize,
) -> Vec<RectI> {
    if delta_y < 0 || dyn_bottom <= dyn_top || upper.width() != lower.width() {
        return Vec::new();
    }
    let overlap_h = (dyn_bottom - dyn_top).saturating_sub(delta_y as usize);
    let w = upper.width() as usize;
    if overlap_h < 24 || w < 32 {
        return Vec::new();
    }
    let ub = to_tight_bgr8(upper);
    let lb = to_tight_bgr8(lower);

    let cell = 16usize;
    let gx = w.div_ceil(cell);
    let gy = overlap_h.div_ceil(cell);
    let mut hot_cells = Vec::new();
    let mut total_cells = 0usize;

    for cy in 0..gy {
        let y0 = cy * cell;
        let y1 = (y0 + cell).min(overlap_h);
        for cx in 0..gx {
            let x0 = cx * cell;
            let x1 = (x0 + cell).min(w);
            total_cells += 1;
            let mut diff_sum = 0u64;
            let mut px_cnt = 0u64;
            let mut r = y0;
            while r < y1 {
                let ra = ub.row((dyn_top + delta_y as usize + r) as u32);
                let rb = lb.row((dyn_top + r) as u32);
                let mut x = x0;
                while x < x1 {
                    let off = x * 3;
                    let la = i32::from(rgb_to_luma_u8(ra[off + 2], ra[off + 1], ra[off]));
                    let lb_v = i32::from(rgb_to_luma_u8(rb[off + 2], rb[off + 1], rb[off]));
                    diff_sum += (la - lb_v).unsigned_abs() as u64;
                    px_cnt += 1;
                    x += 2;
                }
                r += 2;
            }
            if px_cnt > 0 && (diff_sum as f64) / (px_cnt as f64) >= 18.0 {
                hot_cells.push(RectI::new(
                    x0 as i32,
                    (dyn_top + y0) as i32,
                    x1 as i32,
                    (dyn_top + y1) as i32,
                ));
            }
        }
    }

    // 仅当异常块高度局部化（<= 12% 网格）时视为光标/局部视频区并屏蔽；否则说明全局未对齐
    if !hot_cells.is_empty() && (hot_cells.len() as f64) <= (total_cells as f64) * 0.12 {
        hot_cells
    } else {
        Vec::new()
    }
}

/// 在指定垂直位移 `delta >= 0` 下执行全重叠区双轨一致性评估（自动屏蔽孤立动态光标/视频块）。
pub fn evaluate_overlap_at_delta(
    upper: &ImageBuf,
    lower: &ImageBuf,
    u_act: &[u8],
    l_act: &[u8],
    dyn_top: usize,
    dyn_bottom: usize,
    delta: i32,
) -> OverlapVerification {
    let (roi_x, roi_w) = compute_content_horiz_roi(upper.width());
    evaluate_overlap_on_x_range(
        upper,
        lower,
        u_act,
        l_act,
        dyn_top,
        dyn_bottom,
        delta,
        roi_x as usize,
        (roi_x + roi_w) as usize,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_overlap_on_x_range(
    upper: &ImageBuf,
    lower: &ImageBuf,
    u_act: &[u8],
    l_act: &[u8],
    dyn_top: usize,
    dyn_bottom: usize,
    delta: i32,
    x_start: usize,
    x_end: usize,
) -> OverlapVerification {
    let mut out = OverlapVerification {
        trimmed_mad: 999.0,
        mean_mad: 999.0,
        active_trimmed_mad: 999.0,
        active_ncc: -1.0,
        ..Default::default()
    };
    if delta < 0 || dyn_bottom <= dyn_top || upper.width() != lower.width() {
        return out;
    }
    let dyn_h = dyn_bottom - dyn_top;
    let d_u = delta as usize;
    if d_u >= dyn_h {
        return out;
    }
    let overlap_rows = dyn_h - d_u;
    if dyn_top + d_u + overlap_rows > upper.height() as usize
        || dyn_top + overlap_rows > lower.height() as usize
    {
        return out;
    }

    let ub = to_tight_bgr8(upper);
    let lb = to_tight_bgr8(lower);
    let w_usize = ub.width() as usize;
    let x_start = x_start.min(w_usize);
    let x_end = x_end.clamp(x_start, w_usize);
    let roi_w = x_end.saturating_sub(x_start);
    if roi_w == 0 {
        return out;
    }
    let step_x = (roi_w / 240).max(1);

    let anomaly_rects = detect_dynamic_anomaly_regions(&ub, &lb, delta, dyn_top, dyn_bottom);

    let mut row_errs = Vec::with_capacity(overlap_rows);
    let mut active_row_errs = Vec::with_capacity(overlap_rows);
    let mut inlier_rows = 0usize;
    let mut active_rows = 0usize;
    let mut active_inlier_rows = 0usize;
    let mut total_mean = 0.0_f64;

    let mut g_su = 0.0_f64;
    let mut g_sl = 0.0_f64;
    let mut g_suu = 0.0_f64;
    let mut g_sll = 0.0_f64;
    let mut g_sul = 0.0_f64;
    let mut g_n = 0usize;

    for r in 0..overlap_rows {
        let uy = dyn_top + d_u + r;
        let ly = dyn_top + r;
        let urow = ub.row(uy as u32);
        let lrow = lb.row(ly as u32);
        let is_active = u_act.get(uy).copied().unwrap_or(0) != 0
            || l_act.get(ly).copied().unwrap_or(0) != 0;

        let mut r_sum = 0.0_f64;
        let mut samples = 0usize;
        let mut r_su = 0.0_f64;
        let mut r_sl = 0.0_f64;
        let mut r_suu = 0.0_f64;
        let mut r_sll = 0.0_f64;
        let mut r_sul = 0.0_f64;

        let mut x = x_start;
        while x < x_end {
            let masked = anomaly_rects.iter().any(|rc| {
                (x as i32) >= rc.left
                    && (x as i32) < rc.right
                    && (ly as i32) >= rc.top
                    && (ly as i32) < rc.bottom
            });
            if masked {
                x += step_x;
                continue;
            }
            let off = x * 3;
            let p_err = ((i32::from(urow[off]) - i32::from(lrow[off])).abs()
                + (i32::from(urow[off + 1]) - i32::from(lrow[off + 1])).abs()
                + (i32::from(urow[off + 2]) - i32::from(lrow[off + 2])).abs()) as f64
                / 3.0;
            r_sum += p_err;
            if is_active {
                let ul = f64::from(rgb_to_luma_u8(urow[off + 2], urow[off + 1], urow[off]));
                let ll = f64::from(rgb_to_luma_u8(lrow[off + 2], lrow[off + 1], lrow[off]));
                r_su += ul;
                r_sl += ll;
                r_suu += ul * ul;
                r_sll += ll * ll;
                r_sul += ul * ll;
            }
            samples += 1;
            x += step_x;
        }
        if samples == 0 {
            continue;
        }
        let r_err = r_sum / (samples as f64);
        row_errs.push(r_err);
        total_mean += r_err;
        if r_err < 6.2 {
            inlier_rows += 1;
        }

        if is_active {
            active_rows += 1;
            active_row_errs.push(r_err);
            g_su += r_su;
            g_sl += r_sl;
            g_suu += r_suu;
            g_sll += r_sll;
            g_sul += r_sul;
            g_n += samples;

            let n_f = samples as f64;
            let mu = r_su / n_f;
            let ml = r_sl / n_f;
            let vu = (r_suu - n_f * mu * mu).max(0.0);
            let vl = (r_sll - n_f * ml * ml).max(0.0);
            let cov = r_sul - n_f * mu * ml;
            let row_ncc = if vu > 25.0 && vl > 25.0 {
                cov / (vu * vl).sqrt()
            } else if r_err < 3.5 {
                1.0
            } else {
                0.0
            };
            if (r_err < 12.0 && row_ncc >= 0.65) || (r_err < 3.5 && row_ncc >= 0.78) {
                active_inlier_rows += 1;
            }
        }
    }

    out.refined_delta = delta;
    out.overlap_rows = overlap_rows as i32;
    out.active_rows = active_rows as i32;
    out.inlier_ratio = (inlier_rows as f64) / (overlap_rows.max(1) as f64);
    out.mean_mad = total_mean / (overlap_rows.max(1) as f64);

    if !row_errs.is_empty() {
        row_errs.sort_by(|a, b| a.total_cmp(b));
        let keep = ((row_errs.len() * 85) / 100).max(1);
        out.trimmed_mad = row_errs[..keep].iter().sum::<f64>() / (keep as f64);
    }

    if active_rows > 0 && g_n > 0 {
        out.active_inlier_ratio = (active_inlier_rows as f64) / (active_rows as f64);
        active_row_errs.sort_by(|a, b| a.total_cmp(b));
        let keep_act = ((active_row_errs.len() * 85) / 100).max(1);
        out.active_trimmed_mad = active_row_errs[..keep_act].iter().sum::<f64>() / (keep_act as f64);

        let n_f = g_n as f64;
        let gmu = g_su / n_f;
        let gml = g_sl / n_f;
        let gvu = (g_suu - n_f * gmu * gmu).max(0.0);
        let gvl = (g_sll - n_f * gml * gml).max(0.0);
        let gcov = g_sul - n_f * gmu * gml;
        out.active_ncc = if gvu > 100.0 && gvl > 100.0 {
            gcov / (gvu * gvl).sqrt()
        } else if out.active_trimmed_mad < 4.5 {
            0.95
        } else {
            0.0
        };
    }

    out.valid = overlap_rows >= 8
        && out.inlier_ratio >= 0.72
        && out.trimmed_mad <= 8.5
        && (active_rows == 0 || (out.active_ncc >= 0.75 && out.active_inlier_ratio >= 0.65));
    out
}

/// 自动检测顶部固定页眉与底部固定页脚像素高度（双帧同位置连续静止 + 防超过 40% 安全上限）。
pub fn detect_sticky_vertical_margins(upper: &ImageBuf, lower: &ImageBuf) -> (usize, usize) {
    if upper.width() != lower.width() || upper.height() != lower.height() || upper.height() < 32 {
        return (0, 0);
    }
    let ub = to_tight_bgr8(upper);
    let lb = to_tight_bgr8(lower);
    let h = ub.height() as usize;
    let (roi_x, roi_w) = compute_content_horiz_roi(ub.width());
    let x_start = roi_x as usize;
    let x_end = (roi_x + roi_w) as usize;
    let step_x = (roi_w as usize / 200).max(1);

    let row_is_identical = |y: usize| -> bool {
        let ur = ub.row(y as u32);
        let lr = lb.row(y as u32);
        let mut diff_sum = 0.0_f64;
        let mut samples = 0usize;
        let mut x = x_start;
        while x < x_end {
            let off = x * 3;
            diff_sum += ((i32::from(ur[off]) - i32::from(lr[off])).abs()
                + (i32::from(ur[off + 1]) - i32::from(lr[off + 1])).abs()
                + (i32::from(ur[off + 2]) - i32::from(lr[off + 2])).abs()) as f64
                / 3.0;
            samples += 1;
            x += step_x;
        }
        samples > 0 && (diff_sum / (samples as f64)) <= 1.8
    };

    let row_act = compute_row_activity(&ub);
    let max_sticky_each = (h * 40) / 100;

    // 1. 顶部连续静止行（必须包含至少 2 行有效纹理，防止纯白页边距误判为固定页眉）
    let mut top = 0usize;
    let mut top_active = 0usize;
    while top < max_sticky_each && row_is_identical(top) {
        if row_act[top] != 0 {
            top_active += 1;
        }
        top += 1;
    }
    if top < 4 || top_active < 2 {
        top = 0;
    }

    // 2. 底部连续静止行（同样要求具备真实 UI 结构纹理，绝不误裁纯白空白页尾）
    let mut bottom = 0usize;
    let mut bot_active = 0usize;
    while bottom < max_sticky_each && (top + bottom + 24) < h && row_is_identical(h - 1 - bottom) {
        if row_act[h - 1 - bottom] != 0 {
            bot_active += 1;
        }
        bottom += 1;
    }
    if bottom < 4 || bot_active < 2 {
        bottom = 0;
    }

    // 若整帧全部静止（非滚动），不要误判为页眉/页脚
    if top + bottom >= (h * 75) / 100 {
        return (0, 0);
    }

    (top, bottom)
}

/// 将灰度图水平 ROI `[rx..rx+rw]` 按盒滤均值下采样到 `dst_w <= 160`（1:1 保留垂直逐行精度，消除宽屏计算开销）。
fn downsample_gray_roi_horiz(
    gray: &ImageBuf,
    rx: usize,
    rw: usize,
    y_start: usize,
    y_end: usize,
    max_w: usize,
) -> (Vec<u8>, usize) {
    let rows = y_end.saturating_sub(y_start);
    let dst_w = rw.min(max_w).max(1);
    let mut out = vec![0u8; dst_w * rows];
    if dst_w == rw {
        for r in 0..rows {
            let src = &gray.row((y_start + r) as u32)[rx..rx + rw];
            out[r * dst_w..(r + 1) * dst_w].copy_from_slice(src);
        }
        return (out, dst_w);
    }
    for r in 0..rows {
        let src = &gray.row((y_start + r) as u32)[rx..rx + rw];
        let dst = &mut out[r * dst_w..(r + 1) * dst_w];
        for (x, slot) in dst.iter_mut().enumerate() {
            let x0 = (x * rw) / dst_w;
            let x1 = (((x + 1) * rw) / dst_w).max(x0 + 1).min(rw);
            let mut sum = 0u32;
            for &v in &src[x0..x1] {
                sum += u32::from(v);
            }
            *slot = (sum / ((x1 - x0) as u32)) as u8;
        }
    }
    (out, dst_w)
}

/// 在 1D 垂直相关响应曲线中提取 Top-K 非极大值抑制峰值（避免周期表格/代码相邻行次峰遮蔽真实滚动位移）。
fn extract_top_k_vertical_peaks(
    scores: &[f32],
    max_peaks: usize,
    suppress_ry: usize,
    min_score: f32,
) -> Vec<(usize, f32)> {
    let mut used = vec![false; scores.len()];
    let mut out = Vec::with_capacity(max_peaks);
    for _ in 0..max_peaks {
        let mut best_val = min_score;
        let mut best_idx = None;
        for (i, &v) in scores.iter().enumerate() {
            if !used[i] && v.is_finite() && v > best_val {
                best_val = v;
                best_idx = Some(i);
            }
        }
        let Some(idx) = best_idx else {
            break;
        };
        out.push((idx, best_val));
        let lo = idx.saturating_sub(suppress_ry);
        let hi = (idx + suppress_ry + 1).min(scores.len());
        used[lo..hi].fill(true);
    }
    out
}

/// 1D 行边缘梯度能量剖面全局位移估计（1:1 对齐 v1.7.25 `estimateRowProfileDelta`：大留白/大幅滚动全局兜底）。
fn estimate_row_profile_delta(u_small: &[u8], l_small: &[u8], w: usize, dyn_h: usize) -> Option<i32> {
    if dyn_h < 32 || w < 4 {
        return None;
    }
    let build_prof = |buf: &[u8]| -> Vec<f64> {
        let mut prof = vec![0.0_f64; dyn_h];
        for y in 0..dyn_h {
            let row = &buf[y * w..(y + 1) * w];
            let prev = &buf[y.saturating_sub(1) * w..(y.saturating_sub(1) + 1) * w];
            let mut acc = 0.0_f64;
            for x in 1..w {
                let gx = (i32::from(row[x]) - i32::from(row[x - 1])).abs();
                let gy = (i32::from(row[x]) - i32::from(prev[x])).abs();
                acc += f64::from(gx + gy);
            }
            prof[y] = acc / ((w - 1) as f64);
        }
        prof
    };
    let up = build_prof(u_small);
    let lp = build_prof(l_small);
    let min_overlap = (dyn_h / 6).max(16);
    if dyn_h <= min_overlap + 4 {
        return None;
    }
    let max_delta = dyn_h - min_overlap;
    let mut best_delta = None;
    let mut best_corr = 0.62_f64;
    for d in 3..=max_delta {
        let ov = dyn_h - d;
        let mut su = 0.0_f64;
        let mut sl = 0.0_f64;
        let mut suu = 0.0_f64;
        let mut sll = 0.0_f64;
        let mut sul = 0.0_f64;
        for i in 0..ov {
            let a = up[d + i];
            let b = lp[i];
            su += a;
            sl += b;
            suu += a * a;
            sll += b * b;
            sul += a * b;
        }
        let n = ov as f64;
        let vu = (suu - (su * su) / n).max(0.0);
        let vl = (sll - (sl * sl) / n).max(0.0);
        if vu < 1e-4 || vl < 1e-4 {
            continue;
        }
        let corr = (sul - (su * sl) / n) / (vu * vl).sqrt();
        if corr > best_corr {
            best_corr = corr;
            best_delta = Some(d as i32);
        }
    }
    best_delta
}

/// 分析相邻两帧的垂直滚动位移与上下固定栏高度（水平降维 8 频带多峰共识 + 1D 行梯度兜底 + 全分辨率双轨校验）。
pub fn analyze_frame_transition(upper: &ImageBuf, lower: &ImageBuf) -> ScrollFrameTransition {
    let mut tr = ScrollFrameTransition::default();
    if upper.width() != lower.width() || upper.height() != lower.height() || upper.height() < 32 {
        return tr;
    }

    // 1. 静止帧前置快筛
    let diff_stats = compute_absdiff_stats(upper, lower);
    if diff_stats.is_static {
        tr.is_unchanged = true;
        return tr;
    }

    // 2. 低纹理门禁
    if compute_frame_texture_std(upper) < MIN_TEXTURE_STD_SUM
        || compute_frame_texture_std(lower) < MIN_TEXTURE_STD_SUM
    {
        tr.is_low_texture = true;
        return tr;
    }

    // 3. 检测上下固定页眉 / 页脚
    let (sticky_top, sticky_bottom) = detect_sticky_vertical_margins(upper, lower);
    let h = upper.height() as usize;
    let dyn_top = sticky_top;
    let dyn_bottom = h.saturating_sub(sticky_bottom);
    if dyn_bottom <= dyn_top + 24 {
        tr.is_unchanged = true;
        return tr;
    }
    let dyn_h = dyn_bottom - dyn_top;

    // 4. 水平盒滤降维至 <= 80 列 + 2x 纵向金字塔粗搜：8 频带多峰 ZNCC 共识 + 1D 行梯度兜底（Release < 5ms）
    let ga = upper.convert_to(PixelFormat::Gray8).to_tight();
    let gb = lower.convert_to(PixelFormat::Gray8).to_tight();
    let (roi_x, roi_w) = compute_content_horiz_roi(ga.width());
    let u_act = compute_row_activity(upper);
    let l_act = compute_row_activity(lower);

    let rx = roi_x as usize;
    let rw = roi_w as usize;
    let (u_small, sw) = downsample_gray_roi_horiz(&ga, rx, rw, dyn_top, dyn_bottom, 80);
    let (l_small, _) = downsample_gray_roi_horiz(&gb, rx, rw, dyn_top, dyn_bottom, 80);

    // 高度 >= 240 时走 2x 纵向金字塔粗搜，再在全分辨率做 ±2px 精配（速度飙升 4x 且保持 1px 精度）
    let v_scale = if dyn_h >= 240 { 2usize } else { 1usize };
    let pyr_h = dyn_h / v_scale;
    let (u_pyr, l_pyr) = if v_scale == 2 {
        let mut up = vec![0u8; sw * pyr_h];
        let mut lp = vec![0u8; sw * pyr_h];
        for r in 0..pyr_h {
            let r0 = (r * 2) * sw;
            let r1 = (r * 2 + 1) * sw;
            let dst = r * sw;
            for x in 0..sw {
                up[dst + x] = ((u16::from(u_small[r0 + x]) + u16::from(u_small[r1 + x])) >> 1) as u8;
                lp[dst + x] = ((u16::from(l_small[r0 + x]) + u16::from(l_small[r1 + x])) >> 1) as u8;
            }
        }
        (up, lp)
    } else {
        (u_small.clone(), l_small.clone())
    };
    let band_h = (pyr_h / 7).clamp(10, 24).min(pyr_h.saturating_sub(4));

    const NUM_BANDS: usize = 8;
    let max_band_rel = pyr_h.saturating_sub(band_h);
    let span_end = ((max_band_rel * 78) / 100).max(1).min(max_band_rel);
    let mut band_rels = Vec::with_capacity(NUM_BANDS);
    for i in 0..NUM_BANDS {
        let rel = if NUM_BANDS <= 1 || span_end == 0 {
            0
        } else {
            (span_end * i) / (NUM_BANDS - 1)
        };
        if band_rels.last().is_none_or(|&prev| rel.abs_diff(prev) >= 3) {
            band_rels.push(rel);
        }
    }

    let mut forward_votes: Vec<(i32, f64)> = Vec::new();
    let mut backward_votes: Vec<(i32, f64)> = Vec::new();

    for &rel_y in &band_rels {
        if rel_y + band_h > pyr_h {
            continue;
        }
        let tpl = &l_pyr[rel_y * sw..(rel_y + band_h) * sw];
        // 快速过滤纯色空白模板带，避免无纹理带产生虚假高相关
        let tpl_mean = tpl.iter().map(|&v| f64::from(v)).sum::<f64>() / (tpl.len().max(1) as f64);
        let tpl_var = tpl
            .iter()
            .map(|&v| {
                let d = f64::from(v) - tpl_mean;
                d * d
            })
            .sum::<f64>()
            / (tpl.len().max(1) as f64);
        if tpl_var < 9.0 {
            continue;
        }
        if let Some(map) = zncc_match_gray_u8(&u_pyr, sw, pyr_h, tpl, sw, band_h) {
            for (best_y, peak) in extract_top_k_vertical_peaks(&map.scores, 3, 3, 0.62) {
                let signed_delta = ((best_y as i32) - (rel_y as i32)) * (v_scale as i32);
                if signed_delta > 0 {
                    forward_votes.push((signed_delta, f64::from(peak)));
                } else if signed_delta < 0 {
                    backward_votes.push((signed_delta, f64::from(peak)));
                }
            }
        }
    }

    // 按 ±4px 聚类聚合正向候选位移（Top-5 权重簇）
    let mut forward_candidates: Vec<(i32, f64)> = Vec::new();
    let mut rem = forward_votes;
    for _ in 0..5 {
        if rem.is_empty() {
            break;
        }
        let mut best_seed = rem[0].0;
        let mut best_w = -1.0_f64;
        for &(d0, _) in &rem {
            let wsum: f64 = rem
                .iter()
                .filter(|&&(d1, _)| (d1 - d0).abs() <= 4)
                .map(|&(_, s)| s)
                .sum();
            if wsum > best_w {
                best_w = wsum;
                best_seed = d0;
            }
        }
        let mut weighted_d = 0.0_f64;
        let mut w_total = 0.0_f64;
        let mut max_peak = 0.0_f64;
        let mut next_rem = Vec::new();
        for (d, s) in rem {
            if (d - best_seed).abs() <= 4 {
                weighted_d += f64::from(d) * s;
                w_total += s;
                max_peak = max_peak.max(s);
            } else {
                next_rem.push((d, s));
            }
        }
        rem = next_rem;
        if w_total > 0.0 {
            let cd = (weighted_d / w_total).round() as i32;
            if cd > 0 && forward_candidates.iter().all(|&(e, _)| (e - cd).abs() > 2) {
                forward_candidates.push((cd, max_peak));
            }
        }
    }

    // 1D 行梯度剖面全局兜底候选（覆盖大幅滚动/稀疏文本场景）
    if let Some(prof_d) = estimate_row_profile_delta(&u_small, &l_small, sw, dyn_h)
        && forward_candidates.iter().all(|&(e, _)| (e - prof_d).abs() > 2)
    {
        forward_candidates.push((prof_d, 0.80));
    }

    // 5. 全分辨率原图双轨实证评估（先粗评中心位移，再对最优候选做 ±2px 精准微调，消除冗余遍历）
    let mut best_forward: Option<(i32, OverlapVerification, f64)> = None;
    let mut best_coarse_seed: Option<(i32, f64)> = None;
    for &(cand_delta, peak_score) in &forward_candidates {
        let offsets: &[i32] = if v_scale == 2 { &[0, -1, 1] } else { &[0] };
        for &jitter in offsets {
            let d = cand_delta + jitter;
            if d < 1 || (d as usize) + 8 >= dyn_h {
                continue;
            }
            let ver = evaluate_overlap_at_delta(upper, lower, &u_act, &l_act, dyn_top, dyn_bottom, d);
            if ver.valid {
                let combined =
                    peak_score * 0.45 + ver.active_ncc.max(0.0) * 0.40 + ver.inlier_ratio * 0.15;
                if best_forward.is_none_or(|(_, _, s)| combined > s) {
                    best_forward = Some((d, ver, combined));
                    best_coarse_seed = Some((d, peak_score));
                }
                break;
            }
        }
    }
    if let Some((seed_d, peak_score)) = best_coarse_seed {
        for jitter in [-2, -1, 1, 2] {
            let d = seed_d + jitter;
            if d < 1 || (d as usize) + 8 >= dyn_h {
                continue;
            }
            let ver = evaluate_overlap_at_delta(upper, lower, &u_act, &l_act, dyn_top, dyn_bottom, d);
            if ver.valid {
                let combined =
                    peak_score * 0.45 + ver.active_ncc.max(0.0) * 0.40 + ver.inlier_ratio * 0.15;
                if best_forward.is_none_or(|(_, _, s)| combined > s) {
                    best_forward = Some((d, ver, combined));
                }
            }
        }
    }

    if let Some((delta, _ver, score)) = best_forward {
        tr.matched = true;
        tr.scroll_delta = delta;
        tr.signed_scroll_delta = delta;
        tr.sticky_top_rows = sticky_top as i32;
        tr.sticky_bottom_rows = sticky_bottom as i32;
        tr.trim_prev_bottom_rows = sticky_bottom as i32;
        tr.lower_start_row = (dyn_bottom as i32) - delta;
        tr.confidence = score;
        return tr;
    }

    // 6. 反向滚动实证核验（同样支持 1D 行梯度反向兜底，防止把反向回滚误报超调）
    let mut best_backward: Option<(i32, f64)> = None;
    let mut back_cands: Vec<(i32, f64)> = Vec::new();
    for (bd, s) in backward_votes {
        if back_cands.iter().all(|&(e, _)| (e - bd).abs() > 2) {
            back_cands.push((bd, s));
        }
    }
    if let Some(rev_prof) = estimate_row_profile_delta(&l_small, &u_small, sw, dyn_h)
        && back_cands.iter().all(|&(e, _)| (e + rev_prof).abs() > 2)
    {
        back_cands.push((-rev_prof, 0.80));
    }
    for (cand_neg, peak_score) in back_cands {
        let rev_d = -cand_neg;
        if rev_d < 1 || (rev_d as usize) + 8 >= dyn_h {
            continue;
        }
        let ver = evaluate_overlap_at_delta(lower, upper, &l_act, &u_act, dyn_top, dyn_bottom, rev_d);
        if ver.valid && best_backward.is_none_or(|(_, s)| peak_score > s) {
            best_backward = Some((-rev_d, peak_score.max(ver.active_ncc)));
        }
    }

    if let Some((b_delta, b_score)) = best_backward {
        tr.is_backward_scroll = true;
        tr.scroll_delta = -b_delta;
        tr.signed_scroll_delta = b_delta;
        tr.sticky_top_rows = sticky_top as i32;
        tr.sticky_bottom_rows = sticky_bottom as i32;
        tr.confidence = b_score;
    }

    tr
}

#[derive(Debug, Clone)]
enum StitchSegment {
    Resident(ImageBuf),
    Spilled {
        height: u32,
        handle: ScrollSpillImageHandle,
    },
}

impl StitchSegment {
    fn height(&self) -> u32 {
        match self {
            Self::Resident(img) => img.height(),
            Self::Spilled { height, .. } => *height,
        }
    }
}

/// 1D 垂直长截图增量拼接器（加固 2 双帧底栏实证锁 + 加固 3 尾部防重 + 固定侧边栏抑制 +
/// 双向世界坐标上滚越顶 `prepend_frame` + 接缝平滑羽化 + 精准撤回 + 超 32MB 磁盘溢写）。
#[derive(Debug)]
pub struct VerticalScrollStitcher {
    width: u32,
    segments: VecDeque<StitchSegment>,
    resident_segment_bytes: usize,
    spill_store: ScrollDiskSpillStore,
    undo_is_prepend: Vec<bool>,
    last_frame: Option<ImageBuf>,
    known_sticky_top: usize,
    known_sticky_top_hits: i32,
    known_sticky_bottom: usize,
    known_sticky_bottom_hits: i32,
    known_sticky_left_cols: usize,
    known_sticky_left_divider: usize,
    known_sticky_left_hits: i32,
    sticky_left_bg: Option<[u8; 3]>,
    known_sticky_right_cols: usize,
    known_sticky_right_divider: usize,
    known_sticky_right_hits: i32,
    sticky_right_bg: Option<[u8; 3]>,
    first_downward_sidebar_blended: bool,
    first_upward_sidebar_blended: bool,
    first_frame_bottom_row: Option<Vec<u8>>,
    first_frame_top_row: Option<Vec<u8>>,
    world_min_y: i32,
    world_max_y: i32,
    current_view_top_y: i32,
    total_rows: usize,
    trim_history: Vec<usize>,
}

impl Default for VerticalScrollStitcher {
    fn default() -> Self {
        Self::new()
    }
}

impl VerticalScrollStitcher {
    pub fn new() -> Self {
        Self {
            width: 0,
            segments: VecDeque::new(),
            resident_segment_bytes: 0,
            spill_store: ScrollDiskSpillStore::new(),
            undo_is_prepend: Vec::new(),
            last_frame: None,
            known_sticky_top: 0,
            known_sticky_top_hits: 0,
            known_sticky_bottom: 0,
            known_sticky_bottom_hits: 0,
            known_sticky_left_cols: 0,
            known_sticky_left_divider: 0,
            known_sticky_left_hits: 0,
            sticky_left_bg: None,
            known_sticky_right_cols: 0,
            known_sticky_right_divider: 0,
            known_sticky_right_hits: 0,
            sticky_right_bg: None,
            first_downward_sidebar_blended: false,
            first_upward_sidebar_blended: false,
            first_frame_bottom_row: None,
            first_frame_top_row: None,
            world_min_y: 0,
            world_max_y: 0,
            current_view_top_y: 0,
            total_rows: 0,
            trim_history: Vec::new(),
        }
    }

    pub fn with_spill_base_dir(base_dir: &std::path::Path, threshold_bytes: usize) -> Self {
        Self {
            spill_store: ScrollDiskSpillStore::with_base_dir(base_dir, threshold_bytes),
            ..Self::new()
        }
    }

    pub fn spill_store(&self) -> &ScrollDiskSpillStore {
        &self.spill_store
    }

    pub const fn resident_segment_bytes(&self) -> usize {
        self.resident_segment_bytes
    }

    fn materialize_segment(&self, seg: &StitchSegment) -> Option<ImageBuf> {
        match seg {
            StitchSegment::Resident(img) => Some(img.clone()),
            StitchSegment::Spilled { handle, .. } => self.spill_store.restore_image(handle).ok(),
        }
    }

    fn ensure_back_resident(&mut self) -> Option<&mut ImageBuf> {
        if let Some(StitchSegment::Spilled { handle, .. }) = self.segments.back() {
            let h = *handle;
            let img = self.spill_store.restore_image(&h).ok()?;
            self.spill_store.remove_chunk(&h.chunk);
            self.resident_segment_bytes += img.as_bytes().len();
            if let Some(back) = self.segments.back_mut() {
                *back = StitchSegment::Resident(img);
            }
        }
        match self.segments.back_mut() {
            Some(StitchSegment::Resident(img)) => Some(img),
            _ => None,
        }
    }

    fn ensure_front_resident(&mut self) -> Option<&mut ImageBuf> {
        if let Some(StitchSegment::Spilled { handle, .. }) = self.segments.front() {
            let h = *handle;
            let img = self.spill_store.restore_image(&h).ok()?;
            self.spill_store.remove_chunk(&h.chunk);
            self.resident_segment_bytes += img.as_bytes().len();
            if let Some(front) = self.segments.front_mut() {
                *front = StitchSegment::Resident(img);
            }
        }
        match self.segments.front_mut() {
            Some(StitchSegment::Resident(img)) => Some(img),
            _ => None,
        }
    }

    /// 当常驻分段超过 `32MB` 阈值时，将中间历史分段（保留首尾各 1 段以支撑快速边界裁剪与羽化）溢写至磁盘。
    fn maybe_spill_segments(&mut self) {
        let threshold = self.spill_store.threshold_bytes();
        if self.resident_segment_bytes <= threshold || self.segments.len() <= 2 {
            return;
        }
        let last_idx = self.segments.len().saturating_sub(1);
        for idx in 1..last_idx {
            if self.resident_segment_bytes <= threshold {
                break;
            }
            if let Some(StitchSegment::Resident(img)) = self.segments.get(idx) {
                let bytes = img.as_bytes().len();
                let h_px = img.height();
                if let Ok(handle) = self.spill_store.spill_image(img) {
                    self.resident_segment_bytes = self.resident_segment_bytes.saturating_sub(bytes);
                    self.segments[idx] = StitchSegment::Spilled {
                        height: h_px,
                        handle,
                    };
                }
            }
        }
        // 若单首/尾段仍超限且非唯二段，允许继续溢写 idx == 0
        if self.resident_segment_bytes > threshold
            && let Some(StitchSegment::Resident(img)) = self.segments.front()
        {
            let bytes = img.as_bytes().len();
            let h_px = img.height();
            if let Ok(handle) = self.spill_store.spill_image(img) {
                self.resident_segment_bytes = self.resident_segment_bytes.saturating_sub(bytes);
                self.segments[0] = StitchSegment::Spilled {
                    height: h_px,
                    handle,
                };
            }
        }
    }

    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    pub fn total_rows(&self) -> usize {
        self.total_rows
    }

    pub fn sticky_top_rows(&self) -> usize {
        self.known_sticky_top
    }

    pub fn sticky_bottom_rows(&self) -> usize {
        self.known_sticky_bottom
    }

    pub fn world_bounds_y(&self) -> (i32, i32) {
        (self.world_min_y, self.world_max_y)
    }

    fn update_static_sidebars(&mut self, prev: &ImageBuf, curr: &ImageBuf, tr: &ScrollFrameTransition) {
        let hm = detect_static_horizontal_margins(
            prev,
            curr,
            tr.sticky_top_rows.max(0) as usize,
            tr.sticky_bottom_rows.max(0) as usize,
        );
        let ref_h = prev.height().min(curr.height()) as i32;
        let dyn_top = tr.sticky_top_rows.clamp(0, ref_h);
        let dyn_bottom = (ref_h - tr.sticky_bottom_rows.max(0)).clamp(dyn_top, ref_h);
        let dyn_h = (dyn_bottom - dyn_top).max(1);

        if hm.left_cols >= STATIC_LEFT_MIN_COLS {
            if self.known_sticky_left_cols == 0 {
                self.known_sticky_left_cols = hm.left_cols;
                self.known_sticky_left_divider = hm.left_divider_cols;
                self.known_sticky_left_hits = if hm.left_has_strong_evidence { 2 } else { 1 };
            } else if self.known_sticky_left_cols.abs_diff(hm.left_cols) <= 4 {
                self.known_sticky_left_cols = (self.known_sticky_left_cols + hm.left_cols) / 2;
                self.known_sticky_left_divider =
                    self.known_sticky_left_divider.max(hm.left_divider_cols);
                self.known_sticky_left_hits += 1;
            }
            if self.known_sticky_left_hits >= 2 && self.sticky_left_bg.is_none() {
                let fill_w = self
                    .known_sticky_left_cols
                    .saturating_sub(self.known_sticky_left_divider.min(2))
                    .max(1) as i32;
                self.sticky_left_bg = sample_dominant_region_color(
                    prev,
                    RectI::from_xywh(0, dyn_top, fill_w, dyn_h),
                );
            }
        }

        if hm.right_cols >= STATIC_RIGHT_MIN_COLS {
            if self.known_sticky_right_cols == 0 {
                self.known_sticky_right_cols = hm.right_cols;
                self.known_sticky_right_divider = hm.right_divider_cols;
                self.known_sticky_right_hits = if hm.right_has_strong_evidence { 2 } else { 1 };
            } else if self.known_sticky_right_cols.abs_diff(hm.right_cols) <= 4 {
                self.known_sticky_right_cols = (self.known_sticky_right_cols + hm.right_cols) / 2;
                self.known_sticky_right_divider =
                    self.known_sticky_right_divider.max(hm.right_divider_cols);
                self.known_sticky_right_hits += 1;
            }
            if self.known_sticky_right_hits >= 2 && self.sticky_right_bg.is_none() {
                let keep_div = self.known_sticky_right_divider.min(2);
                let cols = prev.width() as i32;
                let start_x = (cols - self.known_sticky_right_cols as i32 + keep_div as i32)
                    .clamp(0, (cols - 1).max(0));
                let fill_w = (cols - start_x).max(1);
                self.sticky_right_bg = sample_dominant_region_color(
                    prev,
                    RectI::from_xywh(start_x, dyn_top, fill_w, dyn_h),
                );
            }
        }
    }

    fn apply_sidebar_suppression(&mut self, segment: &mut ImageBuf, is_prepend: bool) {
        let cfg = SidebarSuppressionConfig {
            left_cols: if self.known_sticky_left_hits >= 2 {
                self.known_sticky_left_cols
            } else {
                0
            },
            left_divider_cols: self.known_sticky_left_divider,
            left_bg_bgr: self.sticky_left_bg,
            right_cols: if self.known_sticky_right_hits >= 2 {
                self.known_sticky_right_cols
            } else {
                0
            },
            right_divider_cols: self.known_sticky_right_divider,
            right_bg_bgr: self.sticky_right_bg,
        };
        if cfg.left_cols == 0 && cfg.right_cols == 0 {
            return;
        }
        let first_blend = if is_prepend {
            !self.first_upward_sidebar_blended
        } else {
            !self.first_downward_sidebar_blended
        };
        let top_row = if !is_prepend && first_blend {
            self.first_frame_bottom_row.as_deref()
        } else {
            None
        };
        let bot_row = if is_prepend && first_blend {
            self.first_frame_top_row.as_deref()
        } else {
            None
        };
        suppress_sidebars_in_patch(segment, &cfg, top_row, bot_row);
        if !is_prepend && first_blend {
            self.first_downward_sidebar_blended = true;
        }
        if is_prepend && first_blend {
            self.first_upward_sidebar_blended = true;
        }
    }

    fn extract_tail_window(&self, trim_prev_rows: usize, max_rows: usize) -> Option<ImageBuf> {
        let avail = self.total_rows.saturating_sub(trim_prev_rows);
        let want = avail.min(max_rows);
        if want == 0 || self.width == 0 {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(self.width, want as u32, PixelFormat::Bgr8)?;
        let mut skip_from_end = trim_prev_rows;
        let mut remaining_to_fill = want;
        for seg in self.segments.iter().rev() {
            if remaining_to_fill == 0 {
                break;
            }
            let sh = seg.height() as usize;
            if skip_from_end >= sh {
                skip_from_end -= sh;
                continue;
            }
            let Some(img) = self.materialize_segment(seg) else {
                break;
            };
            let usable_end = sh - skip_from_end;
            skip_from_end = 0;
            let take = usable_end.min(remaining_to_fill);
            let src_start = usable_end - take;
            let dst_start = remaining_to_fill - take;
            for r in 0..take {
                out.row_mut((dst_start + r) as u32)
                    .copy_from_slice(img.row((src_start + r) as u32));
            }
            remaining_to_fill -= take;
        }
        Some(out)
    }

    /// 推入一帧新截图，返回本帧过渡分析结果（自动忽略静止帧，支持底栏静止锁、尾部防重、侧栏抑制与上滚越顶扩图）。
    pub fn push_frame(&mut self, frame: &ImageBuf) -> ScrollFrameTransition {
        let bgr = to_tight_bgr8(frame);
        let Some(prev) = self.last_frame.clone() else {
            self.width = bgr.width();
            self.total_rows = bgr.height() as usize;
            self.world_min_y = 0;
            self.world_max_y = bgr.height() as i32;
            self.current_view_top_y = 0;
            self.resident_segment_bytes += bgr.as_bytes().len();
            self.segments.push_back(StitchSegment::Resident(bgr.clone()));
            self.undo_is_prepend.push(false);
            self.trim_history.push(0);
            self.last_frame = Some(bgr);
            self.maybe_spill_segments();
            return ScrollFrameTransition {
                matched: true,
                scroll_delta: 0,
                confidence: 1.0,
                ..Default::default()
            };
        };

        if bgr.width() != self.width || bgr.height() != prev.height() {
            return ScrollFrameTransition::default();
        }

        let tr = analyze_frame_transition(&prev, &bgr);
        if tr.is_unchanged || tr.is_low_texture {
            return tr;
        }

        // 反向滚动（双向世界坐标追踪 + 上滚越顶反向扩图 prepend_frame）
        if tr.is_backward_scroll && tr.signed_scroll_delta < 0 {
            self.update_static_sidebars(&prev, &bgr, &tr);
            let new_view_top = self.current_view_top_y + tr.signed_scroll_delta;
            if new_view_top >= self.world_min_y {
                self.current_view_top_y = new_view_top;
                self.last_frame = Some(bgr);
                return tr;
            }
            let prepend_rows = (self.world_min_y - new_view_top) as usize;
            self.prepend_frame_inner(&prev, bgr, &tr, prepend_rows);
            return tr;
        }

        if !tr.matched || tr.scroll_delta <= 0 {
            return tr;
        }

        self.update_static_sidebars(&prev, &bgr, &tr);

        // 双向世界坐标追踪：画布内向下回看仅重定位不重复拼接
        let frame_h = bgr.height() as i32;
        let new_view_top = self.current_view_top_y + tr.scroll_delta;
        let new_view_bottom = new_view_top + frame_h;
        if new_view_bottom <= self.world_max_y {
            self.current_view_top_y = new_view_top;
            self.last_frame = Some(bgr);
            return tr;
        }
        let effective_delta = tr.scroll_delta.min(new_view_bottom - self.world_max_y);
        if effective_delta <= 0 {
            self.current_view_top_y = new_view_top;
            self.last_frame = Some(bgr);
            return tr;
        }

        // 跟踪顶部固定页眉稳定性（供上滚越顶使用）
        if tr.sticky_top_rows >= 12 {
            let st = tr.sticky_top_rows as usize;
            if self.known_sticky_top > 0 && self.known_sticky_top.abs_diff(st) <= 10 {
                self.known_sticky_top = (self.known_sticky_top + st) / 2;
                self.known_sticky_top_hits += 1;
            } else if self.known_sticky_top_hits < 2 {
                self.known_sticky_top = st;
                self.known_sticky_top_hits = 1;
            }
        } else if tr.sticky_top_rows > 0 && self.known_sticky_top == 0 {
            self.known_sticky_top = tr.sticky_top_rows as usize;
        }

        // 加固 2：固定底栏双帧原地静止实证锁
        let mut candidate_bottom = tr.sticky_bottom_rows.max(0);
        if candidate_bottom < 24
            && self.known_sticky_bottom_hits >= 2
            && self.known_sticky_bottom >= 24
            && (candidate_bottom as usize) + 8 < self.known_sticky_bottom
        {
            candidate_bottom = (self.known_sticky_bottom as i32).min((frame_h * 45) / 100);
        }
        let effective_sticky_bottom = if candidate_bottom > 0 {
            verify_and_clamp_sticky_bottom_trim(
                &prev,
                &bgr,
                candidate_bottom,
                tr.scroll_delta,
                self.known_sticky_bottom_hits,
            )
            .verified_trim_rows
            .max(0) as usize
        } else {
            0
        };
        if effective_sticky_bottom >= 24 {
            if self.known_sticky_bottom > 0
                && self.known_sticky_bottom.abs_diff(effective_sticky_bottom) <= 12
            {
                self.known_sticky_bottom =
                    (self.known_sticky_bottom + effective_sticky_bottom) / 2;
                self.known_sticky_bottom_hits += 1;
            } else if self.known_sticky_bottom_hits < 2 {
                self.known_sticky_bottom = effective_sticky_bottom;
                self.known_sticky_bottom_hits = 1;
            }
        } else if effective_sticky_bottom > 0 && self.known_sticky_bottom == 0 {
            self.known_sticky_bottom = effective_sticky_bottom;
        }

        let prev_rows = self.segments.back().map_or(0, |s| s.height() as usize);
        let max_safe_trim = effective_sticky_bottom
            .min(prev_rows.saturating_sub(1))
            .min(
                (frame_h - tr.sticky_top_rows.max(0) - effective_delta)
                    .max(0) as usize,
            )
            .min((frame_h as usize).saturating_sub(1));
        let offset = ((frame_h as usize).saturating_sub(max_safe_trim + effective_delta as usize))
            .min(frame_h as usize);
        let remaining = (frame_h as usize).saturating_sub(offset);
        if remaining == 0 {
            return tr;
        }

        // 加固 3：24~55px 短段与 >=56px 长段尾部防重（豁免周期表格）
        let dyn_rows = remaining.saturating_sub(max_safe_trim);
        if self.segments.len() >= 2
            && (dyn_rows as i32) >= MIN_SHORT_DUP_SEGMENT_ROWS
            && offset + dyn_rows <= frame_h as usize
            && let Some(new_dyn) = crop_rows(&bgr, offset, dyn_rows)
            && let Some(tail_win) = self.extract_tail_window(max_safe_trim, 960)
            && is_duplicate_segment_in_tail(&tail_win, &new_dyn).0
        {
            return tr;
        }

        if !self.first_downward_sidebar_blended && (prev.height() as usize) > max_safe_trim {
            let y = (prev.height() as usize) - 1 - max_safe_trim;
            self.first_frame_bottom_row = Some(prev.row(y as u32).to_vec());
        }

        let mut trimmed_prev = 0usize;
        if max_safe_trim > 0
            && let Some(last_seg) = self.ensure_back_resident()
            && (last_seg.height() as usize) > max_safe_trim
        {
            let old_bytes = last_seg.as_bytes().len();
            let keep_h = (last_seg.height() as usize) - max_safe_trim;
            if let Some(cropped) = crop_rows(last_seg, 0, keep_h) {
                let new_bytes = cropped.as_bytes().len();
                *last_seg = cropped;
                self.resident_segment_bytes = self
                    .resident_segment_bytes
                    .saturating_sub(old_bytes)
                    .saturating_add(new_bytes);
                self.total_rows -= max_safe_trim;
                trimmed_prev = max_safe_trim;
            }
        }

        if let Some(mut new_seg) = crop_rows(&bgr, offset, remaining) {
            self.apply_sidebar_suppression(&mut new_seg, false);
            if let Some(prev_seg) = self.ensure_back_resident() {
                feather_vertical_seam(prev_seg, &mut new_seg);
            }
            self.total_rows += new_seg.height() as usize;
            self.world_max_y += effective_delta;
            self.current_view_top_y = new_view_top;
            self.resident_segment_bytes += new_seg.as_bytes().len();
            self.segments.push_back(StitchSegment::Resident(new_seg));
            self.undo_is_prepend.push(false);
            self.trim_history.push(trimmed_prev);
            self.last_frame = Some(bgr);
            self.maybe_spill_segments();
        }
        tr
    }

    fn prepend_frame_inner(
        &mut self,
        prev: &ImageBuf,
        bgr: ImageBuf,
        tr: &ScrollFrameTransition,
        prepend_rows: usize,
    ) {
        let frame_h = bgr.height() as usize;
        if prepend_rows == 0 || frame_h == 0 {
            return;
        }
        let mut effective_sticky_top = tr.sticky_top_rows.max(0) as usize;
        if effective_sticky_top >= 12 {
            if self.known_sticky_top > 0
                && self.known_sticky_top.abs_diff(effective_sticky_top) <= 10
            {
                self.known_sticky_top = (self.known_sticky_top + effective_sticky_top) / 2;
                self.known_sticky_top_hits += 1;
            } else if self.known_sticky_top_hits < 2 {
                self.known_sticky_top = effective_sticky_top;
                self.known_sticky_top_hits = 1;
            }
        } else if self.known_sticky_top_hits >= 2 && self.known_sticky_top >= 12 {
            effective_sticky_top = self.known_sticky_top;
        }

        let sticky_bot = (tr.sticky_bottom_rows.max(0) as usize).min(frame_h.saturating_sub(1));
        let top_seg_rows = self.segments.front().map_or(0, |s| s.height() as usize);
        let max_prepend = frame_h.saturating_sub(sticky_bot).max(1);
        let safe_prepend = prepend_rows.clamp(1, max_prepend);
        let trim_top_rows = effective_sticky_top
            .min(top_seg_rows.saturating_sub(1))
            .min(frame_h.saturating_sub(sticky_bot + safe_prepend))
            .min(frame_h.saturating_sub(1));
        let head_seg_rows = (trim_top_rows + safe_prepend).clamp(1, frame_h);

        if !self.first_upward_sidebar_blended && (prev.height() as usize) > trim_top_rows {
            self.first_frame_top_row = Some(prev.row(trim_top_rows as u32).to_vec());
        }

        if trim_top_rows > 0
            && let Some(front_seg) = self.ensure_front_resident()
            && (front_seg.height() as usize) > trim_top_rows
        {
            let old_bytes = front_seg.as_bytes().len();
            let keep_h = (front_seg.height() as usize) - trim_top_rows;
            if let Some(cropped) = crop_rows(front_seg, trim_top_rows, keep_h) {
                let new_bytes = cropped.as_bytes().len();
                *front_seg = cropped;
                self.resident_segment_bytes = self
                    .resident_segment_bytes
                    .saturating_sub(old_bytes)
                    .saturating_add(new_bytes);
                self.total_rows -= trim_top_rows;
            }
        }

        if let Some(mut head_seg) = crop_rows(&bgr, 0, head_seg_rows) {
            self.apply_sidebar_suppression(&mut head_seg, true);
            if let Some(existing_top) = self.ensure_front_resident() {
                feather_prepend_seam(existing_top, &bgr, head_seg_rows);
            }
            self.total_rows += head_seg.height() as usize;
            self.world_min_y -= safe_prepend as i32;
            self.current_view_top_y = self.world_min_y;
            self.resident_segment_bytes += head_seg.as_bytes().len();
            self.segments.push_front(StitchSegment::Resident(head_seg));
            self.undo_is_prepend.push(true);
            self.trim_history.push(trim_top_rows);
            self.last_frame = Some(bgr);
            self.maybe_spill_segments();
        }
    }

    /// 撤回最后一次成功拼接的增量段（支持尾追加与顶前置，保留首帧）。
    pub fn undo_last_segment(&mut self) -> bool {
        if self.segments.len() <= 1 {
            return false;
        }
        let was_prepend = self.undo_is_prepend.pop().unwrap_or(false);
        let removed = if was_prepend {
            self.segments.pop_front()
        } else {
            self.segments.pop_back()
        };
        if let Some(seg) = removed {
            self.total_rows = self.total_rows.saturating_sub(seg.height() as usize);
            match seg {
                StitchSegment::Resident(img) => {
                    self.resident_segment_bytes = self
                        .resident_segment_bytes
                        .saturating_sub(img.as_bytes().len());
                }
                StitchSegment::Spilled { handle, .. } => {
                    self.spill_store.remove_chunk(&handle.chunk);
                }
            }
            let _ = self.trim_history.pop();
            return true;
        }
        false
    }

    /// 合成最终完整 1D 垂直长截图（BGR8）。
    pub fn build_stitched_image(&self) -> Option<ImageBuf> {
        if self.segments.is_empty() || self.width == 0 || self.total_rows == 0 {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(self.width, self.total_rows as u32, PixelFormat::Bgr8)?;
        let mut dst_y = 0u32;
        for seg in &self.segments {
            let img = self.materialize_segment(seg)?;
            for sy in 0..img.height() {
                out.row_mut(dst_y).copy_from_slice(img.row(sy));
                dst_y += 1;
            }
        }
        Some(out)
    }
}

/// 离线批量垂直长图拼接便捷入口。
pub fn stitch_vertical_frames(frames: &[ImageBuf]) -> Option<ImageBuf> {
    let mut stitcher = VerticalScrollStitcher::new();
    for f in frames {
        stitcher.push_frame(f);
    }
    stitcher.build_stitched_image()
}

pub(crate) fn to_tight_bgr8(img: &ImageBuf) -> ImageBuf {
    if img.format() == PixelFormat::Bgr8 {
        img.to_tight()
    } else {
        img.convert_to(PixelFormat::Bgr8).to_tight()
    }
}

pub(crate) fn crop_rows_bgr(src: &ImageBuf, start_row: usize, row_count: usize) -> Option<ImageBuf> {
    crop_rows(src, start_row, row_count)
}

pub(super) fn crop_rows(src: &ImageBuf, start_row: usize, row_count: usize) -> Option<ImageBuf> {
    if row_count == 0 || start_row + row_count > src.height() as usize {
        return None;
    }
    let mut out = ImageBuf::new_zeroed(src.width(), row_count as u32, src.format())?;
    for y in 0..row_count {
        out.row_mut(y as u32)
            .copy_from_slice(src.row((start_row + y) as u32));
    }
    Some(out)
}

pub(crate) fn crop_rect_bgr(
    src: &ImageBuf,
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
) -> Option<ImageBuf> {
    if w == 0 || h == 0 || x0 + w > src.width() as usize || y0 + h > src.height() as usize {
        return None;
    }
    let mut out = ImageBuf::new_zeroed(w as u32, h as u32, PixelFormat::Bgr8)?;
    let byte_off = x0 * 3;
    let byte_len = w * 3;
    for y in 0..h {
        let srow = src.row((y0 + y) as u32);
        out.row_mut(y as u32)
            .copy_from_slice(&srow[byte_off..byte_off + byte_len]);
    }
    Some(out)
}

fn feather_prepend_seam(existing_top: &mut ImageBuf, full_curr: &ImageBuf, seam_row_in_frame: usize) {
    if existing_top.width() != full_curr.width()
        || existing_top.format() != PixelFormat::Bgr8
        || full_curr.format() != PixelFormat::Bgr8
        || (existing_top.height() as usize) < SEAM_FEATHER_ROWS
        || seam_row_in_frame + SEAM_FEATHER_ROWS > full_curr.height() as usize
    {
        return;
    }
    let w = existing_top.width() as usize;
    for i in 0..SEAM_FEATHER_ROWS {
        let w_curr = (SEAM_FEATHER_ROWS - i) as f32 / (SEAM_FEATHER_ROWS + 1) as f32;
        let w_old = 1.0 - w_curr;
        let e_row = existing_top.row_mut(i as u32);
        let c_row = full_curr.row((seam_row_in_frame + i) as u32);
        for x in 0..w {
            let off = x * 3;
            let l1 = (i32::from(e_row[off]) - i32::from(c_row[off])).abs()
                + (i32::from(e_row[off + 1]) - i32::from(c_row[off + 1])).abs()
                + (i32::from(e_row[off + 2]) - i32::from(c_row[off + 2])).abs();
            if l1 <= 36 {
                for c in 0..3 {
                    let blended = f32::from(e_row[off + c]) * w_old + f32::from(c_row[off + c]) * w_curr;
                    e_row[off + c] = blended.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn feather_vertical_seam(prev_seg: &ImageBuf, next_seg: &mut ImageBuf) {
    if prev_seg.width() != next_seg.width() || prev_seg.height() == 0 || next_seg.height() == 0 {
        return;
    }
    let prev_last = prev_seg.row(prev_seg.height() - 1);
    let rows_to_blend = SEAM_FEATHER_ROWS.min(next_seg.height() as usize);
    let w = next_seg.width() as usize;
    for r in 0..rows_to_blend {
        let w_prev = 0.25 * (1.0 - (r as f32) / (rows_to_blend as f32));
        let w_next = 1.0 - w_prev;
        let dst = next_seg.row_mut(r as u32);
        for x in 0..w {
            let off = x * 3;
            let l1 = (i32::from(prev_last[off]) - i32::from(dst[off])).abs()
                + (i32::from(prev_last[off + 1]) - i32::from(dst[off + 1])).abs()
                + (i32::from(prev_last[off + 2]) - i32::from(dst[off + 2])).abs();
            // 仅对轻微亮差做柔化，保留文字锐利边缘和纯合成零误差
            if l1 > 0 && l1 <= 18 {
                for c in 0..3 {
                    let blended = f32::from(prev_last[off + c]) * w_prev + f32::from(dst[off + c]) * w_next;
                    dst[off + c] = blended.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}
}

#[cfg(feature = "full")]
pub use full_impl::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "full")]
    fn make_long_document_with_sticky_header(w: u32, doc_h: u32, header_h: u32) -> (ImageBuf, Vec<ImageBuf>) {
        // 构造带唯一随机行纹理的虚拟长文档
        let mut doc = ImageBuf::new_zeroed(w, doc_h, PixelFormat::Bgr8).unwrap();
        for y in 0..doc_h {
            let row = doc.row_mut(y);
            for x in 0..w {
                let h = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)) >> 24;
                let band = if (y / 14) % 2 == 0 { 35 } else { 0 };
                let glyph = if ((x + (y * 3)) % 19) < 7 && (y % 14) >= 3 && (y % 14) <= 10 {
                    90
                } else {
                    0
                };
                let off = (x as usize) * 3;
                row[off] = ((60 + (h % 80) + band + glyph) % 255) as u8;
                row[off + 1] = ((70 + ((h * 3) % 90) + band) % 255) as u8;
                row[off + 2] = ((80 + ((h * 7) % 100) + glyph) % 255) as u8;
            }
        }

        // 构造带固定顶部导航栏 (header_h = 28px) 的 3 帧滚动截图（每帧 160x140，步进 52px）
        let view_h = 140u32;
        let body_h = view_h - header_h;
        let offsets = [0u32, 52u32, 104u32];
        let mut frames = Vec::new();
        for &off_y in &offsets {
            let mut f = ImageBuf::new_zeroed(w, view_h, PixelFormat::Bgr8).unwrap();
            // 顶部固定页眉（含明确高对比条纹结构）
            for y in 0..header_h {
                let row = f.row_mut(y);
                for x in 0..w {
                    let i = (x as usize) * 3;
                    let is_logo = (12..=72).contains(&x) && (8..=20).contains(&y) && ((x + y) % 3 == 0);
                    let px = if is_logo { [250, 220, 40] } else { [32, 42, 64] };
                    row[i..i + 3].copy_from_slice(&px);
                }
            }
            // 动态正文区
            for y in 0..body_h {
                f.row_mut(header_h + y)
                    .copy_from_slice(doc.row(off_y + y));
            }
            frames.push(f);
        }
        (doc, frames)
    }

    #[cfg(feature = "full")]
    #[test]
    fn scroll_1d_stitches_frames_with_sticky_header_without_ghosting() {
        let (_doc, frames) = make_long_document_with_sticky_header(160, 260, 28);
        let mut stitcher = VerticalScrollStitcher::new();
        let t0 = stitcher.push_frame(&frames[0]);
        assert!(t0.matched);
        let t1 = stitcher.push_frame(&frames[1]);
        assert!(t1.matched);
        assert_eq!(t1.scroll_delta, 52);
        assert_eq!(t1.sticky_top_rows, 28);

        // 推入重复静止帧 -> 自动跳过不增高
        let dup = stitcher.push_frame(&frames[1]);
        assert!(dup.is_unchanged);

        let t2 = stitcher.push_frame(&frames[2]);
        assert!(t2.matched);
        assert_eq!(t2.scroll_delta, 52);

        let stitched = stitcher.build_stitched_image().expect("stitched image");
        // 期望总高度 = 140 + 52 + 52 = 244（固定页眉仅在顶部出现 1 次，零重影）
        assert_eq!(stitched.width(), 160);
        assert_eq!(stitched.height(), 244);

        // 撤回最后一段恢复至 140 + 52 = 192
        assert!(stitcher.undo_last_segment());
        assert_eq!(stitcher.total_rows(), 192);
    }

    #[test]
    fn manual_resync_guard_forbids_settle_only_resync_and_requires_forward_chain() {
        let mut guard = ManualResyncGuard::new(ManualResyncPolicy::production());
        assert_eq!(
            guard.on_step(false, false, false, 0, 300, 12, 1000),
            ManualResyncDecision::ResetChainToCurrent
        );
        // 连续 10 次静止采样绝不触发无条件断档重锚
        for i in 1..=10 {
            assert_eq!(
                guard.on_step(true, false, false, 0, 300, 12, 1000 + i * 200),
                ManualResyncDecision::TrackContinue
            );
        }
        // 连续 3 次有效正向推进 + 距离 >= 100px + 宽限 >= 1200ms -> ReadyToResync
        assert_eq!(
            guard.on_step(false, false, true, 40, 300, 12, 3200),
            ManualResyncDecision::TrackContinue
        );
        assert_eq!(
            guard.on_step(false, false, true, 40, 300, 12, 3400),
            ManualResyncDecision::TrackContinue
        );
        assert_eq!(
            guard.on_step(false, false, true, 40, 300, 12, 3600),
            ManualResyncDecision::ReadyToResync
        );
    }

    #[cfg(feature = "full")]
    fn make_unique_doc(w: u32, h: u32) -> ImageBuf {
        let mut doc = ImageBuf::new_zeroed(w, h, PixelFormat::Bgr8).unwrap();
        for y in 0..h {
            let row = doc.row_mut(y);
            for x in 0..w {
                let hval = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) >> 24;
                let line_band = if (y % 18) >= 4 && (y % 18) <= 12 {
                    let word = ((x.wrapping_add(y.wrapping_mul(13))) % 23) < 9;
                    if word { 110 } else { 18 }
                } else {
                    0
                };
                let off = (x as usize) * 3;
                row[off] = ((45 + (hval % 70) + line_band) % 255) as u8;
                row[off + 1] = ((55 + ((hval * 5) % 80) + line_band / 2) % 255) as u8;
                row[off + 2] = ((65 + ((hval * 11) % 90) + (y % 37)) % 255) as u8;
            }
        }
        doc
    }

    #[cfg(feature = "full")]
    #[test]
    fn sidebar_suppression_cleans_left_nav_and_preserves_divider_while_prepend_expands_top() {
        let w = 260u32;
        let view_h = 150u32;
        let doc = make_unique_doc(w, 360);
        let sidebar_w = 56u32;

        // 构造带深灰左侧固定导航栏 (55px) + 1px 竖直深色分隔线 (x=55) + 8px 正文纯白左边距 (x=56..64) 的真实页面帧
        let make_frame_with_sidebar = |doc_y: u32| -> ImageBuf {
            let mut f = crop_rows(&doc, doc_y as usize, view_h as usize).unwrap();
            for y in 0..view_h {
                let row = f.row_mut(y);
                for x in 0..(sidebar_w + 8) {
                    let off = (x as usize) * 3;
                    if x >= sidebar_w {
                        // 正文区 8px 纯色左边距（与正文底色相近，回缩后应精确停在竖分隔线 x=55）
                        row[off..off + 3].copy_from_slice(&[245, 245, 245]);
                    } else if x == sidebar_w - 1 {
                        // 1px 竖分隔线
                        row[off..off + 3].copy_from_slice(&[120, 120, 120]);
                    } else {
                        let is_item = (8..42).contains(&x) && (y % 24) >= 6 && (y % 24) <= 14;
                        let px = if is_item { [210, 210, 210] } else { [36, 40, 48] };
                        row[off..off + 3].copy_from_slice(&px);
                    }
                }
            }
            // 正文空白底色衬托（每隔 18 行中 6 行留白，使正文主底色为 [245,245,245]）
            for y in 0..view_h {
                if (y + doc_y) % 18 < 10 {
                    let row = f.row_mut(y);
                    for x in (sidebar_w + 8)..w {
                        let off = (x as usize) * 3;
                        if (x % 3) != 0 {
                            row[off..off + 3].copy_from_slice(&[245, 245, 245]);
                        }
                    }
                }
            }
            f
        };

        let f_mid = make_frame_with_sidebar(80);
        let f_down = make_frame_with_sidebar(130);
        let f_up_overshoot = make_frame_with_sidebar(30);

        let hm = detect_static_horizontal_margins(&f_mid, &f_down, 0, 0);
        assert!(
            hm.left_cols >= 54 && hm.left_cols <= 58,
            "left sidebar should be detected (~56px), got {hm:?}"
        );
        assert!(hm.left_divider_cols >= 1, "vertical divider must be detected");

        let mut stitcher = VerticalScrollStitcher::new();
        assert!(stitcher.push_frame(&f_mid).matched);
        assert!(stitcher.push_frame(&f_down).matched);
        assert_eq!(stitcher.total_rows(), 200);
        // 向下滚动再回看 f_mid（画布内回看，不重复增高），再继续向上越顶滚至 y=30（反向扩图 +50px）
        let tr_back_in = stitcher.push_frame(&f_mid);
        assert!(tr_back_in.is_backward_scroll);
        assert_eq!(stitcher.total_rows(), 200, "in-canvas backward scroll must not grow height");

        let tr_overshoot = stitcher.push_frame(&f_up_overshoot);
        assert!(tr_overshoot.is_backward_scroll);
        assert_eq!(stitcher.total_rows(), 250, "top overshoot must prepend 50 rows");
        assert_eq!(stitcher.world_bounds_y(), (-50, 200));

        // 验证下游段左侧导航栏文字被主背景色无痕抑制，同时第 55 列竖分隔线被保留
        let stitched = stitcher.build_stitched_image().expect("stitched");
        assert_eq!(stitched.height(), 250);
        let bottom_row = stitched.row(235);
        let nav_px = &bottom_row[20 * 3..20 * 3 + 3];
        assert!(
            (i32::from(nav_px[0]) - 36).abs() <= 4
                && (i32::from(nav_px[1]) - 40).abs() <= 4
                && (i32::from(nav_px[2]) - 48).abs() <= 4,
            "sidebar text should be suppressed to dominant bg, got {nav_px:?}"
        );
        let div_px = &bottom_row[((sidebar_w - 1) as usize) * 3..((sidebar_w - 1) as usize) * 3 + 3];
        assert_eq!(div_px, &[120, 120, 120], "1px vertical divider must be preserved");

        // 撤回刚前置的顶段应精确恢复至 200 行
        assert!(stitcher.undo_last_segment());
        assert_eq!(stitcher.total_rows(), 200);
    }

    #[cfg(feature = "full")]
    #[test]
    fn scroll_spill_activates_above_32mb_and_cleans_temp_dir_on_drop() {
        use crate::spill_store::SCROLL_SPILL_THRESHOLD_BYTES;

        assert_eq!(SCROLL_SPILL_THRESHOLD_BYTES, 32 * 1024 * 1024);

        let sandbox = std::env::temp_dir().join(format!(
            "t3k_spill_test_root_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&sandbox);
        std::fs::create_dir_all(&sandbox).unwrap();

        // 1. 验证 1D 垂直长截图分段累计 > 32MB 时自动溢写至临时目录、常驻内存回落，且拼接无损、Drop 零残留
        let spill_dir_1d: std::path::PathBuf;
        {
            let w = 2400u32;
            let view_h = 1400u32; // 单帧 ~10.08 MB，5 帧累计增量 > 32 MB
            let doc = make_unique_doc(w, 6000);
            let mut stitcher =
                VerticalScrollStitcher::with_spill_base_dir(&sandbox, SCROLL_SPILL_THRESHOLD_BYTES);
            spill_dir_1d = stitcher.spill_store().spill_dir().to_path_buf();

            for i in 0..5u32 {
                let frame = crop_rows(&doc, (i * 1020) as usize, view_h as usize).unwrap();
                let tr = stitcher.push_frame(&frame);
                assert!(tr.matched, "frame {i} should stitch cleanly");
            }
            assert!(
                stitcher.spill_store().has_spilled_chunks(),
                "exceeding 32MB must activate ScrollDiskSpillStore"
            );
            assert!(
                stitcher.spill_store().spilled_bytes() > 0,
                "spilled_bytes must be > 0"
            );
            assert!(
                stitcher.resident_segment_bytes() <= SCROLL_SPILL_THRESHOLD_BYTES,
                "resident segment bytes ({}) should drop back <= 32MB",
                stitcher.resident_segment_bytes()
            );
            assert!(spill_dir_1d.exists(), "spill temp dir must exist while active");

            let stitched = stitcher.build_stitched_image().expect("stitched from spilled chunks");
            assert_eq!(stitched.width(), w);
            assert_eq!(stitched.height(), stitcher.total_rows() as u32);
        }
        assert!(
            !spill_dir_1d.exists(),
            "ScrollDiskSpillStore Drop must clean temp dir with zero residue"
        );

        // 2. 验证 2D 全景撤销栈累计 > 32MB 时自动溢写历史快照、支持无损 undo_last，且 Drop 零残留
        let spill_dir_2d: std::path::PathBuf;
        {
            use crate::ScrollPanCanvas;
            let w = 2000u32;
            let h = 1400u32; // 单快照 (prev + canvas + mask) > 19MB，3 步撤销栈即 > 32MB
            let world = make_unique_doc(2600, 1500);
            let mut canvas =
                ScrollPanCanvas::with_spill_base_dir(&sandbox, SCROLL_SPILL_THRESHOLD_BYTES);
            spill_dir_2d = canvas.spill_store().spill_dir().to_path_buf();

            for step in 0..4u32 {
                let f = crop_rect_bgr(&world, (step * 140) as usize, 40, w as usize, h as usize)
                    .unwrap();
                let res = canvas.add_frame(&f, true, 512 * 1024 * 1024);
                assert_eq!(res, crate::scroll_pan_2d::PanAddResult::Updated);
            }
            assert!(
                canvas.spill_store().has_spilled_chunks(),
                "2D pan undo stack > 32MB must spill to disk"
            );
            assert!(
                canvas.resident_undo_bytes() <= SCROLL_SPILL_THRESHOLD_BYTES,
                "2D resident undo bytes must drop <= 32MB"
            );
            assert!(spill_dir_2d.exists());
            let before_undo_w = canvas.image().unwrap().width();
            assert!(canvas.undo_last());
            assert!(canvas.image().unwrap().width() < before_undo_w);
        }
        assert!(
            !spill_dir_2d.exists(),
            "2D ScrollPanCanvas Drop must clean spill temp dir"
        );
        let _ = std::fs::remove_dir_all(&sandbox);
    }

    #[cfg(feature = "full")]
    #[test]
    fn scroll_1d_large_viewport_60pct_jump_matches_fast_without_2d_fft_stall() {
        let w = 1600u32;
        let h = 900u32;
        let world = make_unique_doc(w, h + 700);
        let frame0 = crop_rect_bgr(&world, 0, 0, w as usize, h as usize).unwrap();
        let jump_delta = 540usize; // 60% 大步长滚动（旧 3 频带 2D FFT 实现会漏检且卡死）
        let frame1 = crop_rect_bgr(&world, 0, jump_delta, w as usize, h as usize).unwrap();

        let t0 = std::time::Instant::now();
        let tr = analyze_frame_transition(&frame0, &frame1);
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(
            tr.matched && !tr.is_unchanged && !tr.is_backward_scroll,
            "60% 大步长滚动必须稳定匹配, tr={tr:?}"
        );
        assert_eq!(
            tr.scroll_delta, jump_delta as i32,
            "位移必须 1px 精确命中 540"
        );
        assert!(
            elapsed_ms < 2500,
            "1600x900 1D 纵向匹配严禁退化为大 2D FFT 卡死, elapsed={elapsed_ms}ms"
        );
    }
}

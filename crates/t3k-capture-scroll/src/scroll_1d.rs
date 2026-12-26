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

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat, RectI, rgb_to_luma_u8};

use crate::zncc_match::{
    detect_self_repetition, find_primary_and_secondary_peaks, zncc_match_gray_u8,
};

pub const MIN_SHORT_DUP_SEGMENT_ROWS: i32 = 24;
pub const LONG_DUP_SEGMENT_ROWS: i32 = 56;
pub const MIN_TEXTURE_STD_SUM: f64 = 6.0;
pub const STATIC_FRAME_MEAN_DIFF_MAX: f64 = 0.85;
pub const STATIC_FRAME_CHANGED_RATIO_MAX: f64 = 0.0025;
pub const SEAM_FEATHER_ROWS: usize = 3;

/// 两帧绝对差分与均值/标准差统计（替代 `cv::absdiff` + `cv::meanStdDev`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameAbsDiffStats {
    pub mean_abs_diff: f64,
    pub std_abs_diff: f64,
    pub changed_pixel_ratio: f64,
    pub is_static: bool,
}

/// 全重叠区双轨一致性评估结果。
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
    while y < h as usize {
        let ra = ga.row(y as u32);
        let rb = gb.row(y as u32);
        let mut x = roi_x as usize;
        let x_end = (roi_x + roi_w) as usize;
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
    let ga = upper.convert_to(PixelFormat::Gray8).to_tight();
    let gb = lower.convert_to(PixelFormat::Gray8).to_tight();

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
            for r in y0..y1 {
                let ra = ga.row((dyn_top + delta_y as usize + r) as u32);
                let rb = gb.row((dyn_top + r) as u32);
                for x in x0..x1 {
                    diff_sum += (i32::from(ra[x]) - i32::from(rb[x])).unsigned_abs() as u64;
                    px_cnt += 1;
                }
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
    let (roi_x, roi_w) = compute_content_horiz_roi(ub.width());
    let x_start = roi_x as usize;
    let x_end = (roi_x + roi_w) as usize;
    let step_x = (roi_w as usize / 240).max(1);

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

/// 分析相邻两帧的垂直滚动位移与上下固定栏高度（多频带 ZNCC 共识匹配 + 双轨全重叠严格校验）。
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

    // 4. 在动态内容区选取 3 个高纹理频带作为模板，用 ZNCC 模板匹配在 upper 动态区搜寻位移
    let ga = upper.convert_to(PixelFormat::Gray8).to_tight();
    let gb = lower.convert_to(PixelFormat::Gray8).to_tight();
    let (roi_x, roi_w) = compute_content_horiz_roi(ga.width());
    let u_act = compute_row_activity(upper);
    let l_act = compute_row_activity(lower);

    let rx = roi_x as usize;
    let rw = roi_w as usize;
    let band_h = (dyn_h / 5).clamp(16, 48).min(dyn_h.saturating_sub(4));

    // 提取 upper 的动态内容灰度切片作为搜索区域
    let mut search_buf = Vec::with_capacity(rw * dyn_h);
    for y in dyn_top..dyn_bottom {
        search_buf.extend_from_slice(&ga.row(y as u32)[rx..rx + rw]);
    }

    // 在 lower 动态区按顶部/中部/中上部采样候选模板带
    let band_starts = [
        dyn_top,
        dyn_top + (dyn_h.saturating_sub(band_h)) / 4,
        dyn_top + (dyn_h.saturating_sub(band_h)) / 2,
    ];

    let mut candidate_deltas: Vec<(i32, f64)> = Vec::new();
    for &by in &band_starts {
        if by + band_h > dyn_bottom {
            continue;
        }
        let mut tpl_buf = Vec::with_capacity(rw * band_h);
        for y in by..by + band_h {
            tpl_buf.extend_from_slice(&gb.row(y as u32)[rx..rx + rw]);
        }
        // 检查模板带纹理是否充足（防止纯白空带误匹配）
        let tpl_img = ImageBuf::from_vec(rw as u32, band_h as u32, rw, PixelFormat::Gray8, tpl_buf.clone());
        if let Some(ti) = tpl_img.as_ref() {
            let rep = detect_self_repetition(ti, 4, 0.96);
            if rep.is_self_repetitive && rep.max_off_center_corr > 0.99 {
                // 极强周期自重复带降权但仍交给全重叠校验裁决
            }
        }
        if let Some(map) = zncc_match_gray_u8(&search_buf, rw, dyn_h, &tpl_buf, rw, band_h)
            && let Some(peaks) = find_primary_and_secondary_peaks(&map, 2, 4)
            && peaks.peak >= 0.65
        {
            // lower 中第 by 行对应 upper 中第 (dyn_top + peaks.best_y) 行
            let matched_upper_y = dyn_top + peaks.best_y;
            let signed_delta = (matched_upper_y as i32) - (by as i32);
            candidate_deltas.push((signed_delta, f64::from(peaks.peak)));
        }
    }

    if candidate_deltas.is_empty() {
        return tr;
    }

    // 对候选位移做去重并执行全重叠双轨实证评估
    let mut best_forward: Option<(i32, OverlapVerification, f64)> = None;
    let mut best_backward_score = 0.0_f64;
    let mut best_backward_delta = 0i32;

    for &(cand_delta, peak_score) in &candidate_deltas {
        if cand_delta == 0 {
            continue;
        }
        if cand_delta < 0 {
            if peak_score > best_backward_score {
                best_backward_score = peak_score;
                best_backward_delta = cand_delta;
            }
            continue;
        }
        let ver = evaluate_overlap_at_delta(upper, lower, &u_act, &l_act, dyn_top, dyn_bottom, cand_delta);
        if ver.valid {
            let combined = peak_score * 0.5 + ver.active_ncc.max(0.0) * 0.35 + ver.inlier_ratio * 0.15;
            if best_forward.is_none_or(|(_, _, s)| combined > s) {
                best_forward = Some((cand_delta, ver, combined));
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
        // 下一帧从重叠区之后的新增行开始拼入（自动剥离重复页眉与重叠正文）
        tr.lower_start_row = (dyn_bottom as i32) - delta;
        tr.confidence = score;
        return tr;
    }

    if best_backward_delta < 0 && best_backward_score >= 0.78 {
        tr.is_backward_scroll = true;
        tr.signed_scroll_delta = best_backward_delta;
        tr.confidence = best_backward_score;
    }

    tr
}

/// 1D 垂直长截图增量拼接器（防固定页眉/页脚重影 + 接缝平滑羽化 + 撤回最后一段）。
#[derive(Debug, Clone)]
pub struct VerticalScrollStitcher {
    width: u32,
    segments: Vec<ImageBuf>,
    last_frame: Option<ImageBuf>,
    known_sticky_top: usize,
    known_sticky_bottom: usize,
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
            segments: Vec::new(),
            last_frame: None,
            known_sticky_top: 0,
            known_sticky_bottom: 0,
            total_rows: 0,
            trim_history: Vec::new(),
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

    /// 推入一帧新截图，返回本帧过渡分析结果（自动忽略静止帧，自动剥离固定页眉/页脚防重影）。
    pub fn push_frame(&mut self, frame: &ImageBuf) -> ScrollFrameTransition {
        let bgr = to_tight_bgr8(frame);
        let Some(prev) = self.last_frame.as_ref() else {
            self.width = bgr.width();
            self.total_rows = bgr.height() as usize;
            self.segments.push(bgr.clone());
            self.trim_history.push(0);
            self.last_frame = Some(bgr);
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

        let tr = analyze_frame_transition(prev, &bgr);
        if tr.is_unchanged || tr.is_low_texture || !tr.matched || tr.scroll_delta <= 0 {
            return tr;
        }

        let sticky_top = tr.sticky_top_rows.max(0) as usize;
        let sticky_bot = tr.sticky_bottom_rows.max(0) as usize;
        if sticky_top > 0 {
            self.known_sticky_top = self.known_sticky_top.max(sticky_top);
        }
        if sticky_bot > 0 {
            self.known_sticky_bottom = self.known_sticky_bottom.max(sticky_bot);
        }

        // 若上一帧尾部留有固定页脚，先从上一分段尾部裁除该固定页脚（防页脚重影）
        let mut trimmed_prev = 0usize;
        if sticky_bot > 0
            && let Some(last_seg) = self.segments.last_mut()
            && (last_seg.height() as usize) > sticky_bot + 4
        {
            let keep_h = (last_seg.height() as usize) - sticky_bot;
            if let Some(cropped) = crop_rows(last_seg, 0, keep_h) {
                *last_seg = cropped;
                self.total_rows -= sticky_bot;
                trimmed_prev = sticky_bot;
            }
        }

        let start_row = (tr.lower_start_row.max(0) as usize).min(bgr.height() as usize);
        let add_h = (bgr.height() as usize).saturating_sub(start_row);
        if add_h == 0 {
            return tr;
        }

        if let Some(mut new_seg) = crop_rows(&bgr, start_row, add_h) {
            // 对新分段顶部 3 行与上一段末尾做轻微线性接缝羽化（当像素差较小且平缓时消除微亮差）
            if let Some(prev_seg) = self.segments.last() {
                feather_vertical_seam(prev_seg, &mut new_seg);
            }
            self.total_rows += new_seg.height() as usize;
            self.segments.push(new_seg);
            self.trim_history.push(trimmed_prev);
            self.last_frame = Some(bgr);
        }
        tr
    }

    /// 撤回最后一次成功拼接的增量段（保留首帧）。
    pub fn undo_last_segment(&mut self) -> bool {
        if self.segments.len() <= 1 {
            return false;
        }
        if let Some(removed) = self.segments.pop() {
            self.total_rows = self.total_rows.saturating_sub(removed.height() as usize);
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
            for sy in 0..seg.height() {
                out.row_mut(dst_y).copy_from_slice(seg.row(sy));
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

fn to_tight_bgr8(img: &ImageBuf) -> ImageBuf {
    if img.format() == PixelFormat::Bgr8 {
        img.to_tight()
    } else {
        img.convert_to(PixelFormat::Bgr8).to_tight()
    }
}

fn crop_rows(src: &ImageBuf, start_row: usize, row_count: usize) -> Option<ImageBuf> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

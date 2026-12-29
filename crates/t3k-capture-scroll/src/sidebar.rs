//! 纵向长截图固定左右侧边栏检测与无痕抑制原语（1:1 对齐 `main:src/capture/{ScrollCaptureStorage.h,ScrollCapturePan.cpp}`）。
//!
//! 职责：
//! 1. `sample_dominant_region_color`：16x16x16 色彩直方图众数桶均值采样（免疫文字/图标/头像污染）；
//! 2. `detect_vertical_divider_cols`：识别紧贴正文边界的 1~2px 竖直分隔线；
//! 3. `detect_static_horizontal_margins`：双帧列运动能量评估 + 3 列盒式平滑 + 桥接 + 正文纯色内边距回缩 + 独立底色/分隔线防误伤门禁 + 45% 主正文安全宽度护盾；
//! 4. `suppress_sidebars_in_patch`：保留 1~2px 竖分隔线、以主背景色无缝延续静栏，并在首帧交界处做 10px 柔顺垂直过渡。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};

pub const STATIC_SIDEBAR_MIN_ROWS: usize = 28;
pub const STATIC_SIDEBAR_MIN_FRAME_WIDTH: usize = 160;
pub const STATIC_LEFT_MIN_COLS: usize = 6;
pub const STATIC_LEFT_MAX_PCT: usize = 32;
pub const STATIC_RIGHT_MIN_COLS: usize = 4;
pub const STATIC_RIGHT_MAX_PCT: usize = 25;
pub const STATIC_COL_MIN_MOTION_MAD: f64 = 2.2;
pub const STATIC_COL_MAX_MAD: f64 = 1.8;
pub const STATIC_COL_MIN_STATIC_FRAC: f64 = 0.90;
pub const STATIC_COL_PIXEL_MAX_L1: i32 = 9;
pub const STATIC_SIDEBAR_BG_DIFF_L1: i32 = 18;
pub const STATIC_DIVIDER_EDGE_L1: i32 = 12;
pub const SIDEBAR_BLEND_ROWS: usize = 10;

/// 双帧静态左右侧边栏检测结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScrollStaticHorizontalMargins {
    pub left_cols: usize,
    pub left_divider_cols: usize,
    pub left_has_strong_evidence: bool,
    pub right_cols: usize,
    pub right_divider_cols: usize,
    pub right_has_strong_evidence: bool,
    pub dynamic_mean_diff: f64,
}

/// 侧边栏抑制参数配置（BGR 通道顺序）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SidebarSuppressionConfig {
    pub left_cols: usize,
    pub left_divider_cols: usize,
    pub left_bg_bgr: Option<[u8; 3]>,
    pub right_cols: usize,
    pub right_divider_cols: usize,
    pub right_bg_bgr: Option<[u8; 3]>,
}

#[inline]
fn bgr_l1(a: [u8; 3], b: [u8; 3]) -> i32 {
    (i32::from(a[0]) - i32::from(b[0])).abs()
        + (i32::from(a[1]) - i32::from(b[1])).abs()
        + (i32::from(a[2]) - i32::from(b[2])).abs()
}

fn to_tight_bgr8(img: &ImageBuf) -> ImageBuf {
    if img.format() == PixelFormat::Bgr8 {
        img.to_tight()
    } else {
        img.convert_to(PixelFormat::Bgr8).to_tight()
    }
}

/// 稳健采样指定区域主背景色（16x16x16 色彩直方图众数桶均值，返回 BGR8）。
pub fn sample_dominant_region_color(img: &ImageBuf, roi: RectI) -> Option<[u8; 3]> {
    let bgr = to_tight_bgr8(img);
    let w = bgr.width() as i32;
    let h = bgr.height() as i32;
    if w <= 0 || h <= 0 {
        return None;
    }
    let x0 = roi.left.clamp(0, w);
    let y0 = roi.top.clamp(0, h);
    let x1 = roi.right.clamp(x0, w);
    let y1 = roi.bottom.clamp(y0, h);
    let rw = (x1 - x0) as usize;
    let rh = (y1 - y0) as usize;
    if rw == 0 || rh == 0 {
        return None;
    }

    const BINS: usize = 16 * 16 * 16;
    let mut counts = vec![0u32; BINS];
    let mut sum_b = vec![0u64; BINS];
    let mut sum_g = vec![0u64; BINS];
    let mut sum_r = vec![0u64; BINS];

    let step_y = (rh / 180).max(1);
    let step_x = (rw / 80).max(1);
    let mut best_count = 0u32;
    let mut best_bin = 0usize;

    let mut y = y0 as usize;
    let y_end = y1 as usize;
    let x_start = x0 as usize;
    let x_end = x1 as usize;
    while y < y_end {
        let row = bgr.row(y as u32);
        let mut x = x_start;
        while x < x_end {
            let off = x * 3;
            let b = row[off];
            let g = row[off + 1];
            let r = row[off + 2];
            let bin = (((b >> 4) as usize) << 8) | (((g >> 4) as usize) << 4) | ((r >> 4) as usize);
            let c = counts[bin].saturating_add(1);
            counts[bin] = c;
            sum_b[bin] += u64::from(b);
            sum_g[bin] += u64::from(g);
            sum_r[bin] += u64::from(r);
            if c > best_count {
                best_count = c;
                best_bin = bin;
            }
            x += step_x;
        }
        y += step_y;
    }

    if best_count == 0 {
        return None;
    }
    let denom = u64::from(best_count);
    Some([
        (sum_b[best_bin] / denom) as u8,
        (sum_g[best_bin] / denom) as u8,
        (sum_r[best_bin] / denom) as u8,
    ])
}

/// 识别紧贴正文边界的 1~2px 竖直分隔线（连续纵向颜色均一且颜色异于侧栏主底色）。
pub fn detect_vertical_divider_cols(
    img: &ImageBuf,
    dyn_top: usize,
    dyn_bottom: usize,
    edge_cols: usize,
    is_left: bool,
    sidebar_bg: [u8; 3],
) -> usize {
    let bgr = to_tight_bgr8(img);
    let cols = bgr.width() as usize;
    let rows = bgr.height() as usize;
    let top = dyn_top.min(rows);
    let bot = dyn_bottom.clamp(top, rows);
    if cols == 0 || edge_cols < 4 || bot.saturating_sub(top) < 16 {
        return 0;
    }
    let step_y = ((bot - top) / 120).max(1);
    let mut div_cols = 0usize;
    let max_k = 2usize.min(edge_cols.saturating_sub(2));

    for k in 0..max_k {
        let x = if is_left {
            edge_cols.saturating_sub(1 + k)
        } else {
            cols.saturating_sub(edge_cols).saturating_add(k)
        };
        if x >= cols {
            break;
        }
        let mut sum_b = 0.0_f64;
        let mut sum_g = 0.0_f64;
        let mut sum_r = 0.0_f64;
        let mut cnt = 0usize;
        let mut y = top;
        while y < bot {
            let row = bgr.row(y as u32);
            let off = x * 3;
            sum_b += f64::from(row[off]);
            sum_g += f64::from(row[off + 1]);
            sum_r += f64::from(row[off + 2]);
            cnt += 1;
            y += step_y;
        }
        if cnt == 0 {
            break;
        }
        let mean_col = [
            (sum_b / cnt as f64).round().clamp(0.0, 255.0) as u8,
            (sum_g / cnt as f64).round().clamp(0.0, 255.0) as u8,
            (sum_r / cnt as f64).round().clamp(0.0, 255.0) as u8,
        ];
        let mut dev_sum = 0.0_f64;
        let mut y2 = top;
        while y2 < bot {
            let row = bgr.row(y2 as u32);
            let off = x * 3;
            dev_sum += f64::from(bgr_l1([row[off], row[off + 1], row[off + 2]], mean_col)) / 3.0;
            y2 += step_y;
        }
        let col_uniform_mad = dev_sum / (cnt as f64);
        let diff_from_sidebar = bgr_l1(mean_col, sidebar_bg);
        if col_uniform_mad <= 4.5 && diff_from_sidebar >= STATIC_DIVIDER_EDGE_L1 {
            div_cols += 1;
        } else {
            break;
        }
    }
    div_cols
}

fn compute_roi_channel_std_sum(bgr: &ImageBuf, roi: RectI) -> f64 {
    let w = bgr.width() as i32;
    let h = bgr.height() as i32;
    let x0 = roi.left.clamp(0, w) as usize;
    let y0 = roi.top.clamp(0, h) as usize;
    let x1 = roi.right.clamp(x0 as i32, w) as usize;
    let y1 = roi.bottom.clamp(y0 as i32, h) as usize;
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let step_x = ((x1 - x0) / 80).max(1);
    let step_y = ((y1 - y0) / 160).max(1);
    let mut sum = [0.0_f64; 3];
    let mut sq = [0.0_f64; 3];
    let mut n = 0.0_f64;

    let mut y = y0;
    while y < y1 {
        let row = bgr.row(y as u32);
        let mut x = x0;
        while x < x1 {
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
    let mut out = 0.0;
    for c in 0..3 {
        let mean = sum[c] / n;
        out += (sq[c] / n - mean * mean).max(0.0).sqrt();
    }
    out
}

/// 检测双帧左右静态固定侧边栏与紧邻竖直分隔线（1:1 复刻 `main:ScrollCapture::detectStaticHorizontalMargins`）。
pub fn detect_static_horizontal_margins(
    upper: &ImageBuf,
    lower: &ImageBuf,
    sticky_top: usize,
    sticky_bottom: usize,
) -> ScrollStaticHorizontalMargins {
    let mut out = ScrollStaticHorizontalMargins::default();
    if upper.width() != lower.width() {
        return out;
    }
    let ub = to_tight_bgr8(upper);
    let lb = to_tight_bgr8(lower);
    let cols = ub.width() as usize;
    let ref_h = (ub.height().min(lb.height())) as usize;
    if cols < STATIC_SIDEBAR_MIN_FRAME_WIDTH || ref_h < STATIC_SIDEBAR_MIN_ROWS {
        return out;
    }

    let dyn_top = sticky_top.min(ref_h);
    let dyn_bottom = ref_h.saturating_sub(sticky_bottom).max(dyn_top);
    let dyn_h = dyn_bottom.saturating_sub(dyn_top);
    if dyn_h < STATIC_SIDEBAR_MIN_ROWS {
        return out;
    }

    let u_row_base = (ub.height() as usize) - ref_h;
    let row_step = (dyn_h / 200).max(1);

    let mut sum_mad = vec![0.0_f64; cols];
    let mut static_cnt = vec![0usize; cols];
    let mut sum_vgrad = vec![0.0_f64; cols];
    let mut sum_b = vec![0.0_f64; cols];
    let mut sum_g = vec![0.0_f64; cols];
    let mut sum_r = vec![0.0_f64; cols];
    let mut sample_rows = 0usize;

    let mut y = dyn_top;
    while y < dyn_bottom {
        let uy = u_row_base + y;
        let uy_prev = u_row_base + y.saturating_sub(1).max(dyn_top);
        let u_row = ub.row(uy as u32);
        let u_prev = ub.row(uy_prev as u32);
        let l_row = lb.row(y as u32);
        for x in 0..cols {
            let off = x * 3;
            let up = [u_row[off], u_row[off + 1], u_row[off + 2]];
            let lp = [l_row[off], l_row[off + 1], l_row[off + 2]];
            let upp = [u_prev[off], u_prev[off + 1], u_prev[off + 2]];
            let l1 = bgr_l1(up, lp);
            sum_mad[x] += f64::from(l1) / 3.0;
            if l1 <= STATIC_COL_PIXEL_MAX_L1 {
                static_cnt[x] += 1;
            }
            sum_vgrad[x] += f64::from(bgr_l1(up, upp)) / 3.0;
            sum_b[x] += f64::from(up[0]);
            sum_g[x] += f64::from(up[1]);
            sum_r[x] += f64::from(up[2]);
        }
        sample_rows += 1;
        y += row_step;
    }
    if sample_rows == 0 {
        return out;
    }

    let sr_f = sample_rows as f64;
    let mut col_mad = vec![0.0_f64; cols];
    let mut col_static_frac = vec![0.0_f64; cols];
    let mut col_vert_grad = vec![0.0_f64; cols];
    let mut col_mean_color = vec![[0u8; 3]; cols];

    for x in 0..cols {
        col_mad[x] = sum_mad[x] / sr_f;
        col_static_frac[x] = (static_cnt[x] as f64) / sr_f;
        col_vert_grad[x] = sum_vgrad[x] / sr_f;
        col_mean_color[x] = [
            (sum_b[x] / sr_f).round().clamp(0.0, 255.0) as u8,
            (sum_g[x] / sr_f).round().clamp(0.0, 255.0) as u8,
            (sum_r[x] / sr_f).round().clamp(0.0, 255.0) as u8,
        ];
    }

    let mut sorted_mad = col_mad.clone();
    sorted_mad.sort_by(|a, b| a.total_cmp(b));
    let top_start = (sorted_mad.len() * 65) / 100;
    let top_cnt = sorted_mad.len().saturating_sub(top_start).max(1);
    let content_motion_mad = sorted_mad[top_start..].iter().sum::<f64>() / (top_cnt as f64);
    out.dynamic_mean_diff = content_motion_mad;
    if content_motion_mad < STATIC_COL_MIN_MOTION_MAD {
        return out;
    }

    let mut smooth_mad = vec![0.0_f64; cols];
    for (x, slot) in smooth_mad.iter_mut().enumerate() {
        let x0 = x.saturating_sub(1);
        let x1 = (x + 1).min(cols - 1);
        let s: f64 = col_mad[x0..=x1].iter().sum();
        *slot = s / ((x1 - x0 + 1) as f64);
    }

    let static_mad_thresh = STATIC_COL_MAX_MAD.min(content_motion_mad * 0.14);
    let is_static_col = |x: usize| -> bool {
        smooth_mad[x] <= static_mad_thresh && col_static_frac[x] >= STATIC_COL_MIN_STATIC_FRAC
    };

    let body_probe_x = (cols / 3) as i32;
    let body_probe_w = ((cols * 45) / 100).max(16).min(cols - cols / 3) as i32;
    let body_bg = sample_dominant_region_color(
        &ub,
        RectI::from_xywh(
            body_probe_x,
            (u_row_base + dyn_top) as i32,
            body_probe_w,
            dyn_h as i32,
        ),
    )
    .unwrap_or([255, 255, 255]);

    let scan_side = |is_left: bool, max_cols: usize, min_cols: usize| -> (usize, usize, bool) {
        let mut raw_span = 0usize;
        let mut bridges_used = 0usize;
        let mut d = 0usize;
        while d < max_cols {
            let x = if is_left { d } else { cols - 1 - d };
            if is_static_col(x) {
                raw_span = d + 1;
                d += 1;
                continue;
            }
            if bridges_used >= 1 || raw_span < 4 {
                break;
            }
            let mut bridge = 0usize;
            while bridge < 3 && (d + bridge) < max_cols {
                let bx = if is_left {
                    d + bridge
                } else {
                    cols - 1 - (d + bridge)
                };
                if is_static_col(bx) {
                    break;
                }
                bridge += 1;
            }
            let mut confirm = 0usize;
            let k_end = max_cols.min(d + bridge + 5);
            for k in (d + bridge)..k_end {
                let kx = if is_left { k } else { cols - 1 - k };
                if is_static_col(kx) {
                    confirm += 1;
                }
            }
            if bridge <= 2 && confirm >= 4 {
                bridges_used += 1;
                d += bridge;
                continue;
            }
            break;
        }
        if raw_span < min_cols {
            return (0, 0, false);
        }

        // 回缩剥离紧邻正文区、与正文底色一致且无竖线/纹理的正文纯色内边距
        let mut trimmed = raw_span;
        while trimmed > 0 {
            let x = if is_left { trimmed - 1 } else { cols - trimmed };
            let bg_diff = bgr_l1(col_mean_color[x], body_bg);
            let neighbor_x = if is_left {
                (x + 1).min(cols - 1)
            } else {
                x.saturating_sub(1)
            };
            let edge_jump = bgr_l1(col_mean_color[x], col_mean_color[neighbor_x]);
            if bg_diff < 12 && col_vert_grad[x] < 1.5 && edge_jump < 10 {
                trimmed -= 1;
            } else {
                break;
            }
        }
        if trimmed < min_cols {
            return (0, 0, false);
        }

        let side_roi = if is_left {
            RectI::from_xywh(0, (u_row_base + dyn_top) as i32, trimmed as i32, dyn_h as i32)
        } else {
            RectI::from_xywh(
                (cols - trimmed) as i32,
                (u_row_base + dyn_top) as i32,
                trimmed as i32,
                dyn_h as i32,
            )
        };
        let Some(side_bg) = sample_dominant_region_color(&ub, side_roi) else {
            return (0, 0, false);
        };
        let divider_cols = detect_vertical_divider_cols(
            &ub,
            u_row_base + dyn_top,
            u_row_base + dyn_bottom,
            trimmed,
            is_left,
            side_bg,
        );
        let bg_dist_to_body = bgr_l1(side_bg, body_bg);
        let side_std_sum = compute_roi_channel_std_sum(&ub, side_roi);

        let has_independent_bg = bg_dist_to_body >= STATIC_SIDEBAR_BG_DIFF_L1;
        let has_clear_divider = divider_cols > 0;
        if !has_independent_bg && !has_clear_divider {
            return (0, 0, false);
        }
        if !has_clear_divider && side_std_sum < 3.0 && trimmed < 8 {
            return (0, 0, false);
        }
        (trimmed, divider_cols, has_independent_bg || has_clear_divider)
    };

    let max_left = (cols * STATIC_LEFT_MAX_PCT) / 100;
    let max_right = (cols * STATIC_RIGHT_MAX_PCT) / 100;
    let (lc, ld, ls) = scan_side(true, max_left, STATIC_LEFT_MIN_COLS);
    let (rc, rd, rs) = scan_side(false, max_right, STATIC_RIGHT_MIN_COLS);
    out.left_cols = lc;
    out.left_divider_cols = ld;
    out.left_has_strong_evidence = ls;
    out.right_cols = rc;
    out.right_divider_cols = rd;
    out.right_has_strong_evidence = rs;

    // 安全宽度护盾：主动态正文区宽度 >= max(120, 45% 屏宽)
    let min_dyn_w = 120usize.max((cols * 45) / 100);
    if cols.saturating_sub(out.left_cols + out.right_cols) < min_dyn_w {
        if out.left_cols > 0 && out.right_cols > 0 {
            if out.left_has_strong_evidence && !out.right_has_strong_evidence {
                out.right_cols = 0;
                out.right_divider_cols = 0;
            } else {
                out.left_cols = 0;
                out.left_divider_cols = 0;
            }
        }
        if cols.saturating_sub(out.left_cols + out.right_cols) < min_dyn_w {
            out.left_cols = 0;
            out.left_divider_cols = 0;
            out.left_has_strong_evidence = false;
            out.right_cols = 0;
            out.right_divider_cols = 0;
            out.right_has_strong_evidence = false;
        }
    }

    out
}

/// 无痕侧边栏抑制（原地作用于 `Bgr8` 分段）：
/// 保留紧贴正文边界的 1~2px 竖直分隔线，将静栏内部以稳健主背景色无缝延续，
/// 并在首帧交界处执行 `SIDEBAR_BLEND_ROWS` (10px) 柔顺垂直过渡，消除重复平铺的脏侧栏文字。
pub fn suppress_sidebars_in_patch(
    segment: &mut ImageBuf,
    cfg: &SidebarSuppressionConfig,
    top_boundary_row: Option<&[u8]>,
    bottom_boundary_row: Option<&[u8]>,
) {
    if segment.format() != PixelFormat::Bgr8 || segment.width() == 0 || segment.height() == 0 {
        return;
    }
    let cols = segment.width() as usize;
    let rows = segment.height() as usize;
    let blend_rows = SIDEBAR_BLEND_ROWS.min(rows);
    let expected_row_len = cols * 3;

    let suppress_range = |seg: &mut ImageBuf, x0: usize, x1: usize, bg_col: [u8; 3]| {
        let x0 = x0.min(cols);
        let x1 = x1.clamp(x0, cols);
        if x1 <= x0 {
            return;
        }
        for y in 0..rows {
            let dst = seg.row_mut(y as u32);
            for x in x0..x1 {
                let off = x * 3;
                dst[off..off + 3].copy_from_slice(&bg_col);
            }
        }
        if let Some(seed) = top_boundary_row
            && seed.len() >= expected_row_len
        {
            for y in 0..blend_rows {
                let t = (y + 1) as f32 / (blend_rows + 1) as f32;
                let inv_t = 1.0 - t;
                let dst = seg.row_mut(y as u32);
                for x in x0..x1 {
                    let off = x * 3;
                    for c in 0..3 {
                        let v = f32::from(seed[off + c]) * inv_t + f32::from(bg_col[c]) * t;
                        dst[off + c] = v.round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        if let Some(seed) = bottom_boundary_row
            && seed.len() >= expected_row_len
        {
            for i in 0..blend_rows {
                let y = rows - blend_rows + i;
                let t = (i + 1) as f32 / (blend_rows + 1) as f32;
                let inv_t = 1.0 - t;
                let dst = seg.row_mut(y as u32);
                for x in x0..x1 {
                    let off = x * 3;
                    for c in 0..3 {
                        let v = f32::from(bg_col[c]) * inv_t + f32::from(seed[off + c]) * t;
                        dst[off + c] = v.round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    };

    if cfg.left_cols >= STATIC_LEFT_MIN_COLS
        && let Some(left_bg) = cfg.left_bg_bgr
    {
        let keep_div = cfg.left_divider_cols.min(2).min(cfg.left_cols.saturating_sub(1));
        suppress_range(segment, 0, cfg.left_cols.saturating_sub(keep_div), left_bg);
    }
    if cfg.right_cols >= STATIC_RIGHT_MIN_COLS
        && let Some(right_bg) = cfg.right_bg_bgr
    {
        let keep_div = cfg.right_divider_cols.min(2).min(cfg.right_cols.saturating_sub(1));
        let start_x = cols.saturating_sub(cfg.right_cols).saturating_add(keep_div);
        suppress_range(segment, start_x, cols, right_bg);
    }
}

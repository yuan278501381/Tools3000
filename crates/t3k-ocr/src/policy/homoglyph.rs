//! Issue `#491` 原图墨迹基线物理实证 `_` vs `-` 纠偏、表格线剥离与众数背景色 `BORDER_CONSTANT` 补边策略（SSOT）。
//!
//! 职责：
//! 1. `pad_image_for_windows_ocr`：通过 32-bin 滑动众数窗口估计内部纯背景色，边缘存在 1px 单元格边框线或窄条时
//!    强制采用 `BORDER_CONSTANT(bg_color)` 留白，杜绝 `BORDER_REPLICATE` 将 Excel 边框拉成 12px 粗黑杠；
//! 2. `measure_glyph_vertical_centroid_norm`：自适应明暗对比阈值 + 贯穿单元格顶/底表格横线屏蔽 + 左右邻字墨迹边界校准
//!    + 薄横线连续水平游程提取，输出归一化垂直质心 `y_norm`（`>= 0.72` 判为 `_`，否则 `-`）；
//! 3. `correct_line_ascii_homoglyphs`：在严格 `[A-Za-z0-9]` 紧邻夹击锚点下，将 `一 / — / ― / – / － / ー` 还原为 `-` 或 `_`，
//!    数字夹击下将全角 `。 / ： / ，` 还原为 `. / : / ,`，保证中文语境 0 误杀与 `char_boxes` 1:1 码点对齐。

use crate::types::{OcrImage, OcrResult, PixelRect, build_proportional_char_boxes};

/// 下划线 `_` 与连字符 `-` 的归一化垂直质心分界阈值。
pub const UNDERSCORE_CENTROID_THRESHOLD: f32 = 0.72;
/// 前景墨迹最小色差下限。
pub const MIN_INK_CONTRAST_DELTA: i32 = 18;
/// 边缘存在边框线/笔画的色差判定阈值。
pub const EDGE_BORDER_DIFF_THRESHOLD: i32 = 12;

/// 同形字纠偏统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HomoglyphCorrectionStats {
    pub dash_to_hyphen_count: usize,
    pub dash_to_underscore_count: usize,
    pub punct_normalized_count: usize,
}

impl HomoglyphCorrectionStats {
    #[inline]
    pub const fn total_corrected(&self) -> usize {
        self.dash_to_hyphen_count + self.dash_to_underscore_count + self.punct_normalized_count
    }

    pub fn accumulate(&mut self, other: &Self) {
        self.dash_to_hyphen_count += other.dash_to_hyphen_count;
        self.dash_to_underscore_count += other.dash_to_underscore_count;
        self.punct_normalized_count += other.punct_normalized_count;
    }
}

/// 区域背景色众数采样结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampledBackground {
    pub color: [u8; 4],
    pub dominance: f32,
    pub valid: bool,
}

impl Default for SampledBackground {
    fn default() -> Self {
        Self {
            color: [255, 255, 255, 255],
            dominance: 0.0,
            valid: false,
        }
    }
}

/// 留白结果（包含填充后的图像及是否走 `BORDER_CONSTANT` 众数背景色）。
#[derive(Debug, Clone)]
pub struct PaddedWindowsOcrImage {
    pub image: OcrImage,
    pub used_constant_border: bool,
    pub sampled_bg: SampledBackground,
}

#[inline]
fn is_horizontal_dash_homoglyph(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}' | '\u{2014}' | '\u{2015}' | '\u{2013}' | '\u{FF0D}' | '\u{30FC}'
    )
}

#[inline]
fn is_code_segment_member(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || is_horizontal_dash_homoglyph(ch)
        || matches!(ch, '-' | '_' | '.' | '/' | ':')
}

#[inline]
fn normalize_digit_flanked_punct(ch: char) -> Option<char> {
    match ch {
        '\u{3002}' => Some('.'),
        '\u{FF1A}' => Some(':'),
        '\u{FF0C}' => Some(','),
        _ => None,
    }
}

#[inline]
fn pixel_luma(px: &[u8], ch: usize) -> i32 {
    if ch == 1 {
        px[0] as i32
    } else {
        (29 * (px[0] as i32) + 150 * (px[1] as i32) + 77 * (px[2] as i32)) >> 8
    }
}

#[inline]
fn max_channel_diff(px: &[u8], bg: &[u8; 4], ch: usize) -> i32 {
    let cmp = if ch >= 3 { 3 } else { 1 };
    let mut best = 0i32;
    for c in 0..cmp {
        let d = (px[c] as i32 - bg[c] as i32).abs();
        if d > best {
            best = d;
        }
    }
    best
}

fn median_i32(vals: &mut [i32]) -> i32 {
    if vals.is_empty() {
        return 0;
    }
    let mid = vals.len() / 2;
    vals.select_nth_unstable(mid);
    vals[mid]
}

/// 通过 32-bin 滑动众数窗口与逐通道中位数提取区域纯正画布背景色（抗文字与边框污染）。
pub fn estimate_region_background_color(
    img: &OcrImage,
    roi: PixelRect,
    max_samples_x: u32,
    max_samples_y: u32,
) -> SampledBackground {
    let mut out = SampledBackground::default();
    if img.is_empty() {
        return out;
    }
    let clamped = roi.clamp_to_bounds(img.width as i32, img.height as i32);
    if clamped.is_empty() {
        return out;
    }
    let ch = img.channels();
    let step_x = ((clamped.width as u32) / max_samples_x.max(1)).max(1);
    let step_y = ((clamped.height as u32) / max_samples_y.max(1)).max(1);

    let mut samples: Vec<(i32, [u8; 4])> = Vec::new();
    let mut hist = [0u32; 32];

    let mut y = clamped.y as u32;
    let y_end = clamped.bottom() as u32;
    let x_end = clamped.right() as u32;
    while y < y_end {
        let row = img.row(y);
        let mut x = clamped.x as u32;
        while x < x_end {
            let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
            let luma = pixel_luma(px, ch);
            let mut val = [0u8, 0, 0, 255];
            val[..ch].copy_from_slice(px);
            samples.push((luma, val));
            let bin = ((luma >> 3).clamp(0, 31)) as usize;
            hist[bin] += 1;
            x += step_x;
        }
        y += step_y;
    }
    if samples.is_empty() {
        return out;
    }

    let mut best_bin = 0usize;
    let mut best_win = 0u32;
    for b in 0..32 {
        let mut win = hist[b];
        if b > 0 {
            win += hist[b - 1];
        }
        if b + 1 < 32 {
            win += hist[b + 1];
        }
        if win > best_win {
            best_win = win;
            best_bin = b;
        }
    }

    let center_luma = (best_bin as i32) * 8 + 4;
    let mut chan_vals: [Vec<i32>; 4] = Default::default();
    for &(luma, val) in &samples {
        if (luma - center_luma).abs() <= 14 {
            for c in 0..ch {
                chan_vals[c].push(val[c] as i32);
            }
        }
    }
    if chan_vals[0].is_empty() {
        for &(_, val) in &samples {
            for c in 0..ch {
                chan_vals[c].push(val[c] as i32);
            }
        }
    }
    for c in 0..ch {
        out.color[c] = median_i32(&mut chan_vals[c]).clamp(0, 255) as u8;
    }
    out.dominance = (best_win as f32) / (samples.len() as f32);
    out.valid = true;
    out
}

/// 针对 `Windows.Media.Ocr` 的自适应内部众数底色静默留白（`BORDER_CONSTANT` vs `BORDER_REPLICATE`）。
pub fn pad_image_for_windows_ocr(src: &OcrImage, border_pad: u32) -> PaddedWindowsOcrImage {
    if src.is_empty() || border_pad == 0 {
        return PaddedWindowsOcrImage {
            image: src.clone(),
            used_constant_border: false,
            sampled_bg: SampledBackground::default(),
        };
    }

    let ch = src.channels();
    let inset_x = if src.width >= 12 {
        3
    } else if src.width >= 6 {
        1
    } else {
        0
    };
    let inset_y = if src.height >= 12 {
        3
    } else if src.height >= 6 {
        1
    } else {
        0
    };
    let inner = PixelRect::new(
        inset_x,
        inset_y,
        (src.width as i32 - inset_x * 2).max(1),
        (src.height as i32 - inset_y * 2).max(1),
    );
    let bg = estimate_region_background_color(src, inner, 64, 32);

    let mut edge_has_border_or_stroke = false;
    if bg.valid {
        let check_h_edge = |y: u32| -> bool {
            let row = src.row(y);
            let step = (src.width / 64).max(1);
            let mut total = 0u32;
            let mut deviated = 0u32;
            let mut x = 0u32;
            while x < src.width {
                total += 1;
                let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
                if max_channel_diff(px, &bg.color, ch) >= EDGE_BORDER_DIFF_THRESHOLD {
                    deviated += 1;
                }
                x += step;
            }
            total > 0 && (deviated as f32) / (total as f32) >= 0.35
        };
        let check_v_edge = |x: u32| -> bool {
            let step = (src.height / 64).max(1);
            let mut total = 0u32;
            let mut deviated = 0u32;
            let mut y = 0u32;
            while y < src.height {
                total += 1;
                let px = src.pixel(x, y);
                if max_channel_diff(px, &bg.color, ch) >= EDGE_BORDER_DIFF_THRESHOLD {
                    deviated += 1;
                }
                y += step;
            }
            total > 0 && (deviated as f32) / (total as f32) >= 0.35
        };
        edge_has_border_or_stroke = check_h_edge(0)
            || check_h_edge(src.height - 1)
            || check_v_edge(0)
            || check_v_edge(src.width - 1);
    }

    let is_narrow_strip =
        (src.height <= 64 && src.width >= 48) || (src.width <= 64 && src.height >= 48);

    if bg.valid && (edge_has_border_or_stroke || is_narrow_strip || bg.dominance >= 0.45) {
        let padded = src
            .pad_constant(border_pad, bg.color)
            .unwrap_or_else(|| src.clone());
        PaddedWindowsOcrImage {
            image: padded,
            used_constant_border: true,
            sampled_bg: bg,
        }
    } else {
        let padded = src.pad_replicate(border_pad).unwrap_or_else(|| src.clone());
        PaddedWindowsOcrImage {
            image: padded,
            used_constant_border: false,
            sampled_bg: bg,
        }
    }
}

fn measure_ink_bounds_in_rect(
    src: &OcrImage,
    rect: PixelRect,
    bg: &[u8; 4],
    ink_thresh: i32,
    scan_top_y: i32,
    is_grid_line_row: &[bool],
) -> Option<(i32, i32)> {
    let r = rect.clamp_to_bounds(src.width as i32, src.height as i32);
    if r.is_empty() {
        return None;
    }
    let ch = src.channels();
    let mut min_y = r.bottom();
    let mut max_y = r.top() - 1;
    let mut hits = 0usize;
    for y in r.top()..r.bottom() {
        let rel = y - scan_top_y;
        if rel >= 0 && (rel as usize) < is_grid_line_row.len() && is_grid_line_row[rel as usize] {
            continue;
        }
        let row = src.row(y as u32);
        for x in r.left()..r.right() {
            let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
            if max_channel_diff(px, bg, ch) >= ink_thresh {
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                hits += 1;
            }
        }
    }
    if hits < 2 || max_y < min_y {
        None
    } else {
        Some((min_y, max_y))
    }
}

fn measure_glyph_vertical_centroid_norm_impl(
    src: &OcrImage,
    char_box: PixelRect,
    ref_top: i32,
    ref_bottom: i32,
    left_neighbor: Option<PixelRect>,
    right_neighbor: Option<PixelRect>,
) -> Option<f32> {
    if src.is_empty() || char_box.is_empty() || ref_bottom <= ref_top {
        return None;
    }
    let ch = src.channels();
    let img_w = src.width as i32;
    let img_h = src.height as i32;
    let ref_h = (ref_bottom - ref_top).max(4);

    let extra_down = ((ref_h as f32) * 0.24).round().clamp(2.0, 6.0) as i32;
    let extra_up = ((ref_h as f32) * 0.12).round().clamp(1.0, 3.0) as i32;
    let band_top = (ref_top.min(char_box.y) - extra_up).clamp(0, img_h - 1);
    let band_bottom = (ref_bottom.max(char_box.bottom()) + extra_down).clamp(band_top + 1, img_h);
    let band_h = (band_bottom - band_top) as usize;
    if band_h <= 1 {
        return None;
    }

    let char_x0 = char_box.x.clamp(0, img_w - 1);
    let char_x1 = char_box.right().clamp(char_x0 + 1, img_w);
    let char_w = char_x1 - char_x0;

    let ctx_margin_x = 24.max((ref_h * 2).max(char_w * 3));
    let span_x0 = (char_x0 - ctx_margin_x).clamp(0, img_w - 1);
    let span_x1 = (char_x1 + ctx_margin_x).clamp(span_x0 + 1, img_w);
    let span_w = span_x1 - span_x0;

    let bg = estimate_region_background_color(
        src,
        PixelRect::new(span_x0, band_top, span_w, band_h as i32),
        80,
        32,
    );
    if !bg.valid {
        return None;
    }

    // 局部色差直方图计算自适应前景墨迹阈值
    let mut diff_hist = [0u32; 256];
    let mut diff_total = 0u32;
    for y in band_top..band_bottom {
        let row = src.row(y as u32);
        for x in span_x0..span_x1 {
            let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
            let d = max_channel_diff(px, &bg.color, ch).clamp(0, 255) as usize;
            diff_hist[d] += 1;
            diff_total += 1;
        }
    }
    if diff_total == 0 {
        return None;
    }
    let percentile = |q: f64| -> i32 {
        let target = ((diff_total as f64) * q).round() as u32;
        let mut acc = 0u32;
        for (d, &cnt) in diff_hist.iter().enumerate() {
            acc += cnt;
            if acc >= target {
                return d as i32;
            }
        }
        255
    };
    let p50 = percentile(0.50);
    let p98 = percentile(0.98);
    if p98 < MIN_INK_CONTRAST_DELTA {
        return None;
    }
    let ink_thresh =
        MIN_INK_CONTRAST_DELTA.max(((p50 as f64) + ((p98 - p50) as f64) * 0.30).round() as i32);

    // Step 1: 检测并屏蔽贯通单元格的顶/底表格边框线
    let mut is_grid_line_row = vec![false; band_h];
    if span_w >= 24.max(char_w * 3) {
        let grid_thresh = 14.max((ink_thresh * 3) / 4);
        let left_ext_x1 = span_x0.max(char_x0 - 1);
        let right_ext_x0 = span_x1.min(char_x1 + 1);
        let left_ext_w = left_ext_x1 - span_x0;
        let right_ext_w = span_x1 - right_ext_x0;

        for y in band_top..band_bottom {
            let row = src.row(y as u32);
            let mut total_hits = 0i32;
            let mut left_hits = 0i32;
            let mut right_hits = 0i32;
            for x in span_x0..span_x1 {
                let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
                if max_channel_diff(px, &bg.color, ch) >= grid_thresh {
                    total_hits += 1;
                    if x < left_ext_x1 {
                        left_hits += 1;
                    }
                    if x >= right_ext_x0 {
                        right_hits += 1;
                    }
                }
            }
            let total_ratio = (total_hits as f32) / (span_w as f32);
            let left_dense = if left_ext_w >= 6 {
                (left_hits as f32) / (left_ext_w as f32) >= 0.72
            } else {
                true
            };
            let right_dense = if right_ext_w >= 6 {
                (right_hits as f32) / (right_ext_w as f32) >= 0.72
            } else {
                true
            };
            if total_ratio >= 0.80
                && left_dense
                && right_dense
                && (left_ext_w >= 6 || right_ext_w >= 6)
            {
                is_grid_line_row[(y - band_top) as usize] = true;
            }
        }
    }

    // Step 2: 左右邻字真实墨迹上下边界校准参考坐标系
    let mut eff_top = ref_top as f32;
    let mut eff_bottom = (ref_top + 1).max(ref_bottom - 1) as f32;
    {
        let mut ink_min_y = img_h;
        let mut ink_max_y = -1;
        let mut valid_nbs = 0;
        for nb in [left_neighbor, right_neighbor].into_iter().flatten() {
            if nb.is_empty() {
                continue;
            }
            let probe = PixelRect::new(nb.x, band_top, nb.width, band_h as i32);
            if let Some((ny0, ny1)) =
                measure_ink_bounds_in_rect(src, probe, &bg.color, ink_thresh, band_top, &is_grid_line_row)
            {
                let min_span = 4.max(((ref_h as f32) * 0.42).round() as i32);
                if (ny1 - ny0 + 1) >= min_span {
                    ink_min_y = ink_min_y.min(ny0);
                    ink_max_y = ink_max_y.max(ny1);
                    valid_nbs += 1;
                }
            }
        }
        let min_cal_span = 4.max(((ref_h as f32) * 0.45).round() as i32);
        if valid_nbs > 0 && ink_max_y > ink_min_y && (ink_max_y - ink_min_y + 1) >= min_cal_span {
            eff_top = ink_min_y as f32;
            eff_bottom = ink_max_y as f32;
        }
    }
    let eff_h = (eff_bottom - eff_top).max(1.0);

    // Step 3: 薄横线连续水平游程提取
    let max_thin_span = 3.max((eff_h * 0.40).round() as i32);
    let min_thin_cy = eff_top + eff_h * 0.22;
    let max_adj_dy = 2.0f32.max(eff_h * 0.15);
    let target_cx = ((char_x0 + char_x1 - 1) as f32) * 0.5;

    let find_best_thin_run = |sx0: i32, sx1: i32, min_run_len: usize| -> Option<f32> {
        let sx0 = sx0.clamp(0, img_w - 1);
        let sx1 = sx1.clamp(sx0 + 1, img_w);
        let sw = (sx1 - sx0) as usize;
        if sw < min_run_len {
            return None;
        }
        #[derive(Clone, Copy, Default)]
        struct ColStat {
            is_thin: bool,
            cy: f32,
            w_sum: f64,
            w_y: f64,
        }
        let mut cols = vec![ColStat::default(); sw];
        for (i, col) in cols.iter_mut().enumerate() {
            let x = (sx0 + i as i32) as u32;
            let mut min_y = band_bottom;
            let mut max_y = band_top - 1;
            let mut w_sum = 0.0f64;
            let mut w_y = 0.0f64;
            for y in band_top..band_bottom {
                if is_grid_line_row[(y - band_top) as usize] {
                    continue;
                }
                let px = src.pixel(x, y as u32);
                let d = max_channel_diff(px, &bg.color, ch);
                if d >= ink_thresh {
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    w_sum += d as f64;
                    w_y += (d as f64) * (y as f64);
                }
            }
            if w_sum > 0.0 && max_y >= min_y {
                let span_y = max_y - min_y + 1;
                let cy = (w_y / w_sum) as f32;
                if span_y <= max_thin_span && cy >= min_thin_cy {
                    *col = ColStat {
                        is_thin: true,
                        cy,
                        w_sum,
                        w_y,
                    };
                }
            }
        }

        let mut best: Option<(f32, f32)> = None;
        let mut i = 0usize;
        while i < sw {
            if !cols[i].is_thin {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            let mut run_w = cols[i].w_sum;
            let mut run_wy = cols[i].w_y;
            while j < sw && cols[j].is_thin && (cols[j].cy - cols[j - 1].cy).abs() <= max_adj_dy {
                run_w += cols[j].w_sum;
                run_wy += cols[j].w_y;
                j += 1;
            }
            let run_len = j - i;
            if run_len >= min_run_len && run_w > 0.0 {
                let run_cx = ((sx0 + i as i32 + sx0 + j as i32 - 1) as f32) * 0.5;
                let score = (run_len as f32) * 2.0 - (run_cx - target_cx).abs() * 0.65;
                let cy = (run_wy / run_w) as f32;
                if best.is_none_or(|(bs, _)| score > bs) {
                    best = Some((score, cy));
                }
            }
            i = j;
        }
        best.map(|(_, cy)| cy)
    };

    let min_core_run = if char_w <= 3 { 1 } else { 2 };
    let mut measured_cy = find_best_thin_run(char_x0, char_x1, min_core_run);
    if measured_cy.is_none() {
        let pad_x = (char_w / 2).clamp(2, 4.max((eff_h * 0.5).round() as i32));
        measured_cy = find_best_thin_run(char_x0 - pad_x, char_x1 + pad_x, 2);
    }

    if measured_cy.is_none() {
        let weighted_centroid = |rx0: i32, rx1: i32| -> Option<f32> {
            let mut w_sum = 0.0f64;
            let mut w_y = 0.0f64;
            let mut hits = 0usize;
            for y in band_top..band_bottom {
                if is_grid_line_row[(y - band_top) as usize] {
                    continue;
                }
                let row = src.row(y as u32);
                for x in rx0..rx1 {
                    let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
                    let d = max_channel_diff(px, &bg.color, ch);
                    if d >= ink_thresh {
                        w_sum += d as f64;
                        w_y += (d as f64) * (y as f64);
                        hits += 1;
                    }
                }
            }
            if hits == 0 || w_sum <= 0.0 {
                None
            } else {
                Some((w_y / w_sum) as f32)
            }
        };
        let inset = if char_w >= 5 { (char_w / 5).clamp(1, 2) } else { 0 };
        if inset > 0 && char_x0 + inset < char_x1 - inset {
            measured_cy = weighted_centroid(char_x0 + inset, char_x1 - inset);
        }
        if measured_cy.is_none() {
            measured_cy = weighted_centroid(char_x0, char_x1);
        }
    }

    measured_cy.map(|cy| (cy - eff_top) / eff_h)
}

/// 公开单字符物理墨迹垂直质心测量接口（供诊断与单元测试直接调用）。
pub fn measure_glyph_vertical_centroid_norm(
    src: &OcrImage,
    char_box: PixelRect,
    ref_top: i32,
    ref_bottom: i32,
) -> Option<f32> {
    measure_glyph_vertical_centroid_norm_impl(src, char_box, ref_top, ref_bottom, None, None)
}

/// 对单行 `OcrResult` 执行原图墨迹基线实证 + ASCII 编码串同形符号纠偏。
/// 保证 1:1 码点替换，绝不改变码点总数与 `line.char_boxes` 的精确对应关系。
pub fn correct_line_ascii_homoglyphs(
    line: &mut OcrResult,
    src_image: Option<&OcrImage>,
) -> HomoglyphCorrectionStats {
    let mut stats = HomoglyphCorrectionStats::default();
    if line.text.len() < 3 || line.text.is_ascii() {
        return stats;
    }

    let chars: Vec<char> = line.text.chars().collect();
    let n = chars.len();
    if n < 3 {
        return stats;
    }

    let mut has_actionable = false;
    for i in 1..(n - 1) {
        let ch = chars[i];
        if is_horizontal_dash_homoglyph(ch)
            && chars[i - 1].is_ascii_alphanumeric()
            && chars[i + 1].is_ascii_alphanumeric()
        {
            has_actionable = true;
            break;
        }
        if normalize_digit_flanked_punct(ch).is_some()
            && chars[i - 1].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
        {
            has_actionable = true;
            break;
        }
    }
    if !has_actionable {
        return stats;
    }

    let fallback_boxes: Vec<PixelRect>;
    let boxes: Option<&[PixelRect]> = if line.char_boxes.len() == n {
        Some(&line.char_boxes)
    } else if !line.box_rect.is_empty() {
        fallback_boxes = build_proportional_char_boxes(&line.text, line.box_rect);
        if fallback_boxes.len() == n {
            Some(&fallback_boxes)
        } else {
            None
        }
    } else {
        None
    };

    let resolve_ref_bounds = |idx: usize| -> Option<(i32, i32)> {
        let b = boxes?;
        let mut seg_l = idx;
        while seg_l > 0 && (idx - seg_l) < 6 && is_code_segment_member(chars[seg_l - 1]) {
            seg_l -= 1;
        }
        let mut seg_r = idx;
        while seg_r + 1 < n && (seg_r - idx) < 6 && is_code_segment_member(chars[seg_r + 1]) {
            seg_r += 1;
        }

        let mut upper_tops = Vec::new();
        let mut upper_bots = Vec::new();
        let mut any_tops = Vec::new();
        let mut any_bots = Vec::new();
        for k in seg_l..=seg_r {
            if k == idx || !chars[k].is_ascii_alphanumeric() {
                continue;
            }
            let rb = b[k];
            if rb.is_empty() {
                continue;
            }
            any_tops.push(rb.y);
            any_bots.push(rb.bottom());
            if chars[k].is_ascii_uppercase() || chars[k].is_ascii_digit() {
                upper_tops.push(rb.y);
                upper_bots.push(rb.bottom());
            }
        }
        let (tops, bots) = if !upper_tops.is_empty() {
            (&mut upper_tops, &mut upper_bots)
        } else {
            (&mut any_tops, &mut any_bots)
        };
        if tops.is_empty() || bots.is_empty() {
            if line.box_rect.height > 0 {
                return Some((line.box_rect.y, line.box_rect.bottom()));
            }
            return None;
        }
        let rt = median_i32(tops);
        let mut rb = median_i32(bots);
        if rb <= rt {
            rb = rt + b[idx].height.max(1);
        }
        Some((rt, rb))
    };

    let mut replacements: Vec<Option<char>> = vec![None; n];
    let mut modified = false;

    for i in 1..(n - 1) {
        let ch = chars[i];
        let left_ch = chars[i - 1];
        let right_ch = chars[i + 1];

        if is_horizontal_dash_homoglyph(ch)
            && left_ch.is_ascii_alphanumeric()
            && right_ch.is_ascii_alphanumeric()
        {
            let mut resolved = '-';
            if let (Some(b), Some((ref_top, ref_bottom))) = (boxes, resolve_ref_bounds(i)) {
                let cur_box = b[i];
                let mut decided = false;
                if let Some(img) = src_image
                    && let Some(y_norm) = measure_glyph_vertical_centroid_norm_impl(
                        img,
                        cur_box,
                        ref_top,
                        ref_bottom,
                        Some(b[i - 1]),
                        Some(b[i + 1]),
                    )
                {
                    resolved = if y_norm >= UNDERSCORE_CENTROID_THRESHOLD {
                        '_'
                    } else {
                        '-'
                    };
                    decided = true;
                }
                if !decided && !cur_box.is_empty() && ref_bottom > ref_top {
                    let y_norm = (cur_box.center_y() - (ref_top as f32))
                        / ((ref_bottom - ref_top) as f32);
                    if y_norm >= UNDERSCORE_CENTROID_THRESHOLD {
                        resolved = '_';
                    }
                }
            }
            replacements[i] = Some(resolved);
            modified = true;
            if resolved == '_' {
                stats.dash_to_underscore_count += 1;
            } else {
                stats.dash_to_hyphen_count += 1;
            }
        } else if let Some(norm_p) = normalize_digit_flanked_punct(ch)
            && left_ch.is_ascii_digit()
            && right_ch.is_ascii_digit()
        {
            replacements[i] = Some(norm_p);
            modified = true;
            stats.punct_normalized_count += 1;
        }
    }

    if modified {
        let mut rebuilt = String::with_capacity(line.text.len());
        for (i, &ch) in chars.iter().enumerate() {
            rebuilt.push(replacements[i].unwrap_or(ch));
        }
        line.text = rebuilt;
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrPixelFormat;

    fn draw_filled_rect(img: &mut OcrImage, r: PixelRect, color: [u8; 3]) {
        for y in r.top().max(0)..r.bottom().min(img.height as i32) {
            for x in r.left().max(0)..r.right().min(img.width as i32) {
                img.set_pixel(x as u32, y as u32, &color);
            }
        }
    }

    #[test]
    fn issue_491_distinguishes_underscore_from_hyphen_even_with_excel_gridline() {
        // 白底 140x48，顶部 y=2 和底部 y=45 画贯穿 1px 灰色 Excel 表格边框线
        let mut img =
            OcrImage::filled(140, 48, OcrPixelFormat::Bgr8, [255, 255, 255, 255]).unwrap();
        draw_filled_rect(&mut img, PixelRect::new(0, 2, 140, 1), [160, 160, 160]);
        draw_filled_rect(&mut img, PixelRect::new(0, 45, 140, 1), [160, 160, 160]);

        // 左侧字 'A' (x=20..34, y=10..34) 与右侧字 '1' (x=54..68, y=10..34)
        draw_filled_rect(&mut img, PixelRect::new(22, 10, 10, 24), [20, 20, 20]);
        draw_filled_rect(&mut img, PixelRect::new(56, 10, 10, 24), [20, 20, 20]);

        // 情况 A: 底部下划线 (y=32..34 -> yNorm ≈ 0.92 >= 0.72)
        let mut img_under = img.clone();
        draw_filled_rect(&mut img_under, PixelRect::new(37, 32, 14, 2), [20, 20, 20]);
        let mut line_u = OcrResult {
            text: "A一1".to_string(),
            confidence: 0.95,
            box_rect: PixelRect::new(20, 10, 50, 24),
            char_boxes: vec![
                PixelRect::new(20, 10, 14, 24),
                PixelRect::new(36, 10, 16, 24),
                PixelRect::new(54, 10, 14, 24),
            ],
            layout_region_id: 0,
            aligned_row_id: 0,
        };
        let st_u = correct_line_ascii_homoglyphs(&mut line_u, Some(&img_under));
        assert_eq!(line_u.text, "A_1");
        assert_eq!(st_u.dash_to_underscore_count, 1);
        assert_eq!(line_u.char_boxes.len(), 3);

        // 情况 B: 中部连字符 (y=21..23 -> yNorm ≈ 0.50 < 0.72)
        let mut img_hyphen = img;
        draw_filled_rect(&mut img_hyphen, PixelRect::new(37, 21, 14, 2), [20, 20, 20]);
        let mut line_h = OcrResult {
            text: "A一1".to_string(),
            confidence: 0.95,
            box_rect: PixelRect::new(20, 10, 50, 24),
            char_boxes: vec![
                PixelRect::new(20, 10, 14, 24),
                PixelRect::new(36, 10, 16, 24),
                PixelRect::new(54, 10, 14, 24),
            ],
            layout_region_id: 0,
            aligned_row_id: 0,
        };
        let st_h = correct_line_ascii_homoglyphs(&mut line_h, Some(&img_hyphen));
        assert_eq!(line_h.text, "A-1");
        assert_eq!(st_h.dash_to_hyphen_count, 1);
    }

    #[test]
    fn chinese_context_zero_false_positive_and_digit_punct_normalization() {
        let mut zh = OcrResult::new("第一名，价格：3。14元", 0.98, PixelRect::new(0, 0, 200, 24));
        let st = correct_line_ascii_homoglyphs(&mut zh, None);
        assert_eq!(zh.text, "第一名，价格：3.14元");
        assert_eq!(st.punct_normalized_count, 1);
        assert_eq!(st.dash_to_hyphen_count, 0);
        assert_eq!(st.dash_to_underscore_count, 0);
    }

    #[test]
    fn pad_windows_ocr_uses_constant_mode_bg_not_black_border_replicate() {
        let mut cell =
            OcrImage::filled(80, 32, OcrPixelFormat::Bgr8, [252, 252, 252, 255]).unwrap();
        // 顶边与底边 1px 黑色单元格边框线
        draw_filled_rect(&mut cell, PixelRect::new(0, 0, 80, 1), [25, 25, 25]);
        draw_filled_rect(&mut cell, PixelRect::new(0, 31, 80, 1), [25, 25, 25]);

        let padded = pad_image_for_windows_ocr(&cell, 12);
        assert!(padded.used_constant_border);
        assert_eq!(padded.image.width, 104);
        assert_eq!(padded.image.height, 56);
        // 留白区应为洁净浅背景色（252），绝非把 1px 黑线拉成 12px 黑杠（25）
        assert_eq!(padded.image.pixel(4, 2), &[252, 252, 252]);
    }
}

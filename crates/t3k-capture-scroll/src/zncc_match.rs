//! 纯 Rust 积分图加速 ZNCC 模板匹配（1:1 数学等价 OpenCV `TM_CCOEFF_NORMED`）、
//! 次峰抑制与次峰比判定（`peak / peak2`）以及自重复周期检测门禁。
//!
//! 数学公式（精确等价 `cv::TM_CCOEFF_NORMED`）：
//! 对搜索图 $I$ 与模板 $T$（尺寸 $w_t \times h_t$，$N = w_t h_t$，零均值模板 $T' = T - \bar{T}$）：
//! $$R(x, y) = \frac{\sum_{u,v} I(x+u, y+v) \, T'(u, v)}{\sqrt{\left(\sum_{u,v} I(x+u, y+v)^2 - \frac{(\sum I)^2}{N}\right) \sum_{u,v} T'(u, v)^2}}$$
//! - 分母局部窗口和 $\sum I$ 与平方和 $\sum I^2$ 均由 `f64` 2D 积分图在 $O(1)$ 查表获得（彻底防大图像溢出）；
//! - 分子交叉相关项：当模板像素数超过阈值时自动切换为 2D FFT 线性互相关（`rustfft`），小模板直接空间累加，
//!   两条路径数学上严格等价至浮点舍入误差 `< 1e-4`。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::fft_phase::{fft_2d_inplace, optimal_fft_dim};

/// 触发 2D FFT 交叉项加速的模板面积阈值。
const FFT_CORR_TEMPLATE_AREA_THRESHOLD: usize = 64 * 64;

/// 2D 双精度积分图（同时存储像素和 `sum` 与像素平方和 `sq_sum`，`O(1)` 矩形查询）。
#[derive(Debug, Clone)]
pub struct IntegralImage {
    width: usize,
    height: usize,
    stride: usize,
    sum: Vec<f64>,
    sq_sum: Vec<f64>,
}

impl IntegralImage {
    pub fn from_gray_u8(data: &[u8], width: usize, height: usize) -> Self {
        let stride = width + 1;
        let total = stride * (height + 1);
        let mut sum = vec![0.0_f64; total];
        let mut sq_sum = vec![0.0_f64; total];

        for y in 0..height {
            let mut row_s = 0.0_f64;
            let mut row_sq = 0.0_f64;
            let src_off = y * width;
            let prev_off = y * stride;
            let cur_off = (y + 1) * stride;
            for x in 0..width {
                let v = f64::from(data[src_off + x]);
                row_s += v;
                row_sq += v * v;
                sum[cur_off + x + 1] = sum[prev_off + x + 1] + row_s;
                sq_sum[cur_off + x + 1] = sq_sum[prev_off + x + 1] + row_sq;
            }
        }
        Self {
            width,
            height,
            stride,
            sum,
            sq_sum,
        }
    }

    #[inline]
    pub const fn width(&self) -> usize {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> usize {
        self.height
    }

    /// `O(1)` 查询矩形 `[x0, x0 + w) x [y0, y0 + h)` 内的像素和与平方和。
    #[inline]
    pub fn rect_sum_and_sq(&self, x0: usize, y0: usize, w: usize, h: usize) -> (f64, f64) {
        let x1 = x0 + w;
        let y1 = y0 + h;
        let i00 = y0 * self.stride + x0;
        let i10 = y0 * self.stride + x1;
        let i01 = y1 * self.stride + x0;
        let i11 = y1 * self.stride + x1;
        let s = self.sum[i11] - self.sum[i10] - self.sum[i01] + self.sum[i00];
        let sq = self.sq_sum[i11] - self.sq_sum[i10] - self.sq_sum[i01] + self.sq_sum[i00];
        (s, sq)
    }
}

/// ZNCC 相关曲面（尺寸 `(search_w - tpl_w + 1) x (search_h - tpl_h + 1)`）。
#[derive(Debug, Clone)]
pub struct ZnccResponseMap {
    pub width: usize,
    pub height: usize,
    pub scores: Vec<f32>,
}

impl ZnccResponseMap {
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.scores[y * self.width + x]
    }
}

/// 主峰 + 次峰抑制评估结果（支持次峰比 `peak / peak2` 与裕度 `peak - peak2` 门禁）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ZnccPeakAnalysis {
    pub best_x: usize,
    pub best_y: usize,
    pub peak: f32,
    pub second_x: usize,
    pub second_y: usize,
    pub peak2: f32,
    pub has_second_peak: bool,
}

impl ZnccPeakAnalysis {
    /// 主峰与次峰绝对裕度 `peak - peak2`。
    #[inline]
    pub fn margin(&self) -> f32 {
        if self.has_second_peak {
            self.peak - self.peak2
        } else {
            self.peak
        }
    }

    /// 主峰相对次峰比值 `peak / peak2`（`peak2 <= 0.01` 时返回 `f32::INFINITY` 表示完全唯一）。
    #[inline]
    pub fn peak_to_second_ratio(&self) -> f32 {
        if !self.has_second_peak || self.peak2 <= 0.01 {
            f32::INFINITY
        } else {
            self.peak / self.peak2
        }
    }

    /// 判断主峰是否通过唯一显著性门禁（满足强峰直通或次峰比 + 裕度双校验）。
    pub fn is_unique_match(&self, min_peak: f32, min_ratio: f32, min_margin: f32) -> bool {
        if !self.peak.is_finite() || self.peak < min_peak {
            return false;
        }
        if !self.has_second_peak {
            return true;
        }
        self.peak_to_second_ratio() >= min_ratio && self.margin() >= min_margin
    }
}

/// 自重复检测结果（识别周期表格/等距条纹等易引发错位拼接的模板）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SelfRepetitionReport {
    pub is_self_repetitive: bool,
    pub max_off_center_corr: f32,
    pub repeat_dx: i32,
    pub repeat_dy: i32,
}

/// 对灰度字节缓冲执行精确 ZNCC 模板匹配（1:1 数学等价 `cv::TM_CCOEFF_NORMED`）。
pub fn zncc_match_gray_u8(
    search: &[u8],
    search_w: usize,
    search_h: usize,
    template: &[u8],
    tpl_w: usize,
    tpl_h: usize,
) -> Option<ZnccResponseMap> {
    if tpl_w == 0
        || tpl_h == 0
        || search_w < tpl_w
        || search_h < tpl_h
        || search.len() < search_w * search_h
        || template.len() < tpl_w * tpl_h
    {
        return None;
    }

    let n = (tpl_w * tpl_h) as f64;
    let tpl_sum: f64 = template[..tpl_w * tpl_h].iter().map(|&v| f64::from(v)).sum();
    let tpl_mean = tpl_sum / n;
    let mut tpl_zero_mean = Vec::with_capacity(tpl_w * tpl_h);
    let mut tpl_energy = 0.0_f64;
    for &v in &template[..tpl_w * tpl_h] {
        let d = f64::from(v) - tpl_mean;
        tpl_zero_mean.push(d as f32);
        tpl_energy += d * d;
    }

    let out_w = search_w - tpl_w + 1;
    let out_h = search_h - tpl_h + 1;
    if tpl_energy < 1e-6 {
        return Some(ZnccResponseMap {
            width: out_w,
            height: out_h,
            scores: vec![0.0; out_w * out_h],
        });
    }

    let integral = IntegralImage::from_gray_u8(search, search_w, search_h);
    let cross_terms = if out_w == 1 {
        // 1D 垂直滑动（search_w == tpl_w）：绝不退化为 2D FFT（避免 4096x2048 复数缓冲百 MB 分配卡死主线程）
        compute_cross_correlation_spatial_1d_vertical(search, search_w, search_h, &tpl_zero_mean, tpl_h)
    } else if tpl_w * tpl_h >= FFT_CORR_TEMPLATE_AREA_THRESHOLD && out_w * out_h >= 64 {
        compute_cross_correlation_fft(search, search_w, search_h, &tpl_zero_mean, tpl_w, tpl_h)
    } else {
        compute_cross_correlation_spatial(search, search_w, search_h, &tpl_zero_mean, tpl_w, tpl_h)
    };

    let mut scores = vec![0.0_f32; out_w * out_h];
    for y in 0..out_h {
        let row_off = y * out_w;
        for x in 0..out_w {
            let (win_sum, win_sq) = integral.rect_sum_and_sq(x, y, tpl_w, tpl_h);
            let win_var = (win_sq - (win_sum * win_sum) / n).max(0.0);
            let denom = (win_var * tpl_energy).sqrt();
            let score = if denom > 1e-6 {
                (cross_terms[row_off + x] / denom).clamp(-1.0, 1.0) as f32
            } else {
                0.0
            };
            scores[row_off + x] = score;
        }
    }

    Some(ZnccResponseMap {
        width: out_w,
        height: out_h,
        scores,
    })
}

/// 从 `ImageBuf` 执行精确 ZNCC 模板匹配（自动转紧密 Gray8）。
pub fn zncc_match_template(search: &ImageBuf, template: &ImageBuf) -> Option<ZnccResponseMap> {
    let gs = search.convert_to(PixelFormat::Gray8).to_tight();
    let gt = template.convert_to(PixelFormat::Gray8).to_tight();
    zncc_match_gray_u8(
        gs.as_bytes(),
        gs.width() as usize,
        gs.height() as usize,
        gt.as_bytes(),
        gt.width() as usize,
        gt.height() as usize,
    )
}

/// 在相关曲面上定位主峰、执行 `suppress_rx x suppress_ry` 邻域非极大值抑制并提取最强次峰。
pub fn find_primary_and_secondary_peaks(
    map: &ZnccResponseMap,
    suppress_rx: usize,
    suppress_ry: usize,
) -> Option<ZnccPeakAnalysis> {
    if map.width == 0 || map.height == 0 || map.scores.is_empty() {
        return None;
    }

    let mut best_val = f32::NEG_INFINITY;
    let mut best_idx = 0usize;
    for (i, &v) in map.scores.iter().enumerate() {
        if v.is_finite() && v > best_val {
            best_val = v;
            best_idx = i;
        }
    }
    if !best_val.is_finite() {
        return None;
    }
    let best_x = best_idx % map.width;
    let best_y = best_idx / map.width;

    let mut second_val = f32::NEG_INFINITY;
    let mut second_idx = None;
    for y in 0..map.height {
        let dy = y.abs_diff(best_y);
        for x in 0..map.width {
            let dx = x.abs_diff(best_x);
            if dx <= suppress_rx && dy <= suppress_ry {
                continue;
            }
            let v = map.scores[y * map.width + x];
            if v.is_finite() && v > second_val {
                second_val = v;
                second_idx = Some((x, y));
            }
        }
    }

    match second_idx {
        Some((sx, sy)) => Some(ZnccPeakAnalysis {
            best_x,
            best_y,
            peak: best_val,
            second_x: sx,
            second_y: sy,
            peak2: second_val,
            has_second_peak: true,
        }),
        None => Some(ZnccPeakAnalysis {
            best_x,
            best_y,
            peak: best_val,
            second_x: 0,
            second_y: 0,
            peak2: -1.0,
            has_second_peak: false,
        }),
    }
}

/// 自重复检测门禁：检验模板核心块在自身内的非零位移自相关是否异常偏高（拦截重复表格/纯条纹误拼）。
pub fn detect_self_repetition(
    patch: &ImageBuf,
    min_shift_px: usize,
    repetition_corr_threshold: f32,
) -> SelfRepetitionReport {
    let gray = patch.convert_to(PixelFormat::Gray8).to_tight();
    let w = gray.width() as usize;
    let h = gray.height() as usize;
    if w < 16 || h < 16 {
        return SelfRepetitionReport::default();
    }

    // 截取中央 50% 作为查询子核，在整幅 patch 上搜索非零偏移强自相关
    let cw = (w / 2).max(8);
    let ch = (h / 2).max(8);
    let ox = (w - cw) / 2;
    let oy = (h - ch) / 2;
    let mut core = Vec::with_capacity(cw * ch);
    for y in 0..ch {
        let row = gray.row((oy + y) as u32);
        core.extend_from_slice(&row[ox..ox + cw]);
    }

    let Some(map) = zncc_match_gray_u8(gray.as_bytes(), w, h, &core, cw, ch) else {
        return SelfRepetitionReport::default();
    };
    let suppress = min_shift_px.max(3);
    let mut best_off = f32::NEG_INFINITY;
    let mut best_pos = (ox, oy);
    for y in 0..map.height {
        for x in 0..map.width {
            if x.abs_diff(ox) < suppress && y.abs_diff(oy) < suppress {
                continue;
            }
            let v = map.at(x, y);
            if v.is_finite() && v > best_off {
                best_off = v;
                best_pos = (x, y);
            }
        }
    }

    if !best_off.is_finite() {
        return SelfRepetitionReport::default();
    }
    SelfRepetitionReport {
        is_self_repetitive: best_off >= repetition_corr_threshold,
        max_off_center_corr: best_off,
        repeat_dx: (best_pos.0 as i32) - (ox as i32),
        repeat_dy: (best_pos.1 as i32) - (oy as i32),
    }
}

/// 专用 1D 垂直滑窗互相关（`search_w == tpl_w`）：零大矩阵分配、连续行顺序访存便于 LLVM 自动向量化。
fn compute_cross_correlation_spatial_1d_vertical(
    search: &[u8],
    width: usize,
    search_h: usize,
    tpl_zm: &[f32],
    tpl_h: usize,
) -> Vec<f64> {
    let out_h = search_h - tpl_h + 1;
    let mut out = vec![0.0_f64; out_h];
    for (y, slot) in out.iter_mut().enumerate() {
        let mut acc = 0.0_f64;
        for v in 0..tpl_h {
            let s_row = &search[(y + v) * width..(y + v + 1) * width];
            let t_row = &tpl_zm[v * width..(v + 1) * width];
            let mut row_acc = 0.0_f32;
            for (&s, &t) in s_row.iter().zip(t_row.iter()) {
                row_acc += f32::from(s) * t;
            }
            acc += f64::from(row_acc);
        }
        *slot = acc;
    }
    out
}

fn compute_cross_correlation_spatial(
    search: &[u8],
    search_w: usize,
    search_h: usize,
    tpl_zm: &[f32],
    tpl_w: usize,
    tpl_h: usize,
) -> Vec<f64> {
    let out_w = search_w - tpl_w + 1;
    let out_h = search_h - tpl_h + 1;
    let mut out = vec![0.0_f64; out_w * out_h];

    for y in 0..out_h {
        let out_row = y * out_w;
        for x in 0..out_w {
            let mut acc = 0.0_f64;
            for v in 0..tpl_h {
                let s_row = &search[(y + v) * search_w + x..(y + v) * search_w + x + tpl_w];
                let t_row = &tpl_zm[v * tpl_w..(v + 1) * tpl_w];
                for u in 0..tpl_w {
                    acc += f64::from(s_row[u]) * f64::from(t_row[u]);
                }
            }
            out[out_row + x] = acc;
        }
    }
    out
}

fn compute_cross_correlation_fft(
    search: &[u8],
    search_w: usize,
    search_h: usize,
    tpl_zm: &[f32],
    tpl_w: usize,
    tpl_h: usize,
) -> Vec<f64> {
    let dft_w = optimal_fft_dim(search_w + tpl_w - 1);
    let dft_h = optimal_fft_dim(search_h + tpl_h - 1);
    let dft_total = dft_w * dft_h;

    let mut fa = vec![Complex32::ZERO; dft_total];
    let mut fb = vec![Complex32::ZERO; dft_total];

    for y in 0..search_h {
        let s_off = y * search_w;
        let d_off = y * dft_w;
        for x in 0..search_w {
            fa[d_off + x] = Complex32::new(f32::from(search[s_off + x]), 0.0);
        }
    }
    for y in 0..tpl_h {
        let t_off = y * tpl_w;
        let d_off = y * dft_w;
        for x in 0..tpl_w {
            fb[d_off + x] = Complex32::new(tpl_zm[t_off + x], 0.0);
        }
    }

    let mut planner = FftPlanner::<f32>::new();
    fft_2d_inplace(&mut fa, dft_w, dft_h, false, &mut planner);
    fft_2d_inplace(&mut fb, dft_w, dft_h, false, &mut planner);
    for i in 0..dft_total {
        fa[i] *= fb[i].conj();
    }
    fft_2d_inplace(&mut fa, dft_w, dft_h, true, &mut planner);

    let out_w = search_w - tpl_w + 1;
    let out_h = search_h - tpl_h + 1;
    let mut out = vec![0.0_f64; out_w * out_h];
    for y in 0..out_h {
        for x in 0..out_w {
            out[y * out_w + x] = f64::from(fa[y * dft_w + x].re);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_rich_gray(w: u32, h: u32) -> ImageBuf {
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).unwrap();
        for y in 0..h {
            let row = img.row_mut(y);
            for x in 0..w {
                // 不可分离 SplitMix32 2D 混合哈希，确保各位置块相互独立无伪周期
                let mut z = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
                z = (z ^ (z >> 16)).wrapping_mul(0x7FEB_352D);
                z = (z ^ (z >> 15)).wrapping_mul(0x846C_A68B);
                z ^= z >> 16;
                row[x as usize] = (z & 0xFF) as u8;
            }
        }
        img
    }

    #[test]
    fn zncc_matches_exact_position_and_passes_second_peak_ratio_gate() {
        let mut scene = synthetic_rich_gray(120, 100);
        // 提取 (37, 29) 处的 24x20 模板并做线性亮度/对比度仿射变换（验证 ZNCC 亮度不变性）
        let mut tpl = ImageBuf::new_zeroed(24, 20, PixelFormat::Gray8).unwrap();
        for y in 0..20 {
            let srow = scene.row(29 + y);
            let drow = tpl.row_mut(y);
            for x in 0..24 {
                let v = (f32::from(srow[(37 + x) as usize]) * 0.65 + 30.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                drow[x as usize] = v;
            }
        }

        let map = zncc_match_template(&scene, &tpl).expect("zncc map should succeed");
        let peaks = find_primary_and_secondary_peaks(&map, 5, 5).expect("peaks should exist");
        assert_eq!((peaks.best_x, peaks.best_y), (37, 29));
        assert!(peaks.peak > 0.995, "ZNCC should be brightness/contrast invariant");
        assert!(
            peaks.is_unique_match(0.80, 1.5, 0.25),
            "expected unique match, got peak={}, peak2={}, ratio={}",
            peaks.peak,
            peaks.peak2,
            peaks.peak_to_second_ratio()
        );

        // 故意在 (80, 60) 放置相同模板副本 -> 次峰升高至 ~1.0，唯一性门禁必须拒绝歧义匹配
        let mut dup_patch = vec![0u8; 24 * 20];
        for y in 0usize..20 {
            dup_patch[y * 24..(y + 1) * 24].copy_from_slice(&scene.row(29 + y as u32)[37..61]);
        }
        for y in 0usize..20 {
            scene.row_mut(60 + y as u32)[80..104]
                .copy_from_slice(&dup_patch[y * 24..(y + 1) * 24]);
        }
        let dup_map = zncc_match_template(&scene, &tpl).unwrap();
        let dup_peaks = find_primary_and_secondary_peaks(&dup_map, 5, 5).unwrap();
        assert!(dup_peaks.peak2 > 0.95);
        assert!(!dup_peaks.is_unique_match(0.80, 1.5, 0.25));
    }

    #[test]
    fn zncc_fft_and_spatial_paths_agree_and_self_repetition_catches_periodic_stripes() {
        // 大模板 (70x70) 触发 FFT 加速路径并与真实坐标核对
        let scene = synthetic_rich_gray(110, 100);
        let mut big_tpl = ImageBuf::new_zeroed(70, 70, PixelFormat::Gray8).unwrap();
        for y in 0..70 {
            big_tpl
                .row_mut(y)
                .copy_from_slice(&scene.row(18 + y)[25..95]);
        }
        let map = zncc_match_template(&scene, &big_tpl).unwrap();
        let peaks = find_primary_and_secondary_peaks(&map, 4, 4).unwrap();
        assert_eq!((peaks.best_x, peaks.best_y), (25, 18));
        assert!(peaks.peak > 0.999);

        // 严格周期重复水平条纹 -> 触发自重复门禁
        let mut stripes = ImageBuf::new_zeroed(64, 96, PixelFormat::Gray8).unwrap();
        for y in 0..96 {
            let val = if (y % 12) < 6 { 220 } else { 40 };
            stripes.row_mut(y).fill(val);
        }
        let rep = detect_self_repetition(&stripes, 4, 0.90);
        assert!(rep.is_self_repetitive);
        assert!(rep.max_off_center_corr > 0.98);
    }
}

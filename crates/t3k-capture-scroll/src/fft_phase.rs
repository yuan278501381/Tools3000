//! 基于 `rustfft` 的行列可分离 2D FFT + Hann 窗 + 归一化互功率谱逆变换相位相关引擎。
//!
//! 100% 零 OpenCV，精确替代 `ScrollPanCanvas.h` 中的 `cv::dft` / `cv::mulSpectrums` /
//! `cv::idft` / `cv::createHanningWindow`：
//! - 零均值直流分量去除 + 可选 2D Hann 窗抑制边缘频谱泄漏；
//! - 2/3/5-平滑尺寸零填充；
//! - `FA * conj(FB) / (|FA * conj(FB)| + eps)` 归一化互功率谱逆变换，峰值精准落在 `(+dx, +dy) mod (W, H)`；
//! - 支持 `(0, 0)` 静止企业水印伪峰抑制、多峰循环非极大值抑制与 1D 抛物线亚像素精修。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use std::f32::consts::PI;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat};

/// 相位相关峰值结果（`dx, dy` 表示图像 B 相对图像 A 的位移：`B(x, y) ≈ A(x + dx, y + dy)`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PhasePeak {
    /// 整数像素位移 X（支持负值，符号约定与 `ScrollPanCanvas::displacement` 1:1 对齐）。
    pub dx: i32,
    /// 整数像素位移 Y（支持负值）。
    pub dy: i32,
    /// 抛物线亚像素精修后的位移 X。
    pub subpixel_dx: f32,
    /// 抛物线亚像素精修后的位移 Y。
    pub subpixel_dy: f32,
    /// 互功率谱逆变换归一化相关峰值响应。
    pub response: f32,
}

/// 相位相关配置选项。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PhaseCorrelateOptions {
    /// 是否应用 2D Hann 窗（抑制频谱边界泄漏；大跨度平移可设 `false` 保留边缘 100% 能量）。
    pub apply_hann_window: bool,
    /// 是否抑制 `(0, 0)` 邻域静止水印伪峰（`suppress_zero_radius > 0` 生效）。
    pub suppress_zero_radius: usize,
    /// 提取的最大峰值数量。
    pub max_peaks: usize,
    /// 有效峰值最小响应阈值。
    pub min_response: f32,
}

impl Default for PhaseCorrelateOptions {
    fn default() -> Self {
        Self {
            apply_hann_window: true,
            suppress_zero_radius: 0,
            max_peaks: 5,
            min_response: 0.014,
        }
    }
}

/// 计算不小于 `n` 的最小 2/3/5-smooth 高速 FFT 长度（等价 `cv::getOptimalDFTSize`）。
pub fn optimal_fft_dim(n: usize) -> usize {
    if n <= 1 {
        return 1;
    }
    let mut best = n.next_power_of_two();
    let mut p2 = 1usize;
    while p2 < best {
        let mut p23 = p2;
        while p23 < best {
            let mut p235 = p23;
            while p235 < best {
                if p235 >= n && p235 < best {
                    best = p235;
                }
                match p235.checked_mul(5) {
                    Some(v) => p235 = v,
                    None => break,
                }
            }
            match p23.checked_mul(3) {
                Some(v) => p23 = v,
                None => break,
            }
        }
        match p2.checked_mul(2) {
            Some(v) => p2 = v,
            None => break,
        }
    }
    best
}

/// 生成 `width x height` 的可分离 2D Hann 窗（行优先 `Vec<f32>`）。
pub fn create_hann_window(width: usize, height: usize) -> Vec<f32> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let wx: Vec<f32> = (0..width)
        .map(|x| {
            if width <= 1 {
                1.0
            } else {
                0.5 * (1.0 - (2.0 * PI * (x as f32) / ((width - 1) as f32)).cos())
            }
        })
        .collect();
    let wy: Vec<f32> = (0..height)
        .map(|y| {
            if height <= 1 {
                1.0
            } else {
                0.5 * (1.0 - (2.0 * PI * (y as f32) / ((height - 1) as f32)).cos())
            }
        })
        .collect();

    let mut out = Vec::with_capacity(width * height);
    for &vy in &wy {
        for &vx in &wx {
            out.push(vx * vy);
        }
    }
    out
}

/// 行列可分离 2D 复数 FFT（原地执行，`inverse = true` 时按 `1 / (w * h)` 归一化）。
pub fn fft_2d_inplace(
    data: &mut [Complex32],
    width: usize,
    height: usize,
    inverse: bool,
    planner: &mut FftPlanner<f32>,
) {
    debug_assert_eq!(data.len(), width * height);
    if width == 0 || height == 0 {
        return;
    }

    // 1. 按行执行 1D FFT
    let row_fft = if inverse {
        planner.plan_fft_inverse(width)
    } else {
        planner.plan_fft_forward(width)
    };
    let mut row_scratch = vec![Complex32::ZERO; row_fft.get_inplace_scratch_len()];
    for y in 0..height {
        let row = &mut data[y * width..(y + 1) * width];
        row_fft.process_with_scratch(row, &mut row_scratch);
    }

    // 2. 按列执行 1D FFT（局部连续列缓冲提升缓存命中率）
    let col_fft = if inverse {
        planner.plan_fft_inverse(height)
    } else {
        planner.plan_fft_forward(height)
    };
    let mut col_buf = vec![Complex32::ZERO; height];
    let mut col_scratch = vec![Complex32::ZERO; col_fft.get_inplace_scratch_len()];
    let inv_norm = if inverse {
        1.0 / ((width * height) as f32)
    } else {
        1.0
    };

    for x in 0..width {
        for y in 0..height {
            col_buf[y] = data[y * width + x];
        }
        col_fft.process_with_scratch(&mut col_buf, &mut col_scratch);
        if inverse {
            for y in 0..height {
                data[y * width + x] = col_buf[y] * inv_norm;
            }
        } else {
            for y in 0..height {
                data[y * width + x] = col_buf[y];
            }
        }
    }
}

/// 从两张同尺寸灰度浮点切片计算多峰互功率谱相位相关。
///
/// 数学约定：若 `b(x, y) == a(x + dx, y + dy)`，则 `FA * conj(FB)` 的逆变换主峰位于 `(+dx, +dy) mod (dft_w, dft_h)`。
pub fn phase_correlate_f32_multi_peak(
    a: &[f32],
    b: &[f32],
    width: usize,
    height: usize,
    options: PhaseCorrelateOptions,
) -> Vec<PhasePeak> {
    let total = width.saturating_mul(height);
    if width < 4 || height < 4 || a.len() < total || b.len() < total || options.max_peaks == 0 {
        return Vec::new();
    }

    let mean_a = a[..total].iter().copied().map(f64::from).sum::<f64>() / (total as f64);
    let mean_b = b[..total].iter().copied().map(f64::from).sum::<f64>() / (total as f64);

    let hann = if options.apply_hann_window {
        Some(create_hann_window(width, height))
    } else {
        None
    };

    let dft_w = optimal_fft_dim(width);
    let dft_h = optimal_fft_dim(height);
    let dft_total = dft_w * dft_h;

    let mut fa = vec![Complex32::ZERO; dft_total];
    let mut fb = vec![Complex32::ZERO; dft_total];

    for y in 0..height {
        let src_row = y * width;
        let dst_row = y * dft_w;
        for x in 0..width {
            let w_val = hann.as_ref().map_or(1.0, |h| h[src_row + x]);
            fa[dst_row + x] = Complex32::new(((a[src_row + x] as f64 - mean_a) as f32) * w_val, 0.0);
            fb[dst_row + x] = Complex32::new(((b[src_row + x] as f64 - mean_b) as f32) * w_val, 0.0);
        }
    }

    let mut planner = FftPlanner::<f32>::new();
    fft_2d_inplace(&mut fa, dft_w, dft_h, false, &mut planner);
    fft_2d_inplace(&mut fb, dft_w, dft_h, false, &mut planner);

    // 归一化互功率谱：CPS = (FA * conj(FB)) / (|FA * conj(FB)| + eps)
    const EPS: f32 = 1e-5;
    for i in 0..dft_total {
        let prod = fa[i] * fb[i].conj();
        let mag = prod.norm() + EPS;
        fa[i] = prod / mag;
    }

    fft_2d_inplace(&mut fa, dft_w, dft_h, true, &mut planner);

    let mut corr: Vec<f32> = fa.into_iter().map(|c| c.re).collect();
    let orig_corr = corr.clone();

    let zero_out_cyclic = |buf: &mut [f32], cx: usize, cy: usize, r: usize| {
        let r_i = r as isize;
        let w_i = dft_w as isize;
        let h_i = dft_h as isize;
        for oy in -r_i..=r_i {
            let yy = (cy as isize + oy).rem_euclid(h_i) as usize;
            let row_off = yy * dft_w;
            for ox in -r_i..=r_i {
                let xx = (cx as isize + ox).rem_euclid(w_i) as usize;
                buf[row_off + xx] = -1.0;
            }
        }
    };

    if options.suppress_zero_radius > 0 {
        zero_out_cyclic(&mut corr, 0, 0, options.suppress_zero_radius);
    }

    let suppress_r = (dft_w.min(dft_h) / 40).max(3);
    let mut peaks = Vec::with_capacity(options.max_peaks);

    for _ in 0..options.max_peaks {
        let mut best_val = f32::NEG_INFINITY;
        let mut best_idx = 0usize;
        for (i, &v) in corr.iter().enumerate() {
            if v.is_finite() && v > best_val {
                best_val = v;
                best_idx = i;
            }
        }
        if !best_val.is_finite() || best_val < options.min_response {
            break;
        }
        let lx = best_idx % dft_w;
        let ly = best_idx / dft_w;

        // 1D 抛物线 3 点亚像素精修（基于未清零原始相关曲面）
        let left_v = orig_corr[ly * dft_w + (lx + dft_w - 1) % dft_w];
        let right_v = orig_corr[ly * dft_w + (lx + 1) % dft_w];
        let up_v = orig_corr[((ly + dft_h - 1) % dft_h) * dft_w + lx];
        let down_v = orig_corr[((ly + 1) % dft_h) * dft_w + lx];

        let sub_x = parabolic_subpixel_offset(left_v, best_val, right_v);
        let sub_y = parabolic_subpixel_offset(up_v, best_val, down_v);

        let dx = if lx > dft_w / 2 {
            (lx as i32) - (dft_w as i32)
        } else {
            lx as i32
        };
        let dy = if ly > dft_h / 2 {
            (ly as i32) - (dft_h as i32)
        } else {
            ly as i32
        };

        peaks.push(PhasePeak {
            dx,
            dy,
            subpixel_dx: (dx as f32) + sub_x,
            subpixel_dy: (dy as f32) + sub_y,
            response: best_val,
        });
        zero_out_cyclic(&mut corr, lx, ly, suppress_r);
    }

    peaks
}

/// 从两张同尺寸 `ImageBuf` 直接计算多峰 2D FFT 相位相关。
pub fn phase_correlate_images(
    a: &ImageBuf,
    b: &ImageBuf,
    options: PhaseCorrelateOptions,
) -> Vec<PhasePeak> {
    if a.width() != b.width() || a.height() != b.height() || a.width() < 4 || a.height() < 4 {
        return Vec::new();
    }
    let ga = a.convert_to(PixelFormat::Gray8).to_tight();
    let gb = b.convert_to(PixelFormat::Gray8).to_tight();
    let fa: Vec<f32> = ga.as_bytes().iter().map(|&v| f32::from(v)).collect();
    let fb: Vec<f32> = gb.as_bytes().iter().map(|&v| f32::from(v)).collect();
    phase_correlate_f32_multi_peak(&fa, &fb, ga.width() as usize, ga.height() as usize, options)
}

/// 便捷单峰相位相关入口（返回最强峰值）。
pub fn phase_correlate_shift(a: &ImageBuf, b: &ImageBuf, apply_hann_window: bool) -> Option<PhasePeak> {
    phase_correlate_images(
        a,
        b,
        PhaseCorrelateOptions {
            apply_hann_window,
            suppress_zero_radius: 0,
            max_peaks: 1,
            min_response: 0.01,
        },
    )
    .into_iter()
    .next()
}

#[inline]
fn parabolic_subpixel_offset(prev: f32, center: f32, next: f32) -> f32 {
    let denom = 2.0 * (prev - 2.0 * center + next);
    if denom.abs() < 1e-6 {
        0.0
    } else {
        ((prev - next) / denom).clamp(-0.5, 0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_textured_canvas(w: u32, h: u32) -> ImageBuf {
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).unwrap();
        for y in 0..h {
            let row = img.row_mut(y);
            for x in 0..w {
                // 非周期伪随机 + 几何块复合纹理，确保位移具有唯一全局尖峰
                let hash = (x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) & 0xFF;
                let block = if ((x / 17) + (y / 23)) % 3 == 0 { 60 } else { 0 };
                let wave = (((x as f32) * 0.13).sin() * 40.0 + ((y as f32) * 0.19).cos() * 40.0) as i32;
                let v = (80 + (hash as i32) / 3 + block + wave).clamp(0, 255) as u8;
                row[x as usize] = v;
            }
        }
        img
    }

    fn crop_gray(src: &ImageBuf, x0: u32, y0: u32, w: u32, h: u32) -> ImageBuf {
        let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).unwrap();
        for y in 0..h {
            let srow = src.row(y0 + y);
            let drow = out.row_mut(y);
            drow.copy_from_slice(&srow[x0 as usize..(x0 + w) as usize]);
        }
        out
    }

    #[test]
    fn fft_phase_correlation_recovers_exact_2d_pixel_shift() {
        let big = make_textured_canvas(240, 200);
        // A 取 (40, 30)，B 取 (40 + 23, 30 - 17) -> B(x, y) == A(x + 23, y - 17)
        let frame_a = crop_gray(&big, 40, 30, 140, 120);
        let frame_b = crop_gray(&big, 63, 13, 140, 120);

        let peak = phase_correlate_shift(&frame_a, &frame_b, true)
            .expect("phase correlation should find a crisp peak");
        assert_eq!(peak.dx, 23);
        assert_eq!(peak.dy, -17);
        assert!((peak.subpixel_dx - 23.0).abs() < 0.25);
        assert!((peak.subpixel_dy + 17.0).abs() < 0.25);
        assert!(peak.response > 0.15);

        // 非加窗路径同样精确恢复大跨度位移
        let peak_no_win = phase_correlate_shift(&frame_a, &frame_b, false)
            .expect("unwindowed phase correlation should succeed");
        assert_eq!(peak_no_win.dx, 23);
        assert_eq!(peak_no_win.dy, -17);
    }

    #[test]
    fn optimal_fft_dim_produces_smooth_sizes() {
        assert_eq!(optimal_fft_dim(128), 128);
        assert_eq!(optimal_fft_dim(100), 100);
        assert!(optimal_fft_dim(129) >= 129);
        assert!(optimal_fft_dim(129) <= 135);
    }
}

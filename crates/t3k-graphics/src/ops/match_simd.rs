//! 通用 SIMD 像素匹配、差分与相关性算子（`ops/match_simd.rs` — x86_64 AVX2+FMA / ARM64 NEON / 便携兜底）。
//!
//! 统一服务长截图 1D/2D 模板匹配 (`t3k-capture-scroll`)、静态帧检测与演播室 VFR 帧去重。

use crate::image_buf::ImageBuf;
use crate::ops::{SimdBackend, detect_simd_backend};

/// SIMD 加速 `sum(a[i] as f32 * b[i])` 点积（专供 1D 垂直 ZNCC 滑窗互相关热路径）。
#[inline]
pub fn dot_u8_f32_simd(a: &[u8], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if detect_simd_backend() == SimdBackend::Avx2Fma {
            // SAFETY: 已在运行期探测 AVX2+FMA。
            return unsafe { dot_u8_f32_avx2_fma(&a[..n], &b[..n]) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: ARM64 全平台标配 NEON。
        return unsafe { dot_u8_f32_neon(&a[..n], &b[..n]) };
    }
    #[allow(unreachable_code)]
    dot_u8_f32_scalar(&a[..n], &b[..n])
}

#[inline]
fn dot_u8_f32_scalar(a: &[u8], b: &[f32]) -> f64 {
    let mut s0 = 0.0_f32;
    let mut s1 = 0.0_f32;
    let mut s2 = 0.0_f32;
    let mut s3 = 0.0_f32;
    let chunks = a.len() / 4;
    for c in 0..chunks {
        let i = c * 4;
        s0 += f32::from(a[i]) * b[i];
        s1 += f32::from(a[i + 1]) * b[i + 1];
        s2 += f32::from(a[i + 2]) * b[i + 2];
        s3 += f32::from(a[i + 3]) * b[i + 3];
    }
    let mut total = f64::from(s0 + s1 + s2 + s3);
    for i in (chunks * 4)..a.len() {
        total += f64::from(a[i]) * f64::from(b[i]);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn dot_u8_f32_avx2_fma(a: &[u8], b: &[f32]) -> f64 {
    use std::arch::x86_64::*;
    let n = a.len();
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    let mut i = 0usize;

    while i + 16 <= n {
        unsafe {
            let u0 = _mm_loadl_epi64(ap.add(i).cast());
            let i0 = _mm256_cvtepu8_epi32(u0);
            let f0 = _mm256_cvtepi32_ps(i0);
            let b0 = _mm256_loadu_ps(bp.add(i));
            acc0 = _mm256_fmadd_ps(f0, b0, acc0);

            let u1 = _mm_loadl_epi64(ap.add(i + 8).cast());
            let i1 = _mm256_cvtepu8_epi32(u1);
            let f1 = _mm256_cvtepi32_ps(i1);
            let b1 = _mm256_loadu_ps(bp.add(i + 8));
            acc1 = _mm256_fmadd_ps(f1, b1, acc1);
        }
        i += 16;
    }
    while i + 8 <= n {
        unsafe {
            let u0 = _mm_loadl_epi64(ap.add(i).cast());
            let f0 = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(u0));
            let b0 = _mm256_loadu_ps(bp.add(i));
            acc0 = _mm256_fmadd_ps(f0, b0, acc0);
        }
        i += 8;
    }
    let sum_v = _mm256_add_ps(acc0, acc1);
    let mut lanes = [0.0f32; 8];
    unsafe {
        _mm256_storeu_ps(lanes.as_mut_ptr(), sum_v);
    }
    let mut total: f64 = lanes.iter().map(|&v| f64::from(v)).sum();
    while i < n {
        unsafe {
            total += f64::from(*ap.add(i)) * f64::from(*bp.add(i));
        }
        i += 1;
    }
    total
}

#[cfg(target_arch = "aarch64")]
unsafe fn dot_u8_f32_neon(a: &[u8], b: &[f32]) -> f64 {
    use std::arch::aarch64::*;
    let n = a.len();
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut acc0 = vdupq_n_f32(0.0);
    let mut acc1 = vdupq_n_f32(0.0);
    let mut i = 0usize;
    while i + 8 <= n {
        unsafe {
            let u8x8 = vld1_u8(ap.add(i));
            let u16x8 = vmovl_u8(u8x8);
            let f0 = vcvtq_f32_u32(vmovl_u16(vget_low_u16(u16x8)));
            let f1 = vcvtq_f32_u32(vmovl_u16(vget_high_u16(u16x8)));
            acc0 = vfmaq_f32(acc0, f0, vld1q_f32(bp.add(i)));
            acc1 = vfmaq_f32(acc1, f1, vld1q_f32(bp.add(i + 4)));
        }
        i += 8;
    }
    let sum_v = vaddq_f32(acc0, acc1);
    let mut total = f64::from(vaddvq_f32(sum_v));
    while i < n {
        unsafe {
            total += f64::from(*ap.add(i)) * f64::from(*bp.add(i));
        }
        i += 1;
    }
    total
}

/// SIMD 加速整字节切片绝对差之和（SAD：`sum |a[i] - b[i]|`，AVX2 一次处理 32 字节）。
#[inline]
pub fn absdiff_bgr_row_sad_simd(a: &[u8], b: &[u8]) -> u64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if detect_simd_backend() == SimdBackend::Avx2Fma {
            // SAFETY: 已在运行期探测 AVX2。
            return unsafe { sad_u8_avx2(&a[..n], &b[..n]) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: ARM64 全平台标配 NEON。
        return unsafe { sad_u8_neon(&a[..n], &b[..n]) };
    }
    #[allow(unreachable_code)]
    a[..n]
        .iter()
        .zip(b[..n].iter())
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn sad_u8_avx2(a: &[u8], b: &[u8]) -> u64 {
    use std::arch::x86_64::*;
    let n = a.len();
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut acc = _mm256_setzero_si256();
    let mut i = 0usize;
    while i + 32 <= n {
        unsafe {
            let va = _mm256_loadu_si256(ap.add(i).cast());
            let vb = _mm256_loadu_si256(bp.add(i).cast());
            acc = _mm256_add_epi64(acc, _mm256_sad_epu8(va, vb));
        }
        i += 32;
    }
    let mut lanes = [0u64; 4];
    unsafe {
        _mm256_storeu_si256(lanes.as_mut_ptr().cast(), acc);
    }
    let mut sum = lanes[0] + lanes[1] + lanes[2] + lanes[3];
    while i < n {
        unsafe {
            sum += u64::from((*ap.add(i)).abs_diff(*bp.add(i)));
        }
        i += 1;
    }
    sum
}

#[cfg(target_arch = "aarch64")]
unsafe fn sad_u8_neon(a: &[u8], b: &[u8]) -> u64 {
    use std::arch::aarch64::*;
    let n = a.len();
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut sum = 0u64;
    let mut i = 0usize;
    while i + 16 <= n {
        unsafe {
            let diff = vabdq_u8(vld1q_u8(ap.add(i)), vld1q_u8(bp.add(i)));
            let p16 = vpaddlq_u8(diff);
            let p32 = vpaddlq_u16(p16);
            let p64 = vpaddlq_u32(p32);
            sum += vgetq_lane_u64(p64, 0) + vgetq_lane_u64(p64, 1);
        }
        i += 16;
    }
    while i < n {
        unsafe {
            sum += u64::from((*ap.add(i)).abs_diff(*bp.add(i)));
        }
        i += 1;
    }
    sum
}

/// 灰度行绝对差统计：返回 `(sum_abs_diff, sum_sq_diff, changed_count_ge_threshold)`。
#[inline]
pub fn absdiff_gray_row_stats_simd(a: &[u8], b: &[u8], threshold: u8) -> (u64, u64, u64) {
    let n = a.len().min(b.len());
    let mut sum = 0u64;
    let mut sq = 0u64;
    let mut changed = 0u64;
    for (&x, &y) in a[..n].iter().zip(b[..n].iter()) {
        let d = u64::from(x.abs_diff(y));
        sum += d;
        sq += d * d;
        if d >= u64::from(threshold) {
            changed += 1;
        }
    }
    (sum, sq, changed)
}

/// 基于 SIMD 行 SAD 的极速静态帧判定（供演播室 VFR 静态帧跳过与录屏去重，4K 仅需 `< 0.3ms`）。
pub fn frames_nearly_identical_simd(a: &ImageBuf, b: &ImageBuf, max_mean_abs_diff: f64) -> bool {
    if a.width() != b.width()
        || a.height() != b.height()
        || a.format() != b.format()
        || a.width() == 0
        || a.height() == 0
    {
        return false;
    }
    let w = a.width() as usize;
    let h = a.height() as usize;
    let bpp = a.format().bytes_per_pixel();
    let row_bytes = w * bpp;
    let step_y = (h / 96).max(1);
    let mut total_sad = 0u64;
    let mut sampled_bytes = 0u64;
    let mut y = 0usize;
    while y < h {
        let ra = &a.row(y as u32)[..row_bytes];
        let rb = &b.row(y as u32)[..row_bytes];
        total_sad += absdiff_bgr_row_sad_simd(ra, rb);
        sampled_bytes += row_bytes as u64;
        y += step_y;
    }
    if sampled_bytes == 0 {
        return true;
    }
    (total_sad as f64) / (sampled_bytes as f64) <= max_mean_abs_diff
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_buf::PixelFormat;

    #[test]
    fn dot_u8_f32_and_sad_match_exact_scalar_reference() {
        let a: Vec<u8> = (0..257).map(|i| ((i * 37 + 11) & 0xFF) as u8).collect();
        let b_u8: Vec<u8> = (0..257).map(|i| ((i * 53 + 7) & 0xFF) as u8).collect();
        let b_f32: Vec<f32> = (0..257).map(|i| (i as f32) * 0.25 - 30.0).collect();

        let simd_dot = dot_u8_f32_simd(&a, &b_f32);
        let ref_dot: f64 = a
            .iter()
            .zip(b_f32.iter())
            .map(|(&x, &y)| f64::from(x) * f64::from(y))
            .sum();
        assert!((simd_dot - ref_dot).abs() < 1e-2, "dot={simd_dot} vs {ref_dot}");

        let simd_sad = absdiff_bgr_row_sad_simd(&a, &b_u8);
        let ref_sad: u64 = a
            .iter()
            .zip(b_u8.iter())
            .map(|(&x, &y)| u64::from(x.abs_diff(y)))
            .sum();
        assert_eq!(simd_sad, ref_sad);

        let f1 = ImageBuf::filled_bgra(120, 80, PixelFormat::Bgra8Straight, [10, 20, 30, 255])
            .unwrap();
        let f2 = ImageBuf::filled_bgra(120, 80, PixelFormat::Bgra8Straight, [11, 20, 30, 255])
            .unwrap();
        assert!(frames_nearly_identical_simd(&f1, &f2, 1.0));
    }
}

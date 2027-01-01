//! `t3k-graphics::ops` — 全仓统一纯净通用 CPU SIMD 视觉算子层（零业务依赖、x64 AVX2 + ARM64 NEON 双架构原生）。
//!
//! 设计原则：
//! 1. **单一事实源 (SSOT)**：收口全仓缩放、模糊、色彩走廊、像素差分/点积与几何透视混合热点，消灭业务层重复标量循环；
//! 2. **运行期动态分派**：x86_64 运行期探测 AVX2+FMA / SSE4.1，aarch64 原生启用 NEON，老硬件自动无损兜底；
//! 3. **零常驻线程池内存**：仅在图像像素量超过阈值时按需使用 `std::thread::scope` 水平条带并行，完成后立即回收线程。

pub mod blur;
pub mod match_simd;
pub mod resize;
pub mod warp_blend;

use std::sync::OnceLock;

pub use blur::{
    boost_saturation_and_corridor_bgra_fast, box_blur_3pass_fast, gaussian_blur_separable_fast,
};
pub use match_simd::{
    absdiff_bgr_row_sad_simd, absdiff_gray_row_stats_simd, dot_u8_f32_simd,
    frames_nearly_identical_simd,
};
pub use resize::{
    downsample_4tap_fast, resize_area_simd, resize_bilinear_simd, resize_crop_region_simd,
    resize_high_quality_simd,
};
pub use warp_blend::{
    apply_directional_motion_blur_fast, composite_perspective_quad_bgra,
    render_rounded_rect_shadow_bgra,
};

/// 运行期探测到的当前 CPU SIMD 加速档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SimdBackend {
    /// x86_64 AVX2 + FMA（8 路 f32 FMA / 32 字节整点 SAD）。
    Avx2Fma,
    /// x86_64 SSE4.1（4 路 f32 / 16 字节整点）。
    Sse41,
    /// ARM64 NEON（4 路 f32 FMA / 16 字节整点）。
    Neon,
    /// 通用便携 4x 展开标量兜底。
    Scalar,
}

impl SimdBackend {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Avx2Fma => "x86_64-avx2-fma",
            Self::Sse41 => "x86_64-sse4.1",
            Self::Neon => "aarch64-neon",
            Self::Scalar => "scalar",
        }
    }
}

/// 运行期探测当前处理器最高可用 SIMD 后端（`OnceLock` 零开销缓存）。
#[inline]
pub fn detect_simd_backend() -> SimdBackend {
    static CACHED: OnceLock<SimdBackend> = OnceLock::new();
    *CACHED.get_or_init(|| {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                return SimdBackend::Avx2Fma;
            }
            if std::arch::is_x86_feature_detected!("sse4.1") {
                return SimdBackend::Sse41;
            }
            SimdBackend::Scalar
        }
        #[cfg(target_arch = "aarch64")]
        {
            SimdBackend::Neon
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            SimdBackend::Scalar
        }
    })
}

/// 计算大图水平条带并行线程数（小图严格返回 1 规避线程唤醒开销，大图按可用核数封顶 6 条带）。
#[inline]
pub(crate) fn parallel_band_count(total_pixels: usize, min_pixels_per_band: usize) -> usize {
    if total_pixels < min_pixels_per_band.saturating_mul(2) {
        return 1;
    }
    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 6);
    let by_work = (total_pixels / min_pixels_per_band.max(1)).clamp(1, hw);
    by_work.min(hw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simd_backend_detection_returns_valid_non_empty_tag() {
        let b = detect_simd_backend();
        assert!(!b.as_str().is_empty());
        assert_eq!(parallel_band_count(10_000, 128_000), 1);
        assert!(parallel_band_count(4_000_000, 256_000) >= 1);
    }
}

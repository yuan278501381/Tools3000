//! 纯 Rust HDR 色调映射内核（100% 对齐 `#516` `CaptureBackend.cpp` 光学配方）。
//!
//! - IEEE-754 FP16 scRGB (`R16G16B16A16_FLOAT`) 与 HDR10 PQ10 (`R10G10B10A2_UNORM`, BT.2020)
//!   -> 1:1 SDR 线性直通（SDR 白点精确输出 255 绝不压灰）+ 保色相 MaxRGB 高光滚降。

use std::sync::OnceLock;

use crate::image_buf::{ImageBuf, PixelFormat};

/// 默认 Windows SDR 白色亮度（nits）。
pub const DEFAULT_SDR_WHITE_NITS: f32 = 240.0;
/// scRGB 1.0 对应的物理基准亮度（80 nits）。
pub const SCRGB_REFERENCE_WHITE_NITS: f32 = 80.0;

const SRGB_LUT_SIZE: usize = 4096;

/// 便携 IEEE-754 binary16 (FP16) -> `f32` 解码（x64 & ARM64 比特级一致，清洗 NaN/Inf）。
#[inline]
pub fn half_float_to_f32(bits: u16) -> f32 {
    let sign = ((bits as u32) & 0x8000) << 16;
    let exp = ((bits as u32) >> 10) & 0x1F;
    let mant = (bits as u32) & 0x03FF;

    let f32_bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e: i32 = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        if mant != 0 || sign != 0 {
            return 0.0;
        }
        return 65504.0;
    } else {
        sign | ((exp + 112) << 23) | (mant << 13)
    };
    f32::from_bits(f32_bits)
}

/// 便携 `f32` -> IEEE-754 binary16 (FP16) 编码（供 HDR 精度测试与纹理打包复用）。
#[inline]
pub fn f32_to_half_float(val: f32) -> u16 {
    if val.is_nan() {
        return 0x7E00;
    }
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127;
    let mant = bits & 0x007F_FFFF;

    if exp > 15 {
        return sign | 0x7C00;
    }
    if exp < -24 {
        return sign;
    }
    if exp < -14 {
        let shift = (-14 - exp) as u32;
        let sub = (mant | 0x0080_0000) >> (shift + 13);
        return sign | (sub as u16);
    }
    let h_exp = ((exp + 15) as u16) << 10;
    let h_mant = ((mant + 0x0000_1000) >> 13) as u16;
    sign | h_exp | (h_mant & 0x03FF)
}

fn fp16_decode_lut() -> &'static [f32; 65536] {
    static LUT: OnceLock<Box<[f32; 65536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut arr = Box::new([0.0f32; 65536]);
        for i in 0..65536 {
            arr[i] = half_float_to_f32(i as u16);
        }
        arr
    })
}

fn linear_to_srgb_lut() -> &'static [u8; SRGB_LUT_SIZE + 1] {
    static LUT: OnceLock<[u8; SRGB_LUT_SIZE + 1]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut arr = [0u8; SRGB_LUT_SIZE + 1];
        for (i, slot) in arr.iter_mut().enumerate() {
            let lin = (i as f32) / (SRGB_LUT_SIZE as f32);
            let srgb = if lin <= 0.0031308 {
                lin * 12.92
            } else {
                1.055 * lin.powf(1.0 / 2.4) - 0.055
            };
            *slot = (srgb.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        arr
    })
}

/// SMPTE ST.2084 PQ 10-bit (`0..=1023`) -> 绝对物理亮度（nits, `0..=10000`）查找表。
pub fn pq10_decode_nits_lut() -> &'static [f32; 1024] {
    static LUT: OnceLock<[f32; 1024]> = OnceLock::new();
    LUT.get_or_init(|| {
        const M1: f64 = 2610.0 / 16384.0;
        const M2: f64 = 2523.0 / 32.0;
        const C1: f64 = 3424.0 / 4096.0;
        const C2: f64 = 2413.0 / 128.0;
        const C3: f64 = 2392.0 / 128.0;
        let mut arr = [0.0f32; 1024];
        for (i, slot) in arr.iter_mut().enumerate() {
            let v = (i as f64) / 1023.0;
            let vp = v.powf(1.0 / M2);
            let num = (vp - C1).max(0.0);
            let den = (C2 - C3 * vp).max(1e-12);
            *slot = (10000.0 * (num / den).powf(1.0 / M1)) as f32;
        }
        arr
    })
}

#[inline]
fn encode_linear_to_srgb8(linear_val: f32, lut: &[u8; SRGB_LUT_SIZE + 1]) -> u8 {
    let idx = ((linear_val.clamp(0.0, 1.0) * (SRGB_LUT_SIZE as f32)) + 0.5) as usize;
    lut[idx.min(SRGB_LUT_SIZE)]
}

/// 纯算法 HDR 色调映射内核（100% 对齐 `CaptureBackend.cpp` `#516` 光学配方）。
pub struct HdrToneMap;

impl HdrToneMap {
    /// 统一 Rec.709 线性光 -> sRGB BGRA8 色调映射：
    /// - 纯 SDR (`max_c <= 1.0`) 严格 1:1 线性直通，SDR 白点 `1.0` 精确输出 `255`；
    /// - 广色域负分量沿 Rec.709 亮度平滑去饱和，杜绝色相硬切；
    /// - 超白 HDR 高光 (`max_c > 1.0`) 执行保色相 MaxRGB + 平滑去饱和滚降。
    #[inline]
    pub fn linear_rec709_to_bgra8(r: f32, g: f32, b: f32) -> [u8; 4] {
        Self::linear_rec709_to_bgra8_with_lut(r, g, b, linear_to_srgb_lut())
    }

    #[inline]
    fn linear_rec709_to_bgra8_with_lut(
        mut r: f32,
        mut g: f32,
        mut b: f32,
        srgb_lut: &[u8; SRGB_LUT_SIZE + 1],
    ) -> [u8; 4] {
        if !r.is_finite() {
            r = 0.0;
        }
        if !g.is_finite() {
            g = 0.0;
        }
        if !b.is_finite() {
            b = 0.0;
        }

        let min_c = r.min(g).min(b);
        if min_c < 0.0 {
            let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(0.0);
            if luma <= 0.0 {
                r = 0.0;
                g = 0.0;
                b = 0.0;
            } else {
                let denom = luma - min_c;
                let t = if denom > 1e-6 { luma / denom } else { 0.0 };
                r = luma + (r - luma) * t;
                g = luma + (g - luma) * t;
                b = luma + (b - luma) * t;
            }
        }

        let max_c = r.max(g).max(b);
        if max_c > 1.0 {
            let inv_max = 1.0 / max_c;
            let r0 = r * inv_max;
            let g0 = g * inv_max;
            let b0 = b * inv_max;
            let excess = max_c - 1.0;
            let desat = excess / (excess + 4.0);
            r = r0 + (1.0 - r0) * desat;
            g = g0 + (1.0 - g0) * desat;
            b = b0 + (1.0 - b0) * desat;
        }

        [
            encode_linear_to_srgb8(b, srgb_lut),
            encode_linear_to_srgb8(g, srgb_lut),
            encode_linear_to_srgb8(r, srgb_lut),
            0xFF,
        ]
    }

    /// 逐行映射线性 scRGB FP16 (`R16G16B16A16_FLOAT`) -> sRGB `BGRA8`。
    pub fn tone_map_scrgb_fp16_row(
        src_rgba16f: &[u16],
        dst_bgra8: &mut [u8],
        sdr_white_nits: f32,
    ) {
        let count = (src_rgba16f.len() / 4).min(dst_bgra8.len() / 4);
        if count == 0 {
            return;
        }
        let safe_nits = if (40.0..=2000.0).contains(&sdr_white_nits) {
            sdr_white_nits
        } else {
            DEFAULT_SDR_WHITE_NITS
        };
        let inv_sdr_scale = SCRGB_REFERENCE_WHITE_NITS / safe_nits;
        let fp16_lut = fp16_decode_lut();
        let srgb_lut = linear_to_srgb_lut();

        for i in 0..count {
            let sp = &src_rgba16f[i * 4..i * 4 + 3];
            let r = fp16_lut[sp[0] as usize] * inv_sdr_scale;
            let g = fp16_lut[sp[1] as usize] * inv_sdr_scale;
            let b = fp16_lut[sp[2] as usize] * inv_sdr_scale;
            let px = Self::linear_rec709_to_bgra8_with_lut(r, g, b, srgb_lut);
            dst_bgra8[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
    }

    /// 逐行映射 HDR10 PQ10 (`R10G10B10A2_UNORM`, BT.2020) -> ITU-R BT.2087 Rec.709 -> sRGB `BGRA8`。
    pub fn tone_map_hdr10_pq10_row(
        src_rgb10a2: &[u32],
        dst_bgra8: &mut [u8],
        sdr_white_nits: f32,
    ) {
        let count = src_rgb10a2.len().min(dst_bgra8.len() / 4);
        if count == 0 {
            return;
        }
        let safe_nits = if (40.0..=2000.0).contains(&sdr_white_nits) {
            sdr_white_nits
        } else {
            DEFAULT_SDR_WHITE_NITS
        };
        let inv_sdr_nits = 1.0 / safe_nits;
        let pq_lut = pq10_decode_nits_lut();
        let srgb_lut = linear_to_srgb_lut();

        for i in 0..count {
            let packed = src_rgb10a2[i];
            let r2020 = pq_lut[(packed & 0x3FF) as usize] * inv_sdr_nits;
            let g2020 = pq_lut[((packed >> 10) & 0x3FF) as usize] * inv_sdr_nits;
            let b2020 = pq_lut[((packed >> 20) & 0x3FF) as usize] * inv_sdr_nits;

            // ITU-R BT.2087 精确 D65 BT.2020 -> Rec.709 矩阵（各行和精确为 1.0）
            let r709 = 1.660_491 * r2020 - 0.5876411 * g2020 - 0.0728499 * b2020;
            let g709 = -0.1245505 * r2020 + 1.1328999 * g2020 - 0.0083494 * b2020;
            let b709 = -0.0181508 * r2020 - 0.1005789 * g2020 + 1.1187297 * b2020;
            let px = Self::linear_rec709_to_bgra8_with_lut(r709, g709, b709, srgb_lut);
            dst_bgra8[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
    }

    /// 整帧 scRGB FP16 表面映射输出为 `ImageBuf(Bgra8Straight)`。
    pub fn tone_map_scrgb_fp16_surface(
        src_rgba16f: &[u16],
        src_row_u16_stride: usize,
        width: u32,
        height: u32,
        sdr_white_nits: f32,
    ) -> Option<ImageBuf> {
        let min_u16 = (width as usize).checked_mul(4)?;
        if src_row_u16_stride < min_u16
            || src_rgba16f.len() < src_row_u16_stride.checked_mul(height as usize)?
        {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
        for y in 0..height {
            let srow = &src_rgba16f[(y as usize) * src_row_u16_stride
                ..(y as usize) * src_row_u16_stride + min_u16];
            Self::tone_map_scrgb_fp16_row(srow, out.row_mut(y), sdr_white_nits);
        }
        Some(out)
    }

    /// 整帧 HDR10 PQ10 表面映射输出为 `ImageBuf(Bgra8Straight)`。
    pub fn tone_map_hdr10_pq10_surface(
        src_rgb10a2: &[u32],
        src_row_u32_stride: usize,
        width: u32,
        height: u32,
        sdr_white_nits: f32,
    ) -> Option<ImageBuf> {
        let min_u32 = width as usize;
        if src_row_u32_stride < min_u32
            || src_rgb10a2.len() < src_row_u32_stride.checked_mul(height as usize)?
        {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
        for y in 0..height {
            let srow = &src_rgb10a2[(y as usize) * src_row_u32_stride
                ..(y as usize) * src_row_u32_stride + min_u32];
            Self::tone_map_hdr10_pq10_row(srow, out.row_mut(y), sdr_white_nits);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pq10_encode_nits(nits: f64) -> u32 {
        const M1: f64 = 2610.0 / 16384.0;
        const M2: f64 = 2523.0 / 32.0;
        const C1: f64 = 3424.0 / 4096.0;
        const C2: f64 = 2413.0 / 128.0;
        const C3: f64 = 2392.0 / 128.0;
        let y = (nits / 10000.0).clamp(0.0, 1.0).powf(M1);
        let pq = ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2);
        (pq * 1023.0).round().clamp(0.0, 1023.0) as u32
    }

    #[test]
    fn hdr_scrgb_fp16_preserves_1_to_1_sdr_white_and_rolls_off_highlights_preserving_hue() {
        let sdr_white_h = f32_to_half_float(3.0);
        let mid_gray_lin = ((0.5_f64 + 0.055) / 1.055).powf(2.4) as f32;
        let mid_gray_h = f32_to_half_float(mid_gray_lin * 3.0);
        let hdr_r = f32_to_half_float(6.0);
        let hdr_g = f32_to_half_float(3.0);
        let hdr_b = f32_to_half_float(0.0);
        let one_h = f32_to_half_float(1.0);

        let src = [
            sdr_white_h, sdr_white_h, sdr_white_h, one_h,
            mid_gray_h, mid_gray_h, mid_gray_h, one_h,
            hdr_r, hdr_g, hdr_b, one_h,
        ];
        let mut dst = [0u8; 12];
        HdrToneMap::tone_map_scrgb_fp16_row(&src, &mut dst, 240.0);

        assert_eq!(&dst[0..4], &[255, 255, 255, 255]);
        assert!((dst[4] as i32 - 128).abs() <= 1);
        assert!((dst[5] as i32 - 128).abs() <= 1);
        assert!((dst[6] as i32 - 128).abs() <= 1);
        assert_eq!(dst[10], 255);
        assert!(dst[9] > dst[8] && dst[8] > 0);
    }

    #[test]
    fn hdr10_pq10_decodes_240_nits_white_to_exact_255_and_handles_1000_nits_peak() {
        let code_240 = pq10_encode_nits(240.0);
        let code_1000 = pq10_encode_nits(1000.0);
        let pack = |r: u32, g: u32, b: u32| (r & 0x3FF) | ((g & 0x3FF) << 10) | ((b & 0x3FF) << 20);
        let src = [
            pack(code_240, code_240, code_240),
            pack(0, 0, 0),
            pack(code_1000, code_240, 0),
        ];
        let mut dst = [0u8; 12];
        HdrToneMap::tone_map_hdr10_pq10_row(&src, &mut dst, 240.0);

        assert!(dst[0] >= 254 && dst[1] >= 254 && dst[2] >= 254 && dst[3] == 255);
        assert_eq!(&dst[4..8], &[0, 0, 0, 255]);
        assert_eq!(dst[10], 255);
        assert!(dst[10] > dst[9] && dst[9] >= dst[8]);

        let surf = HdrToneMap::tone_map_hdr10_pq10_surface(&src, 3, 3, 1, 240.0).unwrap();
        assert_eq!(surf.width(), 3);
        assert_eq!(surf.height(), 1);
        assert_eq!(surf.row(0), &dst);
    }

    #[test]
    fn negative_gamut_and_non_finite_values_are_sanitized_without_hue_clipping() {
        let px = HdrToneMap::linear_rec709_to_bgra8(0.8, 0.2, -0.15);
        assert!(px[2] > px[1] && px[3] == 255);
        let nan_px = HdrToneMap::linear_rec709_to_bgra8(f32::NAN, f32::NEG_INFINITY, 0.0);
        assert_eq!(nan_px, [0, 0, 0, 255]);
    }
}

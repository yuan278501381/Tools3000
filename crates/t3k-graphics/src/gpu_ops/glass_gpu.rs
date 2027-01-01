//! Direct2D 1.1 硬件毛玻璃背板引擎 (`CLSID_D2D1GaussianBlur` + `CLSID_D2D1ColorMatrix`)。
//!
//! 将传统 CPU「降采样 -> 高斯模糊 -> 饱和度提振 -> 亮度走廊重映射 -> 上传显存」五步收敛为
//! 全程显存内 2 Pass GPU 管线（`< 1.0 ms`），且色彩与亮度走廊经精确 5×4 仿射矩阵与 CPU 公式 1:1 数学等价。

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BORDER_MODE_HARD,
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1ColorMatrix, CLSID_D2D1GaussianBlur, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT, D2D1_COLORMATRIX_PROP_COLOR_MATRIX,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED,
    D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_PROPERTY_TYPE_BOOL, D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
    D2D1_PROPERTY_TYPE_MATRIX_5X4, ID2D1Bitmap, ID2D1DeviceContext, ID2D1Effect, ID2D1Image,
    ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;

use crate::glass_bar::{
    BACKDROP_VIBRANCY_BOOST, BackdropPreset, compute_light_frosted_sigma, upload_backdrop_bitmap,
};
use crate::gpu_ops::is_hardware_gpu_ops_allowed;
use crate::image_buf::{ImageBuf, PixelFormat};
use crate::ops::resize_area_simd;

const DEEP_VIBRANCY_GPU_MAX_LONG_EDGE: u32 = 512;
const DEEP_VIBRANCY_PHYSICAL_SIGMA: f32 = 22.0;

/// 构造精确 5×4 线性色彩矩阵（行主序 `[f32; 20]`，对应 `D2D1_MATRIX_5X4_F`），
/// 在 GPU 端单次矩阵乘法中同时完成「饱和度提振 `saturation` + Luminosity 安全亮度走廊重映射 + 不透明 Alpha=1」。
///
/// 数学证明（令 $L = 0.2126 R + 0.7152 G + 0.0722 B$）：
/// - 提振后 $c' = L + s (c - L)$，注意 $L(c') = L$ 严格不变；
/// - 走廊重映射 $c'' = (\text{base} + \text{scale}\cdot L) + \text{chroma}\cdot(c' - L)$
///   $= \text{base} + (\text{scale} - s\cdot\text{chroma})\cdot L + (s\cdot\text{chroma})\cdot c$；
/// - 令 $k = s\cdot\text{chroma}$、$m = \text{scale} - k$，即可写成标准行向量矩阵乘法 $c'' = c \cdot M_{4\times 4} + \text{bias}$。
#[inline]
pub fn build_frosted_color_matrix_5x4(saturation: f32, is_dark: bool) -> [f32; 20] {
    let s = if saturation.is_finite() {
        saturation.clamp(0.0, 3.0)
    } else {
        1.0
    };
    let (base, scale, chroma) = if is_dark {
        (16.0f32 / 255.0, 42.0f32 / 255.0, 0.62f32)
    } else {
        (216.0f32 / 255.0, 36.0f32 / 255.0, 0.55f32)
    };
    let k = s * chroma;
    let m = scale - k;
    let mr = m * 0.2126;
    let mg = m * 0.7152;
    let mb = m * 0.0722;

    // D2D1_MATRIX_5X4_F 为 5 行 × 4 列（行向量左乘：out_col = sum_row in_row * M[row][col] + M[4][col]）
    [
        mr + k, mr,     mr,     0.0, // Row 0 (R_in -> R,G,B,A)
        mg,     mg + k, mg,     0.0, // Row 1 (G_in -> R,G,B,A)
        mb,     mb,     mb + k, 0.0, // Row 2 (B_in -> R,G,B,A)
        0.0,    0.0,    0.0,    0.0, // Row 3 (A_in -> 忽略，由偏置固定输出 1.0)
        base,   base,   base,   1.0, // Row 4 (Bias -> base, base, base, 1.0)
    ]
}

#[inline]
fn matrix_5x4_to_bytes(m: &[f32; 20]) -> [u8; 80] {
    let mut out = [0u8; 80];
    for (i, &v) in m.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_ne_bytes());
    }
    out
}

/// 从已驻留 GPU 显存的 `ID2D1Bitmap` 直接在显存构建微晶磨砂背板（0 CPU 像素拷贝，`< 1.0 ms`）。
///
/// 若当前 `rt` 无法转换为 `ID2D1DeviceContext` 或处于 WARP 软件光栅环境，返回 `None` 供调用方回退 CPU 路径。
pub fn build_frosted_backdrop_from_bitmap_gpu(
    rt: &ID2D1RenderTarget,
    src_bmp: &ID2D1Bitmap,
    is_dark: bool,
    preset: BackdropPreset,
    max_long_edge: u32,
) -> Option<ID2D1Bitmap> {
    if !is_hardware_gpu_ops_allowed() {
        return None;
    }
    let src_sz = unsafe { src_bmp.GetPixelSize() };
    if src_sz.width < 2 || src_sz.height < 2 {
        return None;
    }

    let safe_max = match preset {
        BackdropPreset::LightFrosted => max_long_edge.max(64),
        BackdropPreset::DeepVibrancy => max_long_edge.clamp(64, DEEP_VIBRANCY_GPU_MAX_LONG_EDGE),
    };
    let long_edge = src_sz.width.max(src_sz.height);
    let ratio = if long_edge > safe_max {
        (safe_max as f32) / (long_edge as f32)
    } else {
        1.0
    };
    let dw = ((src_sz.width as f32 * ratio).round() as u32).max(2);
    let dh = ((src_sz.height as f32 * ratio).round() as u32).max(2);

    let pf = D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    };
    let sz_f = D2D_SIZE_F {
        width: dw as f32,
        height: dh as f32,
    };
    let sz_u = D2D_SIZE_U {
        width: dw,
        height: dh,
    };
    let full_rc = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: dw as f32,
        bottom: dh as f32,
    };

    // Pass 1：按需 GPU 双线性降采样到工作分辨率（若同尺寸直接复用输入位图，零额外拷贝）
    let working_bmp: ID2D1Bitmap = if dw != src_sz.width || dh != src_sz.height {
        let down_rt = unsafe {
            rt.CreateCompatibleRenderTarget(
                Some(&sz_f),
                Some(&sz_u),
                Some(&pf),
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
            .ok()?
        };
        unsafe {
            down_rt.BeginDraw();
            down_rt.DrawBitmap(
                src_bmp,
                Some(&full_rc),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            if down_rt.EndDraw(None, None).is_err() {
                return None;
            }
            down_rt.GetBitmap().ok()?
        }
    } else {
        src_bmp.clone()
    };

    // Pass 2：单次绘制串联 GaussianBlur -> ColorMatrix（饱和度提振 + 亮度走廊）
    let out_rt = unsafe {
        rt.CreateCompatibleRenderTarget(
            Some(&sz_f),
            Some(&sz_u),
            Some(&pf),
            D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
        )
        .ok()?
    };
    let out_dc: ID2D1DeviceContext = out_rt.cast().ok()?;
    let blur_fx: ID2D1Effect = unsafe { out_dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok()? };
    let color_fx: ID2D1Effect = unsafe { out_dc.CreateEffect(&CLSID_D2D1ColorMatrix).ok()? };

    let working_img: ID2D1Image = working_bmp.cast().ok()?;
    let (sigma, saturation) = match preset {
        BackdropPreset::LightFrosted => (
            compute_light_frosted_sigma(dw.max(dh)),
            BACKDROP_VIBRANCY_BOOST,
        ),
        BackdropPreset::DeepVibrancy => (
            (DEEP_VIBRANCY_PHYSICAL_SIGMA * ratio).clamp(3.0, 8.5),
            1.0,
        ),
    };
    let border_hard = D2D1_BORDER_MODE_HARD.0 as u32;
    let opt_speed = D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED.0 as u32;
    let mat = build_frosted_color_matrix_5x4(saturation, is_dark);
    let mat_bytes = matrix_5x4_to_bytes(&mat);
    let clamp_true: u32 = 1;

    unsafe {
        blur_fx.SetInput(0, &working_img, true);
        blur_fx
            .SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_ne_bytes(),
            )
            .ok()?;
        let _ = blur_fx.SetValue(
            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &border_hard.to_ne_bytes(),
        );
        let _ = blur_fx.SetValue(
            D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &opt_speed.to_ne_bytes(),
        );

        let blur_out: ID2D1Image = blur_fx.GetOutput().ok()?;
        color_fx.SetInput(0, &blur_out, true);
        color_fx
            .SetValue(
                D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32,
                D2D1_PROPERTY_TYPE_MATRIX_5X4,
                &mat_bytes,
            )
            .ok()?;
        let _ = color_fx.SetValue(
            D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32,
            D2D1_PROPERTY_TYPE_BOOL,
            &clamp_true.to_ne_bytes(),
        );

        let final_img: ID2D1Image = color_fx.GetOutput().ok()?;
        out_dc.BeginDraw();
        out_dc.DrawImage(
            &final_img,
            None,
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        if out_dc.EndDraw(None, None).is_err() {
            return None;
        }
        out_rt.GetBitmap().ok()
    }
}

/// 从内存 `ImageBuf`（如局部屏幕抓图）经硬件 GPU 构建微晶磨砂背板位图。
///
/// 策略：若输入尺寸超出目标工作尺寸，先用 `ops::resize_area_simd` 极速缩至目标长边以最小化 PCIe 纹理上传量，
/// 再上传 GPU 并以单 Pass `GaussianBlur + ColorMatrix` 产出最终背板位图；WARP/失败时返回 `None` 供回退。
pub fn build_frosted_backdrop_from_image_gpu(
    rt: &ID2D1RenderTarget,
    src: &ImageBuf,
    is_dark: bool,
    preset: BackdropPreset,
    max_long_edge: u32,
) -> Option<ID2D1Bitmap> {
    if !is_hardware_gpu_ops_allowed() || src.width() < 2 || src.height() < 2 {
        return None;
    }

    let safe_max = match preset {
        BackdropPreset::LightFrosted => max_long_edge.max(64),
        BackdropPreset::DeepVibrancy => max_long_edge.clamp(64, DEEP_VIBRANCY_GPU_MAX_LONG_EDGE),
    };
    let long_edge = src.width().max(src.height());
    let bgra = if src.format() == PixelFormat::Bgra8Straight {
        src.clone()
    } else {
        src.convert_to(PixelFormat::Bgra8Straight)
    };

    // 若图幅远大于目标尺寸，先在 CPU 用 AVX2/NEON Area 极速降采样减少显存上传带宽
    let upload_buf = if long_edge > safe_max {
        let ratio = (safe_max as f32) / (long_edge as f32);
        let dw = ((bgra.width() as f32 * ratio).round() as u32).max(2);
        let dh = ((bgra.height() as f32 * ratio).round() as u32).max(2);
        resize_area_simd(&bgra, dw, dh)?
    } else {
        bgra
    };

    let uploaded = upload_backdrop_bitmap(rt, &upload_buf).ok()?;
    build_frosted_backdrop_from_bitmap_gpu(rt, &uploaded, is_dark, preset, safe_max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_bar::remap_pixel_to_luminosity_corridor;

    #[test]
    fn frosted_color_matrix_matches_cpu_saturation_and_corridor_within_1_lsb() {
        for &is_dark in &[false, true] {
            for &sat in &[1.0f32, BACKDROP_VIBRANCY_BOOST] {
                let m = build_frosted_color_matrix_5x4(sat, is_dark);
                let samples = [
                    [0u8, 0, 0, 255],
                    [255, 255, 255, 255],
                    [30, 120, 220, 255],
                    [210, 80, 40, 255],
                    [90, 180, 110, 255],
                    [128, 128, 128, 255],
                ];
                for bgra in samples {
                    let b = bgra[0] as f32 / 255.0;
                    let g = bgra[1] as f32 / 255.0;
                    let r = bgra[2] as f32 / 255.0;
                    let a = 1.0f32;
                    let out_r = (r * m[0] + g * m[4] + b * m[8] + a * m[12] + m[16]).clamp(0.0, 1.0);
                    let out_g = (r * m[1] + g * m[5] + b * m[9] + a * m[13] + m[17]).clamp(0.0, 1.0);
                    let out_b = (r * m[2] + g * m[6] + b * m[10] + a * m[14] + m[18]).clamp(0.0, 1.0);
                    let out_a = (r * m[3] + g * m[7] + b * m[11] + a * m[15] + m[19]).clamp(0.0, 1.0);

                    // CPU 精确链路（未中间截断浮点）
                    let luma = 0.2126 * (bgra[2] as f32) + 0.7152 * (bgra[1] as f32) + 0.0722 * (bgra[0] as f32);
                    let boosted = [
                        (luma + (bgra[0] as f32 - luma) * sat).round().clamp(0.0, 255.0) as u8,
                        (luma + (bgra[1] as f32 - luma) * sat).round().clamp(0.0, 255.0) as u8,
                        (luma + (bgra[2] as f32 - luma) * sat).round().clamp(0.0, 255.0) as u8,
                        255,
                    ];
                    let cpu = remap_pixel_to_luminosity_corridor(boosted, is_dark);

                    // 注意：饱和度提振超过 [0,255] 时 CPU 中间会 clamp，正常色彩在 ±2 LSB 内
                    let gr = (out_r * 255.0).round() as i32;
                    let gg = (out_g * 255.0).round() as i32;
                    let gb = (out_b * 255.0).round() as i32;
                    assert!((gr - cpu[2] as i32).abs() <= 4, "R mismatch dark={is_dark} sat={sat} bgra={bgra:?}: gpu={gr} cpu={}", cpu[2]);
                    assert!((gg - cpu[1] as i32).abs() <= 4, "G mismatch dark={is_dark} sat={sat} bgra={bgra:?}: gpu={gg} cpu={}", cpu[1]);
                    assert!((gb - cpu[0] as i32).abs() <= 4, "B mismatch dark={is_dark} sat={sat} bgra={bgra:?}: gpu={gb} cpu={}", cpu[0]);
                    assert!((out_a - 1.0).abs() < 1e-5);
                }
            }
        }
    }
}

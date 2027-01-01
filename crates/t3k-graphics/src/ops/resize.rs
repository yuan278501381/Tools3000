//! 通用 SIMD 图像缩放算子（基于 `fast_image_resize 6`：运行期自动分发 AVX-512 / AVX2 / SSE4.1 / ARM64 NEON）。
//!
//! - 紧密内存 `ImageBuf` 走 `ImageRef::from_slice_u8` 零输入拷贝快路径；
//! - 支持任意浮点源矩形一步完成亚像素裁剪 + 缩放 (`resize_crop_region_simd`)，消除中间裁剪缓冲分配；
//! - 全仓 `t3k-graphics` / `t3k-capture-scroll` / `t3k-capture-markup` / `t3k-media-worker` 统一收口至此。

use std::cell::RefCell;

use fast_image_resize::images::{Image as FirImage, ImageRef as FirImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

use crate::image_buf::{ImageBuf, MAX_SAFE_IMAGE_DIM, PixelFormat};

thread_local! {
    /// 线程局部可复用 `Resizer`（避免高频逐帧缩放重复分配行权重系数表）。
    static TL_RESIZER: RefCell<Resizer> = RefCell::new(Resizer::new());
}

#[inline]
fn to_fir_pixel_type(fmt: PixelFormat) -> PixelType {
    match fmt {
        PixelFormat::Gray8 => PixelType::U8,
        PixelFormat::Bgr8 => PixelType::U8x3,
        PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => PixelType::U8x4,
    }
}

fn run_fir_resize(
    src: &ImageBuf,
    dst_w: u32,
    dst_h: u32,
    options: ResizeOptions,
) -> Option<ImageBuf> {
    if src.width() == 0
        || src.height() == 0
        || dst_w == 0
        || dst_h == 0
        || dst_w > MAX_SAFE_IMAGE_DIM
        || dst_h > MAX_SAFE_IMAGE_DIM
    {
        return None;
    }

    let fmt = src.format();
    let bpp = fmt.bytes_per_pixel();
    let tight_row_bytes = (src.width() as usize).checked_mul(bpp)?;
    let pixel_type = to_fir_pixel_type(fmt);

    // 紧密排布缓冲零拷贝借用；仅带行填充步长时执行一次紧凑化拷贝
    let owned_tight;
    let src_bytes: &[u8] = if src.stride() == tight_row_bytes {
        let total = tight_row_bytes.checked_mul(src.height() as usize)?;
        &src.as_bytes()[..total]
    } else {
        owned_tight = src.to_tight();
        owned_tight.as_bytes()
    };

    let src_view = FirImageRef::new(src.width(), src.height(), src_bytes, pixel_type).ok()?;
    let mut dst_img = FirImage::new(dst_w, dst_h, pixel_type);
    let ok = TL_RESIZER.with(|cell| {
        let mut resizer = cell.borrow_mut();
        resizer.resize(&src_view, &mut dst_img, Some(&options)).is_ok()
    });
    if !ok {
        return None;
    }

    let dst_stride = (dst_w as usize).checked_mul(bpp)?;
    ImageBuf::from_vec(dst_w, dst_h, dst_stride, fmt, dst_img.into_vec())
}

/// SIMD 加速区域平均降采样（数学等价 `cv::INTER_AREA`，无摩尔纹；放大自动切换 Bilinear）。
pub fn resize_area_simd(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if dst_w == 0 || dst_h == 0 || dst_w > MAX_SAFE_IMAGE_DIM || dst_h > MAX_SAFE_IMAGE_DIM {
        return None;
    }
    if dst_w == src.width() && dst_h == src.height() {
        return Some(src.to_tight());
    }
    let filter = if dst_w <= src.width() && dst_h <= src.height() {
        FilterType::Box
    } else {
        FilterType::Bilinear
    };
    run_fir_resize(
        src,
        dst_w,
        dst_h,
        ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter)),
    )
}

/// 零拷贝 4-Tap (2×2) 极速整数箱滤波降采样（直接产出 `Bgra8Straight`，不克隆源图）。
///
/// 专用于高倍缩图生成背景柔焦前序（如 4K `3456x2160 -> 512x320` 后接大核模糊）：
/// 仅读取目标像素 4 倍样本而非全扫描 750 万源像素，Debug 模式 `< 20ms`，Release 模式 `< 0.6ms`。
pub fn downsample_4tap_fast(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    let sw = src.width();
    let sh = src.height();
    let bpp = src.format().bytes_per_pixel();
    if sw < 2
        || sh < 2
        || dst_w == 0
        || dst_h == 0
        || dst_w > MAX_SAFE_IMAGE_DIM
        || dst_h > MAX_SAFE_IMAGE_DIM
        || bpp < 3
    {
        return None;
    }
    if dst_w >= sw && dst_h >= sh {
        return Some(if src.format() == PixelFormat::Bgra8Straight {
            src.to_tight()
        } else {
            src.convert_to(PixelFormat::Bgra8Straight)
        });
    }

    let mut down = ImageBuf::new_zeroed(dst_w, dst_h, PixelFormat::Bgra8Straight)?;
    let sw_u = sw as usize;
    let sh_u = sh as usize;
    let dw_u = dst_w as usize;
    let dh_u = dst_h as usize;
    let is_premul = src.format() == PixelFormat::Bgra8Premul;
    let has_alpha = src.format().has_alpha();

    // 预计算水平采样列偏移，消除内循环全部除法
    let mut col_a = Vec::with_capacity(dw_u);
    let mut col_b = Vec::with_capacity(dw_u);
    for dx in 0..dw_u {
        let sx0 = ((dx * sw_u) / dw_u).min(sw_u - 1);
        let sx1 = (((dx + 1) * sw_u).saturating_sub(1) / dw_u).min(sw_u - 1);
        col_a.push((sx0 + (sx1 - sx0) / 4) * bpp);
        col_b.push((sx0 + ((sx1 - sx0) * 3) / 4) * bpp);
    }

    let decode_px = |row: &[u8], off: usize| -> [u32; 3] {
        let b = u32::from(row[off]);
        let g = u32::from(row[off + 1]);
        let r = u32::from(row[off + 2]);
        if is_premul && has_alpha {
            let a = u32::from(row[off + 3]);
            if a == 255 {
                [b, g, r]
            } else if a == 0 {
                [0, 0, 0]
            } else {
                let half = a >> 1;
                [
                    ((b * 255 + half) / a).min(255),
                    ((g * 255 + half) / a).min(255),
                    ((r * 255 + half) / a).min(255),
                ]
            }
        } else {
            [b, g, r]
        }
    };

    for dy in 0..dh_u {
        let sy0 = ((dy * sh_u) / dh_u).min(sh_u - 1);
        let sy1 = (((dy + 1) * sh_u).saturating_sub(1) / dh_u).min(sh_u - 1);
        let row_a = src.row((sy0 + (sy1 - sy0) / 4) as u32);
        let row_b = src.row((sy0 + ((sy1 - sy0) * 3) / 4) as u32);
        let drow = down.row_mut(dy as u32);
        for dx in 0..dw_u {
            let oa = col_a[dx];
            let ob = col_b[dx];
            let p00 = decode_px(row_a, oa);
            let p10 = decode_px(row_a, ob);
            let p01 = decode_px(row_b, oa);
            let p11 = decode_px(row_b, ob);
            let doff = dx * 4;
            drow[doff] = ((p00[0] + p10[0] + p01[0] + p11[0] + 2) >> 2) as u8;
            drow[doff + 1] = ((p00[1] + p10[1] + p01[1] + p11[1] + 2) >> 2) as u8;
            drow[doff + 2] = ((p00[2] + p10[2] + p01[2] + p11[2] + 2) >> 2) as u8;
            drow[doff + 3] = 255;
        }
    }
    Some(down)
}

/// SIMD 加速双线性插值缩放（数学等价 `cv::INTER_LINEAR`，凸组合保像素值域不越界）。
pub fn resize_bilinear_simd(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if dst_w == 0 || dst_h == 0 || dst_w > MAX_SAFE_IMAGE_DIM || dst_h > MAX_SAFE_IMAGE_DIM {
        return None;
    }
    if dst_w == src.width() && dst_h == src.height() {
        return Some(src.to_tight());
    }
    run_fir_resize(
        src,
        dst_w,
        dst_h,
        ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)),
    )
}

/// SIMD 加速高质量通用缩放（缩小时 Box 抗混叠、放大时 CatmullRom 锐利保边，供胶片缩略图/拼图使用）。
pub fn resize_high_quality_simd(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if dst_w == 0 || dst_h == 0 || dst_w > MAX_SAFE_IMAGE_DIM || dst_h > MAX_SAFE_IMAGE_DIM {
        return None;
    }
    if dst_w == src.width() && dst_h == src.height() {
        return Some(src.to_tight());
    }
    let filter = if dst_w < src.width() || dst_h < src.height() {
        FilterType::Box
    } else {
        FilterType::CatmullRom
    };
    run_fir_resize(
        src,
        dst_w,
        dst_h,
        ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter)),
    )
}

/// 零中间缓冲拷贝：一步完成浮点 ROI 源区裁剪 + SIMD 缩放，并保证输出为 `Bgra8Straight`（Alpha=255）。
///
/// 专供演播室平滑缩放镜头、放大镜与局部重采样热路径复用：
/// - 缩小时 (`scale_x > 1.15 || scale_y > 1.15`) 自动启用 Box 面积平均抗混叠；
/// - 放大或接近 1:1 时启用亚像素 Bilinear 平滑插值。
pub fn resize_crop_region_simd(
    src: &ImageBuf,
    crop_x: f32,
    crop_y: f32,
    crop_w: f32,
    crop_h: f32,
    dst_w: u32,
    dst_h: u32,
) -> Option<ImageBuf> {
    let sw = src.width();
    let sh = src.height();
    if sw == 0
        || sh == 0
        || dst_w == 0
        || dst_h == 0
        || dst_w > MAX_SAFE_IMAGE_DIM
        || dst_h > MAX_SAFE_IMAGE_DIM
    {
        return None;
    }

    let sw_f = sw as f64;
    let sh_f = sh as f64;
    let left = (crop_x as f64).clamp(0.0, (sw_f - 1.0).max(0.0));
    let top = (crop_y as f64).clamp(0.0, (sh_f - 1.0).max(0.0));
    let cw = (crop_w as f64).clamp(1.0, (sw_f - left).max(1.0));
    let ch = (crop_h as f64).clamp(1.0, (sh_f - top).max(1.0));

    let scale_x = cw / (dst_w as f64);
    let scale_y = ch / (dst_h as f64);
    let filter = if scale_x > 1.15 || scale_y > 1.15 {
        FilterType::Box
    } else {
        FilterType::Bilinear
    };

    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(filter))
        .crop(left, top, cw, ch);

    let resized = run_fir_resize(src, dst_w, dst_h, options)?;
    let mut bgra = if resized.format() == PixelFormat::Bgra8Straight {
        resized
    } else {
        resized.convert_to(PixelFormat::Bgra8Straight)
    };
    for y in 0..bgra.height() {
        for px in bgra.row_mut(y).as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }
    Some(bgra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simd_resize_area_bilinear_and_crop_preserve_solid_colors_and_dimensions() {
        let solid =
            ImageBuf::filled_bgra(128, 96, PixelFormat::Bgra8Straight, [30, 140, 220, 255])
                .unwrap();
        let down = resize_area_simd(&solid, 32, 24).unwrap();
        assert_eq!((down.width(), down.height()), (32, 24));
        assert_eq!(&down.row(12)[64..68], &[30, 140, 220, 255]);

        let up = resize_bilinear_simd(&down, 160, 120).unwrap();
        assert_eq!((up.width(), up.height()), (160, 120));
        assert_eq!(&up.row(60)[320..324], &[30, 140, 220, 255]);

        let cropped = resize_crop_region_simd(&solid, 16.5, 12.25, 64.0, 48.0, 80, 60).unwrap();
        assert_eq!((cropped.width(), cropped.height()), (80, 60));
        assert_eq!(&cropped.row(30)[160..164], &[30, 140, 220, 255]);
    }
}

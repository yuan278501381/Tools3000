//! `Windows::Media::Ocr` (`windows 0.101.0`) 惰性初始化引擎 + 纯 Rust 8×8 瓦片 CLAHE 局部对比度增强。
//!
//! 彻底替代 OpenCV `cv::createCLAHE`，冷启动零预载 WinRT OCR 运行时（仅首次探测/识别时按需惰性初始化）。

use std::sync::OnceLock;

use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine as WinRtOcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::engines::preprocess::preprocess_image_for_ocr;
use crate::policy::dedup::deduplicate_cross_block_overlaps;
use crate::policy::homoglyph::pad_image_for_windows_ocr;
use crate::policy::layout_xycut::assemble_lines_with_xycut;
use crate::types::{OcrError, OcrImage, OcrPixelFormat, OcrResult, OcrWordToken, PixelRect};

const WINRT_UPSCALE_HARD_CAP_PX: u32 = 3960;

/// Windows OCR 预处理缩放规划。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowsOcrScalePlan {
    pub border_pad: u32,
    pub target_width: u32,
    pub target_height: u32,
    pub scale_factor: f32,
    pub apply_unsharp_mask: bool,
}

/// 根据原图物理分辨率与 `Windows.Media.Ocr` 最大边上限规划预处理尺寸与留白方案。
pub fn plan_windows_ocr_scaling(
    src_width: u32,
    src_height: u32,
    engine_max_dim: u32,
) -> WindowsOcrScalePlan {
    let w = src_width.max(1);
    let h = src_height.max(1);
    let max_dim = engine_max_dim.max(512);
    let border_pad = if w.min(h) <= 64 { 16 } else { 12 };

    let padded_w = w + border_pad * 2;
    let padded_h = h + border_pad * 2;
    let max_padded = padded_w.max(padded_h);

    let effective_upscale_cap = max_dim.min(WINRT_UPSCALE_HARD_CAP_PX);
    let mut scale = 1.0f32;
    let mut unsharp = false;
    if max_padded > max_dim {
        scale = (max_dim as f32) / (max_padded as f32);
    } else if h < 48 || w < 120 {
        let up = (2.0f32).min((effective_upscale_cap as f32) / (max_padded as f32));
        if up > 1.05 {
            scale = up;
            unsharp = true;
        }
    } else if (1280..=2800).contains(&w) || (1280..=2800).contains(&h) {
        let up = (1.5f32).min((effective_upscale_cap as f32) / (max_padded as f32));
        if up > 1.05 {
            scale = up;
            unsharp = true;
        }
    }

    let target_w = (((padded_w as f32) * scale).round() as u32).clamp(1, max_dim);
    let target_h = (((padded_h as f32) * scale).round() as u32).clamp(1, max_dim);
    WindowsOcrScalePlan {
        border_pad,
        target_width: target_w,
        target_height: target_h,
        scale_factor: scale,
        apply_unsharp_mask: unsharp,
    }
}

/// 判定图像是否属于深色模式 UI / 黑底浅字截图特征（平均亮度 `< 108` 且暗像素占比 `>= 52%`）。
pub fn is_dark_background_image(image: &OcrImage) -> bool {
    if image.is_empty() {
        return false;
    }
    let gray = image.to_gray8();
    let step = ((gray.width.max(gray.height)) / 200).max(1);
    let mut sum = 0u64;
    let mut dark = 0u64;
    let mut total = 0u64;
    let mut y = 0u32;
    while y < gray.height {
        let row = gray.row(y);
        let mut x = 0u32;
        while x < gray.width {
            let v = row[x as usize] as u64;
            sum += v;
            if v < 110 {
                dark += 1;
            }
            total += 1;
            x += step;
        }
        y += step;
    }
    if total == 0 {
        return false;
    }
    let mean = (sum as f32) / (total as f32);
    let dark_ratio = (dark as f32) / (total as f32);
    mean < 108.0 && dark_ratio >= 0.52
}

/// 纯 Rust 8×8 瓦片受限对比度自适应直方图均衡化（CLAHE，彻底替代 OpenCV `cv::createCLAHE`）。
///
/// 算法步骤：
/// 1. 将灰度图划分为 `tiles_x x tiles_y`（默认 `8 x 8`）瓦片网格；
/// 2. 对每个瓦片统计 256-bin 直方图，按 `clip_limit * (tile_pixels / 256)` 裁剪超高尖峰并将余量均匀重分配到全部 256 bin；
/// 3. 计算每个瓦片的归一化累积分布函数 LUT (`[u8; 256]`)；
/// 4. 对整图每个像素按其相对 4 个邻近瓦片中心的双线性权重插值映射，平滑消除瓦片接缝。
pub fn apply_clahe_gray8(gray: &OcrImage, clip_limit: f32, tiles_x: usize, tiles_y: usize) -> OcrImage {
    let gray = if gray.format == OcrPixelFormat::Gray8 {
        gray.clone()
    } else {
        gray.to_gray8()
    };
    if gray.is_empty() || gray.width < 4 || gray.height < 4 {
        return gray;
    }

    let w = gray.width as usize;
    let h = gray.height as usize;
    let tx = tiles_x.clamp(1, w.min(16));
    let ty = tiles_y.clamp(1, h.min(16));
    let clip = if clip_limit.is_finite() && clip_limit > 0.0 {
        clip_limit
    } else {
        2.0
    };

    // 1. 构造每个瓦片的边界与中心坐标
    let mut x_bounds = Vec::with_capacity(tx + 1);
    for i in 0..=tx {
        x_bounds.push((i * w) / tx);
    }
    let mut y_bounds = Vec::with_capacity(ty + 1);
    for j in 0..=ty {
        y_bounds.push((j * h) / ty);
    }

    // 2. 计算每个瓦片的裁剪均衡 LUT
    let mut luts = vec![[0u8; 256]; tx * ty];
    for gy in 0..ty {
        let y0 = y_bounds[gy];
        let y1 = y_bounds[gy + 1].max(y0 + 1).min(h);
        for gx in 0..tx {
            let x0 = x_bounds[gx];
            let x1 = x_bounds[gx + 1].max(x0 + 1).min(w);
            let mut hist = [0u32; 256];
            let mut tile_pixels = 0u32;
            for y in y0..y1 {
                let row = gray.row(y as u32);
                for &v in &row[x0..x1] {
                    hist[v as usize] += 1;
                    tile_pixels += 1;
                }
            }
            if tile_pixels == 0 {
                for (i, slot) in luts[gy * tx + gx].iter_mut().enumerate() {
                    *slot = i as u8;
                }
                continue;
            }

            // 裁剪超高 bin 并将超额计数均匀重分配（带余数轮询防止截断丢计数）
            let limit = (((clip * (tile_pixels as f32)) / 256.0).round() as u32).max(1);
            let mut excess = 0u32;
            for bin in &mut hist {
                if *bin > limit {
                    excess += *bin - limit;
                    *bin = limit;
                }
            }
            let avg_inc = excess / 256;
            let mut rem = excess % 256;
            for bin in &mut hist {
                *bin += avg_inc;
                if rem > 0 {
                    *bin += 1;
                    rem -= 1;
                }
            }

            // CDF 映射表
            let lut = &mut luts[gy * tx + gx];
            let denom = tile_pixels.max(1) as f32;
            let mut cdf = 0u32;
            for (v, &cnt) in hist.iter().enumerate() {
                cdf += cnt;
                let mapped = ((cdf as f32) * 255.0 / denom).round().clamp(0.0, 255.0) as u8;
                lut[v] = mapped;
            }
        }
    }

    // 3. 逐像素按四邻近瓦片中心双线性插值输出
    let x_centers: Vec<f32> = (0..tx)
        .map(|i| ((x_bounds[i] + x_bounds[i + 1]) as f32) * 0.5 - 0.5)
        .collect();
    let y_centers: Vec<f32> = (0..ty)
        .map(|j| ((y_bounds[j] + y_bounds[j + 1]) as f32) * 0.5 - 0.5)
        .collect();

    let mut out = OcrImage::new_zeroed(gray.width, gray.height, OcrPixelFormat::Gray8)
        .expect("validated dimensions");

    for y in 0..h {
        let fy = y as f32;
        let (gy0, gy1, wy) = locate_tile_weights(fy, &y_centers);
        let srow = gray.row(y as u32);
        let drow = out.row_mut(y as u32);
        for x in 0..w {
            let fx = x as f32;
            let (gx0, gx1, wx) = locate_tile_weights(fx, &x_centers);
            let pix = srow[x] as usize;
            let v00 = luts[gy0 * tx + gx0][pix] as f32;
            let v10 = luts[gy0 * tx + gx1][pix] as f32;
            let v01 = luts[gy1 * tx + gx0][pix] as f32;
            let v11 = luts[gy1 * tx + gx1][pix] as f32;
            let top = v00 * (1.0 - wx) + v10 * wx;
            let bot = v01 * (1.0 - wx) + v11 * wx;
            drow[x] = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn locate_tile_weights(pos: f32, centers: &[f32]) -> (usize, usize, f32) {
    let n = centers.len();
    if n <= 1 || pos <= centers[0] {
        return (0, 0, 0.0);
    }
    if pos >= centers[n - 1] {
        return (n - 1, n - 1, 0.0);
    }
    let mut hi = 1usize;
    while hi < n && centers[hi] < pos {
        hi += 1;
    }
    let lo = hi - 1;
    let span = (centers[hi] - centers[lo]).max(1e-4);
    let w = ((pos - centers[lo]) / span).clamp(0.0, 1.0);
    (lo, hi, w)
}

/// 针对黑底白字代码、暗色毛玻璃或低对比度截图执行 8×8 CLAHE 局部增强与智能反相预处理。
pub fn enhance_image_for_recognition(image: &OcrImage) -> (OcrImage, bool) {
    if image.is_empty() {
        return (image.clone(), false);
    }
    let dark = is_dark_background_image(image);
    let mut gray = image.to_gray8();
    if dark {
        gray = gray.invert();
    }
    let clahe = apply_clahe_gray8(&gray, 2.2, 8, 8);
    // 0.72 CLAHE + 0.28 原灰度柔和融合，保留笔画锐度抑制纯背景噪点放大
    let mut blended = OcrImage::new_zeroed(gray.width, gray.height, OcrPixelFormat::Gray8)
        .expect("validated dimensions");
    for (i, dst) in blended.data.iter_mut().enumerate() {
        let v = (clahe.data[i] as f32) * 0.72 + (gray.data[i] as f32) * 0.28;
        *dst = v.round().clamp(0.0, 255.0) as u8;
    }
    (blended.to_bgr8(), dark)
}

/// Windows.Media.Ocr 可用语言包探测快照（经 `OnceLock` 惰性初始化，冷启动 0 开销）。
#[derive(Debug, Clone)]
pub struct WinRtOcrCapabilities {
    pub available: bool,
    pub has_chinese_pack: bool,
    pub max_image_dimension: u32,
    pub language_tags: Vec<String>,
}

static WINRT_OCR_CAPS: OnceLock<WinRtOcrCapabilities> = OnceLock::new();

fn ensure_com_mta_on_thread() {
    // 忽略 RPC_E_CHANGED_MODE（若当前线程已 STA 初始化，WinRT 仍可正常调用）
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn probe_winrt_ocr_capabilities_once() -> WinRtOcrCapabilities {
    ensure_com_mta_on_thread();
    let max_dim = WinRtOcrEngine::MaxImageDimension().unwrap_or(2600);
    let mut tags = Vec::new();
    let mut has_zh = false;

    if let Ok(langs) = WinRtOcrEngine::AvailableRecognizerLanguages() {
        let count = langs.Size().unwrap_or(0);
        for i in 0..count {
            if let Ok(lang) = langs.GetAt(i)
                && let Ok(tag_hstr) = lang.LanguageTag()
            {
                let tag = tag_hstr.to_string_lossy();
                let low = tag.to_ascii_lowercase();
                if low.starts_with("zh-hans")
                    || low.starts_with("zh-cn")
                    || low.starts_with("zh-sg")
                    || low == "zh"
                {
                    has_zh = true;
                }
                tags.push(tag);
            }
        }
    }

    WinRtOcrCapabilities {
        available: !tags.is_empty(),
        has_chinese_pack: has_zh,
        max_image_dimension: max_dim,
        language_tags: tags,
    }
}

/// 惰性探测本机 `Windows.Media.Ocr` 可用语言包（冷启不触发）。
pub fn winrt_ocr_capabilities() -> &'static WinRtOcrCapabilities {
    WINRT_OCR_CAPS.get_or_init(probe_winrt_ocr_capabilities_once)
}

const WINRT_TALL_TILE_OVERLAP_PX: u32 = 128;

/// 规划超限长图的纵向重叠切片范围 `[(y_start, tile_height), ...]`。
pub fn plan_winrt_vertical_tiles(height: u32, max_dim: u32) -> Vec<(u32, u32)> {
    let limit = max_dim.max(512);
    if height <= limit {
        return vec![(0, height)];
    }
    let tile_h = limit.saturating_sub(32).max(512);
    let overlap = WINRT_TALL_TILE_OVERLAP_PX.min(tile_h / 4);
    let stride = tile_h.saturating_sub(overlap).max(128);
    let mut tiles = Vec::new();
    let mut y = 0u32;
    while y < height {
        let h = tile_h.min(height - y);
        tiles.push((y, h));
        if y + h >= height {
            break;
        }
        y = y.saturating_add(stride);
    }
    tiles
}

fn recognize_single_bitmap_winrt(
    engine: &WinRtOcrEngine,
    image: &OcrImage,
    max_dim: u32,
) -> Result<Vec<OcrResult>, OcrError> {
    let plan = plan_windows_ocr_scaling(image.width, image.height, max_dim);
    let padded = pad_image_for_windows_ocr(image, plan.border_pad).image;
    let scaled = if padded.width != plan.target_width || padded.height != plan.target_height {
        padded
            .resize_bilinear(plan.target_width, plan.target_height)
            .unwrap_or(padded)
    } else {
        padded
    };
    let bgra = scaled.to_bgra8();

    let writer = DataWriter::new()
        .map_err(|e| OcrError::RuntimeFailure(format!("DataWriter::new failed: {e}")))?;
    writer
        .WriteBytes(&bgra.data)
        .map_err(|e| OcrError::RuntimeFailure(format!("DataWriter::WriteBytes failed: {e}")))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| OcrError::RuntimeFailure(format!("DataWriter::DetachBuffer failed: {e}")))?;

    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        bgra.width as i32,
        bgra.height as i32,
    )
    .map_err(|e| OcrError::RuntimeFailure(format!("SoftwareBitmap create failed: {e}")))?;

    let ocr_res = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| OcrError::RuntimeFailure(format!("RecognizeAsync start failed: {e}")))?
        .join()
        .map_err(|e| OcrError::RuntimeFailure(format!("RecognizeAsync join failed: {e}")))?;

    let lines = ocr_res
        .Lines()
        .map_err(|e| OcrError::RuntimeFailure(format!("OcrResult::Lines failed: {e}")))?;
    let line_count = lines.Size().unwrap_or(0);
    let mut tokens = Vec::new();

    for line_idx in 0..line_count {
        let Ok(line) = lines.GetAt(line_idx) else {
            continue;
        };
        let Ok(words) = line.Words() else {
            continue;
        };
        let word_count = words.Size().unwrap_or(0);
        let mut line_top = f32::MAX;
        let mut line_bot = f32::MIN;
        let start_len = tokens.len();

        for w_idx in 0..word_count {
            let Ok(word) = words.GetAt(w_idx) else {
                continue;
            };
            let Ok(text) = word.Text() else {
                continue;
            };
            let Ok(rect) = word.BoundingRect() else {
                continue;
            };
            line_top = line_top.min(rect.Y);
            line_bot = line_bot.max(rect.Y + rect.Height);
            tokens.push(OcrWordToken {
                text: text.to_string_lossy(),
                x: rect.X,
                y: rect.Y,
                w: rect.Width,
                h: rect.Height,
                native_line_id: line_idx as i32,
                native_line_top: 0.0,
                native_line_bottom: 0.0,
            });
        }
        if line_top < line_bot {
            for tok in &mut tokens[start_len..] {
                tok.native_line_top = line_top;
                tok.native_line_bottom = line_bot;
            }
        }
    }

    Ok(assemble_lines_with_xycut(
        tokens,
        plan.scale_factor,
        plan.border_pad as i32,
        image.width as i32,
        image.height as i32,
        Some(image),
    ))
}

fn recognize_tile_with_clahe_fallback(
    engine: &WinRtOcrEngine,
    tile: &OcrImage,
    max_dim: u32,
) -> Result<Vec<OcrResult>, OcrError> {
    let dark = is_dark_background_image(tile);
    let (preprocessed, prep_report) = preprocess_image_for_ocr(tile);
    let mut best = recognize_single_bitmap_winrt(engine, tile, max_dim)?;
    let mut best_chars: usize = best.iter().map(|r| r.text.chars().count()).sum();

    if prep_report.any_applied() {
        let prep_res = recognize_single_bitmap_winrt(engine, &preprocessed, max_dim).unwrap_or_default();
        let prep_chars: usize = prep_res.iter().map(|r| r.text.chars().count()).sum();
        if prep_chars > best_chars
            || (prep_report.red_stamp_suppressed && prep_chars >= best_chars && prep_chars > 0)
            || (prep_report.code_gutter_x.is_some() && prep_chars >= best_chars && prep_chars > 0)
        {
            best = prep_res;
            best_chars = prep_chars;
        }
    }

    if !dark && best_chars > 0 {
        return Ok(best);
    }
    let (enhanced, _) = enhance_image_for_recognition(tile);
    let alt = recognize_single_bitmap_winrt(engine, &enhanced, max_dim).unwrap_or_default();
    let alt_chars: usize = alt.iter().map(|r| r.text.chars().count()).sum();
    if alt_chars > best_chars {
        Ok(alt)
    } else {
        Ok(best)
    }
}

/// 将用户配置语言/脚本提示规范化为本机已安装的 `Windows.Media.Ocr` 语言标签（`None` 表示走用户配置文件语言）。
pub fn resolve_winrt_language_tag(
    preferred_language_tag: Option<&str>,
    installed_tags: &[String],
) -> Option<String> {
    let raw = preferred_language_tag.map(str::trim).unwrap_or("");
    if raw.is_empty() || raw.eq_ignore_ascii_case("auto") {
        return None;
    }
    let mapped = match raw.to_ascii_lowercase().as_str() {
        "korean" | "ko" => "ko",
        "cyrillic" | "ru" => "ru",
        "arabic" | "ar" => "ar",
        "thai" | "th" => "th",
        "zh" | "zh-cn" | "zh-hans" => "zh-Hans",
        "zh-tw" | "zh-hk" | "zh-hant" => "zh-Hant",
        "ja" | "jp" | "japanese" => "ja",
        _ => raw,
    };
    if let Some(exact) = installed_tags
        .iter()
        .find(|t| t.eq_ignore_ascii_case(mapped))
    {
        return Some(exact.clone());
    }
    let mapped_low = mapped.to_ascii_lowercase();
    let prefix = mapped_low.split('-').next().unwrap_or(&mapped_low);
    if let Some(matched) = installed_tags.iter().find(|t| {
        let tl = t.to_ascii_lowercase();
        tl == mapped_low || tl.starts_with(&format!("{mapped_low}-")) || tl.starts_with(&format!("{prefix}-"))
    }) {
        return Some(matched.clone());
    }
    Some(mapped.to_string())
}

/// 基于 `windows 0.101.0` `Windows::Media::Ocr::OcrEngine` 执行本地离线文字识别（含暗底反相/CLAHE 增强与超限长图纵向重叠分片去重）。
pub fn recognize_with_windows_ocr(
    image: &OcrImage,
    preferred_language_tag: Option<&str>,
) -> Result<Vec<OcrResult>, OcrError> {
    if image.is_empty() {
        return Err(OcrError::InvalidInput("empty image".to_string()));
    }
    let caps = winrt_ocr_capabilities();
    if !caps.available {
        return Err(OcrError::EngineUnavailable(
            "no Windows.Media.Ocr language packs installed".to_string(),
        ));
    }

    ensure_com_mta_on_thread();
    let resolved_tag = resolve_winrt_language_tag(preferred_language_tag, &caps.language_tags);
    let engine = if let Some(tag) = resolved_tag.as_deref() {
        let lang = Language::CreateLanguage(&windows::core::HSTRING::from(tag))
            .map_err(|e| OcrError::EngineUnavailable(format!("invalid language tag {tag}: {e}")))?;
        WinRtOcrEngine::TryCreateFromLanguage(&lang)
            .or_else(|_| WinRtOcrEngine::TryCreateFromUserProfileLanguages())
            .map_err(|e| OcrError::EngineUnavailable(format!("OcrEngine init failed: {e}")))?
    } else {
        WinRtOcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| OcrError::EngineUnavailable(format!("OcrEngine init failed: {e}")))?
    };

    // 超限长图按引擎最大边长切分为纵向重叠分片并回投全局坐标 + 跨片去重
    if image.height > caps.max_image_dimension && image.height.saturating_mul(2) > image.width.saturating_mul(3) {
        let tiles = plan_winrt_vertical_tiles(image.height, caps.max_image_dimension);
        let mut all_lines = Vec::new();
        for (y_off, tile_h) in tiles {
            let roi = PixelRect::new(0, y_off as i32, image.width as i32, tile_h as i32);
            let Some(tile_img) = image.crop(roi) else {
                continue;
            };
            if let Ok(mut tile_lines) = recognize_tile_with_clahe_fallback(&engine, &tile_img, caps.max_image_dimension) {
                for line in &mut tile_lines {
                    line.box_rect.y += y_off as i32;
                    for cb in &mut line.char_boxes {
                        cb.y += y_off as i32;
                    }
                }
                all_lines.extend(tile_lines);
            }
        }
        let _ = deduplicate_cross_block_overlaps(&mut all_lines);
        return Ok(all_lines);
    }

    recognize_tile_with_clahe_fallback(&engine, image, caps.max_image_dimension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_rust_8x8_clahe_expands_low_contrast_local_dynamic_range() {
        // 构造低对比度暗灰背景 (100) + 淡灰前景笔画 (122)
        let mut img = OcrImage::filled(128, 64, OcrPixelFormat::Gray8, [100, 0, 0, 0]).unwrap();
        for y in 16..48 {
            for x in 16..112 {
                if ((x / 6) + (y / 6)) % 2 == 0 {
                    img.set_pixel(x, y, &[122]);
                }
            }
        }
        let enhanced = apply_clahe_gray8(&img, 2.2, 8, 8);
        assert_eq!(enhanced.width, 128);
        assert_eq!(enhanced.height, 64);

        let orig_range = img.data.iter().copied().max().unwrap()
            - img.data.iter().copied().min().unwrap();
        let new_range = enhanced.data.iter().copied().max().unwrap()
            - enhanced.data.iter().copied().min().unwrap();
        assert!(
            new_range > orig_range * 2,
            "CLAHE should significantly boost low-contrast dynamic range: orig={orig_range}, new={new_range}"
        );
    }

    #[test]
    fn dark_background_detection_and_enhance_invert() {
        let mut dark_img =
            OcrImage::filled(120, 60, OcrPixelFormat::Bgr8, [24, 24, 24, 255]).unwrap();
        for y in 20..40 {
            for x in 20..100 {
                dark_img.set_pixel(x, y, &[220, 220, 220]);
            }
        }
        assert!(is_dark_background_image(&dark_img));
        let (enhanced, inverted) = enhance_image_for_recognition(&dark_img);
        assert!(inverted);
        assert_eq!(enhanced.format, OcrPixelFormat::Bgr8);
        // 反相后原暗底变为亮底
        assert!(enhanced.pixel(2, 2)[0] > 180);
    }

    #[test]
    fn windows_ocr_scaling_plan_respects_max_dim_and_small_upscale() {
        let small = plan_windows_ocr_scaling(80, 24, 2600);
        assert!(small.scale_factor > 1.5);
        assert!(small.apply_unsharp_mask);

        let mid = plan_windows_ocr_scaling(1600, 900, 2600);
        assert!((mid.scale_factor - 1.5).abs() < 1e-4);
        assert!(mid.apply_unsharp_mask);
        assert!(mid.target_width <= 2600);

        let capped_high_res = plan_windows_ocr_scaling(2800, 1800, 4096);
        assert!(capped_high_res.scale_factor > 1.05);
        assert!(capped_high_res.target_width <= 3960);
        assert!(capped_high_res.target_height <= 3960);

        let huge = plan_windows_ocr_scaling(4000, 3000, 2600);
        assert!(huge.target_width <= 2600);
        assert!(huge.target_height <= 2600);
        assert!(huge.scale_factor < 1.0);
    }

    #[test]
    fn winrt_vertical_tiling_covers_full_tall_image_with_overlap() {
        let tiles = plan_winrt_vertical_tiles(6400, 2600);
        assert!(tiles.len() >= 3);
        assert_eq!(tiles.first().unwrap().0, 0);
        let last = tiles.last().unwrap();
        assert_eq!(last.0 + last.1, 6400);
        for w in tiles.windows(2) {
            assert!(w[0].0 + w[0].1 > w[1].0, "adjacent tiles must overlap");
        }
    }

    #[test]
    fn winrt_language_tag_resolution_handles_auto_script_aliases_and_prefixes() {
        let installed = vec![
            "zh-Hans-CN".to_string(),
            "en-US".to_string(),
            "ko-KR".to_string(),
        ];
        assert_eq!(resolve_winrt_language_tag(None, &installed), None);
        assert_eq!(resolve_winrt_language_tag(Some("auto"), &installed), None);
        assert_eq!(
            resolve_winrt_language_tag(Some("korean"), &installed),
            Some("ko-KR".to_string())
        );
        assert_eq!(
            resolve_winrt_language_tag(Some("zh-CN"), &installed),
            Some("zh-Hans-CN".to_string())
        );
        assert_eq!(
            resolve_winrt_language_tag(Some("en"), &installed),
            Some("en-US".to_string())
        );
    }
}

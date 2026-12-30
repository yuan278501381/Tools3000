//! 纯 Rust `rxing` 三层级联二维码 / 条码解码引擎（彻底替代 ZXing-cpp，零 C 依赖）。
//!
//! 覆盖制式：QR Code / MicroQR / EAN-13 / EAN-8 / UPC-A / UPC-E / DataMatrix / PDF417 / Aztec / Code128 / Code39。
//! 三层级联管线（每层入口均检查协作式取消 `should_cancel`）：
//! - L1 常规解码：对原图灰度（最大边限 2400px）分别使用 `HybridBinarizer` 与 `GlobalHistogramBinarizer`
//!   调用 `GenericMultipleBarcodeReader<MultiUseMultiFormatReader>` 与单码 `MultiUseMultiFormatReader`；
//! - L2 增强解码：静音区白边扩充 -> 小码 2x 上采样 -> 反相（暗底亮码）-> 纯 Rust CLAHE + 局部均值自适应二值化；
//! - L3 多尺度降采样兜底：对高分辨率大图 0.5x 区域降采样后再解，兼顾高密度与巨幅截图。

use std::collections::HashSet;

use rxing::common::{GlobalHistogramBinarizer, HybridBinarizer};
use rxing::multi::{GenericMultipleBarcodeReader, MultipleBarcodeReader};
use rxing::{
    BarcodeFormat, BinaryBitmap, DecodeHints, Luma8LuminanceSource, MultiUseMultiFormatReader,
    RXingResult, Reader, Writer,
};

use crate::engines::winrt_ocr::apply_clahe_gray8;
use crate::types::{OcrError, OcrImage, OcrPixelFormat, OcrQrResult, PixelRect, Point2f};

const MAX_BASE_LONG_SIDE: u32 = 2400;
const COMPACT_SMALL_SIDE: u32 = 160;
const QUIET_ZONE_PX: u32 = 20;

fn build_default_decode_hints() -> DecodeHints {
    let mut formats = HashSet::new();
    formats.insert(BarcodeFormat::QR_CODE);
    formats.insert(BarcodeFormat::MICRO_QR_CODE);
    formats.insert(BarcodeFormat::EAN_13);
    formats.insert(BarcodeFormat::EAN_8);
    formats.insert(BarcodeFormat::UPC_A);
    formats.insert(BarcodeFormat::UPC_E);
    formats.insert(BarcodeFormat::DATA_MATRIX);
    formats.insert(BarcodeFormat::PDF_417);
    formats.insert(BarcodeFormat::AZTEC);
    formats.insert(BarcodeFormat::CODE_128);
    formats.insert(BarcodeFormat::CODE_39);
    formats.insert(BarcodeFormat::ITF);
    formats.insert(BarcodeFormat::CODABAR);

    DecodeHints {
        TryHarder: Some(true),
        AlsoInverted: Some(true),
        PossibleFormats: Some(formats),
        ..Default::default()
    }
}

fn format_name(fmt: BarcodeFormat) -> String {
    match fmt {
        BarcodeFormat::QR_CODE => "QR_CODE",
        BarcodeFormat::MICRO_QR_CODE => "MICRO_QR_CODE",
        BarcodeFormat::EAN_13 => "EAN_13",
        BarcodeFormat::EAN_8 => "EAN_8",
        BarcodeFormat::UPC_A => "UPC_A",
        BarcodeFormat::UPC_E => "UPC_E",
        BarcodeFormat::DATA_MATRIX => "DATA_MATRIX",
        BarcodeFormat::PDF_417 => "PDF_417",
        BarcodeFormat::AZTEC => "AZTEC",
        BarcodeFormat::CODE_128 => "CODE_128",
        BarcodeFormat::CODE_39 => "CODE_39",
        BarcodeFormat::ITF => "ITF",
        BarcodeFormat::CODABAR => "CODABAR",
        other => return format!("{other:?}"),
    }
    .to_string()
}

#[derive(Clone, Copy)]
struct CoordTransform {
    scale_back_x: f32,
    scale_back_y: f32,
    offset_x: f32,
    offset_y: f32,
    orig_w: u32,
    orig_h: u32,
}

fn convert_rxing_result(res: &RXingResult, tf: CoordTransform) -> Option<OcrQrResult> {
    let text = res.getText().trim().to_string();
    if text.is_empty() {
        return None;
    }

    let pts = res.getRXingResultPoints();
    let max_x = tf.orig_w as f32;
    let max_y = tf.orig_h as f32;
    let map_pt = |px: f32, py: f32| -> Point2f {
        Point2f::new(
            ((px - tf.offset_x) * tf.scale_back_x).clamp(0.0, max_x),
            ((py - tf.offset_y) * tf.scale_back_y).clamp(0.0, max_y),
        )
    };

    let (corners, bounding_box) = if !pts.is_empty() {
        let mapped: Vec<Point2f> = pts.iter().map(|p| map_pt(p.x, p.y)).collect();
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_px = f32::MIN;
        let mut max_py = f32::MIN;
        for &p in &mapped {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_px = max_px.max(p.x);
            max_py = max_py.max(p.y);
        }
        let c = if mapped.len() >= 4 {
            [mapped[0], mapped[1], mapped[2], mapped[3]]
        } else {
            [
                Point2f::new(min_x, min_y),
                Point2f::new(max_px, min_y),
                Point2f::new(max_px, max_py),
                Point2f::new(min_x, max_py),
            ]
        };
        let x = min_x.floor() as i32;
        let y = min_y.floor() as i32;
        let w = (max_px.ceil() as i32 - x).max(1);
        let h = (max_py.ceil() as i32 - y).max(1);
        (c, PixelRect::new(x, y, w, h))
    } else {
        (
            [
                Point2f::new(0.0, 0.0),
                Point2f::new(max_x, 0.0),
                Point2f::new(max_x, max_y),
                Point2f::new(0.0, max_y),
            ],
            PixelRect::new(0, 0, tf.orig_w as i32, tf.orig_h as i32),
        )
    };

    Some(OcrQrResult {
        text,
        bounding_box,
        corners,
        format: format_name(*res.getBarcodeFormat()),
    })
}

fn try_decode_gray_once(gray: &OcrImage, hints: &DecodeHints) -> Vec<RXingResult> {
    if gray.is_empty() || gray.format != OcrPixelFormat::Gray8 {
        return Vec::new();
    }
    let w = gray.width;
    let h = gray.height;

    // 1. 多码 HybridBinarizer
    if let Ok(src1) = Luma8LuminanceSource::new(gray.data.clone(), w, h) {
        let mut bmp1 = BinaryBitmap::new(HybridBinarizer::new(src1));
        let mut multi_reader =
            GenericMultipleBarcodeReader::new(MultiUseMultiFormatReader::default());
        if let Ok(found) = multi_reader.decode_multiple_with_hints(&mut bmp1, hints)
            && !found.is_empty()
        {
            return found;
        }
    }

    // 2. 单码 HybridBinarizer
    let mut single_reader = MultiUseMultiFormatReader::default();
    if let Ok(src2) = Luma8LuminanceSource::new(gray.data.clone(), w, h) {
        let mut bmp2 = BinaryBitmap::new(HybridBinarizer::new(src2));
        if let Ok(found) = single_reader.decode_with_hints(&mut bmp2, hints) {
            return vec![found];
        }
    }

    // 3. GlobalHistogramBinarizer 兜底（处理低对比度/光照渐变条码）
    if let Ok(src3) = Luma8LuminanceSource::new(gray.data.clone(), w, h) {
        let mut bmp3 = BinaryBitmap::new(GlobalHistogramBinarizer::new(src3));
        if let Ok(found) = single_reader.decode_with_hints(&mut bmp3, hints) {
            return vec![found];
        }
    }

    Vec::new()
}

/// 纯 Rust 积分图局部均值自适应二值化（替代 OpenCV `adaptiveThreshold`）。
fn adaptive_local_binarize_gray8(gray: &OcrImage, radius: usize, bias: i32) -> OcrImage {
    let w = gray.width as usize;
    let h = gray.height as usize;
    let iw = w + 1;
    let mut integral = vec![0u64; iw * (h + 1)];
    for y in 0..h {
        let row = gray.row(y as u32);
        let mut row_sum = 0u64;
        for x in 0..w {
            row_sum += row[x] as u64;
            integral[(y + 1) * iw + (x + 1)] = integral[y * iw + (x + 1)] + row_sum;
        }
    }

    let mut out = OcrImage::new_zeroed(gray.width, gray.height, OcrPixelFormat::Gray8)
        .expect("validated dimensions");
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(h);
        let srow = gray.row(y as u32);
        let drow = out.row_mut(y as u32);
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius + 1).min(w);
            let sum = integral[y1 * iw + x1] + integral[y0 * iw + x0]
                - integral[y0 * iw + x1]
                - integral[y1 * iw + x0];
            let area = ((x1 - x0) * (y1 - y0)).max(1) as u64;
            let mean = (sum / area) as i32;
            drow[x] = if (srow[x] as i32) > mean - bias {
                255
            } else {
                0
            };
        }
    }
    out
}

fn append_unique_results(dst: &mut Vec<OcrQrResult>, raw: &[RXingResult], tf: CoordTransform) {
    for r in raw {
        let Some(item) = convert_rxing_result(r, tf) else {
            continue;
        };
        let duplicate = dst
            .iter()
            .any(|ex| ex.format == item.format && ex.text == item.text);
        if !duplicate {
            dst.push(item);
        }
    }
}

/// 毫秒级检测并解码图像中的全部二维码与条码（三层级联，支持协作式取消）。
pub fn detect_barcodes_cancellable<F>(image: &OcrImage, mut should_cancel: F) -> Vec<OcrQrResult>
where
    F: FnMut() -> bool,
{
    let mut results = Vec::new();
    if should_cancel() || image.is_empty() || image.width < 16 || image.height < 16 {
        return results;
    }

    let orig_w = image.width;
    let orig_h = image.height;
    let hints = build_default_decode_hints();

    let (base_gray, base_inv_scale) = {
        let gray = image.to_gray8();
        let max_side = orig_w.max(orig_h);
        if max_side > MAX_BASE_LONG_SIDE {
            let sc = (MAX_BASE_LONG_SIDE as f32) / (max_side as f32);
            let nw = ((orig_w as f32 * sc).round() as u32).max(16);
            let nh = ((orig_h as f32 * sc).round() as u32).max(16);
            match gray.resize_area(nw, nh) {
                Some(resized) => (resized, 1.0 / sc),
                None => (gray, 1.0),
            }
        } else {
            (gray, 1.0)
        }
    };

    let mk_tf = |inv_scale: f32, off: f32| CoordTransform {
        scale_back_x: inv_scale,
        scale_back_y: inv_scale,
        offset_x: off,
        offset_y: off,
        orig_w,
        orig_h,
    };

    // ── Layer 1: 常规原图灰度快路径 ───────────────────────────────────────────
    if should_cancel() {
        return results;
    }
    let l1 = try_decode_gray_once(&base_gray, &hints);
    append_unique_results(&mut results, &l1, mk_tf(base_inv_scale, 0.0));
    if !results.is_empty() {
        return results;
    }

    // ── Layer 2: 静音区留白 + 小码放大 + 反相 + CLAHE + 局部自适应二值化 ───────
    if should_cancel() {
        return results;
    }
    if let Some(padded) = base_gray.pad_constant(QUIET_ZONE_PX, [255, 255, 255, 255]) {
        let found = try_decode_gray_once(&padded, &hints);
        append_unique_results(
            &mut results,
            &found,
            mk_tf(base_inv_scale, QUIET_ZONE_PX as f32),
        );
        if !results.is_empty() {
            return results;
        }
    }

    // 小尺寸码 2x 放大补强
    if !should_cancel()
        && base_gray.width.min(base_gray.height) <= COMPACT_SMALL_SIDE
        && let Some(up) = base_gray.resize_bilinear(base_gray.width * 2, base_gray.height * 2)
        && let Some(up_pad) = up.pad_constant(QUIET_ZONE_PX, [255, 255, 255, 255])
    {
        let found = try_decode_gray_once(&up_pad, &hints);
        append_unique_results(
            &mut results,
            &found,
            mk_tf(base_inv_scale * 0.5, QUIET_ZONE_PX as f32),
        );
        if !results.is_empty() {
            return results;
        }
    }

    // 反相（暗底亮码）
    if !should_cancel() {
        let inverted = base_gray.invert();
        if let Some(inv_pad) = inverted.pad_constant(QUIET_ZONE_PX, [255, 255, 255, 255]) {
            let found = try_decode_gray_once(&inv_pad, &hints);
            append_unique_results(
                &mut results,
                &found,
                mk_tf(base_inv_scale, QUIET_ZONE_PX as f32),
            );
            if !results.is_empty() {
                return results;
            }
        }
    }

    // CLAHE + 局部均值自适应二值化（低对比/阴影码）
    if !should_cancel() {
        let clahe = apply_clahe_gray8(&base_gray, 2.5, 8, 8);
        let bin = adaptive_local_binarize_gray8(&clahe, 12, 8);
        if let Some(bin_pad) = bin.pad_constant(QUIET_ZONE_PX, [255, 255, 255, 255]) {
            let found = try_decode_gray_once(&bin_pad, &hints);
            append_unique_results(
                &mut results,
                &found,
                mk_tf(base_inv_scale, QUIET_ZONE_PX as f32),
            );
            if !results.is_empty() {
                return results;
            }
        }
    }

    // ── Layer 3: 多尺度 0.5x 降采样兜底（针对超高分辨率大截图中的粗模块码） ────
    if !should_cancel()
        && base_gray.width >= 320
        && base_gray.height >= 320
        && let Some(half) = base_gray.resize_area(base_gray.width / 2, base_gray.height / 2)
    {
        let found = try_decode_gray_once(&half, &hints);
        append_unique_results(&mut results, &found, mk_tf(base_inv_scale * 2.0, 0.0));
    }

    results
}

/// 便捷接口：无取消回调的三层级联条码/二维码检测。
pub fn detect_barcodes(image: &OcrImage) -> Vec<OcrQrResult> {
    detect_barcodes_cancellable(image, || false)
}

/// 基于纯 Rust `rxing::qrcode::QRCodeWriter` 生成标准白底黑码灰度 QR 图像（可用于生成、分享与端到端测试）。
pub fn generate_qr_code_image(
    payload: &str,
    size_px: u32,
) -> Result<OcrImage, OcrError> {
    if payload.is_empty() || size_px < 32 {
        return Err(OcrError::InvalidInput(
            "qr payload must be non-empty and size >= 32".to_string(),
        ));
    }
    let writer = rxing::qrcode::QRCodeWriter;
    let matrix = writer
        .encode(
            payload,
            &BarcodeFormat::QR_CODE,
            size_px as i32,
            size_px as i32,
        )
        .map_err(|e| OcrError::RuntimeFailure(format!("QRCodeWriter encode failed: {e}")))?;

    let w = matrix.getWidth();
    let h = matrix.getHeight();
    let mut img = OcrImage::filled(w, h, OcrPixelFormat::Gray8, [255, 0, 0, 0])
        .ok_or_else(|| OcrError::RuntimeFailure("failed to allocate qr image".to_string()))?;
    for y in 0..h {
        let row = img.row_mut(y);
        for x in 0..w {
            row[x as usize] = if matrix.get(x, y) { 0 } else { 255 };
        }
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rxing_end_to_end_generate_and_decode_normal_and_inverted_qr_code() {
        let payload = "https://github.com/yuan278501381/tools3000?phase=5";
        let qr = generate_qr_code_image(payload, 240).expect("generate qr");

        // 1. 标准白底黑码 L1 直接解码
        let decoded = detect_barcodes(&qr);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].format, "QR_CODE");
        assert_eq!(decoded[0].text, payload);
        assert!(!decoded[0].bounding_box.is_empty());

        // 2. 反相（暗底白码）经 L2 自动增强解码
        let inverted = qr.invert();
        let decoded_inv = detect_barcodes(&inverted);
        assert_eq!(decoded_inv.len(), 1);
        assert_eq!(decoded_inv[0].text, payload);

        // 3. 协作式取消立即中止返回空结果
        let cancelled = detect_barcodes_cancellable(&qr, || true);
        assert!(cancelled.is_empty());
    }

    #[test]
    fn rxing_end_to_end_decodes_code128_and_datamatrix_formats() {
        // 生成真实 CODE_128 条码并端到端解码
        let writer = rxing::MultiFormatWriter;
        let matrix = writer
            .encode("T3K-2026-OK", &BarcodeFormat::CODE_128, 320, 96)
            .expect("encode code128");
        let mut bar_img =
            OcrImage::filled(matrix.getWidth(), matrix.getHeight(), OcrPixelFormat::Gray8, [255, 0, 0, 0])
                .unwrap();
        for y in 0..matrix.getHeight() {
            for x in 0..matrix.getWidth() {
                bar_img.set_pixel(x, y, &[if matrix.get(x, y) { 0 } else { 255 }]);
            }
        }
        let decoded = detect_barcodes(&bar_img);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].format, "CODE_128");
        assert_eq!(decoded[0].text, "T3K-2026-OK");

        // 生成真实 DATA_MATRIX 二维码并经静音区补边解码
        let dm = writer
            .encode("TOOLS3000-DM", &BarcodeFormat::DATA_MATRIX, 120, 120)
            .expect("encode datamatrix");
        let mut dm_img =
            OcrImage::filled(dm.getWidth(), dm.getHeight(), OcrPixelFormat::Gray8, [255, 0, 0, 0])
                .unwrap();
        for y in 0..dm.getHeight() {
            for x in 0..dm.getWidth() {
                dm_img.set_pixel(x, y, &[if dm.get(x, y) { 0 } else { 255 }]);
            }
        }
        let dm_res = detect_barcodes(&dm_img);
        assert_eq!(dm_res.len(), 1);
        assert_eq!(dm_res[0].format, "DATA_MATRIX");
        assert_eq!(dm_res[0].text, "TOOLS3000-DM");
    }
}

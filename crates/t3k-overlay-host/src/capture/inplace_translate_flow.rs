//! P3 截图/贴图原位翻译与文字无痕替换执行流 (`inplace_translate_flow.rs`)。
//!
//! 严格对齐 M0/SPEC §2.2.5 跨轨道公开契约：
//! 1. `run_ocr_line_boxes`：经 `OverlayIpcClient::delegate_to_worker("ocr", "recognize", ...)`
//!    委托 P4 OCR 获取精准行包围盒与字符盒；
//! 2. `run_inplace_translate_sync_or_async` / `spawn_inplace_translate_async`：
//!    - 经 `t3k_capture_markup::should_skip_translation` 代码/SQL/Hash 防火墙过滤与结构化分段合并；
//!    - 经 `call_host_rpc_sync(..., "app", "overlay.translateBatch", ..., 12_000)` 批量翻译
//!      （`endpoint_override` 透传至 P1 `overlay.translateBatch`，绝不改动生产默认路径）；
//!    - 经 `inpaint::analyze_inpaint_background` + 平面拟合/Telea 无痕擦除原文背景；
//!    - 经 `solve_in_place_translate_layout` 自适应字号/换行/高对比度配色 + DirectWrite 渲染生成
//!      `rendered_translated` 与 `rendered_bilingual`，支持 `Source | Translated | Bilingual` 三态瞬切；
//! 3. `run_text_replace_apply`：提取 6 维视觉 DNA -> 无痕擦除原字 -> 按原样式重绘新字并输出图元与画布。

#![allow(dead_code)]

use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_capture_markup::{
    InPlaceTranslateLayoutConstraints, InpaintSceneKind, MarkupColor, MarkupElement, MarkupTool,
    PointI, StructuredLineHeadKind, StructuredLineTailKind, TextReplaceBgMode,
    TextReplaceEngine, TextReplaceFontClass, TextReplaceRenderSpec, analyze_inpaint_background,
    classify_structured_line_head, classify_structured_line_tail, encode_image_png_bytes,
    render_clean_plane_inpaint, render_fast_pyramid_telea, should_skip_translation,
    solve_in_place_translate_layout,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI, rgb_to_luma_u8};
use t3k_ocr::{PixelRect, build_proportional_char_boxes};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{Interface, PCWSTR};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::to_wide_null;
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::SharedGraphics;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InPlaceTranslateMode {
    Source,
    #[default]
    Translated,
    Bilingual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrLineBox {
    pub rect: RectI,
    pub text: String,
    pub char_boxes: Vec<RectI>,
    pub detected_lang: String,
}

#[derive(Debug, Clone, Default)]
pub struct TranslateSessionState {
    pub mode: InPlaceTranslateMode,
    pub source_lang: String,
    pub target_lang: String,
    pub line_boxes: Vec<OcrLineBox>,
    pub translated_lines: Vec<String>,
    pub rendered_translated: Option<ImageBuf>,
    pub rendered_bilingual: Option<ImageBuf>,
    pub pending: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TextReplaceSessionState {
    pub line_boxes: Vec<OcrLineBox>,
    pub hovered_index: Option<usize>,
    pub active_index: Option<usize>,
    pub draft_text: String,
    pub editing_rect: Option<RectI>,
    pub pending: bool,
    pub last_error: Option<String>,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn next_temp_ocr_png_path() -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("t3k_ov_ocr_{}_{}_{}.png", std::process::id(), ts, n))
}

fn parse_rect_value(v: &Value) -> Option<RectI> {
    if let (Some(x), Some(y), Some(w), Some(h)) = (
        v.get("x").and_then(Value::as_i64),
        v.get("y").and_then(Value::as_i64),
        v.get("width").and_then(Value::as_i64),
        v.get("height").and_then(Value::as_i64),
    ) && w > 0
        && h > 0
    {
        return Some(RectI::from_xywh(x as i32, y as i32, w as i32, h as i32));
    }
    if let (Some(l), Some(t), Some(r), Some(b)) = (
        v.get("left").and_then(Value::as_i64),
        v.get("top").and_then(Value::as_i64),
        v.get("right").and_then(Value::as_i64),
        v.get("bottom").and_then(Value::as_i64),
    ) && r > l
        && b > t
    {
        return Some(RectI::new(l as i32, t as i32, r as i32, b as i32));
    }
    None
}

fn infer_line_lang(text: &str) -> String {
    let mut has_cjk = false;
    let mut has_kana = false;
    let mut has_hangul = false;
    let mut has_arabic = false;
    let mut has_cyrillic = false;
    for ch in text.chars() {
        let cp = ch as u32;
        if (0x3040..=0x30FF).contains(&cp) {
            has_kana = true;
        } else if (0xAC00..=0xD7AF).contains(&cp) {
            has_hangul = true;
        } else if (0x4E00..=0x9FFF).contains(&cp) {
            has_cjk = true;
        } else if (0x0600..=0x06FF).contains(&cp) {
            has_arabic = true;
        } else if (0x0400..=0x04FF).contains(&cp) {
            has_cyrillic = true;
        }
    }
    if has_kana {
        "ja".to_string()
    } else if has_hangul {
        "ko".to_string()
    } else if has_cjk {
        "zh-CN".to_string()
    } else if has_arabic {
        "ar".to_string()
    } else if has_cyrillic {
        "ru".to_string()
    } else {
        "en".to_string()
    }
}

/// 解析 P4 OCR 返回 JSON 为 `Vec<OcrLineBox>`（兼容 `lines` / `data.lines` / `blocks` 与 `charBoxes`）。
pub(crate) fn parse_ocr_response_lines(resp: &Value) -> Result<Vec<OcrLineBox>, String> {
    if resp.get("success") == Some(&Value::Bool(false))
        || resp.get("ok") == Some(&Value::Bool(false))
    {
        let err = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("OCR worker reported failure");
        return Err(err.to_string());
    }

    let arr = resp
        .get("lines")
        .and_then(Value::as_array)
        .or_else(|| resp.get("blocks").and_then(Value::as_array))
        .or_else(|| {
            resp.get("data")
                .and_then(|d| d.get("lines").or_else(|| d.get("blocks")))
                .and_then(Value::as_array)
        });

    let Some(items) = arr else {
        return Ok(Vec::new());
    };

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let rect_val = item
            .get("boxRect")
            .or_else(|| item.get("box_rect"))
            .or_else(|| item.get("rect"))
            .or_else(|| item.get("box"))
            .unwrap_or(item);
        let Some(rect) = parse_rect_value(rect_val) else {
            continue;
        };

        let mut char_boxes: Vec<RectI> = item
            .get("charBoxes")
            .or_else(|| item.get("char_boxes"))
            .and_then(Value::as_array)
            .map(|c_arr| c_arr.iter().filter_map(parse_rect_value).collect())
            .unwrap_or_default();

        if char_boxes.is_empty() {
            let pr = PixelRect::new(rect.left, rect.top, rect.width(), rect.height());
            char_boxes = build_proportional_char_boxes(&text, pr)
                .into_iter()
                .map(|b| RectI::from_xywh(b.x, b.y, b.width, b.height))
                .collect();
        }

        let detected_lang = item
            .get("detectedLang")
            .or_else(|| item.get("language"))
            .or_else(|| item.get("lang"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| infer_line_lang(&text));

        out.push(OcrLineBox {
            rect,
            text,
            char_boxes,
            detected_lang,
        });
    }
    Ok(out)
}

/// 经 `OverlayIpcClient::delegate_to_worker("ocr", "recognize", ...)` 获取精准 OCR 行包围盒与字符盒。
pub fn run_ocr_line_boxes(image: &ImageBuf, lang_hint: &str) -> Result<Vec<OcrLineBox>, String> {
    if image.width() == 0 || image.height() == 0 {
        return Err("run_ocr_line_boxes: empty image".to_string());
    }
    if std::thread::current().name() == Some("t3k-ipc-reader") {
        return Err("run_ocr_line_boxes forbidden on t3k-ipc-reader thread".to_string());
    }
    let client = OverlayIpcClient::global();
    if !client.has_pipe_session() {
        return Err("run_ocr_line_boxes: no active P1 IPC pipe session".to_string());
    }

    let png_bytes = encode_image_png_bytes(image, png::Compression::Fast)?;
    let tmp_path = next_temp_ocr_png_path();
    std::fs::write(&tmp_path, &png_bytes)
        .map_err(|e| format!("write temp OCR PNG failed: {e}"))?;
    let _guard = TempFileGuard(tmp_path.clone());

    let lang = if lang_hint.trim().is_empty() {
        "auto"
    } else {
        lang_hint.trim()
    };

    let (tx, rx) = std::sync::mpsc::sync_channel::<Value>(1);
    let rpc_id = client.delegate_to_worker(
        "ocr",
        "recognize",
        json!({
            "imagePath": tmp_path.display().to_string(),
            "width": image.width(),
            "height": image.height(),
            "language": lang,
        }),
        move |val| {
            let _ = tx.send(val);
        },
    );
    if rpc_id == 0 {
        return Err("run_ocr_line_boxes: failed to send delegate_to_worker RPC".to_string());
    }
    let resp = rx
        .recv_timeout(Duration::from_millis(15_000))
        .map_err(|e| format!("run_ocr_line_boxes timeout: {e}"))?;

    parse_ocr_response_lines(&resp)
}

#[derive(Debug, Clone)]
struct TranslateParagraphGroup {
    line_indices: Vec<usize>,
    union_rect: RectI,
    original_text: String,
    skip_translation: bool,
}

fn should_merge_into_paragraph(prev: &OcrLineBox, curr: &OcrLineBox) -> bool {
    if classify_structured_line_tail(&prev.text) != StructuredLineTailKind::None {
        return false;
    }
    if classify_structured_line_head(&curr.text) != StructuredLineHeadKind::None {
        return false;
    }
    let prev_h = prev.rect.height().max(8) as f32;
    let curr_h = curr.rect.height().max(8) as f32;
    let ratio = (prev_h / curr_h).max(curr_h / prev_h);
    if ratio > 1.45 {
        return false;
    }
    let v_gap = curr.rect.top - prev.rect.bottom;
    if v_gap < -(prev_h * 0.4) as i32 || v_gap > (prev_h * 0.72).round() as i32 {
        return false;
    }
    let horiz_overlap = (prev.rect.right.min(curr.rect.right) - prev.rect.left.max(curr.rect.left))
        .max(0);
    let min_w = prev.rect.width().min(curr.rect.width()).max(1);
    let left_aligned = (prev.rect.left - curr.rect.left).abs() <= (prev_h * 1.4) as i32;
    left_aligned || horiz_overlap * 3 >= min_w
}

fn group_ocr_lines_into_paragraphs(lines: &[OcrLineBox]) -> Vec<TranslateParagraphGroup> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&i| (lines[i].rect.top, lines[i].rect.left));

    let mut groups: Vec<TranslateParagraphGroup> = Vec::new();
    for idx in order {
        let line = &lines[idx];
        let skip = should_skip_translation(&line.text);
        if !skip
            && let Some(last) = groups.last_mut()
            && !last.skip_translation
            && let Some(&prev_idx) = last.line_indices.last()
            && should_merge_into_paragraph(&lines[prev_idx], line)
        {
            last.line_indices.push(idx);
            last.union_rect = RectI::new(
                last.union_rect.left.min(line.rect.left),
                last.union_rect.top.min(line.rect.top),
                last.union_rect.right.max(line.rect.right),
                last.union_rect.bottom.max(line.rect.bottom),
            );
            if !last.original_text.ends_with(' ') && !line.text.starts_with(' ') {
                last.original_text.push(' ');
            }
            last.original_text.push_str(line.text.trim());
            continue;
        }
        groups.push(TranslateParagraphGroup {
            line_indices: vec![idx],
            union_rect: line.rect,
            original_text: line.text.trim().to_string(),
            skip_translation: skip,
        });
    }
    groups
}

fn resolve_font_family_for_lang(font_class: TextReplaceFontClass, target_lang: &str) -> &'static str {
    if font_class == TextReplaceFontClass::Monospace {
        return "Cascadia Mono";
    }
    let low = target_lang.trim().to_ascii_lowercase();
    if low.starts_with("ar") {
        return "Segoe UI";
    }
    if font_class == TextReplaceFontClass::Serif {
        if low.starts_with("zh") {
            return "SimSun";
        }
        return "Georgia";
    }
    if low == "zh-tw" || low == "zh-hk" {
        return "Microsoft JhengHei UI";
    }
    if low.starts_with("zh") {
        return "Microsoft YaHei UI";
    }
    if low.starts_with("ja") {
        return "Yu Gothic UI";
    }
    if low.starts_with("ko") {
        return "Malgun Gothic";
    }
    "Segoe UI"
}

fn resolve_bcp47_for_lang(target_lang: &str) -> String {
    let t = target_lang.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        OverlayI18n::global().dwrite_locale().to_string()
    } else {
        t.to_string()
    }
}

/// 根据目标替换文本脚本特征、`detected_lang` 与当前 `OverlayI18n` 语言动态推导 DirectWrite 语言标签（严禁硬编码 `"zh-CN"`）。
fn resolve_text_replace_target_lang(new_text: &str, box_item: &OcrLineBox) -> String {
    let inferred = infer_line_lang(new_text);
    let ui_tag = OverlayI18n::global().current_language().canonical_tag();
    let ui_locale = OverlayI18n::global().dwrite_locale();
    match inferred.as_str() {
        "ja" => "ja-JP".to_string(),
        "ko" => "ko-KR".to_string(),
        "ar" => "ar-SA".to_string(),
        "ru" => "ru-RU".to_string(),
        "zh-CN" => {
            let det = box_item.detected_lang.trim();
            if det.eq_ignore_ascii_case("zh-TW") || det.eq_ignore_ascii_case("zh-HK") {
                det.to_string()
            } else if ui_tag == "zh-TW" || ui_tag == "zh-HK" {
                ui_tag.to_string()
            } else {
                "zh-CN".to_string()
            }
        }
        _ => {
            let det = box_item.detected_lang.trim();
            if !det.is_empty()
                && !det.eq_ignore_ascii_case("auto")
                && !det.eq_ignore_ascii_case("en")
            {
                det.to_string()
            } else {
                ui_locale.to_string()
            }
        }
    }
}

struct DwriteImageTextStyle<'a> {
    font_px: f32,
    font_weight: i32,
    font_class: TextReplaceFontClass,
    target_lang: &'a str,
    color: MarkupColor,
    center_h: bool,
}

/// 使用 DirectWrite + `ID2D1DCRenderTarget` 在离屏 `ImageBuf` 上绘制抗锯齿高清晰度文本。
fn draw_dwrite_text_onto_image_buf(
    canvas: &mut ImageBuf,
    rect: RectI,
    text: &str,
    style: &DwriteImageTextStyle<'_>,
) -> bool {
    let font_px = style.font_px;
    let font_weight = style.font_weight;
    let font_class = style.font_class;
    let target_lang = style.target_lang;
    let color = style.color;
    let center_h = style.center_h;
    if text.trim().is_empty() || !rect.is_valid() {
        return true;
    }
    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    let rx0 = rect.left.clamp(0, cw - 1);
    let ry0 = rect.top.clamp(0, ch - 1);
    let rx1 = rect.right.clamp(rx0 + 1, cw);
    let ry1 = rect.bottom.clamp(ry0 + 1, ch);
    let rw = rx1 - rx0;
    let rh = ry1 - ry0;
    if rw <= 1 || rh <= 1 {
        return false;
    }

    let Ok(gfx) = SharedGraphics::new() else {
        return false;
    };
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: Default::default(),
    };
    let Ok(dc_rt) = (unsafe { gfx.d2d_factory.CreateDCRenderTarget(&props) }) else {
        return false;
    };

    let fam = to_wide_null(resolve_font_family_for_lang(font_class, target_lang));
    let locale_str = resolve_bcp47_for_lang(target_lang);
    let loc = to_wide_null(&locale_str);
    let dw_weight = if font_weight >= 700 {
        DWRITE_FONT_WEIGHT_BOLD
    } else if font_weight >= 600 {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else if font_weight >= 500 {
        DWRITE_FONT_WEIGHT_MEDIUM
    } else {
        DWRITE_FONT_WEIGHT_REGULAR
    };
    let Ok(fmt) = (unsafe {
        gfx.dwrite_factory.CreateTextFormat(
            PCWSTR(fam.as_ptr()),
            None,
            dw_weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font_px.clamp(8.0, 96.0),
            PCWSTR(loc.as_ptr()),
        )
    }) else {
        return false;
    };
    unsafe {
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let _ = fmt.SetTextAlignment(if center_h {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = fmt.SetParagraphAlignment(if center_h {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        if locale_str.to_ascii_lowercase().starts_with("ar") {
            let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
        }
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: rw,
            biHeight: -rh,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return false;
        }
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return false;
        };
        let old = SelectObject(mem_dc, dib.into());
        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: rw,
            bottom: rh,
        };
        let mut ok = false;
        if dc_rt.BindDC(mem_dc, &bind_rect).is_ok()
            && let Ok(rt) = dc_rt.cast::<ID2D1RenderTarget>()
        {
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            if let Ok(brush) = rt.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: color.r as f32 / 255.0,
                    g: color.g as f32 / 255.0,
                    b: color.b as f32 / 255.0,
                    a: color.a as f32 / 255.0,
                },
                None,
            ) {
                let wide: Vec<u16> = text.encode_utf16().collect();
                let d_rect = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: rw as f32,
                    bottom: rh as f32,
                };
                rt.DrawText(
                    &wide,
                    &fmt,
                    &d_rect,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }
            if rt.EndDraw(None, None).is_ok() && !bits.is_null() {
                let src = std::slice::from_raw_parts(bits as *const u8, (rw * rh * 4) as usize);
                for ly in 0..rh {
                    let srow = &src[(ly * rw * 4) as usize..((ly + 1) * rw * 4) as usize];
                    let drow = canvas.row_mut((ry0 + ly) as u32);
                    for lx in 0..rw {
                        let so = (lx as usize) * 4;
                        let sa = srow[so + 3] as u32;
                        if sa == 0 {
                            continue;
                        }
                        let doff = ((rx0 + lx) as usize) * 4;
                        if sa == 255 {
                            drow[doff..doff + 3].copy_from_slice(&srow[so..so + 3]);
                            drow[doff + 3] = 255;
                        } else {
                            let inv = 255 - sa;
                            // srow 为预乘 BGRA，直接 SrcOver 混合到直通背景
                            for c in 0..3 {
                                let blended = (srow[so + c] as u32)
                                    + ((drow[doff + c] as u32 * inv + 127) / 255);
                                drow[doff + c] = blended.min(255) as u8;
                            }
                        }
                    }
                }
                ok = true;
            }
        }
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        ok
    }
}

fn ensure_high_contrast_text_color(ink: MarkupColor, bg_bgr: [u8; 3]) -> MarkupColor {
    let bg_luma = rgb_to_luma_u8(bg_bgr[2], bg_bgr[1], bg_bgr[0]) as f32 / 255.0;
    let ink_luma = rgb_to_luma_u8(ink.r, ink.g, ink.b) as f32 / 255.0;
    let ratio = (bg_luma.max(ink_luma) + 0.05) / (bg_luma.min(ink_luma) + 0.05);
    if ratio >= 3.8 {
        return ink;
    }
    if bg_luma < 0.48 {
        MarkupColor::rgba(248, 250, 252, 255)
    } else {
        MarkupColor::rgba(15, 23, 42, 255)
    }
}

fn sample_ring_pixels_bgr(
    canvas: &ImageBuf,
    rect: RectI,
    dist: i32,
) -> Vec<[u8; 3]> {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let x0 = rect.left - dist;
    let x1 = rect.right + dist - 1;
    let y0 = rect.top - dist;
    let y1 = rect.bottom + dist - 1;
    let mut out = Vec::new();

    for y in [y0, y1] {
        if y < 0 || y >= h {
            continue;
        }
        let row = canvas.row(y as u32);
        let sx = x0.max(0);
        let ex = x1.min(w - 1);
        for x in sx..=ex {
            let off = (x as usize) * 4;
            out.push([row[off], row[off + 1], row[off + 2]]);
        }
    }
    for x in [x0, x1] {
        if x < 0 || x >= w {
            continue;
        }
        let sy = (y0 + 1).max(0);
        let ey = (y1 - 1).min(h - 1);
        for y in sy..=ey {
            let row = canvas.row(y as u32);
            let off = (x as usize) * 4;
            out.push([row[off], row[off + 1], row[off + 2]]);
        }
    }
    out
}

fn median_bgr(samples: &[[u8; 3]]) -> Option<[u8; 3]> {
    if samples.is_empty() {
        return None;
    }
    let mid = samples.len() / 2;
    let mut ch = [0u8; 3];
    for c in 0..3 {
        let mut vals: Vec<u8> = samples.iter().map(|p| p[c]).collect();
        vals.sort_unstable();
        ch[c] = vals[mid];
    }
    Some(ch)
}

/// 探测贴紧文本框外圈 1..=12px 的色彩阶跃边界：防止紧凑按钮/胶囊越界采到外部底色。
fn resolve_adaptive_erase_pad(canvas: &ImageBuf, union_rect: RectI) -> i32 {
    let mut base_samples = sample_ring_pixels_bgr(canvas, union_rect, 1);
    base_samples.extend(sample_ring_pixels_bgr(canvas, union_rect, 2));
    let Some(base_bgr) = median_bgr(&base_samples) else {
        return 12;
    };
    let contrast_limit = if union_rect.height() <= 42 { 36 } else { 48 };
    for d in 3..=12 {
        let ring = sample_ring_pixels_bgr(canvas, union_rect, d);
        if ring.is_empty() {
            continue;
        }
        if let Some(med) = median_bgr(&ring) {
            let l1 = (med[0] as i32 - base_bgr[0] as i32).abs()
                + (med[1] as i32 - base_bgr[1] as i32).abs()
                + (med[2] as i32 - base_bgr[2] as i32).abs();
            let outlier_cnt = ring
                .iter()
                .filter(|p| {
                    let dl = (p[0] as i32 - base_bgr[0] as i32).abs()
                        + (p[1] as i32 - base_bgr[1] as i32).abs()
                        + (p[2] as i32 - base_bgr[2] as i32).abs();
                    dl > contrast_limit
                })
                .count();
            if l1 > contrast_limit || outlier_cnt * 100 >= ring.len() * 35 {
                return (d - 1).clamp(2, 12);
            }
        }
    }
    12
}

fn erase_paragraph_background(
    canvas: &mut ImageBuf,
    line_boxes: &[OcrLineBox],
    para: &TranslateParagraphGroup,
) -> MarkupColor {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let pad = resolve_adaptive_erase_pad(canvas, para.union_rect);
    let rx0 = (para.union_rect.left - pad).clamp(0, (w - 1).max(0));
    let ry0 = (para.union_rect.top - pad).clamp(0, (h - 1).max(0));
    let rx1 = (para.union_rect.right + pad).clamp(rx0 + 1, w.max(1));
    let ry1 = (para.union_rect.bottom + pad).clamp(ry0 + 1, h.max(1));
    let rw = (rx1 - rx0) as u32;
    let rh = (ry1 - ry0) as u32;

    let Some(mut sub) = ImageBuf::new_zeroed(rw, rh, PixelFormat::Bgra8Straight) else {
        return MarkupColor::BLACK;
    };
    let Some(mut mask) = ImageBuf::new_zeroed(rw, rh, PixelFormat::Gray8) else {
        return MarkupColor::BLACK;
    };
    for y in 0..rh {
        let srow = canvas.row((ry0 + y as i32) as u32);
        let drow = sub.row_mut(y);
        let off = (rx0 as usize) * 4;
        drow.copy_from_slice(&srow[off..off + (rw as usize) * 4]);
    }
    for &li in &para.line_indices {
        let r = line_boxes[li].rect;
        let lx0 = (r.left - 1 - rx0).clamp(0, rw as i32 - 1);
        let ly0 = (r.top - 1 - ry0).clamp(0, rh as i32 - 1);
        let lx1 = (r.right + 1 - rx0).clamp(lx0 + 1, rw as i32);
        let ly1 = (r.bottom + 1 - ry0).clamp(ly0 + 1, rh as i32);
        for y in ly0..ly1 {
            let mrow = mask.row_mut(y as u32);
            for x in lx0..lx1 {
                mrow[x as usize] = 255;
            }
        }
    }

    let analysis = analyze_inpaint_background(&sub, &mask);
    let erased = if analysis.scene_kind == InpaintSceneKind::CleanSolidOrGradient {
        render_clean_plane_inpaint(&sub, &mask, &analysis)
    } else {
        render_fast_pyramid_telea(&sub, &mask, 12, false)
    };
    if let Some(rep) = erased {
        for y in 0..rh {
            let mrow = mask.row(y);
            let rrow = rep.row(y);
            let drow = canvas.row_mut((ry0 + y as i32) as u32);
            for (x, &mv) in mrow.iter().enumerate().take(rw as usize) {
                if mv > 0 {
                    let so = x * 4;
                    let doff = ((rx0 as usize) + x) * 4;
                    drow[doff..doff + 3].copy_from_slice(&rrow[so..so + 3]);
                }
            }
        }
    }
    let avg_bgr = [
        analysis.c0[0].round().clamp(0.0, 255.0) as u8,
        analysis.c0[1].round().clamp(0.0, 255.0) as u8,
        analysis.c0[2].round().clamp(0.0, 255.0) as u8,
    ];
    MarkupColor::rgba(avg_bgr[2], avg_bgr[1], avg_bgr[0], 255)
}

fn render_translated_and_bilingual(
    source: &ImageBuf,
    line_boxes: &[OcrLineBox],
    groups: &[TranslateParagraphGroup],
    para_translations: &[Option<String>],
    target_lang: &str,
) -> (ImageBuf, ImageBuf) {
    let mut translated_canvas = source.convert_to(PixelFormat::Bgra8Straight);
    let mut bilingual_canvas = translated_canvas.clone();

    for (gi, para) in groups.iter().enumerate() {
        let Some(ref tr_text) = para_translations[gi] else {
            continue;
        };
        if tr_text.trim().is_empty() {
            continue;
        }
        let first_line = &line_boxes[para.line_indices[0]];
        let style = TextReplaceEngine::extract_style(
            source,
            para.union_rect,
            &first_line.char_boxes,
            &para.original_text,
        );

        let bg_sample = erase_paragraph_background(&mut translated_canvas, line_boxes, para);
        let ink = ensure_high_contrast_text_color(
            style.text_color,
            [bg_sample.b, bg_sample.g, bg_sample.r],
        );
        let rep_line_h = para
            .line_indices
            .iter()
            .map(|&idx| line_boxes[idx].rect.height())
            .min()
            .unwrap_or(para.union_rect.height())
            .max(10) as f32;
        let preferred_px = if para.line_indices.len() == 1 {
            (rep_line_h * 0.84).clamp(10.0, 64.0)
        } else {
            style.font_size_px.min(rep_line_h * 0.92).clamp(10.0, 64.0)
        };

        let layout = solve_in_place_translate_layout(
            tr_text,
            &InPlaceTranslateLayoutConstraints {
                target_box: para.union_rect,
                preferred_font_px: preferred_px,
                min_font_px: 9.0,
                line_height_ratio: 1.24,
                padding_px: 2.0,
                allow_box_expand_height: true,
                max_expand_height_ratio: 1.35,
            },
        );
        let joined = layout.lines.join("\n");
        let drawn = draw_dwrite_text_onto_image_buf(
            &mut translated_canvas,
            layout.effective_box,
            &joined,
            &DwriteImageTextStyle {
                font_px: layout.font_size_px,
                font_weight: style.font_weight,
                font_class: style.font_class,
                target_lang,
                color: ink,
                center_h: false,
            },
        );
        if !drawn {
            let _ = TextReplaceEngine::render_replacement(
                &mut translated_canvas,
                &TextReplaceRenderSpec {
                    source_rect: layout.effective_box,
                    char_boxes: Vec::new(),
                    original_text: para.original_text.clone(),
                    new_text: joined.clone(),
                    text_color: ink,
                    font_size_px: layout.font_size_px,
                    font_weight: style.font_weight,
                    font_class: style.font_class,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    bg_mode: TextReplaceBgMode::CleanPlane,
                    style_initialized: true,
                    reflow_right_tail: false,
                    right_tail_rect: RectI::default(),
                },
            );
        }

        // 双语对照模式：保留原文并在其下方叠加高对比半透明胶囊条呈现译文
        let cw = bilingual_canvas.width() as i32;
        let ch = bilingual_canvas.height() as i32;
        let pill_h = (layout.font_size_px * 1.35).ceil().max(18.0) as i32;
        let pill_top = if para.union_rect.bottom + pill_h + 4 <= ch {
            para.union_rect.bottom + 2
        } else {
            (para.union_rect.top - pill_h - 2).max(0)
        };
        let pill_rect = RectI::new(
            para.union_rect.left.clamp(0, (cw - 20).max(0)),
            pill_top,
            para.union_rect.right.max(para.union_rect.left + 80).min(cw),
            (pill_top + pill_h).min(ch),
        );
        if pill_rect.is_valid() {
            let dark_pill = !style.dark_background;
            let (bg_c, fg_c) = if dark_pill {
                ([30u8, 23, 15, 224], MarkupColor::rgba(248, 250, 252, 255))
            } else {
                ([252u8, 250, 248, 232], MarkupColor::rgba(15, 23, 42, 255))
            };
            for y in pill_rect.top..pill_rect.bottom {
                let drow = bilingual_canvas.row_mut(y as u32);
                for x in pill_rect.left..pill_rect.right {
                    let o = (x as usize) * 4;
                    let a = bg_c[3] as u32;
                    let inv = 255 - a;
                    for c in 0..3 {
                        drow[o + c] =
                            ((bg_c[c] as u32 * a + drow[o + c] as u32 * inv + 127) / 255) as u8;
                    }
                }
            }
            let text_box = RectI::new(
                pill_rect.left + 4,
                pill_rect.top + 1,
                (pill_rect.right - 4).max(pill_rect.left + 8),
                pill_rect.bottom,
            );
            let _ = draw_dwrite_text_onto_image_buf(
                &mut bilingual_canvas,
                text_box,
                tr_text,
                &DwriteImageTextStyle {
                    font_px: layout.font_size_px.clamp(9.0, 18.0),
                    font_weight: 500,
                    font_class: style.font_class,
                    target_lang,
                    color: fg_c,
                    center_h: false,
                },
            );
        }
    }

    (translated_canvas, bilingual_canvas)
}

/// 基于已知 OCR 行框执行「防火墙过滤 -> 批量翻译 RPC -> 无痕擦底 -> 原位/双语渲染」核心流程。
pub(crate) fn run_inplace_translate_with_boxes(
    image: &ImageBuf,
    line_boxes: Vec<OcrLineBox>,
    target_lang: &str,
    endpoint_override: Option<&str>,
) -> Result<TranslateSessionState, String> {
    let resolved_target = resolve_bcp47_for_lang(target_lang).to_string();
    let groups = group_ocr_lines_into_paragraphs(&line_boxes);
    let mut translatable_texts = Vec::new();
    let mut translatable_group_indices = Vec::new();
    for (gi, g) in groups.iter().enumerate() {
        if !g.skip_translation && !g.original_text.trim().is_empty() {
            translatable_texts.push(g.original_text.clone());
            translatable_group_indices.push(gi);
        }
    }

    let mut para_translations: Vec<Option<String>> = vec![None; groups.len()];
    let mut detected_source = line_boxes
        .first()
        .map(|l| l.detected_lang.clone())
        .unwrap_or_else(|| "auto".to_string());

    if !translatable_texts.is_empty() {
        let mut payload = json!({
            "texts": translatable_texts,
            "sourceLang": "auto",
            "targetLang": resolved_target,
        });
        if let Some(ep) = endpoint_override.map(str::trim).filter(|s| !s.is_empty())
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("endpointOverride".to_string(), json!(ep));
        }

        let rpc_resp = OverlayIpcClient::global().call_host_rpc_sync(
            "app",
            "overlay.translateBatch",
            payload,
            12_000,
        )?;
        if rpc_resp.get("ok") == Some(&Value::Bool(false)) {
            let err = rpc_resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("overlay.translateBatch failed");
            return Err(err.to_string());
        }
        let translations: Vec<String> = rpc_resp
            .get("translations")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(det) = rpc_resp
            .get("detectedSourceLangs")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            detected_source = det.to_string();
        }
        for (ti, &gi) in translatable_group_indices.iter().enumerate() {
            if let Some(tr_val) = translations.get(ti) {
                para_translations[gi] = Some(tr_val.clone());
            }
        }
    }

    let mut translated_lines = vec![String::new(); line_boxes.len()];
    for (gi, g) in groups.iter().enumerate() {
        let tr_str = para_translations[gi]
            .as_deref()
            .unwrap_or(g.original_text.as_str());
        for (offset, &li) in g.line_indices.iter().enumerate() {
            if offset == 0 {
                translated_lines[li] = tr_str.to_string();
            } else {
                translated_lines[li].clear();
            }
        }
    }

    let (rendered_translated, rendered_bilingual) = render_translated_and_bilingual(
        image,
        &line_boxes,
        &groups,
        &para_translations,
        &resolved_target,
    );

    Ok(TranslateSessionState {
        mode: InPlaceTranslateMode::Translated,
        source_lang: detected_source,
        target_lang: resolved_target,
        line_boxes,
        translated_lines,
        rendered_translated: Some(rendered_translated),
        rendered_bilingual: Some(rendered_bilingual),
        pending: false,
        last_error: None,
    })
}

/// 同步执行原位翻译全链路（OCR -> 防火墙过滤 -> `overlay.translateBatch` -> 擦底回填）。
pub fn run_inplace_translate_sync_or_async(
    image: &ImageBuf,
    target_lang: &str,
    endpoint_override: Option<&str>,
) -> Result<TranslateSessionState, String> {
    let line_boxes = run_ocr_line_boxes(image, "auto")?;
    run_inplace_translate_with_boxes(image, line_boxes, target_lang, endpoint_override)
}

/// 在后台工作线程异步执行原位翻译，并在完成后经 `PostMessageW` 唤醒 UI 线程（不阻塞 UI 消息泵）。
pub fn spawn_inplace_translate_async<F>(
    image: ImageBuf,
    target_lang: String,
    endpoint_override: Option<String>,
    notify_hwnd: usize,
    msg_id: u32,
    on_complete: F,
) where
    F: FnOnce(Result<TranslateSessionState, String>) + Send + 'static,
{
    let _ = std::thread::Builder::new()
        .name("t3k-ov-inplace-tr".to_string())
        .spawn(move || {
            let res = run_inplace_translate_sync_or_async(
                &image,
                &target_lang,
                endpoint_override.as_deref(),
            );
            on_complete(res);
            if notify_hwnd != 0 && msg_id != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(notify_hwnd as *mut c_void)),
                        msg_id,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
}

/// 原位无痕文字替换执行流：提取 6 维视觉 DNA -> 无痕擦除原字 -> 原样式重绘新字并输出图元与更新画布。
pub fn run_text_replace_apply(
    canvas: &ImageBuf,
    box_item: &OcrLineBox,
    new_text: &str,
    bg_mode: TextReplaceBgMode,
) -> Result<(MarkupElement, ImageBuf), String> {
    if canvas.width() == 0 || canvas.height() == 0 {
        return Err("run_text_replace_apply: empty canvas".to_string());
    }
    if !box_item.rect.is_valid() {
        return Err("run_text_replace_apply: invalid target line rect".to_string());
    }

    let style = TextReplaceEngine::extract_style(
        canvas,
        box_item.rect,
        &box_item.char_boxes,
        &box_item.text,
    );

    let mut elem = MarkupElement::new(0, MarkupTool::TextReplace);
    elem.start_pt = PointI::new(box_item.rect.left, box_item.rect.top);
    elem.end_pt = PointI::new(box_item.rect.right, box_item.rect.bottom);
    elem.text = new_text.to_string();
    elem.replace_original_text = box_item.text.clone();
    elem.replace_char_boxes = box_item.char_boxes.clone();
    elem.replace_font_class = style.font_class;
    elem.replace_bg_mode = bg_mode;
    elem.color = style.text_color;
    elem.font_size = style.font_size_px;
    elem.font_bold = style.font_weight >= 600;

    let mut updated = canvas.convert_to(PixelFormat::Bgra8Straight);
    if new_text.is_ascii() {
        let spec = TextReplaceRenderSpec {
            source_rect: box_item.rect,
            char_boxes: box_item.char_boxes.clone(),
            original_text: box_item.text.clone(),
            new_text: new_text.to_string(),
            text_color: style.text_color,
            font_size_px: style.font_size_px,
            font_weight: style.font_weight,
            font_class: style.font_class,
            offset_x: 0.0,
            offset_y: 0.0,
            bg_mode,
            style_initialized: true,
            reflow_right_tail: false,
            right_tail_rect: RectI::default(),
        };
        let _ = TextReplaceEngine::render_replacement(&mut updated, &spec)
            .ok_or_else(|| "TextReplaceEngine::render_replacement failed".to_string())?;
    } else {
        // 先经 TextReplaceEngine 无痕擦除原字背景，再使用 DirectWrite 绘制非 ASCII / CJK 清晰字形
        let erase_spec = TextReplaceRenderSpec {
            source_rect: box_item.rect,
            char_boxes: box_item.char_boxes.clone(),
            original_text: box_item.text.clone(),
            new_text: String::new(),
            text_color: style.text_color,
            font_size_px: style.font_size_px,
            font_weight: style.font_weight,
            font_class: style.font_class,
            offset_x: 0.0,
            offset_y: 0.0,
            bg_mode,
            style_initialized: true,
            reflow_right_tail: false,
            right_tail_rect: RectI::default(),
        };
        let _ = TextReplaceEngine::render_replacement(&mut updated, &erase_spec)
            .ok_or_else(|| "TextReplaceEngine erase failed".to_string())?;
        let approx_w = (new_text.chars().count().max(1) as f32 * style.font_size_px).ceil() as i32;
        let draw_rect = RectI::new(
            box_item.rect.left,
            box_item.rect.top,
            (box_item.rect.left + approx_w.max(box_item.rect.width()))
                .min(updated.width() as i32),
            box_item.rect.bottom.min(updated.height() as i32),
        );
        let resolved_lang = resolve_text_replace_target_lang(new_text, box_item);
        if !draw_dwrite_text_onto_image_buf(
            &mut updated,
            draw_rect,
            new_text,
            &DwriteImageTextStyle {
                font_px: style.font_size_px,
                font_weight: style.font_weight,
                font_class: style.font_class,
                target_lang: &resolved_lang,
                color: style.text_color,
                center_h: false,
            },
        ) {
            let fallback_spec = TextReplaceRenderSpec {
                new_text: new_text.to_string(),
                ..erase_spec
            };
            let _ = TextReplaceEngine::render_replacement(&mut updated, &fallback_spec);
        }
    }

    Ok((elem, updated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;
    use tools3000_ipc_client::{HostEnvelope, dispatch_inbound_envelope, set_outbound_sender};

    #[test]
    fn parses_ocr_response_lines_and_synthesizes_char_boxes() {
        let val = json!({
            "ok": true,
            "lines": [
                {
                    "text": "Hello World",
                    "boxRect": { "x": 20, "y": 30, "width": 110, "height": 22 }
                },
                {
                    "text": "你好",
                    "boxRect": { "left": 20, "top": 64, "right": 68, "bottom": 88 },
                    "detectedLang": "zh-CN"
                }
            ]
        });
        let lines = parse_ocr_response_lines(&val).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].rect, RectI::new(20, 30, 130, 52));
        assert_eq!(lines[0].char_boxes.len(), "Hello World".chars().count());
        assert_eq!(lines[0].detected_lang, "en");
        assert_eq!(lines[1].detected_lang, "zh-CN");
    }

    #[test]
    fn inplace_translate_with_loopback_stub_filters_code_and_renders_bilingual() {
        // 启动真实本地回环 HTTP 桩并挂接 P3 outbound test sender 模拟 P1 overlay.translateBatch
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let srv = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !stop_bg.load(Ordering::Relaxed) && Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                        assert!(req.contains("Settings"));
                        assert!(!req.contains("SELECT * FROM"));
                        let body = json!({
                            "translations": ["系统设置"],
                            "detectedSourceLangs": ["en"]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let endpoint_url = format!("http://{addr}/batch");
        set_outbound_sender(Some(Arc::new(move |raw| {
            let Ok(env) = serde_json::from_str::<HostEnvelope>(raw) else {
                return;
            };
            if env.method != "overlay.translateBatch" {
                return;
            }
            let ep = env.payload["endpointOverride"].as_str().unwrap().to_string();
            let texts: Vec<String> = env.payload["texts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let body = json!({ "texts": texts, "targetLang": "zh-CN" }).to_string();
            let host_port = ep.trim_start_matches("http://").split('/').next().unwrap();
            let mut tcp = std::net::TcpStream::connect(host_port).unwrap();
            let req = format!(
                "POST /batch HTTP/1.1\r\nHost: {host_port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            tcp.write_all(req.as_bytes()).unwrap();
            let mut raw_resp = String::new();
            tcp.read_to_string(&mut raw_resp).unwrap();
            let json_body = raw_resp.split("\r\n\r\n").nth(1).unwrap();
            let parsed: Value = serde_json::from_str(json_body).unwrap();
            std::thread::spawn(move || {
                dispatch_inbound_envelope(HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: env.id,
                    target: env.target,
                    method: env.method,
                    payload: json!({
                        "ok": true,
                        "translations": parsed["translations"],
                        "detectedSourceLangs": parsed["detectedSourceLangs"]
                    }),
                    trace_id: env.trace_id,
                });
            });
        })));

        let bg = ImageBuf::filled_bgra(320, 140, PixelFormat::Bgra8Straight, [245, 244, 242, 255])
            .unwrap();
        let boxes = vec![
            OcrLineBox {
                rect: RectI::new(20, 20, 140, 46),
                text: "Settings".to_string(),
                char_boxes: Vec::new(),
                detected_lang: "en".to_string(),
            },
            OcrLineBox {
                rect: RectI::new(20, 80, 260, 104),
                text: "SELECT * FROM users WHERE id = 1;".to_string(),
                char_boxes: Vec::new(),
                detected_lang: "en".to_string(),
            },
        ];

        let state = run_inplace_translate_with_boxes(&bg, boxes, "zh-CN", Some(&endpoint_url))
            .expect("inplace translate succeeds");
        set_outbound_sender(None);
        stop.store(true, Ordering::Relaxed);
        let _ = srv.join();

        assert_eq!(state.translated_lines[0], "系统设置");
        // SQL 语句必须被防火墙跳过，保留原文
        assert_eq!(state.translated_lines[1], "SELECT * FROM users WHERE id = 1;");
        assert!(state.rendered_translated.is_some());
        assert!(state.rendered_bilingual.is_some());
    }

    #[test]
    fn text_replace_apply_erases_original_and_redraws_new_text() {
        let mut canvas =
            ImageBuf::filled_bgra(220, 80, PixelFormat::Bgra8Straight, [240, 240, 240, 255])
                .unwrap();
        // 绘制深色模拟原文字块
        for y in 26..42u32 {
            let row = canvas.row_mut(y);
            for x in 24..72usize {
                row[x * 4..x * 4 + 4].copy_from_slice(&[20, 20, 20, 255]);
            }
        }
        let box_item = OcrLineBox {
            rect: RectI::new(20, 20, 110, 48),
            text: "OLD".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        };
        let (elem, updated) =
            run_text_replace_apply(&canvas, &box_item, "NEW", TextReplaceBgMode::CleanPlane)
                .unwrap();
        assert_eq!(elem.tool, MarkupTool::TextReplace);
        assert_eq!(elem.text, "NEW");
        assert_eq!(elem.replace_original_text, "OLD");
        assert_ne!(updated.as_bytes(), canvas.as_bytes());
    }

    #[test]
    fn compact_button_background_erasure_preserves_interior_and_detects_target_lang() {
        // 1) 白底上的深蓝色紧凑按钮 (x=40..140, y=30..62, height=32)，文字框仅留 4px 内边距
        let mut canvas =
            ImageBuf::filled_bgra(200, 100, PixelFormat::Bgra8Straight, [248, 248, 248, 255])
                .unwrap();
        for y in 30..62u32 {
            let row = canvas.row_mut(y);
            for x in 40..140usize {
                row[x * 4..x * 4 + 4].copy_from_slice(&[190, 95, 25, 255]); // BGR 深蓝
            }
        }
        // 按钮内白色字形区域
        for y in 38..54u32 {
            let row = canvas.row_mut(y);
            for x in 56..124usize {
                if (x / 4) % 2 == 0 {
                    row[x * 4..x * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
        let boxes = vec![OcrLineBox {
            rect: RectI::new(45, 35, 135, 57),
            text: "Submit".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        }];
        let para = TranslateParagraphGroup {
            line_indices: vec![0],
            union_rect: boxes[0].rect,
            original_text: "Submit".to_string(),
            skip_translation: false,
        };
        let bg = erase_paragraph_background(&mut canvas, &boxes, &para);
        // 擦除后按钮内部采样中心应保持深蓝（B > 150, R < 60），严禁被外部白底擦白
        let center = &canvas.row(46)[90 * 4..90 * 4 + 4];
        assert!(center[0] > 150 && center[2] < 60, "button interior erased with outer white: {:?}, bg={:?}", center, bg);
        assert!(bg.b > 150 && bg.r < 60, "erased bg color poisoned by outer white: {:?}", bg);

        // 2) 非 ASCII 目标语言动态推导验证（日文/韩文/阿拉伯文/繁体中文）
        let en_box = &boxes[0];
        assert_eq!(resolve_text_replace_target_lang("設定を開く", en_box), "ja-JP");
        assert_eq!(resolve_text_replace_target_lang("설정 열기", en_box), "ko-KR");
        assert_eq!(resolve_text_replace_target_lang("الإعدادات", en_box), "ar-SA");
        let tw_box = OcrLineBox {
            rect: RectI::new(0, 0, 40, 20),
            text: "設定".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "zh-TW".to_string(),
        };
        assert_eq!(resolve_text_replace_target_lang("開啟設定", &tw_box), "zh-TW");
    }
}

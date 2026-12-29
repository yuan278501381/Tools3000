//! OCR 结果工作台全链路 P1 RPC 异步桥接与双文档隔离状态机 (`studio_ocr/ocr_result/rpc_actions.rs`)。
//!
//! 严格遵循 P1 标准 `call_host_rpc_sync` 协议（`env.method` 为完整点分方法名）与后台线程零死锁铁律：
//! - VLM 识图 (`ocr.recognizeVlm`)：编码原图 PNG Base64，成败必经 `WM_APP_OCR_VLM_DONE` 复位 `vlm_in_flight`/`loading_busy`；
//! - ROI 局部重识 (`ocr.recognizeRegion` + `ocr.recognizeImageFile` 无缝兜底)：裁切局部 PNG，成败必经 `WM_APP_OCR_ROI_DONE` 复位并原位替换/按 Y 插入+复制；
//! - 朗读 (`translate.speakTts`) & 查词 (`translate.lookupWord` + `translate.openWindow` 兜底)：完整焦点文本不截断；
//! - 拖入本地图片 (`WM_DROPFILES` -> `ocr.recognizeImageFile`)：成败必经 `WM_APP_OCR_DROP_DONE` 刷新工作台并复位忙态；
//! - 纯文本就地翻译 (`overlay.translateBatch`)：原/译双份 `OcrWorkbenchDocument` 彻底隔离撤销栈与 `source_ocr_line_ids`，未改原文直接复用译图缓存；
//! - 简繁互转 (`translate.convertChineseScript` + 逐行保留溯源 + 本地兜底)；
//! - 底栏高精度离线 OCR 升级胶囊 (`ocr.downloadModel` + `ocr.getModelStatus` 进度轮询 + 失败重试 + 下完自动重识 + 独立 `[x]` 关闭)。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use t3k_capture_markup::encode_image_png_bytes;
use t3k_graphics::{PixelFormat, RectI};
use t3k_logging::t3k_warn;
use t3k_ocr::types::{OcrImage, OcrPageExtraction, OcrPixelFormat, OcrResult, PixelRect};
use t3k_ocr::ui::result_window::OcrViewMode;
use t3k_ocr::ui::workbench_doc::OcrTextPaneTranslationState;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

use super::extras::{
    OcrExtractionExtras, parse_ocr_lines_payload, parse_ocr_show_result_payload,
    toggle_simp_trad_local,
};
use super::{
    OcrResultWindow, TIMER_DEEP_OCR_POLL_ID, TIMER_LOADING_ANIM_ID, WM_APP_OCR_DROP_DONE,
    WM_APP_OCR_MODEL_STATUS, WM_APP_OCR_NOTICE, WM_APP_OCR_ROI_DONE,
    WM_APP_OCR_TEXT_TRANSLATE_DONE, WM_APP_OCR_VLM_DONE, geometry, workbench_pane,
};
use crate::capture::collage_editor::decode_image_file_wic;
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::crop_image_buf;
use crate::overlay_i18n::OverlayI18n;

// ── 异步跨线程结果暂存槽（均按 generation_token 隔离防跨代覆盖）─────────────────

struct VlmAsyncResult {
    ok: bool,
    text: String,
    provider: String,
    error: String,
}

struct RoiAsyncResult {
    ok: bool,
    roi_rect: PixelRect,
    lines: Vec<OcrResult>,
    text: String,
    error: String,
}

struct DropAsyncResult {
    ok: bool,
    image: Option<OcrImage>,
    page: Option<OcrPageExtraction>,
    extras: OcrExtractionExtras,
    error: String,
}

#[derive(Debug, Clone, Default)]
pub struct ModelStatusSnapshot {
    pub ok: bool,
    pub installed: bool,
    pub downloading: bool,
    pub error: bool,
    pub error_detail: String,
    pub progress_percent: u8,
}

static PENDING_VLM_RESULTS: OnceLock<Mutex<HashMap<u64, VlmAsyncResult>>> = OnceLock::new();
static PENDING_ROI_RESULTS: OnceLock<Mutex<HashMap<u64, RoiAsyncResult>>> = OnceLock::new();
static PENDING_DROP_RESULTS: OnceLock<Mutex<HashMap<u64, DropAsyncResult>>> = OnceLock::new();
static PENDING_TEXT_TR_RESULTS: OnceLock<
    Mutex<HashMap<(u64, u64), Result<(String, String), String>>>,
> = OnceLock::new();
static PENDING_MODEL_STATUS: OnceLock<Mutex<Option<(u64, ModelStatusSnapshot)>>> = OnceLock::new();
static PENDING_ASYNC_NOTICES: OnceLock<Mutex<HashMap<u64, (String, u64)>>> = OnceLock::new();

static TMP_PNG_SEQ: AtomicU64 = AtomicU64::new(1);

/// 标准 RFC 4648 Base64 编码器（零外部依赖）。
pub fn encode_base64_bytes(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | (input[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = (input[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

fn next_temp_png_path(prefix: &str) -> PathBuf {
    let seq = TMP_PNG_SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("t3k_ocr_{prefix}_{}_{seq}.png", std::process::id()))
}

fn post_wm_app(hwnd_raw: usize, msg: u32, wp: usize, lp: isize) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut c_void)),
                msg,
                WPARAM(wp),
                LPARAM(lp),
            );
        }
    }
}

pub fn sync_loading_anim_timer(win: &OcrResultWindow) {
    if cfg!(test) || win.hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(win.hwnd_raw as *mut c_void);
    let active = win.is_loading_state
        || win.translate_in_flight
        || win.vlm_in_flight
        || win.roi_in_flight
        || win.drop_in_flight
        || win.deep_ocr_rerunning;
    unsafe {
        if active {
            let _ = SetTimer(Some(hwnd), TIMER_LOADING_ANIM_ID, 60, None);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_LOADING_ANIM_ID);
        }
    }
}

fn sync_loading_busy_flag(win: &mut OcrResultWindow) {
    win.loading_busy = win.vlm_in_flight
        || win.roi_in_flight
        || win.drop_in_flight
        || win.deep_ocr_rerunning;
    sync_loading_anim_timer(win);
}

fn post_async_notice(hwnd_raw: usize, token: u64, msg: String, duration_ms: u64) {
    if let Ok(mut map) = PENDING_ASYNC_NOTICES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        map.insert(token, (msg, duration_ms));
    }
    post_wm_app(hwnd_raw, WM_APP_OCR_NOTICE, 0, token as isize);
}

pub fn consume_pending_async_notice(win: &mut OcrResultWindow, posted_token: u64) {
    if posted_token != win.generation_token {
        return;
    }
    let Some((msg, dur)) = PENDING_ASYNC_NOTICES
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&posted_token))
    else {
        return;
    };
    win.set_transient_notice(msg, dur);
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

/// 求解当前完整焦点文本（绝不截断为单词，完整对齐 `main:OcrResultWindowWorkbench.cpp:1694-1714`）。
pub fn resolve_active_focus_text(win: &OcrResultWindow) -> String {
    if win.document.translation_pane.showing_translated {
        let sel = workbench_pane::selected_text_or_rows_utf8(win);
        if !sel.is_empty() {
            return sel;
        }
        return win.document.text_utf8().to_string();
    }
    if win.view_mode == OcrViewMode::InPlace
        && win.showing_translated
        && !win.translate_state.translated_lines.is_empty()
    {
        let joined = win.translate_state.translated_lines.join("\n");
        if !joined.trim().is_empty() {
            return joined;
        }
    }
    let canvas_sel = super::canvas_view::selected_canvas_text(win);
    if !canvas_sel.is_empty() {
        return canvas_sel;
    }
    let text_sel = workbench_pane::selected_text_or_rows_utf8(win);
    if !text_sel.is_empty() {
        return text_sel;
    }
    win.document.text_utf8().to_string()
}

// ── 1. VLM AI 识图 (`ocr.recognizeVlm`) ────────────────────────────────────

pub fn trigger_vlm_ocr(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    if win.vlm_in_flight {
        return;
    }
    let Some(img) = win.cached_source_bgra.clone() else {
        win.set_transient_notice(i18n.tr("无可用图像", "No source image"), 1800);
        return;
    };
    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("AI 识图未连接宿主服务", "AI OCR host unavailable"), 2200);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    win.vlm_in_flight = true;
    win.roi_selecting = false;
    sync_loading_busy_flag(win);
    win.set_transient_notice(i18n.tr("AI 识图中...", "AI recognizing..."), 30_000);
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let w = img.width();
    let h = img.height();

    let _ = std::thread::Builder::new()
        .name("t3k-ocr-vlm".to_string())
        .spawn(move || {
            let res = match encode_image_png_bytes(&img, png::Compression::Fast) {
                Ok(png_bytes) => {
                    let b64 = encode_base64_bytes(&png_bytes);
                    match OverlayIpcClient::global().call_host_rpc_sync(
                        "ocr",
                        "ocr.recognizeVlm",
                        json!({
                            "imageBase64": b64,
                            "imageWidth": w,
                            "imageHeight": h,
                            "mode": "general",
                            "structuredRegions": true,
                            "fallbackLocal": false,
                            "generationToken": token,
                        }),
                        35_000,
                    ) {
                        Ok(val) => {
                            let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false)
                                || val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                            let mut text = val
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if text.is_empty()
                                && let Some(arr) = val.get("lines").and_then(Value::as_array)
                            {
                                text = arr
                                    .iter()
                                    .filter_map(|v| v.get("text").and_then(Value::as_str))
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join("\n");
                            }
                            let provider = val
                                .get("modelUsed")
                                .or_else(|| val.get("providerName"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let err = val
                                .get("errorDetail")
                                .or_else(|| val.get("error"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            VlmAsyncResult {
                                ok: (ok || !text.is_empty()) && !text.is_empty(),
                                text,
                                provider,
                                error: err,
                            }
                        }
                        Err(e) => VlmAsyncResult {
                            ok: false,
                            text: String::new(),
                            provider: String::new(),
                            error: e,
                        },
                    }
                }
                Err(e) => VlmAsyncResult {
                    ok: false,
                    text: String::new(),
                    provider: String::new(),
                    error: e,
                },
            };

            if let Ok(mut map) = PENDING_VLM_RESULTS
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
            {
                map.insert(token, res);
            }
            post_wm_app(hwnd_raw, WM_APP_OCR_VLM_DONE, 0, token as isize);
        });
}

pub fn consume_pending_vlm_result(win: &mut OcrResultWindow, posted_token: u64) {
    if posted_token != win.generation_token {
        if let Some(m) = PENDING_VLM_RESULTS.get()
            && let Ok(mut map) = m.lock()
        {
            map.remove(&posted_token);
        }
        return;
    }
    win.vlm_in_flight = false;
    sync_loading_busy_flag(win);

    let Some(res) = PENDING_VLM_RESULTS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&posted_token))
    else {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    };

    let i18n = OverlayI18n::global();
    if res.ok && !res.text.is_empty() {
        if win.document.translation_pane.showing_translated {
            exit_text_pane_translation_to_original(win, false);
        }
        reset_dual_text_translation_docs(win);
        if win.document.replace_with_ai_text(&res.text) {
            win.has_caret = false;
            win.selected_row_anchor = -1;
            win.selected_row_end = -1;
            win.text_scroll_y = 0.0;
            workbench_pane::recompute_find_matches(win);
            if win.view_mode == OcrViewMode::InPlace {
                win.set_view_mode(OcrViewMode::Split);
            }
        }
        let notice = if res.provider.trim().is_empty() {
            i18n.tr("AI 识图完成 (Ctrl+Z 撤销)", "AI OCR ready (Ctrl+Z to undo)")
        } else {
            format!(
                "{} ({})",
                i18n.tr("AI 识图完成", "AI OCR ready"),
                res.provider.trim()
            )
        };
        win.set_transient_notice(notice, 2800);
    } else {
        if !res.error.is_empty() {
            t3k_warn!("OCR VLM 识图失败: {}", res.error);
        }
        let msg = if !res.error.is_empty() && res.error.chars().count() <= 48 {
            res.error
        } else {
            i18n.tr("AI 识图失败，请检查模型配置", "AI OCR failed")
        };
        win.set_transient_notice(msg, 2800);
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

// ── 2. ROI 局部重识 (`ocr.recognizeRegion` + `ocr.recognizeImageFile` 无缝兜底) ──

pub fn trigger_roi_re_recognize(win: &mut OcrResultWindow, roi_img_rect: PixelRect) {
    win.roi_selecting = false;
    if roi_img_rect.width < 6 || roi_img_rect.height < 6 {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    let i18n = OverlayI18n::global();
    let Some(src_img) = win.cached_source_bgra.clone() else {
        return;
    };
    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("局部重识未连接宿主服务", "ROI OCR host unavailable"), 2000);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    win.roi_in_flight = true;
    sync_loading_busy_flag(win);
    win.set_transient_notice(i18n.tr("正在局部重识...", "Re-recognizing ROI..."), 15_000);
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;

    let _ = std::thread::Builder::new()
        .name("t3k-ocr-roi".to_string())
        .spawn(move || {
            let rel = RectI::from_xywh(
                roi_img_rect.x,
                roi_img_rect.y,
                roi_img_rect.width,
                roi_img_rect.height,
            );
            let Some(cropped) = crop_image_buf(&src_img, rel) else {
                store_and_post_roi(
                    hwnd_raw,
                    token,
                    RoiAsyncResult {
                        ok: false,
                        roi_rect: roi_img_rect,
                        lines: Vec::new(),
                        text: String::new(),
                        error: "crop ROI failed".to_string(),
                    },
                );
                return;
            };
            let Ok(png_bytes) = encode_image_png_bytes(&cropped, png::Compression::Fast) else {
                store_and_post_roi(
                    hwnd_raw,
                    token,
                    RoiAsyncResult {
                        ok: false,
                        roi_rect: roi_img_rect,
                        lines: Vec::new(),
                        text: String::new(),
                        error: "encode ROI PNG failed".to_string(),
                    },
                );
                return;
            };

            let tmp_path = next_temp_png_path("roi");
            let wrote_tmp = std::fs::write(&tmp_path, &png_bytes).is_ok();
            let b64 = encode_base64_bytes(&png_bytes);

            // 优先调用标准 ocr.recognizeRegion（供 P1 原生路由）；若 P1 尚未注册返回 UNKNOWN_METHOD 则无缝回退 ocr.recognizeImageFile
            let region_resp = OverlayIpcClient::global().call_host_rpc_sync(
                "ocr",
                "ocr.recognizeRegion",
                json!({
                    "generationToken": token,
                    "rect": {
                        "x": roi_img_rect.x,
                        "y": roi_img_rect.y,
                        "width": roi_img_rect.width,
                        "height": roi_img_rect.height,
                    },
                    "imagePath": if wrote_tmp { tmp_path.display().to_string() } else { String::new() },
                    "imageBase64": b64,
                }),
                15_000,
            );

            let is_unknown = |v: &Value| {
                v.get("code").and_then(Value::as_str) == Some("UNKNOWN_METHOD")
                    || v.get("error")
                        .and_then(Value::as_str)
                        .is_some_and(|e| e.contains("UNKNOWN_METHOD") || e.contains("unknown method"))
            };

            let final_resp = match region_resp {
                Ok(ref v) if !is_unknown(v) && v.get("ok") != Some(&Value::Bool(false)) => {
                    Ok(v.clone())
                }
                _ if wrote_tmp => OverlayIpcClient::global().call_host_rpc_sync(
                    "ocr",
                    "ocr.recognizeImageFile",
                    json!({
                        "path": tmp_path.display().to_string(),
                        "language": "auto",
                    }),
                    15_000,
                ),
                other => other,
            };

            if wrote_tmp {
                let _ = std::fs::remove_file(&tmp_path);
            }

            let res = match final_resp {
                Ok(val) => {
                    let roi_text = val
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let mut roi_lines = parse_ocr_lines_payload(&val, &roi_text);
                    for l in &mut roi_lines {
                        if l.box_rect.is_empty() {
                            l.box_rect = roi_img_rect;
                        } else {
                            l.box_rect.x += roi_img_rect.x;
                            l.box_rect.y += roi_img_rect.y;
                        }
                    }
                    let has_any = !roi_lines.is_empty() || !roi_text.trim().is_empty();
                    RoiAsyncResult {
                        ok: has_any,
                        roi_rect: roi_img_rect,
                        lines: roi_lines,
                        text: roi_text,
                        error: val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    }
                }
                Err(e) => RoiAsyncResult {
                    ok: false,
                    roi_rect: roi_img_rect,
                    lines: Vec::new(),
                    text: String::new(),
                    error: e,
                },
            };
            store_and_post_roi(hwnd_raw, token, res);
        });
}

fn store_and_post_roi(hwnd_raw: usize, token: u64, res: RoiAsyncResult) {
    if let Ok(mut map) = PENDING_ROI_RESULTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        map.insert(token, res);
    }
    post_wm_app(hwnd_raw, WM_APP_OCR_ROI_DONE, 0, token as isize);
}

pub fn consume_pending_roi_result(win: &mut OcrResultWindow, posted_token: u64) {
    if posted_token != win.generation_token {
        if let Some(m) = PENDING_ROI_RESULTS.get()
            && let Ok(mut map) = m.lock()
        {
            map.remove(&posted_token);
        }
        return;
    }
    win.roi_in_flight = false;
    sync_loading_busy_flag(win);

    let Some(res) = PENDING_ROI_RESULTS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&posted_token))
    else {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    };

    let i18n = OverlayI18n::global();
    if res.ok {
        if win.document.translation_pane.showing_translated {
            exit_text_pane_translation_to_original(win, false);
        }
        let out = win
            .document
            .apply_roi_re_recognize(res.roi_rect, &res.lines, &res.text);
        if out.changed {
            // 1:1 对齐 main：选中受影响行并复制局部重识新文本到剪贴板
            win.selected_row_anchor = out.first_affected_row;
            win.selected_row_end = out.last_affected_row;
            win.has_caret = false;
            let copied = workbench_pane::selected_text_or_rows_utf8(win);
            if !copied.is_empty() {
                let _ = write_unicode_text_to_clipboard(&copied);
            }
            workbench_pane::recompute_find_matches(win);
            win.set_transient_notice(
                i18n.tr("局部重识已更新并复制 (Ctrl+Z 撤销)", "ROI updated & copied"),
                2200,
            );
        } else {
            win.set_transient_notice(i18n.tr("选区未识别到新文字", "No new text in ROI"), 1800);
        }
    } else {
        if !res.error.is_empty() {
            t3k_warn!("OCR 局部重识失败: {}", res.error);
        }
        win.set_transient_notice(i18n.tr("选区未识别到文字", "No text recognized in ROI"), 2000);
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

// ── 3. 朗读 (`translate.speakTts`) & 查词 (`translate.lookupWord`) ──────────

pub fn trigger_speak_tts(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let text = resolve_active_focus_text(win);
    if text.trim().is_empty() {
        win.set_transient_notice(i18n.tr("无可朗读文本", "No text to speak"), 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("朗读服务未就绪", "TTS unavailable"), 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    let lang = win.source_lang_label.clone();
    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    win.set_transient_notice(i18n.tr("正在朗读...", "Speaking..."), 2200);
    if win.visible {
        let _ = win.render_workbench_window();
    }
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-tts".to_string())
        .spawn(move || {
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "translate",
                "translate.speakTts",
                json!({
                    "text": text,
                    "langHint": lang,
                    "lang": lang,
                }),
                10_000,
            );
            if let Err(err) = resp {
                t3k_warn!("OCR 工作台朗读失败: {err}");
                post_async_notice(
                    hwnd_raw,
                    token,
                    OverlayI18n::global().tr("朗读失败", "TTS failed"),
                    2200,
                );
            } else if let Ok(v) = resp
                && v.get("ok") == Some(&Value::Bool(false))
            {
                post_async_notice(
                    hwnd_raw,
                    token,
                    OverlayI18n::global().tr("朗读失败", "TTS failed"),
                    2200,
                );
            }
        });
}

pub fn trigger_lookup_search(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let text = resolve_active_focus_text(win).trim().to_string();
    if text.is_empty() {
        win.set_transient_notice(i18n.tr("无可查询文本", "No text to look up"), 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("查词服务未就绪", "Lookup unavailable"), 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    win.set_transient_notice(i18n.tr("正在查词...", "Looking up..."), 2500);
    if win.visible {
        let _ = win.render_workbench_window();
    }
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-lookup".to_string())
        .spawn(move || {
            // 传完整焦点文本（绝不用 split_whitespace 截断中文短语！）
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "translate",
                "translate.lookupWord",
                json!({
                    "word": text,
                    "text": text,
                }),
                8_000,
            );
            let mut summary = String::new();
            if let Ok(ref val) = resp {
                let phonetic = val
                    .get("phonetic")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let first_def = val
                    .get("meanings")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|m| {
                        m.get("definitions")
                            .and_then(Value::as_array)
                            .and_then(|ds| ds.first())
                            .and_then(|d| {
                                d.as_str()
                                    .or_else(|| d.get("definition").and_then(Value::as_str))
                            })
                            .or_else(|| m.get("definition").and_then(Value::as_str))
                    })
                    .map(str::trim)
                    .unwrap_or("");
                if !first_def.is_empty() {
                    if !phonetic.is_empty() {
                        summary = format!("{phonetic} · {first_def}");
                    } else {
                        summary = first_def.to_string();
                    }
                }
            }
            if !summary.is_empty() {
                post_async_notice(hwnd_raw, token, summary, 5000);
            } else {
                // 词典无条目（如中文长短语）时直接唤起翻译窗口展示完整释义
                let open_res = OverlayIpcClient::global().call_host_rpc_sync(
                    "translate",
                    "translate.openWindow",
                    json!({ "text": text }),
                    3_000,
                );
                if open_res.is_err() {
                    post_async_notice(
                        hwnd_raw,
                        token,
                        OverlayI18n::global().tr("未查到词条", "No dictionary entry"),
                        2000,
                    );
                }
            }
        });
}

// ── 4. 拖入本地图片 (`WM_DROPFILES` -> `ocr.recognizeImageFile`) ─────────────

pub fn handle_drop_files(win: &mut OcrResultWindow, hdrop_raw: usize) {
    let hdrop = HDROP(hdrop_raw as *mut c_void);
    let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
    let mut picked: Option<String> = None;
    for i in 0..count {
        let need = unsafe { DragQueryFileW(hdrop, i, None) } as usize;
        if need == 0 {
            continue;
        }
        let mut buf = vec![0u16; need + 1];
        let got = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) } as usize;
        let path_str = String::from_utf16_lossy(&buf[..got]);
        let ext = Path::new(&path_str)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff"
        ) {
            picked = Some(path_str);
            break;
        }
    }
    unsafe {
        DragFinish(hdrop);
    }

    let Some(path) = picked else {
        return;
    };
    let i18n = OverlayI18n::global();
    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("识图服务未连接", "OCR host unavailable"), 2000);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    win.drop_in_flight = true;
    sync_loading_busy_flag(win);
    win.set_transient_notice(i18n.tr("正在识别拖入图片...", "Recognizing dropped image..."), 15_000);
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-drop".to_string())
        .spawn(move || {
            let decoded_img = decode_image_file_wic(&path).map(|buf| {
                let straight = buf.convert_to(PixelFormat::Bgra8Straight);
                OcrImage {
                    width: straight.width(),
                    height: straight.height(),
                    format: OcrPixelFormat::Bgra8,
                    data: straight.as_bytes().to_vec(),
                }
            });
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "ocr",
                "ocr.recognizeImageFile",
                json!({
                    "path": path,
                    "language": "auto",
                }),
                25_000,
            );
            let res = match resp {
                Ok(val) => {
                    let parsed = parse_ocr_show_result_payload(&val);
                    let page = OcrPageExtraction {
                        lines: parsed.lines,
                        active_engine: parsed.active_engine,
                        elapsed_ms: parsed.elapsed_ms,
                        ..Default::default()
                    };
                    DropAsyncResult {
                        ok: decoded_img.is_some() || !page.lines.is_empty(),
                        image: decoded_img,
                        page: Some(page),
                        extras: parsed.extras,
                        error: val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    }
                }
                Err(e) => DropAsyncResult {
                    ok: false,
                    image: None,
                    page: None,
                    extras: OcrExtractionExtras::default(),
                    error: e,
                },
            };
            if let Ok(mut map) = PENDING_DROP_RESULTS
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
            {
                map.insert(token, res);
            }
            post_wm_app(hwnd_raw, WM_APP_OCR_DROP_DONE, 0, token as isize);
        });
}

pub fn consume_pending_drop_result(win: &mut OcrResultWindow, posted_token: u64) {
    if posted_token != win.generation_token {
        if let Some(m) = PENDING_DROP_RESULTS.get()
            && let Ok(mut map) = m.lock()
        {
            map.remove(&posted_token);
        }
        return;
    }
    win.drop_in_flight = false;
    win.deep_ocr_rerunning = false;
    sync_loading_busy_flag(win);

    let Some(res) = PENDING_DROP_RESULTS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&posted_token))
    else {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    };

    let i18n = OverlayI18n::global();
    if res.ok
        && let Some(page) = res.page
    {
        let img = res.image.or_else(|| win.image.clone()).unwrap_or(OcrImage {
            width: 640,
            height: 480,
            format: OcrPixelFormat::Bgra8,
            data: vec![240; 640 * 480 * 4],
        });
        win.load_extraction_internal(img, page, res.extras, true);
        win.set_transient_notice(i18n.tr("图片识别完成", "Image recognized"), 1800);
    } else {
        if !res.error.is_empty() {
            t3k_warn!("OCR 拖入图片识别失败: {}", res.error);
        }
        win.set_transient_notice(i18n.tr("图片识别失败", "Image OCR failed"), 2200);
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

// ── 5. 纯文本就地翻译 (`overlay.translateBatch` + 原/译双文档物理隔离) ───────

pub fn reset_dual_text_translation_docs(win: &mut OcrResultWindow) {
    win.document.translation_pane.reset();
    win.text_pane_original_doc.clear();
    win.text_pane_translated_doc.clear();
}

pub fn exit_text_pane_translation_to_original(win: &mut OcrResultWindow, show_notice: bool) {
    if !win.document.translation_pane.showing_translated {
        return;
    }
    let state_backup = win.document.translation_pane.clone();
    let mut edited_trans = state_backup.clone();
    edited_trans.translated_text = win.document.text_utf8().to_string();
    edited_trans.showing_translated = false;

    // 交换回独立保存的原文文档（彻底保留原文撤销栈与 source_ocr_line_ids）
    win.text_pane_translated_doc = std::mem::take(&mut win.document);
    win.document = std::mem::take(&mut win.text_pane_original_doc);
    win.document.translation_pane = edited_trans;

    win.text_scroll_y = 0.0;
    win.has_caret = false;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
    workbench_pane::recompute_find_matches(win);
    if show_notice {
        let i18n = OverlayI18n::global();
        win.set_transient_notice(i18n.tr("已切回原文文本", "Switched to Original Text"), 1600);
    }
}

fn enter_text_pane_translated_document(win: &mut OcrResultWindow, reuse_cached_doc: bool) {
    let mut tp_state = win.document.translation_pane.clone();
    tp_state.showing_translated = true;

    if !reuse_cached_doc || win.text_pane_translated_doc.rows().is_empty() {
        let mut tr_doc = t3k_ocr::ui::workbench_doc::OcrWorkbenchDocument::new();
        tr_doc.load_plain_text_document(&tp_state.translated_text);
        win.text_pane_translated_doc = tr_doc;
    }
    win.text_pane_original_doc = std::mem::take(&mut win.document);
    win.document = std::mem::take(&mut win.text_pane_translated_doc);
    win.document.translation_pane = tp_state;

    win.text_scroll_y = 0.0;
    win.has_caret = false;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
    workbench_pane::recompute_find_matches(win);
}

pub fn toggle_text_pane_translation(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    if win.document.translation_pane.in_flight {
        return;
    }
    if win.document.translation_pane.showing_translated {
        exit_text_pane_translation_to_original(win, true);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let cur_orig = win.document.text_utf8().to_string();
    if cur_orig.trim().is_empty() {
        win.set_transient_notice(i18n.tr("无可翻译文字", "No text to translate"), 1600);
        return;
    }

    // 1. 命中新鲜文本译文缓存 -> 0ms 秒切独立译文文档
    if win.document.translation_pane.has_fresh_cache_for(&cur_orig) {
        enter_text_pane_translated_document(win, true);
        win.set_transient_notice(i18n.tr("已切至译文", "Showing translation"), 1600);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    // 2. 原文未改且已有原位译图 `translated_lines` 缓存 -> 直接零网络复用（1:1 对齐 main:425-435）
    let wb_translated = win.translate_state.translated_lines.join("\n");
    if OcrTextPaneTranslationState::can_reuse_workbench_translation(
        &cur_orig,
        win.document.original_raw_text_utf8(),
        win.document.is_modified_from_original(),
        &wb_translated,
    ) {
        win.document.translation_pane.original_snapshot = cur_orig;
        win.document.translation_pane.translated_text = wb_translated;
        win.document.translation_pane.target_lang_label = win.target_lang_label.clone();
        enter_text_pane_translated_document(win, false);
        win.set_transient_notice(i18n.tr("已切至译文", "Showing translation"), 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("翻译失败，请稍后重试", "Translation failed"), 2000);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let req_id = win.document.translation_pane.begin_request(cur_orig.clone());
    win.text_pane_translated_doc.clear();
    let target_lang = i18n.dwrite_locale().to_string();
    let lines: Vec<String> = cur_orig.lines().map(str::to_string).collect();
    win.set_transient_notice(i18n.tr("正在翻译文本...", "Translating text..."), 12_000);
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let _ = std::thread::Builder::new()
        .name("t3k-ocr-text-tr".to_string())
        .spawn(move || {
            // 严格使用 `"overlay.translateBatch"` 完整方法名，命中 runtime_inbound 正确拦截分支杜绝 UNKNOWN_METHOD 竞态！
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "app",
                "overlay.translateBatch",
                json!({
                    "texts": lines,
                    "sourceLang": "auto",
                    "targetLang": target_lang,
                }),
                15_000,
            );
            let result = match resp {
                Ok(val) => {
                    if val.get("ok") == Some(&Value::Bool(false)) {
                        Err(val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("overlay.translateBatch failed")
                            .to_string())
                    } else {
                        let translated = val
                            .get("translations")
                            .or_else(|| val.get("results"))
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .map(|v| v.as_str().unwrap_or("").to_string())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                            .or_else(|| val.get("text").and_then(Value::as_str).map(str::to_string))
                            .unwrap_or_default();
                        if translated.trim().is_empty() {
                            Err("empty translation".to_string())
                        } else {
                            Ok((translated, target_lang))
                        }
                    }
                }
                Err(e) => Err(e),
            };
            if let Ok(mut map) = PENDING_TEXT_TR_RESULTS
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
            {
                map.insert((token, req_id), result);
            }
            post_wm_app(
                hwnd_raw,
                WM_APP_OCR_TEXT_TRANSLATE_DONE,
                req_id as usize,
                token as isize,
            );
        });
}

pub fn consume_pending_text_translate_result(
    win: &mut OcrResultWindow,
    req_id: u64,
    posted_token: u64,
) {
    if posted_token != win.generation_token {
        return;
    }
    let Some(res) = PENDING_TEXT_TR_RESULTS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&(posted_token, req_id)))
    else {
        return;
    };
    if !win.visible || !win.document.translation_pane.is_current_request(req_id) {
        return;
    }
    let i18n = OverlayI18n::global();
    match res {
        Ok((translated, target_lang)) => {
            if win
                .document
                .translation_pane
                .complete_request(req_id, translated, target_lang)
            {
                enter_text_pane_translated_document(win, false);
                win.set_transient_notice(i18n.tr("文本翻译完成", "Text translated"), 2000);
            }
        }
        Err(err) => {
            let _ = win.document.translation_pane.fail_request(req_id);
            t3k_warn!("OCR 纯文本翻译失败: {err}");
            win.set_transient_notice(i18n.tr("翻译失败，请稍后重试", "Translation failed"), 2400);
        }
    }
    let _ = win.render_workbench_window();
}

// ── 6. 简繁互转 (`translate.convertChineseScript` + 保留行级溯源) ───────────

pub fn run_convert_chinese_script(win: &mut OcrResultWindow) -> bool {
    let rows = win.document.rows();
    if rows.is_empty() {
        return false;
    }
    let joined: String = rows
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if joined.trim().is_empty() {
        return false;
    }

    let i18n = OverlayI18n::global();
    let mut converted_text: Option<String> = None;
    let mut to_trad = true;

    if OverlayIpcClient::global().has_pipe_session() {
        if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
            "translate",
            "translate.convertChineseScript",
            json!({
                "text": joined,
                "direction": "auto",
            }),
            2_500,
        ) && let Some(t) = resp
            .get("convertedText")
            .or_else(|| resp.get("text"))
            .or_else(|| resp.get("result"))
            .and_then(Value::as_str)
            && !t.is_empty()
        {
            to_trad = resp
                .get("toTraditional")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            converted_text = Some(t.to_string());
        }
    }

    let final_joined = match converted_text {
        Some(t) => t,
        None => {
            let (t, dir) = toggle_simp_trad_local(&joined);
            to_trad = dir;
            t
        }
    };
    if final_joined == joined {
        win.set_transient_notice(i18n.tr("无可转换汉字", "No convertible Chinese text"), 1600);
        return false;
    }

    let converted_rows: Vec<String> = final_joined.split('\n').map(str::to_string).collect();
    let changed = if converted_rows.len() == rows.len() {
        win.document.convert_rows_preserving_provenance(converted_rows)
    } else {
        let last_r = rows.len() - 1;
        let end_pos = t3k_ocr::ui::workbench_doc::DocumentTextPos::new(
            last_r as i32,
            rows[last_r].text.chars().count(),
        );
        win.document
            .insert_text(
                t3k_ocr::ui::workbench_doc::DocumentTextPos::new(0, 0),
                end_pos,
                &final_joined,
            )
            .changed
    };

    if changed {
        workbench_pane::recompute_find_matches(win);
        let msg = if to_trad {
            i18n.tr("已转为繁体 (Ctrl+Z 撤销)", "Converted to Traditional")
        } else {
            i18n.tr("已转为简体 (Ctrl+Z 撤销)", "Converted to Simplified")
        };
        win.set_transient_notice(msg, 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
    }
    changed
}

// ── 7. 底栏高精度离线 OCR 升级胶囊 (`ocr.downloadModel` + `ocr.getModelStatus` + 自动重识) ──

pub fn is_deep_ocr_guide_visible(win: &OcrResultWindow) -> bool {
    if win.is_loading_state
        || win.image.is_none()
        || win.showing_translated
        || win.deep_ocr_dismissed
    {
        return false;
    }
    if win.deep_ocr_rerunning || win.deep_ocr_downloading || win.deep_ocr_error {
        return true;
    }
    if win.deep_ocr_installed {
        return false;
    }
    win.active_engine.is_empty() || win.active_engine == "windows_ocr"
}

pub fn trigger_deep_ocr_upgrade(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    if win.deep_ocr_rerunning || win.deep_ocr_downloading {
        return;
    }
    if !OverlayIpcClient::global().has_pipe_session() {
        win.deep_ocr_error = true;
        win.set_transient_notice(i18n.tr("模型下载服务未连接", "Model download service unavailable"), 2200);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    win.deep_ocr_downloading = true;
    win.deep_ocr_error = false;
    win.deep_ocr_progress = 1;
    win.set_transient_notice(
        i18n.tr("正在后台下载高精度离线 OCR 模型...", "Downloading offline HD OCR model..."),
        4000,
    );
    if !cfg!(test) && win.hwnd_raw != 0 {
        unsafe {
            let _ = SetTimer(
                Some(HWND(win.hwnd_raw as *mut c_void)),
                TIMER_DEEP_OCR_POLL_ID,
                500,
                None,
            );
        }
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-dl".to_string())
        .spawn(move || {
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "ocr",
                "ocr.downloadModel",
                json!({ "tier": "mobile" }),
                8_000,
            );
            let snap = match resp {
                Ok(v) => parse_model_status_value(v.get("modelStatus").or_else(|| v.get("status")).unwrap_or(&v)),
                Err(e) => ModelStatusSnapshot {
                    ok: false,
                    installed: false,
                    downloading: false,
                    error: true,
                    error_detail: e,
                    progress_percent: 0,
                },
            };
            if let Ok(mut slot) = PENDING_MODEL_STATUS.get_or_init(|| Mutex::new(None)).lock() {
                *slot = Some((token, snap));
            }
            post_wm_app(hwnd_raw, WM_APP_OCR_MODEL_STATUS, 0, token as isize);
        });
}

pub fn poll_deep_ocr_download_async(win: &mut OcrResultWindow) {
    if !win.deep_ocr_downloading || win.deep_ocr_poll_in_flight || !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    win.deep_ocr_poll_in_flight = true;
    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-dl-poll".to_string())
        .spawn(move || {
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "ocr",
                "ocr.getModelStatus",
                json!({}),
                3_000,
            );
            let snap = match resp {
                Ok(v) => parse_model_status_value(&v),
                Err(e) => ModelStatusSnapshot {
                    ok: false,
                    installed: false,
                    downloading: false,
                    error: true,
                    error_detail: e,
                    progress_percent: 0,
                },
            };
            if let Ok(mut slot) = PENDING_MODEL_STATUS.get_or_init(|| Mutex::new(None)).lock() {
                *slot = Some((token, snap));
            }
            post_wm_app(hwnd_raw, WM_APP_OCR_MODEL_STATUS, 0, token as isize);
        });
}

fn parse_model_status_value(v: &Value) -> ModelStatusSnapshot {
    let installed = v.get("installed").and_then(Value::as_bool).unwrap_or(false);
    let downloading = v.get("downloading").and_then(Value::as_bool).unwrap_or(false);
    let state = v.get("state").and_then(Value::as_str).unwrap_or("");
    let err_str = v
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pct = v
        .get("progressPercent")
        .or_else(|| v.get("progress"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(100) as u8;
    ModelStatusSnapshot {
        ok: true,
        installed,
        downloading,
        error: state == "error" || (!err_str.is_empty() && !downloading && !installed),
        error_detail: err_str,
        progress_percent: pct,
    }
}

pub fn consume_pending_model_status(win: &mut OcrResultWindow, posted_token: u64) {
    win.deep_ocr_poll_in_flight = false;
    if posted_token != win.generation_token {
        return;
    }
    let Some((tok, snap)) = PENDING_MODEL_STATUS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut s| s.take())
    else {
        return;
    };
    if tok != win.generation_token {
        return;
    }
    let i18n = OverlayI18n::global();
    win.deep_ocr_installed = snap.installed;
    win.deep_ocr_downloading = snap.downloading;
    win.deep_ocr_error = snap.error;
    win.deep_ocr_progress = snap.progress_percent;

    if !snap.downloading && !cfg!(test) && win.hwnd_raw != 0 {
        unsafe {
            let _ = KillTimer(Some(HWND(win.hwnd_raw as *mut c_void)), TIMER_DEEP_OCR_POLL_ID);
        }
    }

    if snap.installed && !snap.downloading && !win.deep_ocr_rerunning {
        // 模型就绪 -> 自动用高精度模型重识当前图片！
        trigger_auto_rerun_after_upgrade(win);
        return;
    }
    if snap.error && !snap.downloading {
        if !snap.error_detail.is_empty() {
            t3k_warn!("OCR 模型下载失败: {}", snap.error_detail);
        }
        win.set_transient_notice(
            i18n.tr("高精度模型下载失败，点击重试", "HD model download failed, click to retry"),
            3000,
        );
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

fn trigger_auto_rerun_after_upgrade(win: &mut OcrResultWindow) {
    let Some(src_img) = win.cached_source_bgra.clone() else {
        return;
    };
    if !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let i18n = OverlayI18n::global();
    win.deep_ocr_rerunning = true;
    sync_loading_busy_flag(win);
    win.set_transient_notice(
        i18n.tr("模型下载完成，正在高精度重识...", "Model ready, re-recognizing..."),
        15_000,
    );
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let orig_ocr_img = win.image.clone();

    let _ = std::thread::Builder::new()
        .name("t3k-ocr-upgrade-rerun".to_string())
        .spawn(move || {
            let res = match encode_image_png_bytes(&src_img, png::Compression::Fast) {
                Ok(png_bytes) => {
                    let tmp_path = next_temp_png_path("rerun");
                    if std::fs::write(&tmp_path, &png_bytes).is_ok() {
                        let resp = OverlayIpcClient::global().call_host_rpc_sync(
                            "ocr",
                            "ocr.recognizeImageFile",
                            json!({
                                "path": tmp_path.display().to_string(),
                                "language": "auto",
                            }),
                            25_000,
                        );
                        let _ = std::fs::remove_file(&tmp_path);
                        match resp {
                            Ok(val) => {
                                let parsed = parse_ocr_show_result_payload(&val);
                                let page = OcrPageExtraction {
                                    lines: parsed.lines,
                                    active_engine: if parsed.active_engine.is_empty() {
                                        "ppocr_v6_medium".to_string()
                                    } else {
                                        parsed.active_engine
                                    },
                                    elapsed_ms: parsed.elapsed_ms,
                                    ..Default::default()
                                };
                                DropAsyncResult {
                                    ok: !page.lines.is_empty(),
                                    image: orig_ocr_img,
                                    page: Some(page),
                                    extras: parsed.extras,
                                    error: String::new(),
                                }
                            }
                            Err(e) => DropAsyncResult {
                                ok: false,
                                image: None,
                                page: None,
                                extras: OcrExtractionExtras::default(),
                                error: e,
                            },
                        }
                    } else {
                        DropAsyncResult {
                            ok: false,
                            image: None,
                            page: None,
                            extras: OcrExtractionExtras::default(),
                            error: "write temp png failed".to_string(),
                        }
                    }
                }
                Err(e) => DropAsyncResult {
                    ok: false,
                    image: None,
                    page: None,
                    extras: OcrExtractionExtras::default(),
                    error: e,
                },
            };
            if let Ok(mut map) = PENDING_DROP_RESULTS
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
            {
                map.insert(token, res);
            }
            post_wm_app(hwnd_raw, WM_APP_OCR_DROP_DONE, 0, token as isize);
        });
}

pub fn dismiss_deep_ocr_guide(win: &mut OcrResultWindow) {
    win.deep_ocr_dismissed = true;
    win.deep_ocr_error = false;
    geometry::mark_deep_guide_dismissed_in_session();
    if !cfg!(test) && OverlayIpcClient::global().has_pipe_session() {
        let _ = std::thread::Builder::new()
            .name("t3k-ocr-dismiss-guide".to_string())
            .spawn(move || {
                let _ = OverlayIpcClient::global().call_host_rpc_sync(
                    "ocr",
                    "ocr.dismissDeepGuide",
                    json!({ "dismissed": true }),
                    1500,
                );
            });
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

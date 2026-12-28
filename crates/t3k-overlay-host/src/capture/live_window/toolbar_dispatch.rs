//! 截图/录屏/非模态贴图工具栏命令分发 (`toolbar_dispatch.rs`)。
//!
//! 承载 `WM_ACCESSIBILITY_INVOKE_TOOLBAR (0x804A)` 全量指令路由（经典 `1..=13, 21` 及扩展 `14..=32`），
//! 从 `live_window/mod.rs` 物理拆分，维持模块高内聚与单文件行数健康阈值。

use std::sync::atomic::Ordering;

use serde_json::json;
use t3k_capture_markup::{
    ActiveCapturePopup, MarkupTool, PopupRect, QrResultPopupState, ToolbarCustomizerPopupState,
};
use t3k_capture_record::{RecordScopeMode, RecordState};
use t3k_graphics::{PixelFormat, RectI};
use t3k_ocr::types::{OcrPageExtraction, OcrResult, PixelRect};
use t3k_ocr::{OcrImage, OcrPixelFormat, detect_barcodes};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, TextReplaceSessionState, run_ocr_line_boxes, spawn_inplace_translate_async,
};
use crate::capture::pin_windows::{create_pin_from_image, finish_modeless_pin_edit_with_rect};
use crate::capture::scroll_overlay::{ScrollOverlayMode, start_scroll_capture_live};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    now_epoch_ms, resolve_capture_save_dir, resolve_recording_countdown_sec,
    resolve_recording_save_dir, write_image_png_to_dir, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::studio_ocr::recording_indicator::start_or_update_recording_indicator;

use super::hud_renderer::copy_text_to_clipboard;
use super::input_handler::current_selection_rect;
use super::screen_grab::resolve_monitor_work_for_rect;
use super::shortcut_hint::{
    ShortcutAvoidPriority, ShortcutHintContext, ShortcutObstacle, show_shortcut_hint_context,
};
use super::{
    CAPTURE_HWND, MODELESS_PIN_ID, RECORDING_MODE_FLAG, WM_APP_TRANSLATE_READY,
    close_capture_overlay_with_reason, compose_modeless_pin_commit_image,
    extract_selected_capture_image, render_capture_overlay_frame, sync_recording_shortcut_hint,
    sync_shortcut_hint_for_current_state,
};

/// `WM_ACCESSIBILITY_INVOKE_TOOLBAR (0x804A)` 全量指令分发（兼容经典 `1..=13, 21` 及扩展 `14..=32`）。
pub fn handle_toolbar_invoke(id: usize) {
    let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
    let is_rec = RECORDING_MODE_FLAG.load(Ordering::Acquire);

    match id {
        1..=10 | 26..=30 => {
            let tool = match id {
                1 => MarkupTool::Rectangle,
                2 => MarkupTool::Ellipse,
                3 => MarkupTool::Arrow,
                4 => MarkupTool::Pen,
                5 => MarkupTool::Text,
                6 => MarkupTool::Number,
                7 => MarkupTool::Mosaic,
                8 => MarkupTool::Blur,
                9 => MarkupTool::RoundedRectangle,
                10 => MarkupTool::Spotlight,
                26 => MarkupTool::Line,
                27 => MarkupTool::Highlight,
                28 => MarkupTool::Magnifier,
                29 => MarkupTool::Inpaint,
                _ => MarkupTool::Eraser,
            };
            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                guard.select_markup_tool(tool);
            }
            render_capture_overlay_frame();
            sync_shortcut_hint_for_current_state();
        }
        11 => {
            if is_rec || modeless_pin != 0 {
                handle_toolbar_invoke(12);
                return;
            }
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = payload {
                if crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let save_dir = resolve_capture_save_dir();
                let saved_path = write_image_png_to_dir(&img, &save_dir, "screenshot").ok();
                let copied = write_image_to_clipboard_dib(&img);
                let clip_seq = unsafe {
                    windows::Win32::System::DataExchange::GetClipboardSequenceNumber()
                };
                if copied && let Some(ref p) = saved_path && OverlayIpcClient::global().has_pipe_session() {
                    let _ = OverlayIpcClient::global().notify_host(
                        "capture.clipboardImageCopied",
                        json!({
                            "path": p.to_string_lossy(),
                            "sourceApp": "Tools3000.exe",
                            "sequenceNumber": clip_seq,
                        }),
                    );
                }
                t3k_logging::t3k_info!(
                    "[Capture] 截图已完成: area={}x{}, copied={}, file={}",
                    sel.width(),
                    sel.height(),
                    copied,
                    saved_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                );
            }
        }
        12 => {
            if is_rec {
                let (sel_rect, show_click_effects, zoom_effect_mode, include_keycast) =
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .map(|g| {
                            (
                                current_selection_rect(&g)
                                    .unwrap_or_else(|| RectI::new(200, 160, 1000, 720)),
                                g.record_show_click_effects,
                                g.record_zoom_effect_mode,
                                g.record_include_keycast,
                            )
                        })
                        .unwrap_or((RectI::new(200, 160, 1000, 720), false, 0, true));
                let countdown = resolve_recording_countdown_sec();
                close_capture_overlay_with_reason("commit");
                let session_id = format!("rec_{}", now_epoch_ms());
                let rec_state = if countdown > 0 {
                    RecordState::Countdown
                } else {
                    RecordState::Recording
                };
                let _ = start_or_update_recording_indicator(
                    session_id.clone(),
                    sel_rect,
                    RecordScopeMode::Region,
                    rec_state,
                    countdown,
                );
                sync_recording_shortcut_hint(rec_state, sel_rect);
                t3k_logging::t3k_info!(
                    "屏幕录制已准备: session={}, countdown={}s, area={}x{}",
                    session_id,
                    countdown,
                    sel_rect.width(),
                    sel_rect.height()
                );
                t3k_logging::flush_global_logger();
                if OverlayIpcClient::global().has_pipe_session() {
                    let _ = OverlayIpcClient::global().notify_host(
                        "recording.startConfirm",
                        json!({
                            "sessionId": session_id,
                            "countdownSec": countdown,
                            "showClickEffects": show_click_effects,
                            "zoomEffectMode": zoom_effect_mode,
                            "includeKeycast": include_keycast,
                            "rect": {
                                "x": sel_rect.left,
                                "y": sel_rect.top,
                                "width": sel_rect.width(),
                                "height": sel_rect.height()
                            }
                        }),
                    );
                    let output_path = resolve_recording_save_dir()
                        .join(format!("record_{session_id}.mp4"))
                        .display()
                        .to_string();
                    let sid_for_shm = session_id.clone();
                    let _ = OverlayIpcClient::global().delegate_to_worker(
                        "record-encode",
                        "start",
                        json!({
                            "sessionId": session_id,
                            "outputPath": output_path,
                            "rect": {
                                "x": sel_rect.left,
                                "y": sel_rect.top,
                                "width": sel_rect.width(),
                                "height": sel_rect.height()
                            }
                        }),
                        move |resp| {
                            if resp.get("success") == Some(&serde_json::Value::Bool(true))
                                && let Some(shm) = resp.get("shmName").and_then(serde_json::Value::as_str)
                                && let Some(slot_bytes) = resp.get("frameSlotBytes").and_then(serde_json::Value::as_u64)
                            {
                                let w = resp.get("width").and_then(serde_json::Value::as_u64).unwrap_or(sel_rect.width().max(16) as u64) as u32;
                                let h = resp.get("height").and_then(serde_json::Value::as_u64).unwrap_or(sel_rect.height().max(16) as u64) as u32;
                                let fps = resp.get("fps").and_then(serde_json::Value::as_u64).unwrap_or(30) as u32;
                                crate::studio_ocr::recording_indicator::attach_record_encode_shm(
                                    &sid_for_shm,
                                    shm,
                                    slot_bytes as usize,
                                    w,
                                    h,
                                    fps,
                                );
                                t3k_logging::t3k_info!(
                                    "RecordEncodeWorker: isolated encoder started: session={}",
                                    sid_for_shm
                                );
                                t3k_logging::flush_global_logger();
                                let _ = OverlayIpcClient::global().notify_host(
                                    "recording.encoderReady",
                                    json!({ "sessionId": sid_for_shm }),
                                );
                            } else {
                                t3k_logging::t3k_warn!(
                                    "RecordEncodeWorker start 失败: session={}, resp={}",
                                    sid_for_shm,
                                    resp
                                );
                            }
                        },
                    );
                }
                return;
            }

            if modeless_pin != 0 {
                let (sel_opt, updated_img) = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|g| {
                        let sel = current_selection_rect(&g);
                        let img = sel.and_then(|s| compose_modeless_pin_commit_image(&g, s));
                        (sel, img)
                    })
                    .unwrap_or((None, None));
                close_capture_overlay_with_reason("commit");
                finish_modeless_pin_edit_with_rect(modeless_pin, updated_img, sel_opt);
                return;
            }

            let pin_payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = pin_payload {
                if crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let _ = create_pin_from_image(
                    None,
                    img,
                    sel,
                    String::new(),
                    format!("sc_{}", now_epoch_ms()),
                    true,
                );
            }
        }
        13 => {
            let sel_rect = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .and_then(|g| current_selection_rect(&g))
                .unwrap_or_else(|| RectI::new(200, 140, 820, 740));
            close_capture_overlay_with_reason("commit");
            let _ = start_scroll_capture_live(sel_rect, ScrollOverlayMode::Vertical1D);
            let mon = resolve_monitor_work_for_rect(sel_rect.to_rect_f(), &[], sel_rect);
            let work_i = RectI::new(
                mon.bounds.left as i32,
                mon.bounds.top as i32,
                mon.bounds.right as i32,
                mon.bounds.bottom as i32,
            );
            let obstacles = crate::capture::scroll_overlay::ScrollCaptureOverlay::global()
                .lock()
                .ok()
                .map(|ov| {
                    [ov.capture_frame_rect, ov.control_bar_rect, ov.thumbnail_rect]
                        .into_iter()
                        .filter(|r| r.width() > 0 && r.height() > 0)
                        .map(|r| ShortcutObstacle {
                            rect: r.to_rect_f(),
                            priority: ShortcutAvoidPriority::Hard,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            show_shortcut_hint_context(
                ShortcutHintContext::ScrollCapture,
                work_i,
                mon.dpi_scale,
                &obstacles,
            );
            if let Ok(ov) = crate::capture::scroll_overlay::ScrollCaptureOverlay::global().lock() {
                crate::capture::scroll_overlay::enforce_scroll_z_order(&ov);
            }
        }
        14 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.undo_annotation();
            }
            render_capture_overlay_frame();
        }
        15 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.redo_annotation();
            }
            render_capture_overlay_frame();
        }
        16 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.clear_annotations();
            }
            render_capture_overlay_frame();
        }
        17 => {
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((_sel, img)) = payload {
                let bgra = img.convert_to(PixelFormat::Bgra8Straight);
                let ocr_img = OcrImage {
                    width: bgra.width(),
                    height: bgra.height(),
                    format: OcrPixelFormat::Bgra8,
                    data: bgra.as_bytes().to_vec(),
                };
                let t0 = std::time::Instant::now();
                let boxes = match run_ocr_line_boxes(&bgra, "auto") {
                    Ok(b) => b,
                    Err(err) => {
                        t3k_logging::t3k_warn!("Capture OCR dispatch: {err}");
                        Vec::new()
                    }
                };
                let elapsed_ms = t0.elapsed().as_millis() as i64;
                if !boxes.is_empty() {
                    let text: String = boxes
                        .iter()
                        .map(|b| b.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let _ = copy_text_to_clipboard(&text);
                }
                let lines = boxes
                    .into_iter()
                    .map(|b| OcrResult {
                        text: b.text,
                        box_rect: PixelRect::new(
                            b.rect.left,
                            b.rect.top,
                            b.rect.width(),
                            b.rect.height(),
                        ),
                        char_boxes: b
                            .char_boxes
                            .into_iter()
                            .map(|c| PixelRect::new(c.left, c.top, c.width(), c.height()))
                            .collect(),
                        ..Default::default()
                    })
                    .collect();
                if let Ok(mut ow) = crate::studio_ocr::ocr_result::global_ocr_result_window().lock() {
                    let page = OcrPageExtraction {
                        lines,
                        elapsed_ms,
                        ..Default::default()
                    };
                    let _ = ow.open_with_extraction(ocr_img, page);
                }
            }
        }
        18 => {
            let cap_hwnd = CAPTURE_HWND.load(Ordering::Acquire) as usize;
            if let Some((_sel, img)) = extract_selected_capture_image() {
                let target_lang = OverlayI18n::global().current_language().canonical_tag().to_string();
                spawn_inplace_translate_async(
                    img,
                    target_lang,
                    None,
                    cap_hwnd,
                    WM_APP_TRANSLATE_READY,
                    move |res| {
                        if let Ok(state) = res
                            && let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
                        {
                            g.translate_session = Some(state);
                        }
                    },
                );
            }
        }
        19 => {
            let (mut boxes, ocr_err) = match extract_selected_capture_image() {
                Some((sel, img)) => match run_ocr_line_boxes(&img, "auto") {
                    Ok(mut lines) => {
                        for b in &mut lines {
                            b.rect = RectI::new(
                                b.rect.left + sel.left,
                                b.rect.top + sel.top,
                                b.rect.right + sel.left,
                                b.rect.bottom + sel.top,
                            );
                            for cb in &mut b.char_boxes {
                                *cb = RectI::new(
                                    cb.left + sel.left,
                                    cb.top + sel.top,
                                    cb.right + sel.left,
                                    cb.bottom + sel.top,
                                );
                            }
                        }
                        (lines, None)
                    }
                    Err(e) => (Vec::new(), Some(e)),
                },
                None => (Vec::new(), None),
            };
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.select_markup_tool(MarkupTool::TextReplace);
                if boxes.is_empty()
                    && let Some(ref tr) = g.translate_session
                    && !tr.line_boxes.is_empty()
                    && let Some(sel) = current_selection_rect(&g)
                {
                    boxes = tr
                        .line_boxes
                        .iter()
                        .map(|b| {
                            let mut c = b.clone();
                            c.rect = RectI::new(
                                c.rect.left + sel.left,
                                c.rect.top + sel.top,
                                c.rect.right + sel.left,
                                c.rect.bottom + sel.top,
                            );
                            for cb in &mut c.char_boxes {
                                *cb = RectI::new(
                                    cb.left + sel.left,
                                    cb.top + sel.top,
                                    cb.right + sel.left,
                                    cb.bottom + sel.top,
                                );
                            }
                            c
                        })
                        .collect();
                }
                g.text_replace_session = Some(TextReplaceSessionState {
                    line_boxes: boxes,
                    last_error: ocr_err,
                    ..Default::default()
                });
            }
            render_capture_overlay_frame();
        }
        31 => {
            let decoded_text = extract_selected_capture_image()
                .map(|(_sel, img)| {
                    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
                    let ocr_img = OcrImage {
                        width: bgra.width(),
                        height: bgra.height(),
                        format: OcrPixelFormat::Bgra8,
                        data: bgra.as_bytes().to_vec(),
                    };
                    let codes = detect_barcodes(&ocr_img);
                    if codes.is_empty() {
                        OverlayI18n::global()
                            .tr("未在选区内识别到二维码", "No QR code found in selection")
                    } else {
                        codes
                            .into_iter()
                            .map(|c| c.text)
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                })
                .unwrap_or_else(|| {
                    OverlayI18n::global()
                        .tr("未在选区内识别到二维码", "No QR code found in selection")
                });
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.set_active_popup(ActiveCapturePopup::QrResultPopup(QrResultPopupState {
                    rect: PopupRect::default(),
                    decoded_text,
                    copied: false,
                }));
            }
            render_capture_overlay_frame();
        }
        32 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
                && let Some(ref mut tr) = g.translate_session
            {
                tr.mode = match tr.mode {
                    InPlaceTranslateMode::Translated => InPlaceTranslateMode::Bilingual,
                    InPlaceTranslateMode::Bilingual => InPlaceTranslateMode::Source,
                    InPlaceTranslateMode::Source => InPlaceTranslateMode::Translated,
                };
            }
            render_capture_overlay_frame();
        }
        20 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.beauty_shell.enabled = !g.beauty_shell.enabled;
            }
            render_capture_overlay_frame();
        }
        21 => {
            let next_wm = CaptureOverlayMultiMonitor::global()
                .lock()
                .map(|mut g| {
                    g.watermark_enabled = !g.watermark_enabled;
                    g.watermark_enabled
                })
                .unwrap_or(false);
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "capture.toggleWatermark",
                    json!({ "enabled": next_wm }),
                );
            }
            render_capture_overlay_frame();
        }
        22 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                if matches!(g.active_popup, ActiveCapturePopup::ToolbarCustomizer(_)) {
                    g.set_active_popup(ActiveCapturePopup::None);
                } else {
                    g.set_active_popup(ActiveCapturePopup::ToolbarCustomizer(
                        ToolbarCustomizerPopupState {
                            rect: PopupRect::default(),
                            dragging_item_id: None,
                            scale: 1.0,
                        },
                    ));
                }
            }
            render_capture_overlay_frame();
        }
        23 => {
            close_capture_overlay_with_reason("cancel");
            if modeless_pin != 0 {
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
        }
        24 => {
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((_sel, img)) = payload {
                if !is_rec
                    && modeless_pin == 0
                    && crate::capture::collage_editor::is_waiting_capture_return()
                {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let save_dir = resolve_capture_save_dir();
                let _ = write_image_png_to_dir(&img, &save_dir, "screenshot");
            }
        }
        25 => {
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((_sel, img)) = payload {
                if !is_rec
                    && modeless_pin == 0
                    && crate::capture::collage_editor::is_waiting_capture_return()
                {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let _ = write_image_to_clipboard_dib(&img);
            }
        }
        _ => {}
    }
}

//! 截图/录屏/非模态贴图工具栏命令分发 (`toolbar_dispatch.rs`)。
//!
//! 承载 `WM_ACCESSIBILITY_INVOKE_TOOLBAR (0x804A)` 全量指令路由（经典 `1..=13, 21` 及扩展 `14..=32`），
//! 从 `live_window/mod.rs` 物理拆分，维持模块高内聚与单文件行数健康阈值。

use std::sync::atomic::Ordering;

use serde_json::json;
use t3k_capture_markup::expand_canvas::compose_expanded_output;
use t3k_capture_markup::{
    ActiveCapturePopup, BeautyShell, ExportWatermarkArtifact, MarkupTool, PointI, PopupRect,
    QrResultPopupState, ToolbarCustomizerPopupState, WatermarkRenderer,
};
use t3k_capture_record::{RecordScopeMode, RecordState};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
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
    close_capture_overlay_with_reason, extract_selected_capture_image, render_capture_overlay_frame,
    sync_recording_shortcut_hint, sync_shortcut_hint_for_current_state,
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
                if let Some(payload) =
                    build_clipboard_image_copied_bypass_payload(saved_path.as_deref(), copied, clip_seq)
                    && OverlayIpcClient::global().has_pipe_session()
                {
                    let _ = OverlayIpcClient::global()
                        .notify_host("capture.clipboardImageCopied", payload);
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
            // 1:1 对照 main：Shift+长截图进入 2D 自由拼接 (PanCanvas2D)，Alt+长截图进入横向滚动 (Horizontal1D)，默认纵向 (Vertical1D)
            let shift_down = unsafe {
                (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                    windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32,
                ) as u16)
                    & 0x8000
                    != 0
            };
            let alt_down = unsafe {
                (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                    windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0 as i32,
                ) as u16)
                    & 0x8000
                    != 0
            };
            let scroll_mode = if shift_down {
                ScrollOverlayMode::PanCanvas2D
            } else if alt_down {
                ScrollOverlayMode::Horizontal1D
            } else {
                ScrollOverlayMode::Vertical1D
            };
            let sel_rect = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .and_then(|g| current_selection_rect(&g))
                .unwrap_or_else(|| RectI::new(200, 140, 820, 740));
            close_capture_overlay_with_reason("commit");
            let _ = start_scroll_capture_live(sel_rect, scroll_mode);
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
            if modeless_pin != 0 {
                // 恢复被隐藏的原贴图，绝不让贴图在按 E 二次标注中点 OCR 后永久失踪
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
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
            let mut decoded_list: Vec<String> = Vec::new();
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
                        decoded_list = codes.into_iter().map(|c| c.text).collect();
                        decoded_list.join("\n")
                    }
                })
                .unwrap_or_else(|| {
                    OverlayI18n::global()
                        .tr("未在选区内识别到二维码", "No QR code found in selection")
                });
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.qr_chip_results = decoded_list;
                g.qr_chip_active_idx = 0;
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
                    g.close_all_popups(false);
                } else {
                    // 1:1 对照 main：点击主栏「...」首先打开 2 列「更多工具 (More tools)」快捷面板
                    g.customizer_more_mode = true;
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
            if let Some((sel, img)) = payload {
                if !is_rec
                    && modeless_pin == 0
                    && crate::capture::collage_editor::is_waiting_capture_return()
                {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let save_dir = resolve_capture_save_dir();
                let _ = write_image_png_to_dir(&img, &save_dir, "screenshot");
                if modeless_pin != 0 {
                    finish_modeless_pin_edit_with_rect(modeless_pin, Some(img), Some(sel));
                }
            } else if modeless_pin != 0 {
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
        }
        25 => {
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = payload {
                if !is_rec
                    && modeless_pin == 0
                    && crate::capture::collage_editor::is_waiting_capture_return()
                {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                // 纯复制不向用户截图目录落盘，也不发送无 path 的残缺 capture.clipboardImageCopied
                // （避免触发 P1 剪贴板旁路抑制导致历史剪贴板吞图，放行 WM_CLIPBOARDUPDATE 自然入库）。
                let copied = write_image_to_clipboard_dib(&img);
                debug_assert!(
                    build_clipboard_image_copied_bypass_payload(None, copied, 0).is_none()
                );
                if modeless_pin != 0 {
                    finish_modeless_pin_edit_with_rect(modeless_pin, Some(img), Some(sel));
                }
            } else if modeless_pin != 0 {
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
        }
        34 => {
            // 软联动切换至录屏 LivePassthrough（完整同步 RECORDING_MODE_FLAG + OverlayModeKind::RecordRegion + Keycast）
            let _ = super::switch_capture_to_recording_live();
        }
        35 => {
            // 另存为：弹出 Win32 原生保存文件对话框（受模态防抢焦守卫保护），取消则保留在截屏覆盖层
            let payload = extract_selected_capture_image();
            if let Some((sel, img)) = payload {
                let owner = windows::Win32::Foundation::HWND(
                    CAPTURE_HWND.load(Ordering::Acquire) as *mut _,
                );
                let _modal_guard = super::live_preview::ModalSystemDialogGuard::enter();
                if let Some(target_path) = open_save_png_file_dialog(owner) {
                    let _ = t3k_capture_markup::encode_image_png_default(&img)
                        .ok()
                        .and_then(|bytes| std::fs::write(&target_path, bytes).ok());
                    close_capture_overlay_with_reason("commit");
                    if modeless_pin != 0 {
                        finish_modeless_pin_edit_with_rect(modeless_pin, Some(img), Some(sel));
                    }
                } else {
                    render_capture_overlay_frame();
                }
            }
        }
        33 => {
            // 1:1 对照 main：截图阶段进入多区拼图捕获态（携带当前选区作为第 1 块，按 Space 可进完整拼图工作台）
            let started_capture_collage = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .is_some_and(|mut g| {
                    if g.scene.mode == t3k_capture_grab::OverlayModeKind::Screenshot
                        && !g.scene.modeless_pin_edit
                        && let Some(sel) = current_selection_rect(&g)
                    {
                        let vb = g.virtual_bounds;
                        g.close_all_popups(false);
                        g.collage.start_with_first_region(sel, None, vb)
                    } else {
                        false
                    }
                });
            if started_capture_collage {
                render_capture_overlay_frame();
                return;
            }
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            let imgs = payload.map(|(_sel, img)| vec![img]).unwrap_or_default();
            if let Ok(mut ed) = crate::capture::collage_editor::CollageEditorWindow::global().lock()
            {
                ed.open_with_tiles(
                    imgs,
                    t3k_capture_scroll::CollageLayoutMode::Horizontal,
                );
            }
        }
        _ => {}
    }
}

pub(super) fn open_save_png_file_dialog(
    owner: windows::Win32::Foundation::HWND,
) -> Option<std::path::PathBuf> {
    use std::ffi::c_void;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{s, w};

    #[repr(C)]
    struct OpenFileNameWAbi {
        l_struct_size: u32,
        hwnd_owner: *mut c_void,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: *const c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }
    type GetSaveFileNameWFn = unsafe extern "system" fn(*mut OpenFileNameWAbi) -> i32;
    const OFN_OVERWRITEPROMPT_FLAG: u32 = 0x0000_0002;
    const OFN_NOCHANGEDIR_FLAG: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST_FLAG: u32 = 0x0000_0800;

    let hmod = unsafe { LoadLibraryW(w!("comdlg32.dll")) }.ok()?;
    let proc = unsafe { GetProcAddress(hmod, s!("GetSaveFileNameW")) }?;
    let get_save_file_name_w: GetSaveFileNameWFn = unsafe { std::mem::transmute(proc) };

    let default_dir = resolve_capture_save_dir();
    let _ = std::fs::create_dir_all(&default_dir);
    let default_name = format!("Tools3000_{}.png", now_epoch_ms());
    let mut file_buf = vec![0u16; 1024];
    for (i, u) in default_name.encode_utf16().enumerate().take(file_buf.len() - 1) {
        file_buf[i] = u;
    }
    let init_dir_w: Vec<u16> = default_dir
        .display()
        .to_string()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let filter_w: Vec<u16> = "PNG Image (*.png)\0*.png\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let def_ext: Vec<u16> = "png\0".encode_utf16().collect();
    let mut ofn = OpenFileNameWAbi {
        l_struct_size: std::mem::size_of::<OpenFileNameWAbi>() as u32,
        hwnd_owner: owner.0,
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: init_dir_w.as_ptr(),
        lpstr_title: std::ptr::null(),
        flags: OFN_OVERWRITEPROMPT_FLAG | OFN_PATHMUSTEXIST_FLAG | OFN_NOCHANGEDIR_FLAG,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: def_ext.as_ptr(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { get_save_file_name_w(&mut ofn) != 0 };
    if !ok {
        return None;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path_str = String::from_utf16_lossy(&file_buf[..end]);
    if path_str.trim().is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(path_str))
    }
}

fn apply_capture_export_post_effects(
    ov: &CaptureOverlayMultiMonitor,
    mut cropped: ImageBuf,
) -> ImageBuf {
    if let Some(ref tr_state) = ov.translate_session {
        let overlay_img = match tr_state.mode {
            InPlaceTranslateMode::Source => None,
            InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
            InPlaceTranslateMode::Bilingual => tr_state
                .rendered_bilingual
                .as_ref()
                .or(tr_state.rendered_translated.as_ref()),
        };
        if let Some(ov_img) = overlay_img
            && ov_img.width() == cropped.width()
            && ov_img.height() == cropped.height()
        {
            cropped = ov_img.convert_to(PixelFormat::Bgra8Straight);
        }
    }
    if ov.beauty_shell.enabled
        && let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell)
    {
        cropped = beautified;
    }
    if ov.watermark_enabled || ov.watermark_config.policy_forced {
        let mut cfg = ov.watermark_config.clone();
        cfg.enabled = true;
        let mut art = ExportWatermarkArtifact::unwatermarked(cropped);
        let _ = WatermarkRenderer::apply_once_for_export(&mut art, &cfg, &ov.watermark_context, None);
        cropped = art.image;
    }
    cropped
}

pub(crate) fn compose_capture_export_image(
    ov: &CaptureOverlayMultiMonitor,
    sel: RectI,
    mut cropped: ImageBuf,
) -> ImageBuf {
    if let Some(ref tr_state) = ov.translate_session {
        let overlay_img = match tr_state.mode {
            InPlaceTranslateMode::Source => None,
            InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
            InPlaceTranslateMode::Bilingual => tr_state
                .rendered_bilingual
                .as_ref()
                .or(tr_state.rendered_translated.as_ref()),
        };
        if let Some(ov_img) = overlay_img
            && ov_img.width() == cropped.width()
            && ov_img.height() == cropped.height()
        {
            cropped = ov_img.convert_to(PixelFormat::Bgra8Straight);
        }
    }
    ov.rasterize_annotations_into_origin((sel.left, sel.top), &mut cropped);
    if ov.beauty_shell.enabled
        && let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell)
    {
        cropped = beautified;
    }
    if ov.watermark_enabled || ov.watermark_config.policy_forced {
        let mut cfg = ov.watermark_config.clone();
        cfg.enabled = true;
        let mut art = ExportWatermarkArtifact::unwatermarked(cropped);
        let _ = WatermarkRenderer::apply_once_for_export(&mut art, &cfg, &ov.watermark_context, None);
        cropped = art.image;
    }
    cropped
}

pub(crate) fn compose_modeless_pin_commit_image(
    ov: &CaptureOverlayMultiMonitor,
    sel: RectI,
) -> Option<ImageBuf> {
    let base = ov.frozen_canvas.as_deref()?;
    let brc = ov.modeless_base_rect.unwrap_or(sel);
    let local_target = RectI::new(0, 0, sel.width(), sel.height());
    let base_origin = PointI::new(brc.left - sel.left, brc.top - sel.top);
    let mut shifted = ov.document.elements().to_vec();
    for el in &mut shifted {
        el.translate(-sel.left, -sel.top);
    }
    compose_expanded_output(base, base_origin, local_target, &shifted)
        .map(|comp| apply_capture_export_post_effects(ov, comp.composited))
}

/// 构造发往 P1 的 `capture.clipboardImageCopied` 旁路直通载荷（SSOT）。
/// 仅当剪贴板已写入且存在有效落盘路径时才返回含 `path`/`sourceApp`/`sequenceNumber` 的完整载荷；
/// 纯复制（无落盘路径）恒返回 `None`，放行系统 `WM_CLIPBOARDUPDATE` 自然入库杜绝吞图。
pub(crate) fn build_clipboard_image_copied_bypass_payload(
    saved_path: Option<&std::path::Path>,
    copied: bool,
    clip_seq: u32,
) -> Option<serde_json::Value> {
    if !copied {
        return None;
    }
    let path = saved_path?;
    let path_str = path.to_string_lossy();
    if path_str.trim().is_empty() {
        return None;
    }
    Some(json!({
        "path": path_str,
        "sourceApp": "Tools3000.exe",
        "sequenceNumber": clip_seq,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_copy_never_emits_pathless_clipboard_bypass_payload() {
        // 槽 25 纯复制无落盘路径 -> 绝不可发射无 path 的 capture.clipboardImageCopied（防 P1 旁路吞图）
        assert!(build_clipboard_image_copied_bypass_payload(None, true, 42).is_none());
        assert!(
            build_clipboard_image_copied_bypass_payload(Some(std::path::Path::new("")), true, 42)
                .is_none()
        );
        assert!(
            build_clipboard_image_copied_bypass_payload(
                Some(std::path::Path::new("C:\\shots\\a.png")),
                false,
                42
            )
            .is_none()
        );

        // 槽 11 确认保存并复制 -> 携带完整 path + sourceApp + sequenceNumber
        let payload = build_clipboard_image_copied_bypass_payload(
            Some(std::path::Path::new("C:\\shots\\a.png")),
            true,
            108,
        )
        .expect("complete bypass payload");
        assert_eq!(payload["path"], "C:\\shots\\a.png");
        assert_eq!(payload["sourceApp"], "Tools3000.exe");
        assert_eq!(payload["sequenceNumber"], 108);
    }
}

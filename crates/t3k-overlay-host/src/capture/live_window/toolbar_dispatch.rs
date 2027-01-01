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
use crate::capture::collage_editor::decode_image_file_wic;
use crate::capture::collage_editor::export::{
    CaptureExportConfig, emit_overlay_completion_toast, encode_image_for_path_with_quality,
    filter_index_for_format, format_capture_export_filename, normalize_capture_format,
    resolve_non_colliding_path, resolve_save_path_with_extension, save_dialog_filters_json,
    save_image_with_export_config,
};
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, TextReplaceSessionState, run_ocr_line_boxes, spawn_inplace_translate_async,
};
use crate::capture::pin_windows::{
    create_pin_from_image, save_pin_sidecar_if_enabled,
};
use crate::capture::scroll_overlay::{ScrollOverlayMode, start_scroll_capture_live};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    crop_image_buf, load_sandbox_config, now_epoch_ms, resolve_capture_save_dir,
    resolve_recording_save_dir, set_native_window_topmost, write_image_to_clipboard_with_options,
};
use crate::overlay_i18n::OverlayI18n;
use crate::studio_ocr::recording_indicator::{
    RecordingSessionOptions, start_recording_indicator_with_session,
};

use super::clipboard_pack::{resolve_confirm_delivery_policy, resolve_copy_as_drop_file_from_cfg};
use super::hud_renderer::copy_text_to_clipboard;
use super::input_handler::current_selection_rect;
use super::screen_grab::resolve_monitor_work_for_rect;
use super::shortcut_hint::{
    ShortcutAvoidPriority, ShortcutHintContext, ShortcutObstacle, show_shortcut_hint_context,
};
use super::standalone_session::{
    ModelessCommitAction, cancel_modeless_session_if_any, commit_modeless_session,
    record_capture_into_histories,
};
use super::{
    CAPTURE_HWND, RECORDING_MODE_FLAG, WM_APP_TRANSLATE_READY,
    close_capture_overlay_with_reason, extract_selected_capture_image, render_capture_overlay_frame,
    sync_recording_shortcut_hint, sync_shortcut_hint_for_current_state,
};

/// 提取常规截屏导出三件套：`(sel, final_composited, clean_base, local_elements, keep_layers, baked)`。
fn extract_regular_capture_bundle()
-> Option<(
    RectI,
    ImageBuf,
    ImageBuf,
    Vec<t3k_capture_markup::MarkupElement>,
    bool,
    bool,
)> {
    CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .and_then(|mut ov| {
            if !ov.active || ov.is_modeless_session() {
                return None;
            }
            super::text_ime::commit_inline_text_edit(&mut ov);
            let _ = super::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut ov);
            let sel = current_selection_rect(&ov)?;
            let rel = RectI::new(
                sel.left - ov.virtual_bounds.left,
                sel.top - ov.virtual_bounds.top,
                sel.right - ov.virtual_bounds.left,
                sel.bottom - ov.virtual_bounds.top,
            );
            let clean_base = ov
                .frozen_canvas
                .as_deref()
                .and_then(|fc| crop_image_buf(fc, rel))
                .or_else(|| {
                    ImageBuf::new_zeroed(
                        sel.width().max(32) as u32,
                        sel.height().max(32) as u32,
                        PixelFormat::Bgra8Straight,
                    )
                })?;
            let clean_straight = clean_base.convert_to(PixelFormat::Bgra8Straight);
            let mut local_elems = ov.document.elements().to_vec();
            for el in &mut local_elems {
                el.translate(-sel.left, -sel.top);
            }
            let composited = compose_capture_export_image(&ov, sel, clean_straight.clone());
            let keep_layers = ov.runtime_prefs.keep_editable_layers;
            let baked = ov.beauty_shell.enabled || ov.scene.corner_radius > 0.5;
            Some((sel, composited, clean_straight, local_elems, keep_layers, baked))
        })
}

fn save_regular_capture_sidecar_if_applicable(
    final_img: &ImageBuf,
    clean_base: &ImageBuf,
    local_elems: &[t3k_capture_markup::MarkupElement],
    keep_layers: bool,
    baked: bool,
) {
    if keep_layers && !baked && !local_elems.is_empty() {
        let _ = save_pin_sidecar_if_enabled(final_img, clean_base, local_elems);
    }
}

/// `WM_ACCESSIBILITY_INVOKE_TOOLBAR (0x804A)` 全量指令分发（兼容经典 `1..=13, 21` 及扩展 `14..=35`）。
pub fn handle_toolbar_invoke(id: usize) {
    let is_modeless = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .is_some_and(|g| g.is_modeless_session());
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
            if is_rec {
                handle_toolbar_invoke(12);
                return;
            }
            if is_modeless {
                let _ = commit_modeless_session(ModelessCommitAction::Confirm, None);
                return;
            }
            let bundle = extract_regular_capture_bundle();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img, clean_base, local_elems, keep_layers, baked)) = bundle {
                if crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let export_cfg = CaptureExportConfig::load_current();
                let policy = resolve_confirm_delivery_policy(
                    export_cfg.copy_to_clipboard,
                    export_cfg.save_to_file,
                );
                let copy_as_drop_file = resolve_copy_as_drop_file_from_cfg(&load_sandbox_config());
                let (saved_path, copied) = if policy.save_to_file
                    && policy.copy_to_clipboard
                    && normalize_capture_format(&export_cfg.format) == "png"
                {
                    // 单遍 PNG 编码同时复用于落盘、剪贴板 PNG 格式与 CF_HDROP，0 重复压缩
                    let pre_png =
                        t3k_capture_markup::encode_image_png_bytes(&img, png::Compression::Fast)
                            .ok();
                    let saved = if let Some(ref bytes) = pre_png {
                        let _ = std::fs::create_dir_all(&export_cfg.save_dir);
                        let fname = format_capture_export_filename(
                            &export_cfg.filename_template,
                            "screenshot",
                            "png",
                            img.width(),
                            img.height(),
                            None,
                        );
                        let dst = resolve_non_colliding_path(&export_cfg.save_dir, &fname);
                        t3k_system::fs_atomic::atomic_write_bytes(&dst, bytes, false)
                            .ok()
                            .map(|_| dst)
                    } else {
                        save_image_with_export_config(&img, &export_cfg, "screenshot").ok()
                    };
                    let ok = write_image_to_clipboard_with_options(
                        &img,
                        pre_png.as_deref(),
                        saved.as_deref(),
                        Some(copy_as_drop_file),
                    );
                    (saved, ok)
                } else {
                    let saved = if policy.save_to_file {
                        save_image_with_export_config(&img, &export_cfg, "screenshot").ok()
                    } else {
                        None
                    };
                    let ok = if policy.copy_to_clipboard {
                        write_image_to_clipboard_with_options(
                            &img,
                            None,
                            saved.as_deref(),
                            Some(copy_as_drop_file),
                        )
                    } else {
                        false
                    };
                    (saved, ok)
                };
                if policy.save_sidecar {
                    save_regular_capture_sidecar_if_applicable(
                        &img,
                        &clean_base,
                        &local_elems,
                        keep_layers,
                        baked,
                    );
                }
                let clip_seq = unsafe {
                    windows::Win32::System::DataExchange::GetClipboardSequenceNumber()
                };
                let saved_is_png = saved_path
                    .as_deref()
                    .and_then(|p| p.extension())
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"));
                if saved_is_png
                    && let Some(payload) =
                        build_clipboard_image_copied_bypass_payload(saved_path.as_deref(), copied, clip_seq)
                    && OverlayIpcClient::global().has_pipe_session()
                {
                    let _ = OverlayIpcClient::global()
                        .notify_host("capture.clipboardImageCopied", payload);
                }
                if policy.record_history {
                    record_capture_into_histories(
                        &img,
                        sel,
                        saved_path.as_deref(),
                        "Tools3000",
                        "Screenshot",
                        true,
                    );
                }
                let i18n = OverlayI18n::global();
                let toast_msg = match (saved_path.is_some(), copied) {
                    (true, true) => i18n.tr("截图已保存并复制到剪贴板", "Saved & copied"),
                    (true, false) => i18n.tr("截图已保存", "Screenshot saved"),
                    (false, true) => i18n.tr("截图已复制到剪贴板", "Copied to clipboard"),
                    (false, false) => String::new(),
                };
                if !toast_msg.is_empty() {
                    emit_overlay_completion_toast(&toast_msg, sel);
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
                let rec_params = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|g| {
                        (
                            current_selection_rect(&g)
                                .unwrap_or_else(|| RectI::new(200, 160, 1000, 720)),
                            g.record_scope_idx,
                            g.record_format_idx,
                            g.record_fps,
                            g.record_bitrate_mbps,
                            g.record_studio_mode,
                            g.record_show_click_effects,
                            g.record_zoom_effect_mode,
                            g.record_include_keycast,
                            g.record_mic,
                            g.record_sys,
                            g.record_sys_device_id.clone(),
                            g.record_mic_device_id.clone(),
                            g.record_countdown_sec,
                            g.record_hide_desktop_icons,
                            g.record_hide_taskbar,
                            g.record_typing_auto_zoom,
                            g.record_voice_enhance,
                            g.record_target_app_audio_only,
                            g.record_copy_to_clipboard,
                            g.record_target_window_hwnd,
                        )
                    })
                    .unwrap_or_else(|| {
                        let mut tmp = CaptureOverlayMultiMonitor::default();
                        super::prefs_io::load_recording_setup_from_config(&mut tmp);
                        (
                            RectI::new(200, 160, 1000, 720),
                            tmp.record_scope_idx,
                            tmp.record_format_idx,
                            tmp.record_fps,
                            tmp.record_bitrate_mbps,
                            tmp.record_studio_mode,
                            tmp.record_show_click_effects,
                            tmp.record_zoom_effect_mode,
                            tmp.record_include_keycast,
                            tmp.record_mic,
                            tmp.record_sys,
                            tmp.record_sys_device_id,
                            tmp.record_mic_device_id,
                            tmp.record_countdown_sec,
                            tmp.record_hide_desktop_icons,
                            tmp.record_hide_taskbar,
                            tmp.record_typing_auto_zoom,
                            tmp.record_voice_enhance,
                            tmp.record_target_app_audio_only,
                            tmp.record_copy_to_clipboard,
                            tmp.record_target_window_hwnd,
                        )
                    });
                let (
                    raw_rect,
                    scope_idx,
                    fmt_idx,
                    fps,
                    bitrate_mbps,
                    studio_mode,
                    show_click_effects,
                    zoom_effect_mode,
                    include_keycast,
                    capture_mic,
                    capture_sys,
                    sys_device_id,
                    mic_device_id,
                    countdown_sec,
                    hide_desktop_icons,
                    hide_taskbar,
                    typing_auto_zoom,
                    voice_enhance,
                    target_app_audio_only,
                    copy_to_clipboard,
                    target_window_hwnd,
                ) = rec_params;
                close_capture_overlay_with_reason("commit");
                launch_recording_session_with_params(RecordingLaunchParams {
                    raw_rect,
                    scope_idx,
                    fmt_idx,
                    fps,
                    bitrate_mbps,
                    studio_mode,
                    show_click_effects,
                    zoom_effect_mode,
                    include_keycast,
                    capture_mic,
                    capture_sys,
                    sys_device_id,
                    mic_device_id,
                    countdown_sec,
                    hide_desktop_icons,
                    hide_taskbar,
                    typing_auto_zoom,
                    voice_enhance,
                    target_app_audio_only,
                    copy_to_clipboard,
                    target_window_hwnd,
                });
                return;
            }

            if is_modeless {
                let _ = commit_modeless_session(ModelessCommitAction::Pin, None);
                return;
            }

            let bundle = extract_regular_capture_bundle();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img, clean_base, local_elems, keep_layers, baked)) = bundle {
                if crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                save_regular_capture_sidecar_if_applicable(
                    &img,
                    &clean_base,
                    &local_elems,
                    keep_layers,
                    baked,
                );
                let pin_res = create_pin_from_image(
                    None,
                    img.clone(),
                    sel,
                    String::new(),
                    format!("sc_{}", now_epoch_ms()),
                    true,
                );
                // 若新建贴图带有可编辑矢量且未烘焙美壳/圆角，同步把干净底图与矢量写回贴图实例（保障首次按 E 立即无损编辑！）
                if let Ok(new_pin_id) = pin_res
                    && !baked
                    && !local_elems.is_empty()
                {
                    let _ = crate::capture::pin_windows::apply_edited_markup(
                        new_pin_id,
                        clean_base,
                        Some(img.clone()),
                        local_elems,
                        None,
                    );
                }
                record_capture_into_histories(&img, sel, None, "Tools3000", "Pin", true);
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
            // 等待 1 个 DWM VSync 刷新，确保全屏截图暗幕/选区框完全退场后再抓长截图纯净第 0 帧
            if !cfg!(test) {
                unsafe {
                    let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                }
            }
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
            if is_modeless {
                cancel_modeless_session_if_any();
            } else {
                close_capture_overlay_with_reason("commit");
            }
            if let Some((sel, img)) = payload {
                let cfg = load_sandbox_config();
                let copy_result = cfg
                    .get("ocr")
                    .and_then(|o| o.get("copyResult"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let presentation = cfg
                    .get("ocr")
                    .and_then(|o| o.get("capturePresentation"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "workbench".to_string());
                let inplace_style = match cfg
                    .get("ocr")
                    .and_then(|o| o.get("inPlaceCanvasStyle"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("clean" | "white" | "paper") => {
                        t3k_ocr::ui::result_window::OcrInPlaceStyle::CleanLayout
                    }
                    _ => t3k_ocr::ui::result_window::OcrInPlaceStyle::Overlay,
                };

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
                let text: String = boxes
                    .iter()
                    .map(|b| b.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if (copy_result || presentation == "silent_copy") && !text.is_empty() {
                    let _ = copy_text_to_clipboard(&text);
                }
                if presentation == "silent_copy" {
                    let i18n = OverlayI18n::global();
                    let msg = if text.is_empty() {
                        i18n.tr("未检测到文字", "No text recognized")
                    } else {
                        i18n.tr("已识别并复制文字到剪贴板", "OCR text copied to clipboard")
                    };
                    emit_overlay_completion_toast(&msg, sel);
                    return;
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
                let page = OcrPageExtraction {
                    lines,
                    elapsed_ms,
                    ..Default::default()
                };
                if presentation == "ephemeral" {
                    let _ = crate::studio_ocr::transient_overlay::TransientResultOverlay::global()
                        .spawn_overlay(
                            ocr_img,
                            PixelRect::new(sel.left, sel.top, sel.width().max(1), sel.height().max(1)),
                            t3k_ocr::ui::transient_overlay::TransientOverlayMode::Ocr,
                            page,
                            Default::default(),
                        );
                } else if presentation == "pin" {
                    let _ = create_pin_from_image(
                        None,
                        bgra,
                        sel,
                        String::new(),
                        format!("ocr_{}", now_epoch_ms()),
                        true,
                    );
                } else if let Ok(mut ow) =
                    crate::studio_ocr::ocr_result::global_ocr_result_window().lock()
                {
                    ow.set_inplace_style(inplace_style);
                    let _ = ow.open_with_extraction(ocr_img, page);
                }
            }
        }
        18 => {
            let cap_hwnd = CAPTURE_HWND.load(Ordering::Acquire) as usize;
            if let Some((sel, img)) = extract_selected_capture_image() {
                let cfg = load_sandbox_config();
                let target_lang = cfg
                    .get("translate")
                    .and_then(|t| t.get("targetLang"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        OverlayI18n::global()
                            .current_language()
                            .canonical_tag()
                            .to_string()
                    });
                let presentation = cfg
                    .get("translate")
                    .and_then(|t| t.get("capturePresentation"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "ephemeral".to_string());
                let src_for_cb = img.clone();
                spawn_inplace_translate_async(
                    img,
                    target_lang,
                    None,
                    cap_hwnd,
                    WM_APP_TRANSLATE_READY,
                    move |res| {
                        if let Ok(state) = res {
                            if presentation == "pin" {
                                close_capture_overlay_with_reason("commit");
                                let out_img = state
                                    .rendered_bilingual
                                    .as_ref()
                                    .or(state.rendered_translated.as_ref())
                                    .cloned()
                                    .unwrap_or(src_for_cb);
                                let _ = create_pin_from_image(
                                    None,
                                    out_img,
                                    sel,
                                    String::new(),
                                    format!("tr_{}", now_epoch_ms()),
                                    true,
                                );
                            } else if presentation == "workbench" {
                                close_capture_overlay_with_reason("commit");
                                let bgra = src_for_cb.convert_to(PixelFormat::Bgra8Straight);
                                let ocr_img = OcrImage {
                                    width: bgra.width(),
                                    height: bgra.height(),
                                    format: OcrPixelFormat::Bgra8,
                                    data: bgra.as_bytes().to_vec(),
                                };
                                let lines: Vec<OcrResult> = state
                                    .line_boxes
                                    .iter()
                                    .map(|b| OcrResult {
                                        text: b.text.clone(),
                                        box_rect: PixelRect::new(
                                            b.rect.left,
                                            b.rect.top,
                                            b.rect.width(),
                                            b.rect.height(),
                                        ),
                                        ..Default::default()
                                    })
                                    .collect();
                                let page = OcrPageExtraction {
                                    lines,
                                    ..Default::default()
                                };
                                let extras = crate::studio_ocr::ocr_result::OcrExtractionExtras {
                                    auto_open_translated: true,
                                    initial_translation: state.translated_lines.clone(),
                                    ..Default::default()
                                };
                                if let Ok(mut ow) =
                                    crate::studio_ocr::ocr_result::global_ocr_result_window().lock()
                                {
                                    let _ = ow.open_with_extraction_extras(ocr_img, page, extras);
                                }
                            } else if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                                g.translate_session = Some(state);
                            }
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
                g.prefs_dirty = true;
                let _ = super::prefs_io::save_all_capture_prefs_from_overlay(&g);
            }
            render_capture_overlay_frame();
        }
        21 => {
            let next_wm = CaptureOverlayMultiMonitor::global()
                .lock()
                .map(|mut g| {
                    g.watermark_enabled = !g.watermark_enabled;
                    g.watermark_config.enabled = g.watermark_enabled;
                    g.prefs_dirty = true;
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
            if is_modeless {
                cancel_modeless_session_if_any();
            } else {
                close_capture_overlay_with_reason("cancel");
            }
        }
        24 => {
            if is_modeless {
                let _ = commit_modeless_session(ModelessCommitAction::QuickSave, None);
                return;
            }
            let bundle = extract_regular_capture_bundle();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img, clean_base, local_elems, keep_layers, baked)) = bundle {
                if !is_rec && crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let export_cfg = CaptureExportConfig::load_current();
                let saved = save_image_with_export_config(
                    &img,
                    &export_cfg,
                    "screenshot",
                )
                .ok();
                save_regular_capture_sidecar_if_applicable(
                    &img,
                    &clean_base,
                    &local_elems,
                    keep_layers,
                    baked,
                );
                record_capture_into_histories(&img, sel, saved.as_deref(), "Tools3000", "Screenshot", true);
                let i18n = OverlayI18n::global();
                emit_overlay_completion_toast(
                    &if saved.is_some() {
                        i18n.tr("截图已保存", "Screenshot saved")
                    } else {
                        i18n.tr("截图保存失败", "Failed to save screenshot")
                    },
                    sel,
                );
            }
        }
        25 => {
            if is_modeless {
                let _ = commit_modeless_session(ModelessCommitAction::Copy, None);
                return;
            }
            let bundle = extract_regular_capture_bundle();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img, clean_base, local_elems, keep_layers, baked)) = bundle {
                if !is_rec && crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                // 纯复制不向用户截图目录落盘，也不发送无 path 的残缺 capture.clipboardImageCopied
                let copied = write_image_to_clipboard_with_options(&img, None, None, None);
                debug_assert!(
                    build_clipboard_image_copied_bypass_payload(None, copied, 0).is_none()
                );
                save_regular_capture_sidecar_if_applicable(
                    &img,
                    &clean_base,
                    &local_elems,
                    keep_layers,
                    baked,
                );
                record_capture_into_histories(&img, sel, None, "Tools3000", "Screenshot", true);
                let i18n = OverlayI18n::global();
                if copied {
                    emit_overlay_completion_toast(&i18n.tr("已复制到剪贴板", "Copied to clipboard"), sel);
                }
            }
        }
        34 => {
            // 软联动切换至录屏 LivePassthrough（完整同步 RECORDING_MODE_FLAG + OverlayModeKind::RecordRegion + Keycast）
            let _ = super::switch_capture_to_recording_live();
        }
        35 => {
            // 另存为：优先走 P4 隔离进程 `shell-dialog` (PNG/JPG/WebP/BMP 4 格式 + 命名模板)，无 pipe 回退本地对话框（[3.7]）
            let export_cfg = CaptureExportConfig::load_current();
            let default_dir = if export_cfg.save_dir.as_os_str().is_empty() {
                resolve_capture_save_dir()
            } else {
                export_cfg.save_dir.clone()
            };
            let _ = std::fs::create_dir_all(&default_dir);

            if is_modeless {
                let preview_dims = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .and_then(|g| current_selection_rect(&g))
                    .map(|s| (s.width().max(1) as u32, s.height().max(1) as u32))
                    .unwrap_or((800, 600));
                let default_name = format_capture_export_filename(
                    &export_cfg.filename_template,
                    "Tools3000",
                    &export_cfg.format,
                    preview_dims.0,
                    preview_dims.1,
                    None,
                );
                if OverlayIpcClient::global().has_pipe_session() {
                    let req = build_shell_dialog_save_request(
                        &OverlayI18n::global().tr("另存为图片", "Save Image As"),
                        &default_dir,
                        &default_name,
                        &export_cfg.format,
                        filter_index_for_format(&export_cfg.format),
                    );
                    // 跨进程隔离弹窗契约：临时解除非模态遮罩 TOPMOST 并放行前景权，避免遮挡或跨进程模态队列耦合
                    let cap_hwnd_raw = CAPTURE_HWND.load(Ordering::Acquire) as usize;
                    if cap_hwnd_raw != 0 {
                        set_native_window_topmost(cap_hwnd_raw, false);
                    }
                    allow_worker_foreground_activation();
                    let _ = OverlayIpcClient::global().delegate_to_worker(
                        "shell-dialog",
                        "saveFile",
                        req,
                        move |resp| {
                            if let Some(raw_p) = resp
                                .get("selectedPath")
                                .or_else(|| resp.get("path"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                let fidx = resp
                                    .get("selectedFilterIndex")
                                    .or_else(|| resp.get("filterIndex"))
                                    .and_then(serde_json::Value::as_u64)
                                    .unwrap_or(1) as u32;
                                let resolved = resolve_save_path_with_extension(raw_p, fidx);
                                let _ = commit_modeless_session(
                                    ModelessCommitAction::SaveAs,
                                    Some(resolved),
                                );
                            } else {
                                let restore_raw = CAPTURE_HWND.load(Ordering::Acquire) as usize;
                                if restore_raw != 0 {
                                    set_native_window_topmost(restore_raw, true);
                                }
                            }
                        },
                    );
                    return;
                }
                let owner = windows::Win32::Foundation::HWND(
                    CAPTURE_HWND.load(Ordering::Acquire) as *mut _,
                );
                let _modal_guard = super::live_preview::ModalSystemDialogGuard::enter();
                if let Some(target_path) = open_save_png_file_dialog(owner) {
                    let _ = commit_modeless_session(ModelessCommitAction::SaveAs, Some(target_path));
                } else {
                    render_capture_overlay_frame();
                }
                return;
            }

            let bundle = extract_regular_capture_bundle();
            if let Some((sel, img, clean_base, local_elems, keep_layers, baked)) = bundle {
                let default_name = format_capture_export_filename(
                    &export_cfg.filename_template,
                    "Tools3000",
                    &export_cfg.format,
                    img.width(),
                    img.height(),
                    None,
                );
                if OverlayIpcClient::global().has_pipe_session() {
                    let quality = export_cfg.quality;
                    let req = build_shell_dialog_save_request(
                        &OverlayI18n::global().tr("另存为图片", "Save Image As"),
                        &default_dir,
                        &default_name,
                        &export_cfg.format,
                        filter_index_for_format(&export_cfg.format),
                    );
                    allow_worker_foreground_activation();
                    close_capture_overlay_with_reason("commit");
                    let _ = OverlayIpcClient::global().delegate_to_worker(
                        "shell-dialog",
                        "saveFile",
                        req,
                        move |resp| {
                            if let Some(raw_p) = resp
                                .get("selectedPath")
                                .or_else(|| resp.get("path"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                let fidx = resp
                                    .get("selectedFilterIndex")
                                    .or_else(|| resp.get("filterIndex"))
                                    .and_then(serde_json::Value::as_u64)
                                    .unwrap_or(1) as u32;
                                let resolved = resolve_save_path_with_extension(raw_p, fidx);
                                if let Ok(bytes) =
                                    encode_image_for_path_with_quality(&img, &resolved, quality)
                                    && std::fs::write(&resolved, bytes).is_ok()
                                {
                                    save_regular_capture_sidecar_if_applicable(
                                        &img,
                                        &clean_base,
                                        &local_elems,
                                        keep_layers,
                                        baked,
                                    );
                                    record_capture_into_histories(
                                        &img,
                                        sel,
                                        Some(&resolved),
                                        "Tools3000",
                                        "Screenshot",
                                        true,
                                    );
                                    let i18n = OverlayI18n::global();
                                    emit_overlay_completion_toast(
                                        &i18n.tr("截图已保存", "Screenshot saved"),
                                        sel,
                                    );
                                }
                            }
                        },
                    );
                    return;
                }
                let owner = windows::Win32::Foundation::HWND(
                    CAPTURE_HWND.load(Ordering::Acquire) as *mut _,
                );
                let _modal_guard = super::live_preview::ModalSystemDialogGuard::enter();
                if let Some(target_path) = open_save_png_file_dialog(owner) {
                    if let Ok(bytes) =
                        encode_image_for_path_with_quality(&img, &target_path, export_cfg.quality)
                    {
                        let _ = std::fs::write(&target_path, bytes);
                    }
                    save_regular_capture_sidecar_if_applicable(
                        &img,
                        &clean_base,
                        &local_elems,
                        keep_layers,
                        baked,
                    );
                    record_capture_into_histories(
                        &img,
                        sel,
                        Some(&target_path),
                        "Tools3000",
                        "Screenshot",
                        true,
                    );
                    close_capture_overlay_with_reason("commit");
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
            crate::capture::collage_editor::open_collage_editor_unlocked(
                imgs,
                t3k_capture_scroll::CollageLayoutMode::Horizontal,
            );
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

pub(super) fn apply_capture_export_post_effects_pub(
    ov: &CaptureOverlayMultiMonitor,
    cropped: ImageBuf,
) -> ImageBuf {
    apply_capture_export_post_effects(ov, cropped)
}

fn load_watermark_logo_if_configured(ov: &CaptureOverlayMultiMonitor) -> Option<ImageBuf> {
    let raw = ov.watermark_config.image_path.trim();
    if raw.is_empty() {
        return None;
    }
    decode_image_file_wic(raw)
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
    if ov.beauty_shell.enabled {
        if let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell) {
            cropped = beautified;
        }
    } else if ov.scene.corner_radius > 0.5 {
        // [2.4] 非美壳分支应用真实选区圆角抗锯齿透明裁切！
        let radius_px = ov.scene.corner_radius * ov.scene.dpi_scale.clamp(1.0, 4.0);
        cropped = t3k_capture_markup::apply_rounded_corners(&cropped, radius_px);
    }
    if ov.watermark_enabled || ov.watermark_config.policy_forced {
        let mut cfg = ov.watermark_config.clone();
        cfg.enabled = true;
        let logo = load_watermark_logo_if_configured(ov);
        let mut art = ExportWatermarkArtifact::unwatermarked(cropped);
        let _ = WatermarkRenderer::apply_once_for_export(
            &mut art,
            &cfg,
            &ov.watermark_context,
            logo.as_ref(),
        );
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
    if ov.beauty_shell.enabled {
        if let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell) {
            cropped = beautified;
        }
    } else if ov.scene.corner_radius > 0.5 {
        // [2.4] 非美壳分支应用真实选区圆角导出（不再永远输出直角！）
        let radius_px = ov.scene.corner_radius * ov.scene.dpi_scale.clamp(1.0, 4.0);
        cropped = t3k_capture_markup::apply_rounded_corners(&cropped, radius_px);
    }
    if ov.watermark_enabled || ov.watermark_config.policy_forced {
        let mut cfg = ov.watermark_config.clone();
        cfg.enabled = true;
        let logo = load_watermark_logo_if_configured(ov);
        let mut art = ExportWatermarkArtifact::unwatermarked(cropped);
        let _ = WatermarkRenderer::apply_once_for_export(
            &mut art,
            &cfg,
            &ov.watermark_context,
            logo.as_ref(),
        );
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

/// 录屏开录完整会话参数（统一服务于准备栏确认开录与快速全屏直录）。
#[derive(Debug, Clone)]
pub(crate) struct RecordingLaunchParams {
    pub raw_rect: RectI,
    pub scope_idx: usize,
    pub fmt_idx: usize,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub studio_mode: bool,
    pub show_click_effects: bool,
    pub zoom_effect_mode: i32,
    pub include_keycast: bool,
    pub capture_mic: bool,
    pub capture_sys: bool,
    pub sys_device_id: String,
    pub mic_device_id: String,
    pub countdown_sec: u32,
    pub hide_desktop_icons: bool,
    pub hide_taskbar: bool,
    pub typing_auto_zoom: bool,
    pub voice_enhance: bool,
    pub target_app_audio_only: bool,
    pub copy_to_clipboard: bool,
    pub target_window_hwnd: usize,
}

/// 选区宽高强制偶像素向下对齐（`w &= !1; h &= !1`，防 NV12/H.264/HEVC 编码器与边框偏移）。
#[inline]
pub fn align_recording_rect_even(raw: RectI) -> RectI {
    let w = (raw.width().max(16)) & !1;
    let h = (raw.height().max(16)) & !1;
    RectI::from_xywh(raw.left, raw.top, w.max(16), h.max(16))
}

/// 统一开录调度：严格对齐 P1 路 A 标准 IPC 字段，透传本次会话快照至 `RecordingIndicator` 与 `record-encode`。
pub(crate) fn launch_recording_session_with_params(p: RecordingLaunchParams) {
    let sel_rect = align_recording_rect_even(p.raw_rect);
    let countdown = p.countdown_sec.min(10);
    let scope_mode = match p.scope_idx {
        1 => RecordScopeMode::Window,
        2 => RecordScopeMode::Fullscreen,
        _ => RecordScopeMode::Region,
    };
    let (fmt_name, fmt_ext) = match p.fmt_idx {
        1 => ("hevc", "mp4"),
        2 => ("webm", "webm"),
        3 => ("gif", "gif"),
        _ => ("mp4", "mp4"),
    };
    let is_gif = fmt_ext == "gif";
    let eff_studio = p.studio_mode && !is_gif;
    let safe_fps = p.fps.clamp(15, 120);
    let safe_bitrate = p.bitrate_mbps.clamp(2, 60);

    let session_id = format!("rec_{}", now_epoch_ms());
    let output_path = resolve_recording_save_dir()
        .join(format!("record_{session_id}.{fmt_ext}"))
        .display()
        .to_string();

    let rec_state = if countdown > 0 {
        RecordState::Countdown
    } else {
        RecordState::Recording
    };

    let sess_opts = RecordingSessionOptions {
        studio_mode: eff_studio,
        format: fmt_name.to_string(),
        output_path: output_path.clone(),
        zoom_mode: if eff_studio { p.zoom_effect_mode } else { 0 },
        typing_auto_zoom: p.typing_auto_zoom,
        show_click_effects: p.show_click_effects,
        copy_to_clipboard: p.copy_to_clipboard,
        fps: safe_fps,
        bitrate_mbps: safe_bitrate,
        include_keycast: p.include_keycast,
        hide_desktop_icons: p.hide_desktop_icons,
        hide_taskbar: p.hide_taskbar,
        target_window_hwnd: p.target_window_hwnd,
        capture_mic: p.capture_mic && !is_gif,
        capture_sys: p.capture_sys && !is_gif,
    };

    let _ = start_recording_indicator_with_session(
        session_id.clone(),
        sel_rect,
        scope_mode,
        rec_state,
        countdown,
        Some(&sess_opts),
    );
    sync_recording_shortcut_hint(rec_state, sel_rect);

    t3k_logging::t3k_info!(
        "屏幕录制已准备: session={}, countdown={}s, fmt={}, fps={}, bitrate={}Mbps, studio={}, area={}x{}",
        session_id,
        countdown,
        fmt_name,
        safe_fps,
        safe_bitrate,
        eff_studio,
        sel_rect.width(),
        sel_rect.height()
    );
    t3k_logging::flush_global_logger();

    if OverlayIpcClient::global().has_pipe_session() {
        let rect_json = json!({
            "x": sel_rect.left,
            "y": sel_rect.top,
            "width": sel_rect.width(),
            "height": sel_rect.height()
        });
        let _ = OverlayIpcClient::global().notify_host(
            "recording.startConfirm",
            json!({
                "sessionId": session_id,
                "rect": rect_json,
                "format": fmt_name,
                "fps": safe_fps,
                "bitrate": safe_bitrate,
                "captureSystemAudio": sess_opts.capture_sys,
                "captureMicrophone": sess_opts.capture_mic,
                "systemAudioDeviceId": p.sys_device_id,
                "microphoneDeviceId": p.mic_device_id,
                "voiceEnhance": p.voice_enhance,
                "countdownSec": countdown,
                "studioMode": eff_studio,
                "hideDesktopIcons": p.hide_desktop_icons,
                "hideTaskbar": p.hide_taskbar,
                "targetWindowHwnd": p.target_window_hwnd as u64,
                "outputPath": output_path,
                "scope": p.scope_idx,
                "showClickEffects": p.show_click_effects,
                "zoomEffectMode": sess_opts.zoom_mode,
                "includeKeycast": p.include_keycast,
                "typingAutoZoom": p.typing_auto_zoom,
                "targetAppAudioOnly": p.target_app_audio_only,
                "copyToClipboard": p.copy_to_clipboard,
            }),
        );

        let sid_for_shm = session_id.clone();
        let gif_loop_count = load_sandbox_config()
            .get("recording")
            .and_then(|r| r.get("gifLoopCount"))
            .and_then(|v| v.as_i64())
            .map(|v| (v as i32).clamp(-1, 100))
            .unwrap_or(0);
        let _ = OverlayIpcClient::global().delegate_to_worker(
            "record-encode",
            "start",
            json!({
                "sessionId": session_id,
                "outputPath": output_path,
                "format": fmt_name,
                "fps": safe_fps,
                "bitrate": safe_bitrate,
                "gifLoopCount": gif_loop_count,
                "captureSystemAudio": sess_opts.capture_sys,
                "captureMicrophone": sess_opts.capture_mic,
                "systemAudioDeviceId": p.sys_device_id,
                "microphoneDeviceId": p.mic_device_id,
                "voiceEnhance": p.voice_enhance,
                "targetWindowHwnd": p.target_window_hwnd as u64,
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
                    && let Some(slot_bytes) = resp
                        .get("frameSlotBytes")
                        .and_then(serde_json::Value::as_u64)
                {
                    let w = resp
                        .get("width")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(sel_rect.width().max(16) as u64)
                        as u32;
                    let h = resp
                        .get("height")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(sel_rect.height().max(16) as u64)
                        as u32;
                    let eff_fps = resp
                        .get("fps")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(safe_fps as u64) as u32;
                    crate::studio_ocr::recording_indicator::attach_record_encode_shm(
                        &sid_for_shm,
                        shm,
                        slot_bytes as usize,
                        w,
                        h,
                        eff_fps,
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
}

/// 快速全屏直录切换（光标所在物理屏整屏直接开录，若已在录制中则直接停录；绝不退化为区域选框）。
pub fn toggle_quick_fullscreen_recording_live() {
    if crate::studio_ocr::recording_indicator::is_recording_active() {
        super::shortcut_hint::hide_shortcut_hint_window();
        let _ = crate::studio_ocr::recording_indicator::stop_recording_and_hide();
        return;
    }
    if super::CAPTURE_OVERLAY_ACTIVE.load(Ordering::Acquire) {
        close_capture_overlay_with_reason("quick_fullscreen_record");
    }
    let mon_rect = super::record_dropdown_helpers::resolve_cursor_monitor_rect();
    let mut cfg_ov = CaptureOverlayMultiMonitor::default();
    super::prefs_io::load_recording_setup_from_config(&mut cfg_ov);
    launch_recording_session_with_params(RecordingLaunchParams {
        raw_rect: mon_rect,
        scope_idx: 2,
        fmt_idx: cfg_ov.record_format_idx,
        fps: cfg_ov.record_fps,
        bitrate_mbps: cfg_ov.record_bitrate_mbps,
        studio_mode: cfg_ov.record_studio_mode,
        show_click_effects: cfg_ov.record_show_click_effects,
        zoom_effect_mode: cfg_ov.record_zoom_effect_mode,
        include_keycast: cfg_ov.record_include_keycast,
        capture_mic: cfg_ov.record_mic,
        capture_sys: cfg_ov.record_sys,
        sys_device_id: cfg_ov.record_sys_device_id,
        mic_device_id: cfg_ov.record_mic_device_id,
        countdown_sec: cfg_ov.record_countdown_sec,
        hide_desktop_icons: cfg_ov.record_hide_desktop_icons,
        hide_taskbar: cfg_ov.record_hide_taskbar,
        typing_auto_zoom: cfg_ov.record_typing_auto_zoom,
        voice_enhance: cfg_ov.record_voice_enhance,
        target_app_audio_only: false,
        copy_to_clipboard: cfg_ov.record_copy_to_clipboard,
        target_window_hwnd: 0,
    });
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

/// 按可选初始范围预设（`"region"` / `"window"` / `"fullscreen"`）打开录屏准备栏。
pub fn show_recording_overlay_with_scope(scope: Option<&str>) -> Result<(), String> {
    super::show_capture_overlay_live_for_role(true, false)?;
    if let Some(sc) = scope
        && !sc.trim().is_empty()
        && let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock()
    {
        super::record_dropdown_helpers::apply_recording_scope_preset(&mut guard, sc);
    }
    super::clear_toolbar_layout_cache();
    render_capture_overlay_frame();
    sync_shortcut_hint_for_current_state();
    Ok(())
}

/// 构造跨进程 `shell-dialog` 保存请求：严禁传入跨进程 `ownerHwnd`（固定为 `0`），防止 Win32 模态队列耦合卡顿或异常。
pub(crate) fn build_shell_dialog_save_request(
    title: &str,
    default_dir: &std::path::Path,
    default_name: &str,
    default_ext: &str,
    filter_idx: u32,
) -> serde_json::Value {
    json!({
        "mode": "saveFile",
        "title": title,
        "ownerHwnd": 0u64,
        "initialDirectory": default_dir.display().to_string(),
        "defaultDir": default_dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultName": default_name,
        "defaultExtension": default_ext,
        "filters": save_dialog_filters_json(),
        "filterIndex": filter_idx.max(1),
    })
}

fn allow_worker_foreground_activation() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hist_072_shell_dialog_save_request_never_passes_cross_process_owner_hwnd() {
        let req = build_shell_dialog_save_request(
            "Save Image As",
            std::path::Path::new("C:\\Shots"),
            "Tools3000_test.png",
            "png",
            1,
        );
        assert_eq!(req["mode"], "saveFile");
        assert_eq!(req["ownerHwnd"], json!(0));
        assert_eq!(req["defaultExtension"], "png");
        assert_eq!(req["filterIndex"], json!(1));
    }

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

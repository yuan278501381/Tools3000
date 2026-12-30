//! 贴图 OCR 选字批注、原位翻译、原位改字、本地撤销重做与拼图合并闭环 (`pin_windows/edit_and_ocr.rs`)。
//!
//! 职责：
//! - 完整闭环 `apply_pin_text_replace_on_line`（零 dead_code）与精调栏字号/字重/背景擦除控制；
//! - 完整本地闭环 `H/W/U` OCR 荧光笔/波浪线/下划线矢量批注、`Ctrl+Z/Y` 撤销重做、`Ctrl+V` 粘贴与 `, / .` 历史浏览；
//! - 完整实现原位翻译（含源语识别语言 `ocr_script_mode` 与目标语选择、`Tab` 0ms 瞬切对照）；
//! - 完整实现「合并全部贴图为拼图 (`merge_all_pins_to_collage`)」，调用 `CollageEditorWindow::global().lock().open_with_tiles(...)`。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use t3k_capture_markup::{
    LineStyle, MarkupColor, MarkupElement, MarkupRasterizer, MarkupTool, PointI, TextMarkupMode,
    TextReplaceBgMode,
};
use t3k_capture_pin::PinFloatingBarKind;
use t3k_capture_scroll::CollageLayoutMode;
use t3k_graphics::{ImageBuf, RectI};
use t3k_logging::t3k_warn;

use super::actions::{
    WM_APP_PIN_OCR_DONE, WM_APP_PIN_TRANSLATE_DONE, copy_pin_image_to_clipboard, show_pin_hud,
    show_pin_toast,
};
use super::ledger_sync::{notify_host_upsert_pin_bgra, sync_pin_metadata_throttled};
use super::{
    PinHideBatch, compute_smart_spawn_rect, create_pin_from_image, pin_registry,
    render_clipboard_text_or_color_pin_card,
};
use crate::capture::collage_editor::CollageEditorWindow;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, OcrLineBox, TranslateSessionState, run_inplace_translate_with_boxes,
    run_ocr_line_boxes, run_text_replace_apply,
};
use crate::capture::pin_window_native::{
    activate_pin_text_replace_edit_popup, prepare_pin_text_replace_edit_popup,
    read_clipboard_dib_as_image_buf, read_clipboard_unicode_text, sync_pin_floating_bar,
    sync_pin_main_window, sync_pin_translate_bar_window, write_unicode_text_to_clipboard,
};
use crate::ipc_client::OverlayIpcClient;
use crate::overlay_i18n::OverlayI18n;

type PendingOcrResultMap = Mutex<HashMap<u64, Result<Vec<OcrLineBox>, String>>>;

fn pending_ocr_results() -> &'static PendingOcrResultMap {
    static MAP: OnceLock<PendingOcrResultMap> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_translate_results() -> &'static Mutex<HashMap<u64, Result<TranslateSessionState, String>>>
{
    static MAP: OnceLock<Mutex<HashMap<u64, Result<TranslateSessionState, String>>>> =
        OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

// ── OCR 划选与工坊模式 ────────────────────────────────────────────────────────

pub fn toggle_pin_ocr_mode(pin_id: u64) {
    let mut hide_batch = PinHideBatch::default();
    let spawn_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.collapsed {
            return;
        }
        inst.ensure_hot_image_materialized();
        inst.ocr_selection_mode = !inst.ocr_selection_mode;
        inst.text_replace_mode = false;
        hide_batch.push_pin_text_replace_edit(inst);
        if !inst.ocr_selection_mode {
            inst.ocr_drag_start = None;
            inst.ocr_drag_end = None;
            inst.ocr_selected_rects.clear();
            inst.ocr_selected_text.clear();
            inst.floating_bar.mode = PinFloatingBarKind::HoverToolbar;
            inst.floating_bar.sticky = false;
            let _ = sync_pin_main_window(inst, false);
            if inst.floating_bar.visible {
                let _ = sync_pin_floating_bar(inst);
            }
            None
        } else {
            inst.floating_bar.mode = PinFloatingBarKind::SelectedTextWorkshop;
            inst.floating_bar.sticky = true;
            inst.floating_bar.visible = true;
            if inst.ocr_lines.is_empty() && !inst.ocr_loading {
                inst.ocr_loading = true;
                let _ = sync_pin_main_window(inst, false);
                let _ = sync_pin_floating_bar(inst);
                Some((
                    inst.active_render_image(),
                    inst.translate_bar.ocr_script_mode.clone(),
                    inst.hwnd_raw,
                ))
            } else {
                let _ = sync_pin_main_window(inst, false);
                let _ = sync_pin_floating_bar(inst);
                None
            }
        }
    };

    hide_batch.execute_unlocked();
    if let Some((img, script, hwnd_raw)) = spawn_info {
        spawn_pin_ocr_worker(pin_id, img, script, hwnd_raw);
    }
}

fn spawn_pin_ocr_worker(pin_id: u64, img: ImageBuf, script: String, hwnd_raw: usize) {
    std::thread::spawn(move || {
        let lang = if script.trim().is_empty() {
            "auto"
        } else {
            script.as_str()
        };
        let res = run_ocr_line_boxes(&img, lang);
        if let Ok(mut m) = pending_ocr_results().lock() {
            m.insert(pin_id, res);
        }
        if hwnd_raw != 0 {
            let hw = windows::Win32::Foundation::HWND(hwnd_raw as *mut _);
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hw),
                    WM_APP_PIN_OCR_DONE,
                    windows::Win32::Foundation::WPARAM(pin_id as usize),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    });
}

pub fn consume_pending_pin_ocr(pin_id: u64) {
    let res = pending_ocr_results()
        .lock()
        .ok()
        .and_then(|mut m| m.remove(&pin_id));
    let Some(res) = res else {
        return;
    };
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.ocr_loading = false;
        match res {
            Ok(lines) => {
                inst.ocr_lines = lines.clone();
                if inst.text_replace_mode {
                    inst.text_replace_state.line_boxes = lines;
                }
            }
            Err(err) => {
                t3k_warn!("pin {pin_id} OCR failed: {err}");
            }
        }
        let _ = sync_pin_main_window(inst, false);
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
    }
}

/// 后台静默预热贴图 Live Text OCR（1:1 复刻 `main:PinWindow::ensureOcrExecutedAsync`）：
/// - 识别结果静默写入 `inst.ocr_lines`，绝不强制弹出选字工坊栏打断阅读；
/// - 规避超长图（高 > 2000 且高宽比 > 1.5）、测试模式或已触发/已识别贴图。
pub fn ensure_pin_live_ocr_async(pin_id: u64, force_interactive: bool) {
    if cfg!(test) && !force_interactive {
        return;
    }
    let spawn_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.collapsed || inst.ocr_loading || !inst.ocr_lines.is_empty() {
            return;
        }
        if !force_interactive {
            let prefs = super::save_and_sidecar::PinRuntimePreferences::load();
            if !prefs.live_text_enabled || inst.is_text_card || inst.live_ocr_auto_triggered {
                return;
            }
            let w = inst.base_width.max(1);
            let h = inst.base_height.max(1);
            if h > 2000 && (h as f32) > (w as f32) * 1.5 {
                return;
            }
        }
        inst.ensure_hot_image_materialized();
        inst.live_ocr_auto_triggered = true;
        inst.ocr_loading = true;
        Some((
            inst.active_render_image(),
            inst.translate_bar.ocr_script_mode.clone(),
            inst.hwnd_raw,
        ))
    };
    if let Some((img, script, hwnd_raw)) = spawn_info {
        spawn_pin_ocr_worker(pin_id, img, script, hwnd_raw);
    }
}

/// 检测贴图客户区坐标是否命中任一已识别 OCR 文字热区（含 2px 舒适容差）。
pub fn hit_test_pin_ocr_block_at_client_pt(pin_id: u64, client_x: i32, client_y: i32) -> bool {
    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get(&pin_id) else {
        return false;
    };
    if inst.collapsed || inst.ocr_lines.is_empty() {
        return false;
    }
    let scale = inst.zoom_scale.max(0.05);
    let img_x = (client_x as f32) / scale;
    let img_y = (client_y as f32) / scale;
    const PAD: f32 = 2.0;
    inst.ocr_lines.iter().any(|line| {
        line.rect.width() > 0
            && line.rect.height() > 0
            && img_x >= (line.rect.left as f32) - PAD
            && img_x <= (line.rect.right as f32) + PAD
            && img_y >= (line.rect.top as f32) - PAD
            && img_y <= (line.rect.bottom as f32) + PAD
    })
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

/// 双击贴图已识别文字盒精准选词（1:1 复刻 `main` 双击选词手感：连续英文/数字词或连续中文词段）。
pub fn select_pin_ocr_word_at_client_pt(pin_id: u64, client_x: i32, client_y: i32) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    if inst.collapsed || inst.ocr_lines.is_empty() {
        return false;
    }
    let scale = inst.zoom_scale.max(0.05);
    let img_x = (client_x as f32) / scale;
    let img_y = (client_y as f32) / scale;
    const PAD: f32 = 3.0;
    let Some(line) = inst.ocr_lines.iter().find(|l| {
        img_x >= (l.rect.left as f32) - PAD
            && img_x <= (l.rect.right as f32) + PAD
            && img_y >= (l.rect.top as f32) - PAD
            && img_y <= (l.rect.bottom as f32) + PAD
    }) else {
        return false;
    };

    let chars: Vec<char> = line.text.chars().collect();
    let (sel_rects, sel_text) = if !line.char_boxes.is_empty() && !chars.is_empty() {
        let len = chars.len().min(line.char_boxes.len());
        let hit_idx = (0..len)
            .min_by_key(|&i| {
                let cx = (line.char_boxes[i].left + line.char_boxes[i].right) as f32 * 0.5;
                ((cx - img_x).abs() * 100.0) as i32
            })
            .unwrap_or(0);
        let anchor = chars[hit_idx];
        let mut start = hit_idx;
        let mut end = hit_idx;
        if is_cjk_char(anchor) {
            while start > 0 && is_cjk_char(chars[start - 1]) {
                start -= 1;
            }
            while end + 1 < len && is_cjk_char(chars[end + 1]) {
                end += 1;
            }
        } else if is_word_char(anchor) {
            while start > 0 && is_word_char(chars[start - 1]) && !is_cjk_char(chars[start - 1]) {
                start -= 1;
            }
            while end + 1 < len
                && is_word_char(chars[end + 1])
                && !is_cjk_char(chars[end + 1])
            {
                end += 1;
            }
        }
        let rects = line.char_boxes[start..=end].to_vec();
        let txt: String = chars[start..=end].iter().collect();
        (rects, txt)
    } else {
        (vec![line.rect], line.text.clone())
    };

    if sel_text.trim().is_empty() {
        return false;
    }
    inst.ocr_selected_rects = sel_rects;
    inst.ocr_selected_text = sel_text;
    inst.floating_bar.mode = PinFloatingBarKind::SelectedTextWorkshop;
    inst.floating_bar.sticky = true;
    inst.floating_bar.visible = true;
    let _ = sync_pin_main_window(inst, false);
    let _ = sync_pin_floating_bar(inst);
    true
}

pub fn update_pin_ocr_drag_selection(pin_id: u64, start_client: (i32, i32), cur_client: (i32, i32)) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.collapsed || (inst.ocr_lines.is_empty() && !inst.ocr_selection_mode) {
        return;
    }
    inst.ocr_drag_start = Some(start_client);
    inst.ocr_drag_end = Some(cur_client);

    let scale = inst.zoom_scale.max(0.05);
    let x0 = (start_client.0.min(cur_client.0) as f32 / scale).floor() as i32;
    let y0 = (start_client.1.min(cur_client.1) as f32 / scale).floor() as i32;
    let x1 = (start_client.0.max(cur_client.0) as f32 / scale).ceil() as i32;
    let y1 = (start_client.1.max(cur_client.1) as f32 / scale).ceil() as i32;
    let sel_rect = RectI::new(x0, y0, x1.max(x0 + 2), y1.max(y0 + 2));

    let mut rects = Vec::new();
    let mut lines_text = Vec::new();
    for line in &inst.ocr_lines {
        if !line.rect.intersects(sel_rect) {
            continue;
        }
        if !line.char_boxes.is_empty() {
            let mut chosen = String::new();
            let mut chars = line.text.chars();
            for cb in &line.char_boxes {
                let ch = chars.next();
                if cb.intersects(sel_rect) {
                    rects.push(*cb);
                    if let Some(c) = ch {
                        chosen.push(c);
                    }
                }
            }
            if chosen.is_empty() {
                rects.push(line.rect);
                lines_text.push(line.text.clone());
            } else {
                lines_text.push(chosen);
            }
        } else {
            rects.push(line.rect);
            lines_text.push(line.text.clone());
        }
    }

    inst.ocr_selected_rects = rects;
    inst.ocr_selected_text = lines_text.join("\r\n");
    inst.floating_bar.mode = PinFloatingBarKind::SelectedTextWorkshop;
    inst.floating_bar.sticky = true;
    inst.floating_bar.visible = true;
    let _ = sync_pin_main_window(inst, true);
    let _ = sync_pin_floating_bar(inst);
}

pub fn select_all_pin_ocr_text(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id)
        && !inst.ocr_lines.is_empty()
    {
        inst.ocr_selection_mode = true;
        inst.ocr_selected_rects = inst.ocr_lines.iter().map(|l| l.rect).collect();
        inst.ocr_selected_text = inst
            .ocr_lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\r\n");
        inst.floating_bar.mode = PinFloatingBarKind::SelectedTextWorkshop;
        inst.floating_bar.sticky = true;
        inst.floating_bar.visible = true;
        let _ = sync_pin_main_window(inst, false);
        let _ = sync_pin_floating_bar(inst);
    }
}

pub fn copy_all_pin_ocr_text(pin_id: u64) -> bool {
    let text = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            return false;
        };
        if !inst.ocr_lines.is_empty() {
            inst.ocr_lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\r\n")
        } else {
            inst.ocr_selected_text.clone()
        }
    };
    if !text.is_empty() {
        write_unicode_text_to_clipboard(&text)
    } else {
        copy_pin_image_to_clipboard(pin_id)
    }
}

// ── 原位翻译与源语/目标语菜单切换 + Tab 0ms 瞬切 ───────────────────────────────

pub fn start_pin_inplace_translate(pin_id: u64, target_lang_override: Option<String>) {
    start_pin_inplace_translate_with_script(pin_id, None, target_lang_override);
}

/// 指定源语识别模式与目标语言触发原位翻译（仅供用户明确选择菜单项或点击「重译」时调用，严禁盲循环发请求）。
pub fn start_pin_inplace_translate_with_script(
    pin_id: u64,
    ocr_script_override: Option<String>,
    target_lang_override: Option<String>,
) {
    let info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        inst.ensure_hot_image_materialized();
        if let Some(ref script) = ocr_script_override {
            inst.translate_bar.ocr_script_mode = script.clone();
            inst.ocr_lines.clear();
        }
        if let Some(ref lang) = target_lang_override {
            inst.translate_bar.target_lang = lang.clone();
            inst.translate_state.target_lang = lang.clone();
        }
        inst.translate_state.pending = true;
        inst.translate_state.last_error = None;
        inst.translate_bar.visible = true;
        inst.translate_bar.hover_outside_since_ms = 0;
        let _ = sync_pin_translate_bar_window(inst);
        (
            inst.image.clone(),
            inst.translate_bar.ocr_script_mode.clone(),
            inst.translate_bar.target_lang.clone(),
            inst.hwnd_raw,
        )
    };

    let (img, ocr_script, target_lang, hwnd_raw) = info;
    let _ = std::thread::Builder::new()
        .name("t3k-ov-pin-tr".to_string())
        .spawn(move || {
            let script = if ocr_script.trim().is_empty() {
                "auto"
            } else {
                ocr_script.as_str()
            };
            let res = run_ocr_line_boxes(&img, script)
                .and_then(|boxes| run_inplace_translate_with_boxes(&img, boxes, &target_lang, None));
            if let Ok(mut m) = pending_translate_results().lock() {
                m.insert(pin_id, res);
            }
            if hwnd_raw != 0 {
                let hw = windows::Win32::Foundation::HWND(hwnd_raw as *mut _);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(hw),
                        WM_APP_PIN_TRANSLATE_DONE,
                        windows::Win32::Foundation::WPARAM(pin_id as usize),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
        });
}

/// 切换贴图 OCR 源语识别语言，并在贴图已翻译时触发重译。
pub fn set_pin_ocr_script_mode(pin_id: u64, script: String) {
    let retranslate = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        inst.translate_bar.ocr_script_mode = script.clone();
        inst.ocr_lines.clear();
        inst.has_translation_result() || inst.translate_bar.visible
    };
    if retranslate {
        start_pin_inplace_translate_with_script(pin_id, Some(script), None);
    }
}

pub fn consume_pending_pin_translate(pin_id: u64) {
    let res = pending_translate_results()
        .lock()
        .ok()
        .and_then(|mut m| m.remove(&pin_id));
    let Some(res) = res else {
        return;
    };
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.translate_state.pending = false;
        match res {
            Ok(state) => {
                inst.translate_state = state;
                inst.translate_bar.showing_translation =
                    !matches!(inst.translate_state.mode, InPlaceTranslateMode::Source);
                inst.translate_bar.visible = true;
                if !inst.translate_state.target_lang.is_empty() {
                    inst.translate_bar.target_lang = inst.translate_state.target_lang.clone();
                }
                if inst.ocr_lines.is_empty() {
                    inst.ocr_lines = inst.translate_state.line_boxes.clone();
                }
                inst.bump_image_generation();
            }
            Err(err) => {
                inst.translate_state.last_error = Some(err.clone());
                t3k_warn!("pin {pin_id} in-place translate failed: {err}");
            }
        }
        let _ = sync_pin_main_window(inst, false);
        let _ = sync_pin_translate_bar_window(inst);
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn set_pin_translate_mode(pin_id: u64, mode: InPlaceTranslateMode) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.translate_state.mode = mode;
        inst.translate_bar.showing_translation = !matches!(mode, InPlaceTranslateMode::Source);
        inst.bump_image_generation();
        let _ = sync_pin_main_window(inst, false);
        let _ = sync_pin_translate_bar_window(inst);
        sync_pin_metadata_throttled(inst, true);
    }
}

/// 1:1 复刻 `PinWindow::toggleTranslationOverlay`（`Tab` 键绑定）：
/// 仅在已有译图结果时 0ms 瞬切「译图 <-> 原图」并展示定时瞬态 HUD，无译图时不乱弹窗。
pub fn toggle_pin_translation_overlay(pin_id: u64) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    if inst.collapsed || !inst.has_translation_result() {
        return false;
    }
    let next_mode = match inst.translate_state.mode {
        InPlaceTranslateMode::Source => InPlaceTranslateMode::Translated,
        InPlaceTranslateMode::Translated | InPlaceTranslateMode::Bilingual => {
            InPlaceTranslateMode::Source
        }
    };
    inst.translate_state.mode = next_mode;
    inst.translate_bar.showing_translation = !matches!(next_mode, InPlaceTranslateMode::Source);
    inst.bump_image_generation();
    let i18n = OverlayI18n::global();
    let hud = if inst.translate_bar.showing_translation {
        i18n.tr("译图模式 (Tab 切原图)", "Translated (Tab: Original)")
    } else {
        i18n.tr("原图对照 (Tab 切译图)", "Original (Tab: Translated)")
    };
    show_pin_hud(inst, hud, 1200);
    let _ = sync_pin_main_window(inst, true);
    if inst.translate_bar.visible {
        let _ = sync_pin_translate_bar_window(inst);
    }
    sync_pin_metadata_throttled(inst, true);
    true
}

pub fn copy_pin_translated_text(pin_id: u64) -> bool {
    let text = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            return false;
        };
        if !inst.translate_state.translated_lines.is_empty() {
            inst.translate_state.translated_lines.join("\r\n")
        } else {
            inst.ocr_lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\r\n")
        }
    };
    if text.is_empty() {
        return false;
    }
    write_unicode_text_to_clipboard(&text)
}

pub fn hide_pin_translate_bar(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.translate_bar.visible = false;
        inst.translate_state.mode = InPlaceTranslateMode::Source;
        inst.bump_image_generation();
        let _ = sync_pin_translate_bar_window(inst);
        let _ = sync_pin_main_window(inst, false);
        sync_pin_metadata_throttled(inst, true);
    }
}

// ── 原位改字闭环（彻底接线 apply_pin_text_replace_on_line） ─────────────────────

pub fn start_pin_text_replace(pin_id: u64) {
    let mut hide_batch = PinHideBatch::default();
    let mut activate_popup: Option<(usize, usize)> = None;
    let spawn_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.collapsed {
            return;
        }
        inst.ensure_hot_image_materialized();
        inst.text_replace_mode = !inst.text_replace_mode;
        inst.ocr_selection_mode = false;
        if !inst.text_replace_mode {
            hide_batch.push_pin_text_replace_edit(inst);
            inst.text_replace_state.active_index = None;
            inst.floating_bar.mode = PinFloatingBarKind::HoverToolbar;
            inst.floating_bar.sticky = false;
            let _ = sync_pin_main_window(inst, false);
            if inst.floating_bar.visible {
                let _ = sync_pin_floating_bar(inst);
            }
            None
        } else {
            inst.floating_bar.mode = PinFloatingBarKind::TextReplaceControls;
            inst.floating_bar.sticky = true;
            inst.floating_bar.visible = true;
            if inst.ocr_lines.is_empty() && !inst.ocr_loading {
                inst.ocr_loading = true;
                let _ = sync_pin_main_window(inst, false);
                let _ = sync_pin_floating_bar(inst);
                Some((
                    inst.active_render_image(),
                    inst.translate_bar.ocr_script_mode.clone(),
                    inst.hwnd_raw,
                ))
            } else {
                inst.text_replace_state.line_boxes = inst.ocr_lines.clone();
                // 若已有选中 OCR 区域，自动定位到首条相交文字行并立即打开编辑框
                let auto_idx = inst.ocr_selected_rects.first().and_then(|sel| {
                    inst.text_replace_state
                        .line_boxes
                        .iter()
                        .position(|b| b.rect.intersects(*sel))
                });
                let _ = sync_pin_main_window(inst, false);
                let _ = sync_pin_floating_bar(inst);
                if let Some(idx) = auto_idx {
                    inst.text_replace_state.active_index = Some(idx);
                    activate_popup = prepare_pin_text_replace_edit_popup(inst, idx).ok();
                }
                None
            }
        }
    };

    hide_batch.execute_unlocked();
    if let Some((hwnd_raw, edit_raw)) = activate_popup {
        activate_pin_text_replace_edit_popup(hwnd_raw, edit_raw);
    }
    if let Some((img, script, hwnd_raw)) = spawn_info {
        spawn_pin_ocr_worker(pin_id, img, script, hwnd_raw);
    }
}

/// 在原位改字模式下根据主贴图窗客户区点击坐标命中 OCR 文字行并打开原生行内编辑框。
pub fn begin_pin_text_replace_edit_at_client_pt(pin_id: u64, client_x: i32, client_y: i32) -> bool {
    let activate_popup = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return false;
        };
        if !inst.text_replace_mode || inst.collapsed {
            return false;
        }
        let scale = inst.zoom_scale.max(0.05);
        let ix = (client_x as f32 / scale).round() as i32;
        let iy = (client_y as f32 / scale).round() as i32;
        let lines = if !inst.text_replace_state.line_boxes.is_empty() {
            &inst.text_replace_state.line_boxes
        } else {
            &inst.ocr_lines
        };
        let hit = lines.iter().position(|b| {
            ix >= b.rect.left - 4
                && ix <= b.rect.right + 4
                && iy >= b.rect.top - 4
                && iy <= b.rect.bottom + 4
        });
        let Some(line_idx) = hit else {
            return false;
        };
        if inst.text_replace_state.line_boxes.is_empty() {
            inst.text_replace_state.line_boxes = inst.ocr_lines.clone();
        }
        inst.text_replace_state.active_index = Some(line_idx);
        inst.text_replace_state.draft_text =
            inst.text_replace_state.line_boxes[line_idx].text.clone();
        let popup = prepare_pin_text_replace_edit_popup(inst, line_idx).ok();
        let _ = sync_pin_main_window(inst, false);
        let _ = sync_pin_floating_bar(inst);
        popup
    };
    if let Some((hwnd_raw, edit_raw)) = activate_popup {
        activate_pin_text_replace_edit_popup(hwnd_raw, edit_raw);
    }
    true
}

/// 调整原位改字精调字号偏移（`delta_px` 如 `-1.0` / `+1.0`）。
pub fn adjust_pin_text_replace_font_delta(pin_id: u64, delta_px: f32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.text_replace_font_delta = (inst.text_replace_font_delta + delta_px).clamp(-12.0, 32.0);
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
    }
}

/// 轮切原位改字精调字重（400 -> 500 -> 600 -> 700）。
pub fn cycle_pin_text_replace_weight(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.text_replace_font_weight = match inst.text_replace_font_weight {
            w if w < 500 => 500,
            w if w < 600 => 600,
            w if w < 700 => 700,
            _ => 400,
        };
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
    }
}

/// 轮切原位改字背景擦除模式（自动 / 纯色 / 无痕修补）。
pub fn cycle_pin_text_replace_bg_mode(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.text_replace_bg_mode = match inst.text_replace_bg_mode {
            TextReplaceBgMode::Auto => TextReplaceBgMode::CleanPlane,
            TextReplaceBgMode::CleanPlane => TextReplaceBgMode::AiInpaint,
            TextReplaceBgMode::AiInpaint => TextReplaceBgMode::Auto,
        };
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
    }
}

/// 提交当前行内编辑框中的改字文本（供精调栏「确认」按钮调用）。
pub fn commit_active_pin_text_replace(pin_id: u64, draft_override: Option<String>) -> Result<(), String> {
    let target = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        let line_idx = inst
            .text_replace_state
            .active_index
            .or_else(|| (!inst.text_replace_state.line_boxes.is_empty()).then_some(0))
            .ok_or_else(|| "no active text replace line".to_string())?;
        let text = draft_override.unwrap_or_else(|| inst.text_replace_state.draft_text.clone());
        (line_idx, text)
    };
    apply_pin_text_replace_on_line(pin_id, target.0, &target.1)
}

/// 取消并退出贴图原位改字模式。
pub fn cancel_pin_text_replace(pin_id: u64) {
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            hide_batch.push_pin_text_replace_edit(inst);
            inst.text_replace_mode = false;
            inst.text_replace_state.active_index = None;
            inst.floating_bar.mode = PinFloatingBarKind::HoverToolbar;
            inst.floating_bar.sticky = false;
            let _ = sync_pin_main_window(inst, false);
            if inst.floating_bar.visible {
                let _ = sync_pin_floating_bar(inst);
            }
        }
    }
    hide_batch.execute_unlocked();
}

/// 真实执行贴图原位无痕改字：压入撤销栈、按当前 `text_replace_bg_mode` 擦底重绘、刷新主图与 P1 SHM。
pub fn apply_pin_text_replace_on_line(
    pin_id: u64,
    line_idx: usize,
    new_text: &str,
) -> Result<(), String> {
    let (img, box_item, bg_mode) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get_mut(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        inst.ensure_hot_image_materialized();
        let item = inst
            .text_replace_state
            .line_boxes
            .get(line_idx)
            .or_else(|| inst.ocr_lines.get(line_idx))
            .cloned()
            .ok_or_else(|| "text replace line box out of range".to_string())?;
        (inst.image.clone(), item, inst.text_replace_bg_mode)
    };
    let (_elem, updated_img) = run_text_replace_apply(&img, &box_item, new_text, bg_mode)?;
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.push_edit_undo_snapshot();
            hide_batch.push_pin_text_replace_edit(inst);
            inst.push_history_image(updated_img.clone());
            inst.image = updated_img;
            inst.clean_base_image = None;
            inst.sync_hot_image_slot();
            inst.rebuild_transformed_cache();
            inst.ocr_lines.clear();
            inst.text_replace_state.line_boxes.clear();
            inst.text_replace_mode = false;
            inst.text_replace_state.active_index = None;
            inst.floating_bar.mode = PinFloatingBarKind::HoverToolbar;
            inst.floating_bar.sticky = false;
            let _ = sync_pin_main_window(inst, false);
            if inst.floating_bar.visible {
                let _ = sync_pin_floating_bar(inst);
            }
            notify_host_upsert_pin_bgra(inst);
            sync_pin_metadata_throttled(inst, true);
        }
    }
    hide_batch.execute_unlocked();
    Ok(())
}

// ── H / W / U OCR 选字批注 + Ctrl+Z / Ctrl+Y 撤销重做 + Ctrl+V + 历史翻页 ────────

/// 在 `pin_windows` 内部形成完整闭环：对选中 OCR 文本区施加/切换荧光笔 (`highlight`)、波浪线 (`wavy`) 或直线 (`underline`)。
pub fn annotate_pin_selected_text(pin_id: u64, style_kind: &str) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.collapsed || inst.ocr_selected_rects.is_empty() {
        return;
    }
    inst.ensure_hot_image_materialized();
    let spans = inst.ocr_selected_rects.clone();
    let mode = match style_kind.trim().to_ascii_lowercase().as_str() {
        "wavy" => TextMarkupMode::WavyUnderline,
        "underline" => TextMarkupMode::StraightUnderline,
        _ => TextMarkupMode::Highlight,
    };

    inst.push_edit_undo_snapshot();

    // 若同几何同模式已存在则切换移除（1:1 对齐 main:PinWindow::annotateSelectedText）
    if let Some(existing_pos) = inst.markup_elements.iter().position(|el| {
        el.text_spans == spans && el.text_markup_mode == mode
    }) {
        inst.markup_elements.remove(existing_pos);
    } else {
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        let mut sum_h = 0i64;
        for r in &spans {
            min_x = min_x.min(r.left);
            min_y = min_y.min(r.top);
            max_x = max_x.max(r.right);
            max_y = max_y.max(r.bottom);
            sum_h += r.height().max(4) as i64;
        }
        let next_id = inst
            .markup_elements
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            + 1;
        let avg_h = (sum_h as f32) / (spans.len().max(1) as f32);
        let mut elem = match mode {
            TextMarkupMode::Highlight => {
                let mut e = MarkupElement::new(next_id, MarkupTool::Highlight);
                e.color = MarkupColor::rgba(250, 204, 21, 180);
                e
            }
            TextMarkupMode::WavyUnderline => {
                let mut e = MarkupElement::new(next_id, MarkupTool::Highlight);
                e.line_style = LineStyle::Wavy;
                e.color = MarkupColor::rgba(239, 68, 68, 255);
                e.thickness = (avg_h * 0.11).clamp(2.0, 3.2);
                e
            }
            _ => {
                let mut e = MarkupElement::new(next_id, MarkupTool::Highlight);
                e.line_style = LineStyle::Solid;
                e.color = MarkupColor::rgba(59, 130, 246, 255);
                e.thickness = (avg_h * 0.11).clamp(2.0, 3.2);
                e
            }
        };
        elem.start_pt = PointI::new(min_x, min_y);
        elem.end_pt = PointI::new(max_x, max_y + 3);
        elem.text_markup_mode = mode;
        elem.text_spans = spans;
        inst.markup_elements.push(elem);
    }

    if inst.clean_base_image.is_none() {
        inst.clean_base_image = Some(inst.image.clone());
    }
    if let Some(composited) =
        MarkupRasterizer::composite(inst.clean_base_image_ref(), &inst.markup_elements)
    {
        inst.image = composited;
        inst.sync_hot_image_slot();
        inst.rebuild_transformed_cache();
    }
    let _ = sync_pin_main_window(inst, false);
    notify_host_upsert_pin_bgra(inst);
    sync_pin_metadata_throttled(inst, true);

    let text = inst.ocr_selected_text.clone();
    drop(reg);
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "pin.annotateSelectedText",
            serde_json::json!({
                "pinId": pin_id,
                "style": style_kind,
                "text": text,
            }),
        );
    }
}

/// 本地闭环撤销贴图裁剪/批注/原位改字/粘贴改动 (`Ctrl+Z`)，不再仅发无人接收的死 IPC。
pub fn undo_pin_markup(pin_id: u64) {
    let has_crop_undo = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .is_some_and(|inst| inst.pre_crop_undo.is_some() && !inst.text_replace_mode)
    };
    if has_crop_undo && super::crop_and_color::undo_last_pin_crop(pin_id) {
        return;
    }
    let mut hide_batch = PinHideBatch::default();
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.text_replace_mode {
        hide_batch.push_pin_text_replace_edit(inst);
        inst.text_replace_mode = false;
        inst.text_replace_state.active_index = None;
        inst.floating_bar.mode = PinFloatingBarKind::HoverToolbar;
        inst.floating_bar.sticky = false;
        let _ = sync_pin_main_window(inst, false);
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
        drop(reg);
        hide_batch.execute_unlocked();
        return;
    }
    if let Some(prev) = inst.undo_stack.pop() {
        inst.redo_stack.push(super::PinEditUndoEntry {
            image: inst.image.clone(),
            clean_base_image: inst.clean_base_image.clone(),
            markup_elements: inst.markup_elements.clone(),
        });
        inst.image = prev.image;
        inst.clean_base_image = prev.clean_base_image;
        inst.markup_elements = prev.markup_elements;
        inst.sync_hot_image_slot();
        inst.rebuild_transformed_cache();
        let hud = OverlayI18n::global().tr("已撤销", "Undone");
        show_pin_hud(inst, hud, 900);
        let _ = sync_pin_main_window(inst, false);
        notify_host_upsert_pin_bgra(inst);
        sync_pin_metadata_throttled(inst, true);
    }
    drop(reg);
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.undoMarkup", serde_json::json!({ "pinId": pin_id }));
    }
}

/// 本地闭环重做贴图批注/原位改字改动 (`Ctrl+Y` / `Ctrl+Shift+Z`)。
pub fn redo_pin_markup(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if let Some(next) = inst.redo_stack.pop() {
        inst.undo_stack.push(super::PinEditUndoEntry {
            image: inst.image.clone(),
            clean_base_image: inst.clean_base_image.clone(),
            markup_elements: inst.markup_elements.clone(),
        });
        inst.image = next.image;
        inst.clean_base_image = next.clean_base_image;
        inst.markup_elements = next.markup_elements;
        inst.sync_hot_image_slot();
        inst.rebuild_transformed_cache();
        let hud = OverlayI18n::global().tr("已重做", "Redone");
        show_pin_hud(inst, hud, 900);
        let _ = sync_pin_main_window(inst, false);
        notify_host_upsert_pin_bgra(inst);
        sync_pin_metadata_throttled(inst, true);
    }
    drop(reg);
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.redoMarkup", serde_json::json!({ "pinId": pin_id }));
    }
}

/// 本地闭环 `Ctrl+V`：优先读取剪贴板图像或剪贴板文本创建新贴图（智能避让落点），兜底通知 P1。
pub fn paste_pin_history_or_clipboard(pin_id: u64) {
    let anchor_hint = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .map(|inst| (inst.rect.left + 28, inst.rect.top + 28))
    };

    if let Some(img) = read_clipboard_dib_as_image_buf() {
        let rect = compute_smart_spawn_rect(
            img.width().max(64) as i32,
            img.height().max(64) as i32,
            anchor_hint,
            None,
            None,
        );
        let _ = create_pin_from_image(None, img, rect, String::new(), String::new(), true);
        return;
    }

    if let Some(txt) = read_clipboard_unicode_text()
        && !txt.trim().is_empty()
        && let Some(card) = render_clipboard_text_or_color_pin_card("text", &txt, None, "")
    {
        let rect = compute_smart_spawn_rect(
            card.width().max(64) as i32,
            card.height().max(64) as i32,
            anchor_hint,
            None,
            None,
        );
        let _ = create_pin_from_image(None, card, rect, String::new(), String::new(), true);
        return;
    }

    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.pasteHistoryOrClipboard", serde_json::json!({ "pinId": pin_id }));
    }
}

/// 本地闭环 `, / .` 贴图历史切换：在当前贴图历史图像队列中前后翻页，支持撤销与 HUD 提示。
pub fn navigate_pin_history(pin_id: u64, delta: i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut switched = false;
    if let Some(inst) = reg.instances.get_mut(&pin_id)
        && inst.history_images.len() > 1
    {
        let len = inst.history_images.len();
        let next = if delta < 0 {
            inst.history_index.saturating_sub(1)
        } else {
            (inst.history_index + 1).min(len - 1)
        };
        if next != inst.history_index {
            inst.push_edit_undo_snapshot();
            inst.history_index = next;
            let img = inst.history_images[next].clone();
            inst.image = img;
            inst.clean_base_image = None;
            inst.markup_elements.clear();
            inst.sync_hot_image_slot();
            inst.rebuild_transformed_cache();
            let hud = format!("{}/{}", next + 1, len);
            show_pin_hud(inst, hud, 1000);
            let _ = sync_pin_main_window(inst, false);
            notify_host_upsert_pin_bgra(inst);
            sync_pin_metadata_throttled(inst, true);
            switched = true;
        }
    }
    drop(reg);
    if !switched && OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "pin.historyStep",
            serde_json::json!({ "pinId": pin_id, "delta": delta }),
        );
    }
}

// ── 合并全部贴图为拼图 (`MergeAllPinsToCollage`) ──────────────────────────────

/// 1:1 复刻 `PinWindow::openCollageFromVisiblePins`：
/// 收集全部可见/非销毁贴图图像，若 `>= 2` 张则以 `CollageLayoutMode::Grid2` (`>=4`) 或 `Vertical` (`2..3`)
/// 打开多区拼图编辑器；不足 2 张时弹 Toast 提示并返回 `Err`。
pub fn merge_all_pins_to_collage() -> Result<usize, String> {
    let images: Vec<ImageBuf> = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let mut ids: Vec<u64> = reg
            .instances
            .iter()
            .filter(|(_, inst)| !inst.all_hidden)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| {
                let inst = reg.instances.get_mut(&id)?;
                inst.ensure_hot_image_materialized();
                Some(inst.active_render_image())
            })
            .collect()
    };

    if images.len() < 2 {
        let msg = OverlayI18n::global().tr(
            "至少需要 2 张贴图才能合并拼图",
            "At least 2 pins are required for collage",
        );
        show_pin_toast(&msg);
        return Err(msg);
    }

    let count = images.len();
    let mode = if count >= 4 {
        CollageLayoutMode::Grid2
    } else {
        CollageLayoutMode::Vertical
    };
    if let Ok(mut editor) = CollageEditorWindow::global().lock() {
        editor.open_with_tiles(images, mode);
    }
    Ok(count)
}

//! 贴图家族全量交互动作协调器 (`pin_windows/actions.rs`)。
//!
//! 涵盖：拖拽磁吸 (`Alt` 禁用)、滚轮缩放/`Alt` 1% 精细缩放 (零激活/零舞台)、
//! `Ctrl+滚轮` 透明度、旋转/翻转/灰度/反色、显著性折叠与 >120ms 偷窥窗、
//! OCR 框选复制、原位翻译与文字替换、非模态二次标注 (`E`)、分组过滤与重命名。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use t3k_capture_markup::{PointI, TextReplaceBgMode};
use t3k_capture_pin::{
    PinAutoFitPolicy, PinDoubleClickAction, PinFileNamingPolicy, PinFoldSaliencyOptions,
    PinFoldThumbnailPolicy, PinMiddleClickAction, PinSnapPolicy, PinZoomAnchorMode, PinZoomPolicy,
    compute_smart_fold_crop_plan,
};
use t3k_graphics::{ImageBuf, RectI};
use t3k_logging::{t3k_info, t3k_warn};

use super::ledger_sync::{notify_host_upsert_pin_bgra, sync_pin_metadata_throttled};
use super::{
    PinGroupBarDisplayMode, close_other_pins, close_pin_window, pin_registry,
    query_work_area_for_rect, start_pin_ole_drag_via_worker,
};
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, OcrLineBox, TranslateSessionState, run_ocr_line_boxes,
    run_text_replace_apply, spawn_inplace_translate_async,
};
use crate::capture::pin_window_native::{
    context_menu::sync_pin_context_menu_with_counts, destroy_pin_host_windows,
    hide_pin_context_menu_window, mark_pin_note_popup_closed, refresh_global_group_bar_window,
    show_pin_note_popup_window, sync_pin_border_chrome, sync_pin_floating_bar,
    sync_pin_fold_peek_window, sync_pin_main_window, sync_pin_note_caption_window,
    sync_pin_note_caption_window_fast, sync_pin_translate_bar_window, write_unicode_text_to_clipboard,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    compute_effective_ui_scale_for_point, hide_native_window, now_epoch_ms,
    resolve_capture_save_dir, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;

pub const WM_APP_PIN_OCR_DONE: u32 = 0x8000 + 0x241;
pub const WM_APP_PIN_TRANSLATE_DONE: u32 = 0x8000 + 0x242;
#[allow(dead_code)]
pub const WM_APP_PIN_TEXT_REPLACE_OCR_DONE: u32 = 0x8000 + 0x243;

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

pub fn handle_pin_click_action(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id)
        && !inst.note_popup.open
        && !inst.collapsed
    {
        inst.border_chrome.visible = true;
        inst.floating_bar.visible = true;
        let _ = sync_pin_border_chrome(inst);
        let _ = sync_pin_floating_bar(inst);
    }
}

#[allow(dead_code)]
pub fn handle_pin_drag_move(pin_id: u64, start_rect: RectI, dx: i32, dy: i32) {
    handle_pin_drag_move_with_mods(pin_id, start_rect, dx, dy, false);
}

pub fn handle_pin_drag_move_with_mods(
    pin_id: u64,
    start_rect: RectI,
    dx: i32,
    dy: i32,
    alt_held: bool,
) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let other_rects: Vec<RectI> = reg
        .instances
        .iter()
        .filter(|(id, p)| **id != pin_id && !p.all_hidden)
        .map(|(_, p)| p.rect)
        .collect();

    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.locked {
            return;
        }
        let raw_pos = PointI::new(start_rect.left + dx, start_rect.top + dy);
        let w = start_rect.width().max(1);
        let h = start_rect.height().max(1);
        let work = query_work_area_for_rect(RectI::from_xywh(raw_pos.x, raw_pos.y, w, h));
        let ui_scale = compute_effective_ui_scale_for_point((raw_pos.x + w / 2, raw_pos.y + h / 2));
        let snap_px = PinSnapPolicy::compute_magnetic_snap_distance_px(6, ui_scale, alt_held);
        let snapped =
            PinSnapPolicy::apply_magnetic_snap(raw_pos, w, h, work, &other_rects, snap_px);

        inst.rect = RectI::from_xywh(snapped.x, snapped.y, w, h);
        if inst.collapsed && (dx.abs() > 2 || dy.abs() > 2) {
            inst.fold_capsule_moved = true;
        }
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible && !inst.collapsed {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible && !inst.note_popup.open && !inst.collapsed {
            let _ = sync_pin_floating_bar(inst);
        }
        if inst.translate_bar.visible && !inst.collapsed {
            let _ = sync_pin_translate_bar_window(inst);
        }
        if inst.note_caption.visible
            && !inst.note_caption.caption.trim().is_empty()
            && !inst.collapsed
        {
            let _ = sync_pin_note_caption_window_fast(inst);
        }
        sync_pin_metadata_throttled(inst, false);
    }
}

pub fn handle_pin_drag_end(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id)
        && inst.metadata_dirty
    {
        sync_pin_metadata_throttled(inst, true);
    }
}

#[allow(dead_code)]
pub fn handle_pin_zoom_wheel(pin_id: u64, delta: i16, fine: bool) {
    handle_pin_zoom_wheel_at(pin_id, delta, fine, None);
}

pub fn handle_pin_zoom_wheel_at(
    pin_id: u64,
    delta: i16,
    fine: bool,
    cursor_screen: Option<(f64, f64)>,
) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.locked || inst.collapsed {
            return;
        }
        let now_ms = now_epoch_ms();
        let eff_delta = inst.wheel_accumulator.consume(delta as i32, now_ms, fine);
        if eff_delta == 0 {
            return;
        }
        let step_res = PinZoomPolicy::compute_wheel_zoom_target(
            inst.zoom_scale as f64,
            eff_delta,
            fine,
            inst.base_width,
            inst.base_height,
        );
        let anchor = inst.zoom_anchor_session.resolve(
            inst.rect,
            cursor_screen,
            now_ms,
            PinZoomAnchorMode::Cursor,
        );

        inst.zoom_scale = step_res.target_scale as f32;
        let new_w = ((inst.base_width as f64) * step_res.target_scale)
            .round()
            .max(40.0) as i32;
        let new_h = ((inst.base_height as f64) * step_res.target_scale)
            .round()
            .max(40.0) as i32;

        let new_left = (anchor.anchor_x - (new_w as f64) * anchor.rel_x).round() as i32;
        let new_top = (anchor.anchor_y - (new_h as f64) * anchor.rel_y).round() as i32;
        let new_rect = RectI::from_xywh(new_left, new_top, new_w, new_h);
        inst.rect = new_rect;
        inst.zoom_anchor_session.record_applied_rect(new_rect);

        let fine_lbl = OverlayI18n::global().tr("精细控件", "Fine");
        inst.zoom_hud_text = PinZoomPolicy::format_zoom_hud_text(
            step_res.target_scale,
            inst.base_width,
            inst.base_height,
            fine,
            new_w as f32,
            1.0,
            &fine_lbl,
        );
        inst.zoom_hud_until_ms = now_ms + if fine { 1000 } else { 800 };

        // 严守零激活、零舞台、保持外部前景焦点！
        let _ = sync_pin_main_window(inst, true);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible && !inst.note_popup.open {
            let _ = sync_pin_floating_bar(inst);
        }
        if inst.translate_bar.visible {
            let _ = sync_pin_translate_bar_window(inst);
        }
        sync_pin_metadata_throttled(inst, false);
        let zoom_line = format!(
            "[PinZoom] wheel pin={} delta={} fine={} path={} zoom={:.3} fgPreserved=true",
            pin_id,
            delta,
            fine,
            if fine { "direct" } else { "stage" },
            inst.zoom_scale
        );
        t3k_info!("{zoom_line}");
        drop(reg);
        if crate::ipc_client::OverlayIpcClient::global().has_pipe_session() {
            let _ = crate::ipc_client::OverlayIpcClient::global()
                .notify_host("pin.zoomTelemetry", serde_json::json!({ "line": zoom_line }));
        }
    }
}

#[allow(dead_code)]
pub fn handle_pin_opacity_wheel(pin_id: u64, delta: i16) {
    handle_pin_opacity_wheel_fine(pin_id, delta, false);
}

pub fn handle_pin_opacity_wheel_fine(pin_id: u64, delta: i16, fine: bool) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.opacity = PinZoomPolicy::compute_wheel_opacity_target(inst.opacity, delta as i32, fine);
        let _ = sync_pin_main_window(inst, true);
        sync_pin_metadata_throttled(inst, false);
    }
}

fn resync_pin_after_transform(inst: &mut super::PinHostInstance) {
    inst.rebuild_transformed_cache();
    let new_w = ((inst.base_width as f32) * inst.zoom_scale)
        .round()
        .max(40.0) as i32;
    let new_h = ((inst.base_height as f32) * inst.zoom_scale)
        .round()
        .max(40.0) as i32;
    let cx = inst.rect.left + inst.rect.width() / 2;
    let cy = inst.rect.top + inst.rect.height() / 2;
    inst.rect = RectI::from_xywh(cx - new_w / 2, cy - new_h / 2, new_w, new_h);
    let _ = sync_pin_main_window(inst, false);
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(inst);
    }
    if inst.floating_bar.visible && !inst.note_popup.open {
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.translate_bar.visible {
        let _ = sync_pin_translate_bar_window(inst);
    }
    sync_pin_metadata_throttled(inst, true);
}

pub fn rotate_pin_cw(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.rotation_deg = (inst.rotation_deg + 90).rem_euclid(360);
        resync_pin_after_transform(inst);
    }
}

pub fn rotate_pin_ccw(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.rotation_deg = (inst.rotation_deg + 270).rem_euclid(360);
        resync_pin_after_transform(inst);
    }
}

pub fn flip_pin_horizontal(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.flip_h = !inst.flip_h;
        resync_pin_after_transform(inst);
    }
}

pub fn flip_pin_vertical(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.flip_v = !inst.flip_v;
        resync_pin_after_transform(inst);
    }
}

pub fn toggle_pin_grayscale(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.grayscale = !inst.grayscale;
        resync_pin_after_transform(inst);
    }
}

pub fn toggle_pin_invert(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.inverted = !inst.inverted;
        resync_pin_after_transform(inst);
    }
}

pub fn reset_pin_scale(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.collapsed {
            return;
        }
        inst.zoom_scale = 1.0;
        let nw = inst.base_width.max(32);
        let nh = inst.base_height.max(32);
        let cx = inst.rect.left + inst.rect.width() / 2;
        let cy = inst.rect.top + inst.rect.height() / 2;
        inst.rect = RectI::from_xywh(cx - nw / 2, cy - nh / 2, nw, nh);
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
        if inst.translate_bar.visible {
            let _ = sync_pin_translate_bar_window(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn fit_pin_to_screen(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.collapsed {
            return;
        }
        let work = query_work_area_for_rect(inst.rect);
        let fit = PinAutoFitPolicy::compute_fit_to_work_area_scale(
            inst.base_width,
            inst.base_height,
            work.width(),
            work.height(),
        );
        inst.zoom_scale = fit;
        let nw = ((inst.base_width as f32) * fit).round().max(32.0) as i32;
        let nh = ((inst.base_height as f32) * fit).round().max(32.0) as i32;
        let cx = (inst.rect.left + inst.rect.right) / 2;
        let cy = (inst.rect.top + inst.rect.bottom) / 2;
        let x = (cx - nw / 2).clamp(work.left, (work.right - nw).max(work.left));
        let y = (cy - nh / 2).clamp(work.top, (work.bottom - nh).max(work.top));
        inst.rect = RectI::from_xywh(x, y, nw, nh);
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn handle_pin_double_click(pin_id: u64) {
    let action = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            return;
        };
        if inst.collapsed {
            PinDoubleClickAction::Fold
        } else {
            inst.double_click_action
        }
    };
    match action {
        PinDoubleClickAction::EditMarkup => handle_pin_edit_shortcut(pin_id),
        PinDoubleClickAction::Fold => toggle_pin_fold(pin_id),
        PinDoubleClickAction::Copy => {
            let _ = copy_pin_image_to_clipboard(pin_id);
        }
        PinDoubleClickAction::ResetScale => reset_pin_scale(pin_id),
        PinDoubleClickAction::Close => {
            let _ = close_pin_window(pin_id);
        }
    }
}

pub fn handle_pin_middle_click(pin_id: u64) {
    let action = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            return;
        };
        inst.middle_click_action
    };
    match action {
        PinMiddleClickAction::ResetScale => reset_pin_scale(pin_id),
        PinMiddleClickAction::Fold => toggle_pin_fold(pin_id),
        PinMiddleClickAction::Close => {
            let _ = close_pin_window(pin_id);
        }
    }
}

pub fn set_pin_double_click_action(pin_id: u64, action: PinDoubleClickAction) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.double_click_action = action;
    }
}

pub fn handle_pin_f2_shortcut(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.note_popup.draft_text = inst.note_caption.caption.clone();
        let _ = show_pin_note_popup_window(inst);
    }
}

fn apply_pin_note_internal(pin_id: u64, note_text: String, notify_host: bool) {
    let trimmed = note_text.trim().to_string();
    let popup_hwnd = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.note_popup.open = false;
            inst.note_popup.draft_text = trimmed.clone();
            inst.note_caption.caption = trimmed.clone();
            inst.note_caption.visible = !trimmed.is_empty();
            let _ = sync_pin_note_caption_window(inst);
            if notify_host {
                sync_pin_metadata_throttled(inst, true);
            }
            inst.note_popup.hwnd_raw
        } else {
            0
        }
    };
    if popup_hwnd != 0 {
        mark_pin_note_popup_closed(popup_hwnd);
        hide_native_window(&format!("pin_note_popup_{pin_id}"), popup_hwnd);
    }
}

pub fn handle_pin_note_commit(pin_id: u64, note_text: String) {
    apply_pin_note_internal(pin_id, note_text, true);
}

pub fn hide_pin_note_popup_by_id(pin_id: u64) {
    let popup_hwnd = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.note_popup.open = false;
            inst.note_popup.hwnd_raw
        } else {
            0
        }
    };
    if popup_hwnd != 0 {
        mark_pin_note_popup_closed(popup_hwnd);
        hide_native_window(&format!("pin_note_popup_{pin_id}"), popup_hwnd);
    }
}

pub fn handle_pin_edit_shortcut(pin_id: u64) {
    let edit_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            if inst.collapsed {
                drop(reg);
                toggle_pin_fold(pin_id);
                return handle_pin_edit_shortcut(pin_id);
            }
            inst.all_hidden = true;
            hide_native_window(&format!("pin_{pin_id}"), inst.hwnd_raw);
            hide_native_window(&format!("pin_bar_{pin_id}"), inst.floating_bar.hwnd_raw);
            hide_native_window(&format!("pin_border_{pin_id}"), inst.border_chrome.hwnd_raw);
            hide_native_window(&format!("pin_caption_{pin_id}"), inst.note_caption.hwnd_raw);
            hide_native_window(&format!("pin_tr_{pin_id}"), inst.translate_bar.hwnd_raw);
            hide_native_window(&format!("pin_fold_{pin_id}"), inst.fold_peek.hwnd_raw);
            hide_pin_context_menu_window(inst);
            Some((inst.rect, inst.active_render_image()))
        } else {
            None
        }
    };
    if let Some((rect, image)) = edit_info {
        let _ = crate::capture::live_window::begin_modeless_pin_edit_live(pin_id, rect, image);
    }
}

/// 完成非模态二次标注（支持扩画布新矩形 `new_rect` 回写），恢复 `Tools3000_PinWindow`、`Tools3000_PinBorderChromeWindow` 与 `Tools3000_PinNoteCaptionWindow`。
pub fn finish_modeless_pin_edit_with_rect(
    pin_id: u64,
    updated_image: Option<ImageBuf>,
    new_rect: Option<RectI>,
) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.all_hidden = false;
        inst.collapsed = false;
        let has_updated = updated_image.is_some();
        if let Some(img) = updated_image {
            let old_bw = inst.base_width.max(1);
            let old_bh = inst.base_height.max(1);
            let new_bw = img.width().max(1) as i32;
            let new_bh = img.height().max(1) as i32;
            inst.image = img;
            // 烘焙入像素的旋转/翻转/灰度/反色统一归零，避免二次应用滤镜
            inst.rotation_deg = 0;
            inst.flip_h = false;
            inst.flip_v = false;
            inst.grayscale = false;
            inst.inverted = false;
            inst.transformed_cache = None;
            inst.base_width = new_bw;
            inst.base_height = new_bh;
            inst.ocr_lines.clear();
            inst.ocr_selected_rects.clear();
            inst.ocr_selected_text.clear();

            if let Some(r) = new_rect {
                let rw = r.width().max(32);
                let rh = r.height().max(32);
                inst.rect = RectI::from_xywh(r.left, r.top, rw, rh);
                inst.zoom_scale = (rw as f32 / new_bw as f32).clamp(0.1, 16.0);
                if (inst.zoom_scale - 1.0).abs() < 0.015 {
                    inst.zoom_scale = 1.0;
                }
            } else if new_bw != old_bw || new_bh != old_bh {
                // 未提供显式新选区但画布尺寸发生变化：按当前缩放比例中心扩展并钳制工作区
                let target_w = ((new_bw as f32) * inst.zoom_scale).round().max(40.0) as i32;
                let target_h = ((new_bh as f32) * inst.zoom_scale).round().max(40.0) as i32;
                let cx = inst.rect.left + inst.rect.width() / 2;
                let cy = inst.rect.top + inst.rect.height() / 2;
                let work = query_work_area_for_rect(inst.rect);
                let x = (cx - target_w / 2).clamp(work.left, (work.right - target_w).max(work.left));
                let y = (cy - target_h / 2).clamp(work.top, (work.bottom - target_h).max(work.top));
                inst.rect = RectI::from_xywh(x, y, target_w, target_h);
            }
        }
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if !inst.note_caption.caption.trim().is_empty() {
            inst.note_caption.visible = true;
            let _ = sync_pin_note_caption_window(inst);
        }
        if inst.translate_bar.visible {
            let _ = sync_pin_translate_bar_window(inst);
        }
        if has_updated {
            notify_host_upsert_pin_bgra(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

#[allow(dead_code)]
pub fn finish_modeless_pin_edit(pin_id: u64, updated_image: Option<ImageBuf>) {
    finish_modeless_pin_edit_with_rect(pin_id, updated_image, None);
}

pub fn open_pin_context_menu(pin_id: u64, x: i32, y: i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut counts = [0usize; 7];
    for p in reg.instances.values() {
        if let Ok(g) = p.group_id.parse::<usize>()
            && (1..=6).contains(&g)
        {
            counts[g] += 1;
        }
    }
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.context_menu.screen_x = x;
        inst.context_menu.screen_y = y;
        inst.context_menu.visible = true;
        inst.context_menu.active_submenu.visible = false;
        let _ = sync_pin_context_menu_with_counts(inst, &counts);
    }
}

#[allow(dead_code)]
pub fn execute_pin_context_menu_item(pin_id: u64, idx: usize) {
    match idx {
        0 => {
            let _ = copy_pin_image_to_clipboard(pin_id);
        }
        1 => handle_pin_edit_shortcut(pin_id),
        2 => handle_pin_f2_shortcut(pin_id),
        3 => toggle_pin_fold(pin_id),
        4 => toggle_pin_always_on_top(pin_id),
        5 => toggle_pin_click_through(pin_id),
        6 => toggle_pin_translate_bar(pin_id),
        7 => {
            let _ = close_pin_window(pin_id);
        }
        _ => {}
    }
}

/// 1:1 复刻 `PinWindow::syncPinZOrderPool`：协调贴图本体、柔和光边与附属悬浮浮条/菜单的同池 Z-Order。
pub(crate) fn sync_pin_zorder_pool_locked(
    reg: &super::PinHostRegistry,
    raised_pin_id: Option<u64>,
) {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IsWindow, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetWindowPos,
    };

    let apply_band = |raw: usize, insert_after: HWND| {
        if raw == 0 {
            return;
        }
        let hw = HWND(raw as *mut c_void);
        if unsafe { IsWindow(Some(hw)).as_bool() } {
            unsafe {
                let _ = SetWindowPos(
                    hw,
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    };

    for inst in reg.instances.values() {
        if inst.all_hidden || inst.hwnd_raw == 0 {
            continue;
        }
        let owner = HWND(inst.hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(owner)).as_bool() } {
            continue;
        }
        let is_raised = raised_pin_id == Some(inst.pin_id);
        if inst.always_on_top {
            if is_raised {
                apply_band(inst.hwnd_raw, HWND_TOPMOST);
            } else {
                // 非当前激活贴图仅在尚未置顶时补设 HWND_TOPMOST，避免抢占 raised 贴图 Z-Order
                use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, WS_EX_TOPMOST};
                let ex = unsafe { GetWindowLongW(owner, GWL_EXSTYLE) } as u32;
                if (ex & WS_EX_TOPMOST.0) == 0 {
                    apply_band(inst.hwnd_raw, HWND_TOPMOST);
                }
            }
        } else {
            apply_band(inst.hwnd_raw, HWND_NOTOPMOST);
            if is_raised {
                apply_band(inst.hwnd_raw, HWND_TOP);
            }
        }
        // 光边装饰锚定于宿主贴图正下方，绝不遮挡贴图本体或浮条
        if inst.border_chrome.visible && inst.border_chrome.hwnd_raw != 0 {
            if !inst.always_on_top {
                apply_band(inst.border_chrome.hwnd_raw, HWND_NOTOPMOST);
            }
            apply_band(inst.border_chrome.hwnd_raw, owner);
        }
        // 附属交互浮条（悬浮工具栏 / 备注字幕 / 翻译条 / 折叠偷窥卡）随宿主同池升降
        let aux_band = if inst.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        if inst.floating_bar.visible {
            apply_band(inst.floating_bar.hwnd_raw, aux_band);
        }
        if inst.note_caption.visible {
            apply_band(inst.note_caption.hwnd_raw, aux_band);
        }
        if inst.translate_bar.visible {
            apply_band(inst.translate_bar.hwnd_raw, aux_band);
        }
        if inst.fold_peek.visible {
            apply_band(inst.fold_peek.hwnd_raw, aux_band);
        }
        if inst.context_menu.visible {
            apply_band(inst.context_menu.hwnd_raw, HWND_TOPMOST);
            if inst.context_menu.active_submenu.visible {
                apply_band(inst.context_menu.submenu_hwnd_raw, HWND_TOPMOST);
            }
        }
    }
}

#[allow(dead_code)]
pub fn sync_pin_zorder_pool(raised_pin_id: Option<u64>) {
    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    sync_pin_zorder_pool_locked(&reg, raised_pin_id);
}

/// 切换贴图始终置顶状态 (`P`)：真实切换 `HWND_TOPMOST` <-> `HWND_NOTOPMOST` 并协调同池 Z-Order。
pub fn toggle_pin_always_on_top(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let updated = if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.always_on_top = !inst.always_on_top;
        if inst.floating_bar.visible && !inst.note_popup.open {
            let _ = sync_pin_floating_bar(inst);
        }
        sync_pin_metadata_throttled(inst, true);
        true
    } else {
        false
    };
    if updated {
        sync_pin_zorder_pool_locked(&reg, Some(pin_id));
    }
}

/// 仅锁定贴图拖动与滚轮缩放 (`L`)，严禁修改 `HWND_TOPMOST` Z-Order 状态。
pub fn toggle_pin_lock(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.locked = !inst.locked;
        let _ = sync_pin_main_window(inst, false);
        if inst.floating_bar.visible && !inst.note_popup.open {
            let _ = sync_pin_floating_bar(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn toggle_pin_fold(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        let work = query_work_area_for_rect(inst.rect);
        let ui_scale =
            compute_effective_ui_scale_for_point((inst.rect.left, inst.rect.top)).clamp(1.0, 3.0);

        if !inst.collapsed {
            inst.unfolded_rect = Some(inst.rect);
            inst.fold_capsule_moved = false;
            let active_img = inst.active_render_image();
            let sal = compute_smart_fold_crop_plan(
                &active_img,
                &PinFoldSaliencyOptions {
                    mode: inst.fold_thumb_mode,
                    display_scale: ui_scale,
                    ..Default::default()
                },
            );
            inst.fold_crop_plan = Some(sal.plan);
            let (fw, fh) = PinFoldThumbnailPolicy::compute_thumb_window_size(
                ui_scale,
                inst.base_width,
                inst.base_height,
                inst.fold_thumb_mode,
            );
            let origin = PinFoldThumbnailPolicy::compute_fold_window_origin(
                inst.rect,
                (fw, fh),
                None,
                work,
                PinZoomAnchorMode::Center,
            );
            inst.rect = RectI::from_xywh(origin.x, origin.y, fw, fh);
            inst.collapsed = true;
            inst.fold_hover_since_ms = 0;
            inst.fold_peek.visible = false;
            inst.border_chrome.visible = false;
            inst.floating_bar.visible = false;

            hide_native_window(&format!("pin_border_{pin_id}"), inst.border_chrome.hwnd_raw);
            hide_native_window(&format!("pin_bar_{pin_id}"), inst.floating_bar.hwnd_raw);
            hide_native_window(&format!("pin_caption_{pin_id}"), inst.note_caption.hwnd_raw);
            hide_native_window(&format!("pin_tr_{pin_id}"), inst.translate_bar.hwnd_raw);
            hide_native_window(&format!("pin_fold_{pin_id}"), inst.fold_peek.hwnd_raw);
            let _ = sync_pin_main_window(inst, true);
        } else {
            let unfolded_w = ((inst.base_width as f32) * inst.zoom_scale)
                .round()
                .max(40.0) as i32;
            let unfolded_h = ((inst.base_height as f32) * inst.zoom_scale)
                .round()
                .max(40.0) as i32;
            let saved = inst.unfolded_rect.unwrap_or(inst.rect);
            inst.rect = PinFoldThumbnailPolicy::compute_unfold_window_rect(
                inst.rect,
                saved,
                inst.fold_capsule_moved,
                (unfolded_w, unfolded_h),
                work,
            );
            inst.collapsed = false;
            inst.fold_hover_since_ms = 0;
            inst.fold_peek.visible = false;
            hide_native_window(&format!("pin_fold_{pin_id}"), inst.fold_peek.hwnd_raw);
            let _ = sync_pin_main_window(inst, false);
            if inst.translate_bar.visible {
                let _ = sync_pin_translate_bar_window(inst);
            }
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn update_pin_fold_peek_hover(pin_id: u64, hovering: bool) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if !inst.collapsed {
            if inst.fold_peek.visible {
                inst.fold_peek.visible = false;
                let _ = sync_pin_fold_peek_window(inst);
            }
            return;
        }
        let now = now_epoch_ms();
        if hovering {
            if inst.fold_hover_since_ms == 0 {
                inst.fold_hover_since_ms = now;
            }
            if now.saturating_sub(inst.fold_hover_since_ms) >= 120 && !inst.fold_peek.visible {
                inst.fold_peek.visible = true;
                let _ = sync_pin_fold_peek_window(inst);
            }
        } else {
            inst.fold_hover_since_ms = 0;
            if inst.fold_peek.visible {
                inst.fold_peek.visible = false;
                let _ = sync_pin_fold_peek_window(inst);
            }
        }
    }
}

pub fn toggle_pin_click_through(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.click_through = !inst.click_through;
        destroy_pin_host_windows(inst);
        inst.hwnd_raw = 0;
        let _ = sync_pin_main_window(inst, false);
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn toggle_pin_translate_bar(pin_id: u64) {
    let should_start = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        inst.translate_bar.visible = !inst.translate_bar.visible;
        let vis = inst.translate_bar.visible;
        let _ = sync_pin_translate_bar_window(inst);
        vis && inst.translate_state.translated_lines.is_empty() && !inst.translate_state.pending
    };
    if should_start {
        start_pin_inplace_translate(pin_id, None);
    }
}

pub fn set_pin_opacity(pin_id: u64, opacity: f32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.opacity = opacity.clamp(0.1, 1.0);
        let _ = sync_pin_main_window(inst, true);
        sync_pin_metadata_throttled(inst, false);
    }
}

pub fn set_pin_zoom(pin_id: u64, zoom_scale: f32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.zoom_scale = zoom_scale.clamp(0.15, 10.0);
        let nw = ((inst.base_width as f32) * inst.zoom_scale)
            .round()
            .max(32.0) as i32;
        let nh = ((inst.base_height as f32) * inst.zoom_scale)
            .round()
            .max(32.0) as i32;
        inst.rect = RectI::from_xywh(inst.rect.left, inst.rect.top, nw, nh);
        let _ = sync_pin_main_window(inst, false);
        sync_pin_metadata_throttled(inst, true);
    }
}

/// 响应 P1 下发的 `pin.setNote`（剪贴板 -> 贴图反向同步），仅静默刷新本地备注字幕条，避免重复回传与无谓 BGRA SHM 重传。
pub fn set_pin_note(pin_id: u64, note: String) {
    apply_pin_note_internal(pin_id, note, false);
}

pub fn copy_pin_image_to_clipboard(pin_id: u64) -> bool {
    let img = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .map(|inst| inst.active_render_image())
    };
    if let Some(i) = img {
        return write_image_to_clipboard_dib(&i);
    }
    false
}

pub fn copy_pin_ocr_or_image(pin_id: u64) -> bool {
    let (sel_text, img) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            return false;
        };
        (inst.ocr_selected_text.clone(), inst.active_render_image())
    };
    if !sel_text.is_empty() {
        write_unicode_text_to_clipboard(&sel_text)
    } else {
        write_image_to_clipboard_dib(&img)
    }
}

pub fn save_pin_image_to_disk(pin_id: u64) -> Result<std::path::PathBuf, String> {
    let (img, note) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        (inst.active_render_image(), inst.note_caption.caption.clone())
    };
    let dir = resolve_capture_save_dir();
    let _ = std::fs::create_dir_all(&dir);
    let sanitized = PinFileNamingPolicy::sanitize_note_for_filename(&note);
    let stem = if sanitized.is_empty() {
        format!("pin_{}", now_epoch_ms())
    } else {
        sanitized
    };
    let path = PinFileNamingPolicy::build_unique_path_in_dir(&dir, &stem, "png");
    let png_bytes = t3k_capture_markup::encode_image_png_bytes(&img, png::Compression::Fast)?;
    t3k_system::fs_atomic::atomic_write_bytes(&path, &png_bytes, false)
        .map_err(|e| e.to_string())?;
    Ok(path)
}

#[allow(dead_code)]
pub fn export_pin_via_ole_or_copy(pin_id: u64) {
    let _ = copy_pin_image_to_clipboard(pin_id);
    let _ = start_pin_ole_drag_via_worker(pin_id, "png");
}

// ── 贴图内 OCR 框选与原位翻译 / 文字替换 ──────────────────────────────────────

pub fn toggle_pin_ocr_mode(pin_id: u64) {
    let spawn_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.collapsed {
            return;
        }
        inst.ocr_selection_mode = !inst.ocr_selection_mode;
        inst.text_replace_mode = false;
        if !inst.ocr_selection_mode {
            inst.ocr_drag_start = None;
            inst.ocr_drag_end = None;
            inst.ocr_selected_rects.clear();
            inst.ocr_selected_text.clear();
            let _ = sync_pin_main_window(inst, false);
            None
        } else if inst.ocr_lines.is_empty() && !inst.ocr_loading {
            inst.ocr_loading = true;
            let _ = sync_pin_main_window(inst, false);
            Some((inst.active_render_image(), inst.hwnd_raw))
        } else {
            let _ = sync_pin_main_window(inst, false);
            None
        }
    };

    if let Some((img, hwnd_raw)) = spawn_info {
        std::thread::spawn(move || {
            let res = run_ocr_line_boxes(&img, "auto");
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
    }
}

pub fn update_pin_ocr_drag_selection(pin_id: u64, start_client: (i32, i32), cur_client: (i32, i32)) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if !inst.ocr_selection_mode {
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
    let _ = sync_pin_main_window(inst, true);
}

pub fn start_pin_inplace_translate(pin_id: u64, target_lang_override: Option<String>) {
    let info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if let Some(ref lang) = target_lang_override {
            inst.translate_bar.target_lang = lang.clone();
            inst.translate_state.target_lang = lang.clone();
        }
        inst.translate_state.pending = true;
        inst.translate_state.last_error = None;
        inst.translate_bar.visible = true;
        let _ = sync_pin_translate_bar_window(inst);
        (
            inst.image.clone(),
            inst.translate_bar.target_lang.clone(),
            inst.hwnd_raw,
        )
    };

    let (img, target_lang, hwnd_raw) = info;
    spawn_inplace_translate_async(
        img,
        target_lang,
        None,
        hwnd_raw,
        WM_APP_PIN_TRANSLATE_DONE,
        move |res| {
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
        },
    );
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
        let _ = sync_pin_main_window(inst, false);
        let _ = sync_pin_translate_bar_window(inst);
        sync_pin_metadata_throttled(inst, true);
    }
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
        let _ = sync_pin_translate_bar_window(inst);
        let _ = sync_pin_main_window(inst, false);
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn start_pin_text_replace(pin_id: u64) {
    let spawn_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        inst.text_replace_mode = !inst.text_replace_mode;
        inst.ocr_selection_mode = false;
        if inst.text_replace_mode && inst.ocr_lines.is_empty() && !inst.ocr_loading {
            inst.ocr_loading = true;
            let _ = sync_pin_main_window(inst, false);
            Some((inst.active_render_image(), inst.hwnd_raw))
        } else {
            inst.text_replace_state.line_boxes = inst.ocr_lines.clone();
            let _ = sync_pin_main_window(inst, false);
            None
        }
    };

    if let Some((img, hwnd_raw)) = spawn_info {
        std::thread::spawn(move || {
            let res = run_ocr_line_boxes(&img, "auto");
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
}

#[allow(dead_code)]
pub fn apply_pin_text_replace_on_line(
    pin_id: u64,
    line_idx: usize,
    new_text: &str,
) -> Result<(), String> {
    let (img, box_item) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        let item = inst
            .text_replace_state
            .line_boxes
            .get(line_idx)
            .or_else(|| inst.ocr_lines.get(line_idx))
            .cloned()
            .ok_or_else(|| "text replace line box out of range".to_string())?;
        (inst.image.clone(), item)
    };
    let (_elem, updated_img) =
        run_text_replace_apply(&img, &box_item, new_text, TextReplaceBgMode::Auto)?;
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.image = updated_img;
        inst.rebuild_transformed_cache();
        inst.ocr_lines.clear();
        inst.text_replace_mode = false;
        inst.text_replace_state.active_index = None;
        let _ = sync_pin_main_window(inst, false);
        notify_host_upsert_pin_bgra(inst);
        sync_pin_metadata_throttled(inst, true);
    }
    Ok(())
}

// ── 贴图分组管理栏 (`PinGroupBarOverlay`) 协同动作 ────────────────────────────

pub fn assign_pin_to_group(pin_id: u64, group_id: i32) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let gid_str = if group_id <= 0 {
            String::new()
        } else {
            group_id.to_string()
        };
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.group_id = gid_str;
            let _ = sync_pin_main_window(inst, false);
            sync_pin_metadata_throttled(inst, true);
        }
        if group_id > 0 && reg.global_group_bar.mode == PinGroupBarDisplayMode::Off {
            reg.global_group_bar.mode = PinGroupBarDisplayMode::Always;
        }
    }
    refresh_global_group_bar_window();
}

pub fn create_new_group_and_assign(pin_id: u64) -> i32 {
    let next_gid = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let mut used = std::collections::HashSet::new();
        for inst in reg.instances.values() {
            if let Ok(g) = inst.group_id.parse::<i32>()
                && g > 0
            {
                used.insert(g);
            }
        }
        (1..=32).find(|g| !used.contains(g)).unwrap_or(1)
    };
    assign_pin_to_group(pin_id, next_gid);
    next_gid
}

pub fn set_global_group_filter(filter: i32) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.active_filter = filter;
        reg.group_manager.active_filter = filter;
        for inst in reg.instances.values_mut() {
            let matches = if filter == -1 {
                true
            } else if filter == 0 {
                inst.group_id.trim().is_empty() || inst.group_id == "0"
            } else {
                inst.group_id == filter.to_string()
            };
            inst.all_hidden = !matches;
            if matches {
                let _ = sync_pin_main_window(inst, true);
            } else {
                hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
                hide_native_window(&format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
                hide_native_window(&format!("pin_bar_{}", inst.pin_id), inst.floating_bar.hwnd_raw);
                hide_native_window(&format!("pin_border_{}", inst.pin_id), inst.border_chrome.hwnd_raw);
                hide_native_window(&format!("pin_tr_{}", inst.pin_id), inst.translate_bar.hwnd_raw);
                hide_native_window(&format!("pin_fold_{}", inst.pin_id), inst.fold_peek.hwnd_raw);
            }
        }
    }
    refresh_global_group_bar_window();
}

#[allow(dead_code)]
pub fn set_global_group_bar_mode(mode: PinGroupBarDisplayMode) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.mode = mode;
    }
    refresh_global_group_bar_window();
}

pub fn rename_pin_group(group_id: i32, new_name: String) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let trimmed = new_name.trim().to_string();
        let val = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        let _ = reg.group_manager.set_group_name(group_id, val);
    }
    refresh_global_group_bar_window();
}

pub fn dissolve_pin_group(group_id: i32) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let target = group_id.to_string();
        for inst in reg.instances.values_mut() {
            if inst.group_id == target {
                inst.group_id.clear();
                inst.all_hidden = false;
                let _ = sync_pin_main_window(inst, true);
                sync_pin_metadata_throttled(inst, true);
            }
        }
        if reg.global_group_bar.active_filter == group_id {
            reg.global_group_bar.active_filter = -1;
            reg.group_manager.active_filter = -1;
        }
        let _ = reg.group_manager.set_group_name(group_id, None);
    }
    refresh_global_group_bar_window();
}

#[allow(dead_code)]
pub fn close_group_pins(group_id: i32) {
    let ids: Vec<u64> = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let target = group_id.to_string();
        reg.instances
            .iter()
            .filter(|(_, inst)| inst.group_id == target)
            .map(|(id, _)| *id)
            .collect()
    };
    for id in ids {
        let _ = close_pin_window(id);
    }
}

pub fn close_other_pins_action(keep_pin_id: u64) {
    close_other_pins(keep_pin_id);
}

pub fn nudge_pin_position(pin_id: u64, dx: i32, dy: i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.locked {
            return;
        }
        inst.rect = RectI::from_xywh(
            inst.rect.left + dx,
            inst.rect.top + dy,
            inst.rect.width().max(1),
            inst.rect.height().max(1),
        );
        if inst.collapsed && (dx != 0 || dy != 0) {
            inst.fold_capsule_moved = true;
        }
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible && !inst.collapsed {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible && !inst.note_popup.open && !inst.collapsed {
            let _ = sync_pin_floating_bar(inst);
        }
        if inst.translate_bar.visible && !inst.collapsed {
            let _ = sync_pin_translate_bar_window(inst);
        }
        if inst.note_caption.visible
            && !inst.note_caption.caption.trim().is_empty()
            && !inst.collapsed
        {
            let _ = sync_pin_note_caption_window_fast(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn adjust_pin_zoom_by_factor(pin_id: u64, factor: f32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.locked || inst.collapsed {
            return;
        }
        let next = (inst.zoom_scale * factor).clamp(0.15, 10.0);
        inst.zoom_scale = next;
        let nw = ((inst.base_width as f32) * next).round().max(40.0) as i32;
        let nh = ((inst.base_height as f32) * next).round().max(40.0) as i32;
        let cx = inst.rect.left + inst.rect.width() / 2;
        let cy = inst.rect.top + inst.rect.height() / 2;
        inst.rect = RectI::from_xywh(cx - nw / 2, cy - nh / 2, nw, nh);
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible && !inst.note_popup.open {
            let _ = sync_pin_floating_bar(inst);
        }
        if inst.translate_bar.visible {
            let _ = sync_pin_translate_bar_window(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn adjust_pin_opacity_by_delta(pin_id: u64, delta: f32) {
    let cur = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id).map(|i| i.opacity)
    };
    if let Some(op) = cur {
        set_pin_opacity(pin_id, op + delta);
    }
}

pub fn toggle_pin_border_chrome(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.border_chrome.visible = !inst.border_chrome.visible;
        let _ = sync_pin_border_chrome(inst);
    }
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
        let _ = sync_pin_main_window(inst, false);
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

pub fn auto_group_ungrouped_pins(pin_id: u64) {
    let ungrouped: Vec<u64> = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .iter()
            .filter(|(_, inst)| inst.group_id.trim().is_empty() || inst.group_id == "0")
            .map(|(id, _)| *id)
            .collect()
    };
    if ungrouped.is_empty() {
        return;
    }
    let gid = create_new_group_and_assign(if ungrouped.contains(&pin_id) {
        pin_id
    } else {
        ungrouped[0]
    });
    for id in ungrouped {
        assign_pin_to_group(id, gid);
    }
}

pub fn undo_pin_markup(pin_id: u64) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.undoMarkup", serde_json::json!({ "pinId": pin_id }));
    }
}

pub fn redo_pin_markup(pin_id: u64) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.redoMarkup", serde_json::json!({ "pinId": pin_id }));
    }
}

pub fn paste_pin_history_or_clipboard(pin_id: u64) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.pasteHistoryOrClipboard", serde_json::json!({ "pinId": pin_id }));
    }
}

pub fn navigate_pin_history(pin_id: u64, delta: i32) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "pin.historyStep",
            serde_json::json!({ "pinId": pin_id, "delta": delta }),
        );
    }
}

pub fn annotate_pin_selected_text(pin_id: u64, style_kind: &str) {
    let text = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .map(|i| i.ocr_selected_text.clone())
            .unwrap_or_default()
    };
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

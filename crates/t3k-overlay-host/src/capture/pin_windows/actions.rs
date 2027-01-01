//! 贴图家族全量交互动作协调器 (`pin_windows/actions.rs`)。
//!
//! 涵盖：拖拽磁吸 (`Alt` 禁用)、滚轮缩放/`Alt` 1% 精细缩放 (零激活/零舞台 + 定时过期 HUD)、
//! `Ctrl+滚轮` 透明度、旋转/翻转/灰度/反色、显著性折叠与 >120ms 偷窥窗、
//! 边框 4 风格与纯无边一键切换 (`B`)、悬浮栏悬停显隐与安全走廊延迟收起、
//! 鼠标穿透真实同步 `WS_EX_TRANSPARENT` + 光标下切换/全部解除防锁死、
//! 备注编辑、非模态二次标注 (`E`)、分组过滤/重命名（严守默认 `Off` 与 `AutoPeek` 行为）。

use std::ffi::c_void;

use t3k_capture_markup::{MarkupElement, MarkupRasterizer, PointI};
use t3k_capture_pin::{
    PinAutoFitPolicy, PinBorderStyle, PinBorderVisualFlags, PinDoubleClickAction,
    PinFoldSaliencyOptions, PinFoldThumbnailPolicy, PinMiddleClickAction, PinSnapPolicy,
    PinToolbarTriggerMode, PinZoomAnchorMode, PinZoomPolicy, apply_image_transforms_bgra,
    compute_pin_post_reedit_rect, compute_pin_reedit_canvas_geometry, compute_smart_fold_crop_plan,
    is_point_in_safe_hover_corridor, toggle_pin_borderless_pure_state,
};
use t3k_graphics::{ImageBuf, RectI};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HWND_NOTOPMOST, HWND_TOP,
    HWND_TOPMOST, IsWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

pub use super::edit_and_ocr::{
    adjust_pin_text_replace_font_delta, annotate_pin_selected_text, apply_pin_text_replace_on_line,
    begin_pin_text_replace_edit_at_client_pt, cancel_pin_text_replace,
    commit_active_pin_text_replace, consume_pending_pin_ocr, consume_pending_pin_translate,
    copy_all_pin_ocr_text, copy_pin_translated_text, cycle_pin_text_replace_bg_mode,
    cycle_pin_text_replace_weight, ensure_pin_live_ocr_async, hide_pin_translate_bar,
    hit_test_pin_ocr_block_at_client_pt, merge_all_pins_to_collage, navigate_pin_history,
    paste_pin_history_or_clipboard, redo_pin_markup, select_all_pin_ocr_text,
    select_pin_ocr_word_at_client_pt, set_pin_ocr_script_mode, set_pin_translate_mode,
    start_pin_inplace_translate, start_pin_inplace_translate_with_script, start_pin_text_replace,
    toggle_pin_ocr_mode, toggle_pin_translation_overlay, undo_pin_markup,
    update_pin_ocr_drag_selection,
};
use super::ledger_sync::{notify_host_upsert_pin_bgra, sync_pin_metadata_throttled};
use super::wheel_zoom::{handle_pin_zoom_wheel_at, stop_pin_zoom_session};
use super::{
    PinGroupBarDisplayMode, PinHideBatch, PinHostInstance, close_other_pins, close_pin_window,
    pin_registry, query_work_area_for_rect, save_pin_sidecar_if_enabled, start_pin_ole_file_drag,
};
use crate::capture::pin_window_native::{
    activate_pin_note_popup_window, arm_pin_hover_bridge_timer, arm_pin_hud_expire_timer,
    context_menu::sync_pin_context_menu_with_counts, mark_pin_note_popup_closed,
    prepare_pin_note_popup_window, refresh_global_group_bar_window, sync_pin_border_chrome,
    sync_pin_floating_bar, sync_pin_fold_peek_window, sync_pin_main_window,
    sync_pin_note_caption_window, sync_pin_note_caption_window_fast, sync_pin_translate_bar_window,
    trigger_global_group_bar_transient_peek, write_unicode_text_to_clipboard,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    compute_effective_ui_scale_for_point, hide_native_window, now_epoch_ms,
    query_primary_work_area, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::toast_and_queue::global_toast_overlay;

pub const WM_APP_PIN_OCR_DONE: u32 = 0x8000 + 0x241;
pub const WM_APP_PIN_TRANSLATE_DONE: u32 = 0x8000 + 0x242;
#[allow(dead_code)]
pub const WM_APP_PIN_TEXT_REPLACE_OCR_DONE: u32 = 0x8000 + 0x243;

const HOVER_LEAVE_GRACE_MS: u64 = 180;

/// 弹出轻量化贴图状态 Toast（测试态不抢焦，运行态呈现原生微晶 Toast 并同步宿主）。
pub(crate) fn show_pin_toast(msg: &str) {
    if msg.trim().is_empty() {
        return;
    }
    if !cfg!(test) {
        let mut pt = POINT::default();
        let wa = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1))
        } else {
            query_primary_work_area()
        };
        if let Ok(mut toast) = global_toast_overlay().try_lock() {
            let _ = toast.show(msg, wa);
        }
    }
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global()
            .notify_host("pin.toast", serde_json::json!({ "text": msg }));
    }
}

/// 在贴图上展示带 Win32 自动过期隐藏定时器的瞬态微晶 HUD（绝不永久残留在画面上）。
pub(crate) fn show_pin_hud(inst: &mut PinHostInstance, text: String, duration_ms: u32) {
    let dur = duration_ms.clamp(350, 4000);
    inst.zoom_hud_text = text;
    inst.zoom_hud_until_ms = now_epoch_ms().saturating_add(dur as u64);
    arm_pin_hud_expire_timer(inst.hwnd_raw, dur);
}

/// 定时到期时清除已过期 HUD 并刷新主贴图窗（供 `WM_TIMER` 与单元测试调用）。
pub fn expire_pin_hud_if_due(pin_id: u64) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    if inst.zoom_hud_until_ms == 0 || inst.zoom_hud_text.is_empty() {
        return false;
    }
    if now_epoch_ms() >= inst.zoom_hud_until_ms {
        inst.zoom_hud_text.clear();
        inst.zoom_hud_until_ms = 0;
        inst.color_pick_swatch = None;
        let _ = sync_pin_main_window(inst, true);
        return true;
    }
    false
}

/// 贴图左键点击聚焦（严守 1:1 Click 触发模式：Click 模式下由干净单击松手双向切换显隐，绝不在此强制置 true）。
pub fn handle_pin_click_action(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let seq = reg.next_active_seq();
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.last_active_seq = seq;
        inst.border_chrome.focused = true;
        if !inst.note_popup.open && !inst.collapsed && !inst.click_through && !inst.crop_mode {
            inst.border_chrome.visible =
                inst.border_chrome.show_border || inst.border_chrome.show_shadow;
            if matches!(inst.toolbar_trigger_mode, PinToolbarTriggerMode::Hover) {
                inst.floating_bar.visible = true;
                inst.floating_bar.mode = inst.resolve_floating_bar_mode();
                inst.floating_bar.hover_outside_since_ms = 0;
                let _ = sync_pin_floating_bar(inst);
                arm_pin_hover_bridge_timer(inst.hwnd_raw);
            }
            let _ = sync_pin_border_chrome(inst);
        }
    }
}

/// Click 模式下单击贴图空白画布松手时双向切换悬浮操作栏显隐（1:1 对齐 `PinCanvasClickReleaseAction::ToggleClickToolbar`）。
pub fn toggle_pin_click_toolbar(pin_id: u64) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    if inst.collapsed || inst.click_through || inst.note_popup.open || inst.crop_mode {
        return false;
    }
    let next_vis = !inst.click_toolbar_pinned;
    inst.click_toolbar_pinned = next_vis;
    inst.floating_bar.visible = next_vis;
    inst.floating_bar.sticky = next_vis;
    inst.floating_bar.hover_outside_since_ms = 0;
    if next_vis {
        inst.floating_bar.mode = inst.resolve_floating_bar_mode();
    } else {
        inst.floating_bar.hover_index = None;
    }
    let _ = sync_pin_floating_bar(inst);
    next_vis
}

/// 失焦或进入模态编辑时收起 Click 模式钉住的常规悬浮工具栏。
pub fn dismiss_pin_click_toolbar(pin_id: u64) {
    let hide_bar_raw = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.click_toolbar_pinned {
            inst.click_toolbar_pinned = false;
            if !inst.ocr_selection_mode && !inst.text_replace_mode {
                inst.floating_bar.visible = false;
                inst.floating_bar.sticky = false;
                inst.floating_bar.hover_index = None;
                inst.floating_bar.hwnd_raw
            } else {
                0
            }
        } else {
            0
        }
    };
    if hide_bar_raw != 0 {
        hide_native_window(&format!("pin_bar_{pin_id}"), hide_bar_raw);
    }
}

/// 鼠标移入贴图：按 `PinToolbarTriggerMode` 自动显现悬浮工具栏、边框悬停高光与已翻译贴图的翻译控制条。
pub fn handle_pin_hover_enter(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.collapsed || inst.click_through || inst.all_hidden || inst.note_popup.open {
        return;
    }
    let mut need_border = false;
    if !inst.border_chrome.hovered {
        inst.border_chrome.hovered = true;
        need_border = inst.border_chrome.show_border || inst.border_chrome.show_shadow;
    }
    inst.floating_bar.hover_outside_since_ms = 0;
    inst.translate_bar.hover_outside_since_ms = 0;

    if matches!(inst.toolbar_trigger_mode, PinToolbarTriggerMode::Hover)
        && !inst.floating_bar.visible
    {
        inst.floating_bar.visible = true;
        inst.floating_bar.mode = inst.resolve_floating_bar_mode();
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.has_translation_result()
        && !inst.translate_bar.visible
        && !inst.ocr_selection_mode
        && !inst.text_replace_mode
    {
        inst.translate_bar.visible = true;
        let _ = sync_pin_translate_bar_window(inst);
    }
    if need_border {
        inst.border_chrome.visible = true;
        let _ = sync_pin_border_chrome(inst);
    }
    arm_pin_hover_bridge_timer(inst.hwnd_raw);
}

/// 悬停桥接走廊定时巡检：光标在安全走廊内持续续期，移出超过 `180ms` 自动隐藏非 sticky 悬浮栏与翻译条。
/// 返回 `true` 表示仍在等待或保持悬停，返回 `false` 表示已安全收起可关闭定时器。
pub fn tick_pin_hover_bridge(pin_id: u64, cursor: (i32, i32)) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    if inst.all_hidden || inst.collapsed {
        return false;
    }
    // 右键菜单打开、原位改字编辑中、选字工坊 sticky 态均暂停自动隐藏
    if inst.context_menu.visible || inst.note_popup.open || inst.floating_bar.sticky {
        inst.floating_bar.hover_outside_since_ms = 0;
        return true;
    }

    let ui_scale =
        compute_effective_ui_scale_for_point((inst.rect.left, inst.rect.top)).clamp(1.0, 2.5);
    let inside_bar_corridor = if inst.floating_bar.visible {
        is_point_in_safe_hover_corridor(
            inst.rect,
            inst.floating_bar.anchor_rect,
            (inst.floating_bar.win_rect != inst.floating_bar.anchor_rect)
                .then_some(inst.floating_bar.win_rect),
            cursor,
            ui_scale,
        )
    } else {
        is_point_in_safe_hover_corridor(inst.rect, inst.rect, None, cursor, ui_scale)
    };
    let inside_tr_corridor = inst.translate_bar.visible
        && is_point_in_safe_hover_corridor(
            inst.rect,
            inst.translate_bar.rect,
            None,
            cursor,
            ui_scale,
        );

    if inside_bar_corridor || inside_tr_corridor {
        inst.floating_bar.hover_outside_since_ms = 0;
        inst.translate_bar.hover_outside_since_ms = 0;
        return inst.floating_bar.visible || inst.translate_bar.visible || inst.border_chrome.hovered;
    }

    let now = now_epoch_ms();
    if inst.floating_bar.hover_outside_since_ms == 0 {
        inst.floating_bar.hover_outside_since_ms = now;
        return true;
    }
    if now.saturating_sub(inst.floating_bar.hover_outside_since_ms) < HOVER_LEAVE_GRACE_MS {
        return true;
    }

    // 超时安全收起
    inst.floating_bar.hover_outside_since_ms = 0;
    if inst.floating_bar.visible && !inst.floating_bar.sticky {
        inst.floating_bar.visible = false;
        inst.floating_bar.hover_index = None;
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.translate_bar.visible && !inst.translate_state.pending && inst.has_translation_result()
    {
        inst.translate_bar.visible = false;
        inst.translate_bar.hovered_button = None;
        let _ = sync_pin_translate_bar_window(inst);
    }
    if inst.border_chrome.hovered {
        inst.border_chrome.hovered = false;
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
    }
    false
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

#[allow(dead_code)]
pub fn handle_pin_opacity_wheel(pin_id: u64, delta: i16) {
    handle_pin_opacity_wheel_fine(pin_id, delta, false);
}

pub fn handle_pin_opacity_wheel_fine(pin_id: u64, delta: i16, fine: bool) {
    stop_pin_zoom_session(pin_id, true, false);
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.opacity = PinZoomPolicy::compute_wheel_opacity_target(inst.opacity, delta as i32, fine);
        let pct = (inst.opacity * 100.0).round() as i32;
        let lbl = OverlayI18n::global().tr("透明度", "Opacity");
        show_pin_hud(inst, format!("{lbl} {pct}%"), 800);
        let _ = sync_pin_main_window(inst, true);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        sync_pin_metadata_throttled(inst, false);
    }
}

fn resync_pin_after_transform(
    inst: &mut PinHostInstance,
    geometry_changed: bool,
    hide_batch: &mut PinHideBatch,
) {
    let was_collapsed = inst.collapsed;
    let anchor_rect = if geometry_changed && was_collapsed && !inst.fold_capsule_moved {
        inst.unfolded_rect.unwrap_or(inst.rect)
    } else {
        inst.rect
    };
    if geometry_changed {
        if was_collapsed {
            inst.collapsed = false;
            inst.fold_hover_since_ms = 0;
            inst.fold_peek.visible = false;
            inst.unfolded_rect = None;
            inst.fold_crop_plan = None;
            inst.border_chrome.visible =
                inst.border_chrome.show_border || inst.border_chrome.show_shadow;
            hide_batch.push(
                format!("pin_fold_{}", inst.pin_id),
                inst.fold_peek.hwnd_raw,
            );
        }
        // 旋转/翻转会改变像素坐标系，立即清空过期 OCR 行与划选框状态
        inst.ocr_lines.clear();
        inst.ocr_selected_rects.clear();
        inst.ocr_selected_text.clear();
        inst.ocr_drag_start = None;
        inst.ocr_drag_end = None;
        inst.ocr_selection_mode = false;
        inst.live_ocr_auto_triggered = false;
    }

    inst.ensure_hot_image_materialized();
    inst.rebuild_transformed_cache();
    if !inst.collapsed {
        let new_w = ((inst.base_width as f32) * inst.zoom_scale)
            .round()
            .max(40.0) as i32;
        let new_h = ((inst.base_height as f32) * inst.zoom_scale)
            .round()
            .max(40.0) as i32;
        let cx = anchor_rect.left + anchor_rect.width() / 2;
        let cy = anchor_rect.top + anchor_rect.height() / 2;
        inst.rect = RectI::from_xywh(cx - new_w / 2, cy - new_h / 2, new_w, new_h);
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
    sync_pin_metadata_throttled(inst, true);
}

pub fn rotate_pin_cw(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.rotation_deg = (inst.rotation_deg + 90).rem_euclid(360);
            resync_pin_after_transform(inst, true, &mut hide_batch);
        }
    }
    hide_batch.execute_unlocked();
}

pub fn rotate_pin_ccw(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.rotation_deg = (inst.rotation_deg + 270).rem_euclid(360);
            resync_pin_after_transform(inst, true, &mut hide_batch);
        }
    }
    hide_batch.execute_unlocked();
}

pub fn flip_pin_horizontal(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.flip_h = !inst.flip_h;
            resync_pin_after_transform(inst, true, &mut hide_batch);
        }
    }
    hide_batch.execute_unlocked();
}

pub fn flip_pin_vertical(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.flip_v = !inst.flip_v;
            resync_pin_after_transform(inst, true, &mut hide_batch);
        }
    }
    hide_batch.execute_unlocked();
}

pub fn toggle_pin_grayscale(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.grayscale = !inst.grayscale;
            resync_pin_after_transform(inst, false, &mut hide_batch);
        }
    }
    hide_batch.execute_unlocked();
}

pub fn toggle_pin_invert(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.inverted = !inst.inverted;
            resync_pin_after_transform(inst, false, &mut hide_batch);
        }
    }
    hide_batch.execute_unlocked();
}

/// 暂停或继续动图贴图播放 (`Space` 键与右键菜单入口)。
pub fn toggle_pin_gif_playback(pin_id: u64) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    let Some(ref mut sched) = inst.gif_scheduler else {
        return false;
    };
    let next = !sched.is_playing();
    sched.set_playing(next);
    let hud = if next {
        OverlayI18n::global().tr("继续播放", "Playing")
    } else {
        OverlayI18n::global().tr("已暂停", "Paused")
    };
    show_pin_hud(inst, hud, 900);
    let _ = sync_pin_main_window(inst, true);
    if inst.floating_bar.visible {
        let _ = sync_pin_floating_bar(inst);
    }
    true
}

pub fn reset_pin_scale(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, false);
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
        show_pin_hud(inst, "100%".to_string(), 800);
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
    stop_pin_zoom_session(pin_id, false, false);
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
        show_pin_hud(inst, format!("{}%", (fit * 100.0).round() as i32), 900);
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
    let prepared = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get_mut(&pin_id).and_then(|inst| {
            inst.note_popup.draft_text = inst.note_caption.caption.clone();
            prepare_pin_note_popup_window(inst).ok()
        })
    };
    if let Some((hwnd_raw, edit_raw, hide_bar_raw)) = prepared {
        activate_pin_note_popup_window(pin_id, hwnd_raw, edit_raw, hide_bar_raw);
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

    // 贴图本地无损二次标注上下文（记录进入编辑时的缩放倍率与 1:1 画布基准，供回写零裁切还原）
/// 贴图进入非模态二次编辑时暂存的坐标系上下文。
#[derive(Debug, Clone, Copy)]
pub struct PinPendingReeditContext {
    pub original_pin_rect: RectI,
    pub original_zoom_scale: f32,
    pub base_canvas_rect: RectI,
    pub had_geometric_transform: bool,
    pub requires_long_canvas: bool,
}

/// 供 1B `wire-capture-core` / 非模态编辑器消费的贴图无损二次编辑载荷（1:1 对齐 `main:PinWindowInlineAnnotate.cpp:47-72`）。
#[derive(Debug, Clone)]
pub struct PinReeditPayload {
    pub pin_id: u64,
    /// 未压平矢量、未烘焙灰度/反色、未烘焙原位译图的 1:1 干净底图。
    pub clean_base_image: ImageBuf,
    /// 完整可编辑矢量图层列表。
    pub markup_elements: Vec<MarkupElement>,
    /// 1:1 原始像素尺寸对应的编辑画布基准矩形（居中锚定贴图中心，彻底与 `zoom_scale` 解耦）。
    pub base_canvas_rect: RectI,
    /// 编辑前的贴图屏幕矩形。
    pub original_pin_rect: RectI,
    /// 编辑前的贴图缩放倍率。
    pub original_zoom_scale: f32,
    /// 是否超过所在单屏工作区（`true` 时应切入 1:1 可滚卷缩放长画布编辑）。
    pub requires_long_canvas: bool,
}

/// 准备贴图无损二次标注载荷：提取干净底图 + 可编辑矢量列表 + 1:1 真实画布几何映射并隐藏贴图窗口。
pub fn prepare_pin_reedit_payload(pin_id: u64) -> Option<PinReeditPayload> {
    stop_pin_zoom_session(pin_id, false, true);
    let need_unfold = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id).is_some_and(|i| i.collapsed)
    };
    if need_unfold {
        toggle_pin_fold(pin_id);
    }

    let (payload, hide_batch) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id)?;
        inst.ensure_hot_image_materialized();

        if inst.crop_mode {
            inst.crop_mode = false;
            inst.crop_dragging = false;
            inst.crop_client_start = None;
            inst.crop_client_end = None;
        }
        inst.ocr_selection_mode = false;
        inst.ocr_selected_rects.clear();
        inst.ocr_selected_text.clear();
        inst.text_replace_mode = false;
        inst.click_toolbar_pinned = false;
        inst.floating_bar.visible = false;
        inst.floating_bar.sticky = false;

        // 严格读取干净底图（未压平矢量、未烘焙反色/灰度滤镜、未烘焙原位译图！）
        let raw_clean_base = inst
            .clean_base_image
            .as_ref()
            .filter(|cb| cb.width() == inst.image.width() && cb.height() == inst.image.height())
            .cloned()
            .unwrap_or_else(|| inst.image.clone());
        let norm_rot = inst.rotation_deg.rem_euclid(360);
        let had_geom = norm_rot != 0 || inst.flip_h || inst.flip_v;
        let (clean_base_image, markup_elements) = if had_geom {
            // 仅应用纯几何旋转/翻转以匹配用户视觉朝向，绝不应用 grayscale / inverted！
            let oriented = apply_image_transforms_bgra(
                &raw_clean_base,
                norm_rot,
                inst.flip_h,
                inst.flip_v,
                false,
                false,
            )
            .unwrap_or(raw_clean_base);
            let oriented_composite = if !inst.markup_elements.is_empty() {
                apply_image_transforms_bgra(
                    &inst.image,
                    norm_rot,
                    inst.flip_h,
                    inst.flip_v,
                    false,
                    false,
                )
                .unwrap_or(oriented)
            } else {
                oriented
            };
            if inst.markup_elements.is_empty() {
                (oriented_composite, Vec::new())
            } else {
                // 若贴图曾旋转翻转且已有矢量，先保持视觉一致避免坐标错位
                (oriented_composite, Vec::new())
            }
        } else {
            (raw_clean_base, inst.markup_elements.clone())
        };

        let work = query_work_area_for_rect(inst.rect);
        let geo = compute_pin_reedit_canvas_geometry(
            inst.rect,
            clean_base_image.width().max(1) as i32,
            clean_base_image.height().max(1) as i32,
            work,
        );

        inst.pending_reedit_ctx = Some(PinPendingReeditContext {
            original_pin_rect: inst.rect,
            original_zoom_scale: inst.zoom_scale,
            base_canvas_rect: geo.base_canvas_rect,
            had_geometric_transform: had_geom,
            requires_long_canvas: geo.requires_long_canvas,
        });

        inst.all_hidden = true;
        // 严禁在持有 pin_registry 锁期间调用 ShowWindow(SW_HIDE)！
        // 先在锁内采集全部待隐藏句柄，drop(reg) 后再统一执行，彻底杜绝前台贴图 WM_KILLFOCUS 同线程自死锁。
        let mut hide_batch = PinHideBatch::default();
        hide_batch.push_pin_aux(inst);
        hide_batch.push_pin_main(inst);

        let payload = PinReeditPayload {
            pin_id,
            clean_base_image,
            markup_elements,
            base_canvas_rect: geo.base_canvas_rect,
            original_pin_rect: inst.rect,
            original_zoom_scale: inst.zoom_scale,
            requires_long_canvas: geo.requires_long_canvas,
        };
        (payload, hide_batch)
    };
    hide_batch.execute_unlocked();

    Some(payload)
}

/// 1:1 复刻 `main:PinWindowOcr.cpp:1211-1294`：
/// 无损回写二次标注结果（完整保留 `clean_base_image` 与 `markup_elements`、保持正交滤镜/反色/原位译图切换能力、
/// 保持用户原有 `zoom_scale` 倍率与 1:1 原图尺寸不裁切，并同步落盘 `MarkupSidecar`）。
pub fn apply_edited_markup(
    pin_id: u64,
    clean_base: ImageBuf,
    composited: Option<ImageBuf>,
    elements: Vec<MarkupElement>,
    new_rect: Option<RectI>,
) -> bool {
    let sidecar_job = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return false;
        };
        let pending_ctx = inst.pending_reedit_ctx.take();
        inst.all_hidden = false;
        inst.collapsed = false;
        inst.push_edit_undo_snapshot();

        let old_w = inst.image.width();
        let old_h = inst.image.height();
        let new_w = clean_base.width().max(1);
        let new_h = clean_base.height().max(1);

        let final_composited = match composited {
            Some(c) if c.width() == new_w && c.height() == new_h => c,
            _ if elements.is_empty() => clean_base.clone(),
            _ => MarkupRasterizer::composite(&clean_base, &elements)
                .unwrap_or_else(|| clean_base.clone()),
        };

        inst.push_history_image(final_composited.clone());
        inst.image = final_composited.clone();
        inst.clean_base_image = Some(clean_base.clone());
        inst.markup_elements = elements.clone();
        inst.sync_hot_image_slot();

        if pending_ctx.is_some_and(|c| c.had_geometric_transform) {
            inst.rotation_deg = 0;
            inst.flip_h = false;
            inst.flip_v = false;
        }
        // 严守正交性：保留 grayscale / inverted 并在新合成图上重建滤镜缓存，随时可按 I / G 无损还原！
        inst.rebuild_transformed_cache();

        // 若画布尺寸发生变化（扩画布或裁切）则清理过期译图；同尺寸下保留原位译图切换能力 (Tab)！
        if new_w != old_w || new_h != old_h {
            inst.translate_state = Default::default();
            inst.translate_bar.showing_translation = false;
        }
        inst.ocr_lines.clear();
        inst.ocr_selected_rects.clear();
        inst.ocr_selected_text.clear();

        let prev_rect = pending_ctx
            .map(|c| c.original_pin_rect)
            .unwrap_or(inst.rect);
        let prev_scale = pending_ctx
            .map(|c| c.original_zoom_scale)
            .unwrap_or(inst.zoom_scale);
        let edit_base = pending_ctx
            .map(|c| c.base_canvas_rect)
            .unwrap_or_else(|| RectI::from_xywh(prev_rect.left, prev_rect.top, new_w as i32, new_h as i32));
        let work = query_work_area_for_rect(prev_rect);
        let (restored_rect, kept_scale) = compute_pin_post_reedit_rect(
            prev_rect,
            prev_scale,
            edit_base,
            new_rect,
            inst.base_width,
            inst.base_height,
            work,
        );
        inst.rect = restored_rect;
        inst.zoom_scale = kept_scale;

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
        notify_host_upsert_pin_bgra(inst);
        sync_pin_metadata_throttled(inst, true);

        let can_sidecar = !elements.is_empty() && !inst.grayscale && !inst.inverted;
        can_sidecar.then_some((final_composited, clean_base, elements))
    };

    if let Some((rendered, clean, elems)) = sidecar_job {
        let _ = save_pin_sidecar_if_enabled(&rendered, &clean, &elems);
    }
    true
}

/// 无损取消非模态贴图二次编辑，原样恢复贴图与附属窗口显示。
pub fn cancel_modeless_pin_edit(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.pending_reedit_ctx = None;
        inst.all_hidden = false;
        inst.collapsed = false;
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
    }
}

pub fn handle_pin_edit_shortcut(pin_id: u64) {
    // 单次调用 begin_modeless_pin_edit_from_pin_id（内部统一走一次 prepare_pin_reedit_payload），
    // 消除重复隐藏/二次 prepare 漏洞；若启动非模态编辑失败，立即回滚恢复原贴图绝不吞错卡死！
    if let Err(err) =
        crate::capture::live_window::begin_modeless_pin_edit_from_pin_id(pin_id, None, None)
    {
        t3k_logging::t3k_warn!("handle_pin_edit_shortcut(pin={pin_id}) failed: {err}");
        cancel_modeless_pin_edit(pin_id);
    }
}

/// 完成非模态二次标注兼容桥接入口：
/// - `updated_image == None` 时原样无损恢复；
/// - `updated_image == Some(img)` 时保持原有 `zoom_scale`、保留滤镜/反色正交性与同尺寸原位译图切换能力，不再破坏缩放倍率。
pub fn finish_modeless_pin_edit_with_rect(
    pin_id: u64,
    updated_image: Option<ImageBuf>,
    new_rect: Option<RectI>,
) {
    let Some(img) = updated_image else {
        cancel_modeless_pin_edit(pin_id);
        return;
    };
    let (preserved_clean, preserved_elements) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get(&pin_id) {
            let same_dim = inst
                .clean_base_image
                .as_ref()
                .is_some_and(|cb| cb.width() == img.width() && cb.height() == img.height());
            if same_dim {
                (inst.clean_base_image.clone(), inst.markup_elements.clone())
            } else {
                (None, Vec::new())
            }
        } else {
            return;
        }
    };
    let clean_base = preserved_clean.unwrap_or_else(|| img.clone());
    let _ = apply_edited_markup(pin_id, clean_base, Some(img), preserved_elements, new_rect);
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
        inst.context_menu.standalone_kind = super::PinSubmenuKind::None;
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

/// 锁内采集同池 Z-Order 变更指令，严格在 `drop(reg)` 释锁后再执行 `SetWindowPos`。
pub(crate) fn collect_pin_zorder_ops_locked(
    reg: &super::PinHostRegistry,
    raised_pin_id: Option<u64>,
) -> Vec<(usize, isize)> {
    let mut ops = Vec::new();
    let push_band = |ops: &mut Vec<(usize, isize)>, raw: usize, insert_after: HWND| {
        if raw != 0 {
            ops.push((raw, insert_after.0 as isize));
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
                push_band(&mut ops, inst.hwnd_raw, HWND_TOPMOST);
            } else {
                let ex = unsafe { GetWindowLongPtrW(owner, GWL_EXSTYLE) } as u32;
                if (ex & WS_EX_TOPMOST.0) == 0 {
                    push_band(&mut ops, inst.hwnd_raw, HWND_TOPMOST);
                }
            }
        } else {
            push_band(&mut ops, inst.hwnd_raw, HWND_NOTOPMOST);
            if is_raised {
                push_band(&mut ops, inst.hwnd_raw, HWND_TOP);
            }
        }
        if inst.border_chrome.visible && inst.border_chrome.hwnd_raw != 0 {
            if !inst.always_on_top {
                push_band(&mut ops, inst.border_chrome.hwnd_raw, HWND_NOTOPMOST);
            }
            push_band(&mut ops, inst.border_chrome.hwnd_raw, owner);
        }
        let aux_band = if inst.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        if inst.floating_bar.visible {
            push_band(&mut ops, inst.floating_bar.hwnd_raw, aux_band);
        }
        if inst.note_caption.visible {
            push_band(&mut ops, inst.note_caption.hwnd_raw, aux_band);
        }
        if inst.translate_bar.visible {
            push_band(&mut ops, inst.translate_bar.hwnd_raw, aux_band);
        }
        if inst.fold_peek.visible {
            push_band(&mut ops, inst.fold_peek.hwnd_raw, aux_band);
        }
        if inst.context_menu.visible {
            push_band(&mut ops, inst.context_menu.hwnd_raw, HWND_TOPMOST);
            if inst.context_menu.active_submenu.visible {
                push_band(&mut ops, inst.context_menu.submenu_hwnd_raw, HWND_TOPMOST);
            }
        }
    }
    ops
}

/// 1:1 复刻 `PinWindow::syncPinZOrderPool`：锁外批量执行同池 Z-Order `SetWindowPos`。
pub(crate) fn apply_pin_zorder_ops_unlocked(ops: &[(usize, isize)]) {
    for &(raw, insert_after_raw) in ops {
        if raw == 0 {
            continue;
        }
        let hw = HWND(raw as *mut c_void);
        if unsafe { IsWindow(Some(hw)).as_bool() } {
            unsafe {
                let _ = SetWindowPos(
                    hw,
                    Some(HWND(insert_after_raw as *mut c_void)),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

#[allow(dead_code)]
pub fn sync_pin_zorder_pool(raised_pin_id: Option<u64>) {
    let ops = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        collect_pin_zorder_ops_locked(&reg, raised_pin_id)
    };
    apply_pin_zorder_ops_unlocked(&ops);
}

/// 切换贴图始终置顶状态 (`P`)：真实切换 `HWND_TOPMOST` <-> `HWND_NOTOPMOST` 并协调同池 Z-Order。
pub fn toggle_pin_always_on_top(pin_id: u64) {
    let zorder_ops = {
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
            collect_pin_zorder_ops_locked(&reg, Some(pin_id))
        } else {
            Vec::new()
        }
    };
    apply_pin_zorder_ops_unlocked(&zorder_ops);
}

/// 仅锁定贴图拖动与滚轮缩放，严禁修改 `HWND_TOPMOST` Z-Order 状态。
pub fn toggle_pin_lock(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.locked = !inst.locked;
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible && !inst.note_popup.open {
            let _ = sync_pin_floating_bar(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

pub fn toggle_pin_fold(pin_id: u64) {
    stop_pin_zoom_session(pin_id, false, true);
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            let work = query_work_area_for_rect(inst.rect);
            let ui_scale =
                compute_effective_ui_scale_for_point((inst.rect.left, inst.rect.top))
                    .clamp(1.0, 3.0);

            if !inst.collapsed {
                inst.ensure_hot_image_materialized();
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

                hide_batch.push_pin_text_replace_edit(inst);
                hide_batch.push(format!("pin_border_{pin_id}"), inst.border_chrome.hwnd_raw);
                hide_batch.push(format!("pin_bar_{pin_id}"), inst.floating_bar.hwnd_raw);
                hide_batch.push(format!("pin_caption_{pin_id}"), inst.note_caption.hwnd_raw);
                hide_batch.push(format!("pin_tr_{pin_id}"), inst.translate_bar.hwnd_raw);
                hide_batch.push(format!("pin_fold_{pin_id}"), inst.fold_peek.hwnd_raw);
                let _ = sync_pin_main_window(inst, true);
            } else {
                inst.ensure_hot_image_materialized();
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
                inst.border_chrome.visible =
                    inst.border_chrome.show_border || inst.border_chrome.show_shadow;
                hide_batch.push(format!("pin_fold_{pin_id}"), inst.fold_peek.hwnd_raw);
                let _ = sync_pin_main_window(inst, false);
                if inst.border_chrome.visible {
                    let _ = sync_pin_border_chrome(inst);
                }
                if inst.translate_bar.visible {
                    let _ = sync_pin_translate_bar_window(inst);
                }
            }
            sync_pin_metadata_throttled(inst, true);
        }
        let _ = reg.enforce_memory_budget_locked();
    }
    hide_batch.execute_unlocked();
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
                inst.ensure_hot_image_materialized();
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

struct PinClickThroughWinOp {
    hwnd_raw: usize,
    always_on_top: bool,
    enable: bool,
}

fn apply_pin_click_through_win_ops_unlocked(ops: &[PinClickThroughWinOp]) {
    for op in ops {
        if op.hwnd_raw == 0 {
            continue;
        }
        let hwnd = HWND(op.hwnd_raw as *mut c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let next_ex = if op.enable {
                    ex | (WS_EX_TRANSPARENT.0 as isize)
                } else {
                    ex & !(WS_EX_TRANSPARENT.0 as isize)
                };
                if next_ex != ex {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
                }
                let band = if op.always_on_top {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                let flags = if op.enable {
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED
                } else {
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_FRAMECHANGED
                };
                let _ = SetWindowPos(hwnd, Some(band), 0, 0, 0, 0, flags);
            }
        }
    }
}

/// 锁内更新穿透状态并采集待执行 Win32 样式/隐藏操作（严禁持锁调 `SetWindowPos`/`ShowWindow`）。
fn prepare_pin_click_through_locked(
    inst: &mut PinHostInstance,
    enable: bool,
    hide_batch: &mut PinHideBatch,
) -> PinClickThroughWinOp {
    inst.click_through = enable;
    if enable {
        inst.floating_bar.visible = false;
        inst.floating_bar.sticky = false;
        hide_batch.push(format!("pin_bar_{}", inst.pin_id), inst.floating_bar.hwnd_raw);
        hide_batch.push_pin_context_menu(inst);
        hide_batch.push_pin_text_replace_edit(inst);
        inst.border_chrome.visible = true;
    }
    let _ = sync_pin_main_window(inst, true);
    if inst.border_chrome.visible && !inst.collapsed {
        let _ = sync_pin_border_chrome(inst);
    }
    sync_pin_metadata_throttled(inst, true);
    PinClickThroughWinOp {
        hwnd_raw: inst.hwnd_raw,
        always_on_top: inst.always_on_top,
        enable,
    }
}

pub fn toggle_pin_click_through(pin_id: u64) {
    stop_pin_zoom_session(pin_id, true, false);
    let mut hide_batch = PinHideBatch::default();
    let (next_state, win_op, zorder_ops) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        let enable = !inst.click_through;
        let op = prepare_pin_click_through_locked(inst, enable, &mut hide_batch);
        let zops = collect_pin_zorder_ops_locked(&reg, (!enable).then_some(pin_id));
        (enable, op, zops)
    };
    apply_pin_click_through_win_ops_unlocked(&[win_op]);
    hide_batch.execute_unlocked();
    apply_pin_zorder_ops_unlocked(&zorder_ops);
    let i18n = OverlayI18n::global();
    let msg = if next_state {
        i18n.tr(
            "贴图已开启鼠标穿透 (按 F4 或 Ctrl+Alt+Shift+X 恢复)",
            "Click-through enabled (F4 or Ctrl+Alt+Shift+X to restore)",
        )
    } else {
        i18n.tr("贴图已退出鼠标穿透模式", "Click-through disabled")
    };
    show_pin_toast(&msg);
}

/// 1:1 复刻 `PinWindow::toggleClickThroughUnderCursor`（供全局热键 F4 / IPC 外部调用）：
/// 先查找光标命中的最顶层贴图切换穿透态；若光标未直接命中但存在穿透贴图，兜底恢复最近一张穿透贴图防锁死。
#[allow(dead_code)]
pub fn toggle_click_through_under_cursor() -> bool {
    let mut pt = POINT::default();
    let has_cursor = unsafe { GetCursorPos(&mut pt) }.is_ok();
    let target = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let mut ordered: Vec<(u64, u64, usize, RectI, bool)> = reg
            .instances
            .values()
            .filter(|i| !i.all_hidden)
            .map(|i| (i.last_active_seq, i.pin_id, i.hwnd_raw, i.rect, i.click_through))
            .collect();
        // 按最近活跃序号降序（模拟 Z-Order 顶部优先）
        ordered.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

        let hit_under_cursor = if has_cursor {
            ordered.iter().find(|(_, _, raw, fallback_rc, _)| {
                let rc = if *raw != 0 {
                    let mut wr = RECT::default();
                    if unsafe { GetWindowRect(HWND(*raw as *mut c_void), &mut wr) }.is_ok() {
                        RectI::new(wr.left, wr.top, wr.right, wr.bottom)
                    } else {
                        *fallback_rc
                    }
                } else {
                    *fallback_rc
                };
                pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom
            })
        } else {
            None
        };

        if let Some(&(_, pid, _, _, _)) = hit_under_cursor {
            Some((pid, None))
        } else {
            ordered
                .iter()
                .find(|(_, _, _, _, ct)| *ct)
                .map(|&(_, pid, _, _, _)| (pid, Some(false)))
        }
    };

    let Some((pin_id, force_val)) = target else {
        return false;
    };
    if let Some(enable) = force_val {
        let mut hide_batch = PinHideBatch::default();
        let (win_op, zorder_ops) = {
            let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let op = reg
                .instances
                .get_mut(&pin_id)
                .map(|inst| prepare_pin_click_through_locked(inst, enable, &mut hide_batch));
            let zops = if op.is_some() {
                collect_pin_zorder_ops_locked(&reg, Some(pin_id))
            } else {
                Vec::new()
            };
            (op, zops)
        };
        if let Some(op) = win_op {
            apply_pin_click_through_win_ops_unlocked(&[op]);
        }
        hide_batch.execute_unlocked();
        apply_pin_zorder_ops_unlocked(&zorder_ops);
        let msg = OverlayI18n::global().tr("贴图已退出鼠标穿透模式", "Click-through disabled");
        show_pin_toast(&msg);
    } else {
        toggle_pin_click_through(pin_id);
    }
    true
}

/// 1:1 复刻 `PinWindow::cancelAllClickThrough`（供全局紧急解锁热键 / IPC 外部调用）：
/// 恢复全部处于鼠标穿透状态的贴图为可交互状态并弹出提示，返回本次恢复张数。
#[allow(dead_code)]
pub fn cancel_all_click_through() -> usize {
    let mut hide_batch = PinHideBatch::default();
    let (win_ops, zorder_ops) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let mut ops = Vec::new();
        for inst in reg.instances.values_mut() {
            if inst.click_through {
                ops.push(prepare_pin_click_through_locked(inst, false, &mut hide_batch));
            }
        }
        let zops = if !ops.is_empty() {
            collect_pin_zorder_ops_locked(&reg, None)
        } else {
            Vec::new()
        };
        (ops, zops)
    };
    let restored_count = win_ops.len();
    apply_pin_click_through_win_ops_unlocked(&win_ops);
    hide_batch.execute_unlocked();
    apply_pin_zorder_ops_unlocked(&zorder_ops);
    if restored_count > 0 {
        let msg = OverlayI18n::global().tr(
            "已解除全部贴图鼠标穿透模式",
            "Disabled click-through on all pins",
        );
        show_pin_toast(&msg);
    }
    restored_count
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
        let pct = (inst.opacity * 100.0).round() as i32;
        let lbl = OverlayI18n::global().tr("透明度", "Opacity");
        show_pin_hud(inst, format!("{lbl} {pct}%"), 800);
        let _ = sync_pin_main_window(inst, true);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        sync_pin_metadata_throttled(inst, false);
    }
}

pub fn set_pin_zoom(pin_id: u64, zoom_scale: f32) {
    stop_pin_zoom_session(pin_id, false, false);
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
        show_pin_hud(inst, format!("{}%", (inst.zoom_scale * 100.0).round() as i32), 800);
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        sync_pin_metadata_throttled(inst, true);
    }
}

/// 响应 P1 下发的 `pin.setNote`（剪贴板 -> 贴图反向同步），仅静默刷新本地备注字幕条。
pub fn set_pin_note(pin_id: u64, note: String) {
    apply_pin_note_internal(pin_id, note, false);
}

pub fn copy_pin_image_to_clipboard(pin_id: u64) -> bool {
    let payload = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get_mut(&pin_id).map(|inst| {
            inst.ensure_hot_image_materialized();
            let display = inst.active_render_image();
            let can_sidecar = !inst.grayscale
                && !inst.inverted
                && inst.rotation_deg.rem_euclid(360) == 0
                && !inst.flip_h
                && !inst.flip_v
                && !inst.translate_bar.showing_translation
                && inst.clean_base_image.is_some()
                && !inst.markup_elements.is_empty();
            (
                display,
                inst.clean_base_image.clone(),
                inst.markup_elements.clone(),
                can_sidecar,
            )
        })
    };
    if let Some((img, clean_base, elements, can_sidecar)) = payload {
        let ok = write_image_to_clipboard_dib(&img);
        if ok && can_sidecar && let Some(ref clean) = clean_base {
            let _ = save_pin_sidecar_if_enabled(&img, clean, &elements);
        }
        return ok;
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinCopyStrategy {
    SelectedOcrText,
    CardSourceText,
    RenderedImage,
}

pub(crate) fn resolve_pin_copy_strategy(inst: &PinHostInstance) -> PinCopyStrategy {
    let in_markup_or_preview =
        !inst.markup_elements.is_empty() || inst.text_replace_mode || inst.crop_mode;
    if !in_markup_or_preview && !inst.ocr_selected_text.is_empty() {
        PinCopyStrategy::SelectedOcrText
    } else if inst.is_text_card
        && !inst.pinned_source_text.is_empty()
        && !in_markup_or_preview
        && !inst.translate_bar.showing_translation
    {
        PinCopyStrategy::CardSourceText
    } else {
        PinCopyStrategy::RenderedImage
    }
}

pub fn copy_pin_ocr_or_image(pin_id: u64) -> bool {
    let (strategy, sel_text, source_text_fallback) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .map(|inst| {
                let strat = resolve_pin_copy_strategy(inst);
                (
                    strat,
                    if strat == PinCopyStrategy::SelectedOcrText {
                        inst.ocr_selected_text.clone()
                    } else {
                        String::new()
                    },
                    if strat == PinCopyStrategy::CardSourceText {
                        inst.pinned_source_text.clone()
                    } else {
                        String::new()
                    },
                )
            })
            .unwrap_or((PinCopyStrategy::RenderedImage, String::new(), String::new()))
    };
    match strategy {
        PinCopyStrategy::SelectedOcrText => write_unicode_text_to_clipboard(&sel_text),
        PinCopyStrategy::CardSourceText => {
            let ok = write_unicode_text_to_clipboard(&source_text_fallback);
            if ok {
                let msg = OverlayI18n::global().tr("已复制原文", "Copied original text");
                show_pin_toast(&msg);
            }
            ok
        }
        PinCopyStrategy::RenderedImage => copy_pin_image_to_clipboard(pin_id),
    }
}

#[allow(dead_code)]
pub fn export_pin_via_ole_or_copy(pin_id: u64) {
    if start_pin_ole_file_drag(pin_id, false).is_err() {
        let _ = copy_pin_image_to_clipboard(pin_id);
    }
}

// ── 边框 4 风格与纯净无边框 (`B`) ──────────────────────────────────────────────

/// 切换单张贴图边框视觉风格（`SoftGlow` / `VividGlow` / `ShadowOnly` / `None`）。
pub fn set_pin_border_style(pin_id: u64, style: PinBorderStyle) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.border_chrome.style = style;
        inst.border_chrome.show_border = style != PinBorderStyle::None;
        inst.border_chrome.show_shadow = style != PinBorderStyle::None;
        inst.border_chrome.force_border_override = style != PinBorderStyle::None;
        inst.border_chrome.visible =
            inst.border_chrome.show_border || inst.border_chrome.show_shadow || inst.click_through;
        let _ = sync_pin_main_window(inst, true);
        let _ = sync_pin_border_chrome(inst);
    }
}

/// 1:1 对齐 `main:PinWindow::toggleBorderlessPureMode`（`B` 键）：无边无影 <-> 恢复边框与柔影。
pub fn toggle_pin_border_chrome(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        let next = toggle_pin_borderless_pure_state(
            PinBorderVisualFlags {
                show_border: inst.border_chrome.show_border,
                show_shadow: inst.border_chrome.show_shadow,
            },
            inst.border_chrome.style,
            true,
            true,
        );
        inst.border_chrome.show_border = next.show_border;
        inst.border_chrome.show_shadow = next.show_shadow;
        inst.border_chrome.visible = next.show_border || next.show_shadow || inst.click_through;
        let _ = sync_pin_main_window(inst, true);
        let _ = sync_pin_border_chrome(inst);
    }
}

// ── 贴图分组管理栏 (`PinGroupBarOverlay`) 协同动作 ────────────────────────────

pub fn assign_pin_to_group(pin_id: u64, group_id: i32) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.ensure_group_bar_mode_loaded();
        let gid_str = if group_id <= 0 {
            String::new()
        } else {
            group_id.to_string()
        };
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            inst.group_id = gid_str;
            let _ = sync_pin_main_window(inst, false);
            if inst.border_chrome.visible {
                let _ = sync_pin_border_chrome(inst);
            }
            sync_pin_metadata_throttled(inst, true);
        }
        // 严守 main 规则：绝不擅自将默认 Off 改写为 Always；AutoPeek 仅通过瞬态唤醒浮现
    }
    trigger_global_group_bar_transient_peek(2600);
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
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.ensure_group_bar_mode_loaded();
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
                inst.ensure_hot_image_materialized();
                let _ = sync_pin_main_window(inst, true);
                if inst.border_chrome.visible && !inst.collapsed {
                    let _ = sync_pin_border_chrome(inst);
                }
            } else {
                hide_batch.push_pin_aux(inst);
                hide_batch.push_pin_main(inst);
            }
        }
        let _ = reg.enforce_memory_budget_locked();
    }
    hide_batch.execute_unlocked();
    trigger_global_group_bar_transient_peek(2600);
    refresh_global_group_bar_window();
}

#[allow(dead_code)]
pub fn set_global_group_bar_mode(mode: PinGroupBarDisplayMode) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.mode = mode;
        reg.global_group_bar.mode_initialized = true;
        if mode == PinGroupBarDisplayMode::AutoPeek {
            reg.global_group_bar.peek_until_ms = now_epoch_ms().saturating_add(2600);
        } else {
            reg.global_group_bar.peek_until_ms = 0;
        }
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
    trigger_global_group_bar_transient_peek(2600);
    refresh_global_group_bar_window();
}

/// 切换指定贴图分组自定义主题色并同步刷新该组全部贴图边框与导览栏。
pub fn set_pin_group_color_preset(group_id: i32, color_hex: String) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let _ = reg.group_manager.set_group_color(group_id, Some(color_hex));
        let target = group_id.to_string();
        for inst in reg.instances.values_mut() {
            if inst.group_id == target && inst.border_chrome.visible && !inst.collapsed {
                let _ = sync_pin_border_chrome(inst);
            }
        }
    }
    trigger_global_group_bar_transient_peek(2600);
    refresh_global_group_bar_window();
}

/// 重置指定分组自定义名称与颜色至默认配置。
pub fn reset_pin_group_meta(group_id: i32) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let _ = reg.group_manager.reset_group_meta(group_id);
        let target = group_id.to_string();
        for inst in reg.instances.values_mut() {
            if inst.group_id == target && inst.border_chrome.visible && !inst.collapsed {
                let _ = sync_pin_border_chrome(inst);
            }
        }
    }
    trigger_global_group_bar_transient_peek(2600);
    refresh_global_group_bar_window();
}

/// 通知主宿主打开翻译设置面板（右键菜单「打开翻译设置...」入口）。
pub fn open_translate_settings_panel() {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "settings.open",
            serde_json::json!({ "tab": "translate" }),
        );
    }
}

/// 通知主宿主打开截图/贴图设置面板（贴图右键菜单「打开贴图设置...」入口）。
pub fn open_pin_settings_panel() {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "settings.open",
            serde_json::json!({ "page": "capture", "tab": "pin_region" }),
        );
    }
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
                if inst.border_chrome.visible && !inst.collapsed {
                    let _ = sync_pin_border_chrome(inst);
                }
                sync_pin_metadata_throttled(inst, true);
            }
        }
        if reg.global_group_bar.active_filter == group_id {
            reg.global_group_bar.active_filter = -1;
            reg.group_manager.active_filter = -1;
        }
        let _ = reg.group_manager.reset_group_meta(group_id);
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
    stop_pin_zoom_session(pin_id, false, false);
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
        show_pin_hud(inst, format!("{}%", (next * 100.0).round() as i32), 800);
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

pub fn auto_group_ungrouped_pins(pin_id: u64) {
    let mut ungrouped: Vec<u64> = {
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
    ungrouped.sort_unstable();
    let gid = create_new_group_and_assign(if ungrouped.contains(&pin_id) {
        pin_id
    } else {
        ungrouped[0]
    });
    for id in ungrouped {
        assign_pin_to_group(id, gid);
    }
}

/// 重置全部分组自定义名称与配色并刷新贴图边框及全局导览栏。
pub fn reset_all_pin_groups_meta() {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let _ = reg.group_manager.reset_all_group_meta();
        for inst in reg.instances.values_mut() {
            if !inst.group_id.trim().is_empty()
                && inst.border_chrome.visible
                && !inst.collapsed
            {
                let _ = sync_pin_border_chrome(inst);
            }
        }
    }
    trigger_global_group_bar_transient_peek(2600);
    refresh_global_group_bar_window();
}

fn extract_ipc_group_id(obj: &serde_json::Map<String, serde_json::Value>) -> Option<i32> {
    obj.get("id")
        .or_else(|| obj.get("groupId"))
        .and_then(|v| v.as_i64())
        .filter(|&g| (1..=32).contains(&g))
        .map(|g| g as i32)
}

/// 主线程处理来自 P1 `capture.pinGroupControl` 的全部 15 类分组/排布/显隐同步指令。
pub fn dispatch_ipc_pin_group_control_on_main_thread(payload: &serde_json::Value) {
    use super::{
        arrange_all_pins, arrange_group_pins, close_all_pins, set_all_pins_hidden,
        toggle_all_pins_visibility,
    };
    if let Some(meta) = payload.get("updateGroupMeta").and_then(|v| v.as_object())
        && let Some(gid) = extract_ipc_group_id(meta)
    {
        if let Some(name) = meta.get("name").and_then(|v| v.as_str()) {
            rename_pin_group(gid, name.to_string());
        }
        if let Some(hex) = meta.get("colorHex").and_then(|v| v.as_str()) {
            let trimmed = hex.trim();
            if !trimmed.is_empty() {
                set_pin_group_color_preset(gid, trimmed.to_string());
            }
        }
        if meta.get("name").is_none() && meta.get("colorHex").is_none() {
            trigger_global_group_bar_transient_peek(2600);
            refresh_global_group_bar_window();
        }
    }
    if let Some(rn) = payload.get("renameGroup").and_then(|v| v.as_object())
        && let Some(gid) = extract_ipc_group_id(rn)
        && let Some(name) = rn.get("name").and_then(|v| v.as_str())
    {
        rename_pin_group(gid, name.to_string());
    }
    if let Some(rc) = payload.get("recolorGroup").and_then(|v| v.as_object())
        && let Some(gid) = extract_ipc_group_id(rc)
        && let Some(hex) = rc.get("colorHex").and_then(|v| v.as_str())
    {
        set_pin_group_color_preset(gid, hex.trim().to_string());
    }
    if let Some(gid) = payload.get("resetGroupMeta").and_then(|v| v.as_i64())
        && (1..=32).contains(&gid)
    {
        reset_pin_group_meta(gid as i32);
    }
    if payload
        .get("resetAllGroupMeta")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        reset_all_pin_groups_meta();
    }
    if let Some(mode_raw) = payload.get("setGroupBarMode").and_then(|v| v.as_str()) {
        let mode = match mode_raw.trim().to_ascii_lowercase().as_str() {
            "always" => PinGroupBarDisplayMode::Always,
            "auto_peek" | "autopeek" | "auto" => PinGroupBarDisplayMode::AutoPeek,
            _ => PinGroupBarDisplayMode::Off,
        };
        set_global_group_bar_mode(mode);
    }
    if payload
        .get("createNewGroup")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        trigger_global_group_bar_transient_peek(2600);
        refresh_global_group_bar_window();
    }
    if payload
        .get("autoGroupUngrouped")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        auto_group_ungrouped_pins(0);
    }
    if let Some(gid) = payload.get("arrangeGroup").and_then(|v| v.as_i64())
        && (1..=32).contains(&gid)
    {
        arrange_group_pins(gid as i32);
    }
    if let Some(gid) = payload.get("dissolveGroup").and_then(|v| v.as_i64())
        && (1..=32).contains(&gid)
    {
        dissolve_pin_group(gid as i32);
    }
    if let Some(gid) = payload.get("closeGroup").and_then(|v| v.as_i64())
        && (1..=32).contains(&gid)
    {
        close_group_pins(gid as i32);
    }
    if let Some(gid) = payload.get("filterGroup").and_then(|v| v.as_i64())
        && (gid == -1 || gid == 0 || (1..=32).contains(&gid))
    {
        set_global_group_filter(gid as i32);
    }
    if payload
        .get("arrangeAll")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        arrange_all_pins();
    }
    if let Some(hide) = payload.get("hideAll").and_then(|v| v.as_bool()) {
        set_all_pins_hidden(hide);
    } else if payload
        .get("toggleHideAll")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        toggle_all_pins_visibility();
    }
    if payload
        .get("closeAll")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        close_all_pins();
    }
}

/// 主线程处理显式路由的 `capture.*` 动作（覆盖 OCR、窗口/全屏/延迟/指定区域截图、区域工作流与长截图 E2E 控制）。
pub fn dispatch_ipc_capture_action_on_main_thread(action: &str, payload: &serde_json::Value) {
    let norm = action.strip_prefix("capture.").unwrap_or(action);
    match norm {
        "triggerOcr" | "startOcr" => {
            if let Err(err) =
                crate::capture::live_window::show_capture_overlay_live_for_role(false, true)
            {
                t3k_logging::t3k_warn!("P3 capture.{norm} overlay display failed: {err}");
            }
        }
        "triggerActiveWindow" | "triggerFullscreen" | "triggerWithRegion" | "runRegionWorkflow" => {
            let is_ocr = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .is_some_and(|m| m.eq_ignore_ascii_case("ocr"));
            if let Err(err) =
                crate::capture::live_window::show_capture_overlay_live_for_role(false, is_ocr)
            {
                t3k_logging::t3k_warn!("P3 capture.{norm} overlay display failed: {err}");
            }
        }
        "triggerDelayed" => {
            let delay_ms = payload
                .get("delayMs")
                .and_then(|v| v.as_u64())
                .or_else(|| {
                    payload
                        .get("delaySec")
                        .and_then(|v| v.as_f64())
                        .map(|s| (s.max(0.0) * 1000.0).round() as u64)
                })
                .unwrap_or(0)
                .min(30_000);
            if delay_ms > 0 {
                let _ = std::thread::Builder::new()
                    .name("t3k-delayed-cap".to_string())
                    .spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                        crate::ipc_dispatch::push_ui_command(
                            crate::ipc_dispatch::OverlayUiCommand::ShowCaptureOverlay {
                                is_recording: false,
                                is_ocr: false,
                            },
                        );
                    });
            } else if let Err(err) =
                crate::capture::live_window::show_capture_overlay_live_for_role(false, false)
            {
                t3k_logging::t3k_warn!("P3 capture.triggerDelayed overlay display failed: {err}");
            }
        }
        "scrollCaptureE2eControl" => {
            use crate::capture::scroll_overlay::{
                ScrollCaptureOverlay, ScrollOverlayMode, start_scroll_capture_live,
                stop_scroll_capture_live,
            };
            let sub = payload
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let parse_mode = |raw: Option<&str>| match raw
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("2d" | "omni" | "pan" | "pan2d" | "pancanvas2d") => {
                    ScrollOverlayMode::PanCanvas2D
                }
                Some("horizontal" | "horizontal1d" | "horiz" | "h1d" | "1d_h") => {
                    ScrollOverlayMode::Horizontal1D
                }
                _ => ScrollOverlayMode::Vertical1D,
            };
            match sub {
                "start" => {
                    let r = payload
                        .get("rect")
                        .or_else(|| payload.get("frameRect"))
                        .and_then(|v| {
                            let x = v.get("x").or_else(|| v.get("left")).and_then(|n| n.as_i64())? as i32;
                            let y = v.get("y").or_else(|| v.get("top")).and_then(|n| n.as_i64())? as i32;
                            let w = v.get("width").or_else(|| v.get("w")).and_then(|n| n.as_i64()).unwrap_or(620) as i32;
                            let h = v.get("height").or_else(|| v.get("h")).and_then(|n| n.as_i64()).unwrap_or(600) as i32;
                            Some(RectI::from_xywh(x, y, w.max(1), h.max(1)))
                        })
                        .unwrap_or_else(|| RectI::new(200, 140, 820, 740));
                    let mode = parse_mode(payload.get("mode").and_then(|v| v.as_str()));
                    let _ = start_scroll_capture_live(r, mode);
                }
                "stop" | "finish" => stop_scroll_capture_live(),
                "pushFrame" => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock()
                        && g.visible
                        && let Some(frame) =
                            crate::native_win::capture_virtual_screen_bgra(g.capture_frame_rect)
                    {
                        let _ = g.push_frame(&frame);
                    }
                }
                "toggleDirection" => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                        g.toggle_mode();
                    }
                }
                "pause" => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                        g.toggle_pause();
                    }
                }
                "setMode" => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                        g.switch_mode(parse_mode(payload.get("mode").and_then(|v| v.as_str())));
                    }
                }
                _ => {
                    t3k_logging::t3k_warn!(
                        "P3 capture.scrollCaptureE2eControl unknown sub-action: {sub}"
                    );
                }
            }
        }
        _ => {
            t3k_logging::t3k_warn!("P3 capture action unhandled: {norm}");
        }
    }
}

#[cfg(test)]
mod ipc_routing_tests {
    use super::*;
    use serde_json::json;
    use tools3000_ipc_client::HostEnvelope;

    #[test]
    fn ipc_dispatch_routes_pin_group_control_and_all_9_capture_actions() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let rx = crate::ipc_dispatch::init_ui_command_channel();

        crate::ipc_dispatch::dispatch_host_command(&HostEnvelope {
            kind: "cmd".to_string(),
            id: 0,
            target: "capture".to_string(),
            method: "pinGroupControl".to_string(),
            payload: json!({
                "autoGroupUngrouped": true,
                "arrangeGroup": 1,
                "hideAll": true
            }),
            trace_id: None,
        });
        match rx.try_recv().expect("PinGroupControl") {
            crate::ipc_dispatch::OverlayUiCommand::PinGroupControl { payload } => {
                assert_eq!(payload["autoGroupUngrouped"], json!(true));
                assert_eq!(payload["arrangeGroup"], json!(1));
                assert_eq!(payload["hideAll"], json!(true));
            }
            _ => panic!("expected PinGroupControl command"),
        }

        for action in [
            "triggerOcr",
            "startOcr",
            "triggerActiveWindow",
            "triggerFullscreen",
            "triggerDelayed",
            "triggerWithRegion",
            "runRegionWorkflow",
            "scrollCaptureE2eControl",
        ] {
            crate::ipc_dispatch::dispatch_host_command(&HostEnvelope {
                kind: "cmd".to_string(),
                id: 0,
                target: "capture".to_string(),
                method: action.to_string(),
                payload: json!({ "source": "test" }),
                trace_id: None,
            });
            match rx.try_recv().expect(action) {
                crate::ipc_dispatch::OverlayUiCommand::CaptureAction { action: got, .. } => {
                    assert_eq!(got, action);
                }
                _ => panic!("expected CaptureAction for {action}"),
            }
        }

        crate::ipc_dispatch::dispatch_host_command(&HostEnvelope {
            kind: "cmd".to_string(),
            id: 0,
            target: "capture".to_string(),
            method: "undoClosePin".to_string(),
            payload: json!({}),
            trace_id: None,
        });
        assert!(matches!(
            rx.try_recv().expect("undoClosePin"),
            crate::ipc_dispatch::OverlayUiCommand::PinUndoClose
        ));
    }

    #[test]
    fn set_all_pins_hidden_and_reset_all_group_meta_are_safe_when_empty() {
        let _ui_guard = crate::native_win::lock_test_ui();
        super::super::set_all_pins_hidden(true);
        assert!(
            pin_registry()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .all_hidden_flag
        );
        super::super::set_all_pins_hidden(false);
        assert!(
            !pin_registry()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .all_hidden_flag
        );
        reset_all_pin_groups_meta();
    }
}

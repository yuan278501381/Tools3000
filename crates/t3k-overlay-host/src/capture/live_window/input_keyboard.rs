//! 截图主覆盖层键盘快捷键路由、Tap-Only Shift 格式切换、窗口层级步进与历史活画布 (`input_keyboard.rs`)。
//!
//! 从 `input_handler.rs` 物理拆分，维持高内聚与单文件行数健康阈值：
//! - 1:1 复刻 `main:CaptureShortcutPolicy.h` 键盘路由（`Ctrl+S` 另存为 `35`、`Ctrl+Shift+S` 快速保存 `24`、
//!   数字键 `1..7` 切 7 色画笔、`Shift+1..5` 锁比例、`Shift+0` 聚光灯、`R/Shift+R` 历史选区、
//!   无 Shift `/` 历史活画布 & `,`/`.` 翻页、`Shift+/` (`?`) 快捷键表、方向键/WASD 移选中图元与四边微调）；
//! - Tap-Only `Shift` 格式切换状态机（仅松手触发，弹 1200ms 格式 Toast）；
//! - `C`/`K`/`I` & `Shift+C/K/I` 真实 CSS 复制、`/capture/copyColorAutoExit` 无选区自动退出与已选区画笔吸色。

use t3k_capture_grab::history::{CaptureHistory, CaptureRegionHistory};
use t3k_capture_grab::selection::{
    compute_selection_rect_for_aspect_ratio, pan_selection_endpoints_clamped,
    resolve_adjusted_selection_rect,
};
use t3k_capture_grab::{HitArea, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{BeautyShellStyle, MarkupTool, TextReplaceBgMode};
use t3k_graphics::RectI;
use t3k_screen_selector::SelectorClientRole;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_CONTROL, VK_ESCAPE, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

use crate::capture::capture_overlay::{CaptureOverlayMultiMonitor, InlineTextEditState};
use crate::capture::collage_editor::export::emit_overlay_completion_toast;
use crate::capture::inplace_translate_flow::{OcrLineBox, run_text_replace_apply};
use crate::capture::live_window::hud_renderer::{
    copy_text_to_clipboard, format_loupe_color_entry_full, sample_frozen_pixel_bgra,
};
use crate::capture::live_window::input_commands::commit_size_inline_edit;
use crate::capture::live_window::input_handler::{
    CaptureInteractionState, current_selection_rect, expand_modeless_selection_for_element,
    is_vk_down, set_selection_rect,
};
use crate::capture::live_window::input_probe::apply_user_pref_edit;
use crate::capture::live_window::popover_customizer::is_customizer_dragging;
use crate::capture::live_window::prefs_io::{
    CaptureKeyAction, CaptureKeyEvalContext, alternate_loupe_color_format,
    loupe_color_format_short_name, resolve_capture_key_down, save_all_capture_prefs_from_overlay,
};
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::text_ime::{handle_inline_text_char, handle_inline_text_key_down};
use crate::native_win::now_epoch_ms;
use crate::overlay_i18n::OverlayI18n;

/// 步进窗口吸附层级（滚轮 / `Tab` / `Shift+Tab` / `[` / `]` / `PgUp` / `PgDn`），触发临界阻尼弹簧动效。
pub(crate) fn step_window_hierarchy_layer(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    delta: i32,
) {
    if ov.element_candidates.is_empty() {
        return;
    }
    let max_idx = ov.element_candidates.len().saturating_sub(1);
    if delta > 0 {
        ov.snap_hierarchy_depth = (ov.snap_hierarchy_depth + 1).min(max_idx);
    } else if delta < 0 {
        ov.snap_hierarchy_depth = ov.snap_hierarchy_depth.saturating_sub(1);
    }
    let next_rc = ov.element_candidates[ov.snap_hierarchy_depth].rect;
    ov.hovered_snap_rect = Some(next_rc);
    ov.spring_animator.animate_hierarchy_to(next_rc.to_rect_f());
    st.user_locked_hierarchy = true;
    st.user_locked_anchor = Some(ov.cursor_pos);
    let total = ov.element_candidates.len();
    let i18n = OverlayI18n::global();
    ov.hierarchy_badge_text = format!(
        "{} {}/{}",
        i18n.tr("窗口层级", "Window Layer"),
        ov.snap_hierarchy_depth + 1,
        total
    );
    ov.hierarchy_badge_until_ms = now_epoch_ms() + 1800;
}

/// 切换历史截图活画布（无 Shift `/` 进入或退出，`,` / `.` 翻页，[2.6]）。
pub(crate) fn toggle_or_step_history_recall(
    ov: &mut CaptureOverlayMultiMonitor,
    delta: Option<isize>,
) -> bool {
    let i18n = OverlayI18n::global();
    if delta.is_none() && ov.history_recall_active {
        // 退出历史活画布，无损还原实时冻屏与选区
        ov.history_recall_active = false;
        if let Some(live_bg) = ov.live_frozen_backup.take() {
            ov.frozen_canvas = Some(live_bg);
        }
        ov.document.reset_hard();
        ov.selected_element_id = None;
        if let Some(prev_sel) = ov.live_selection_backup.take() {
            set_selection_rect(ov, prev_sel);
        } else {
            ov.selector.selection = None;
            ov.scene.drag_start = (0, 0);
            ov.scene.drag_end = (0, 0);
            ov.scene.lifecycle = OverlayLifecycleState::Selecting;
        }
        ov.loupe_toast_text = i18n.tr("已返回实时截屏", "Returned to live capture");
        ov.loupe_toast_until_ms = now_epoch_ms() + 1100;
        return true;
    }

    let (total, entry_opt, target_idx) = {
        let Ok(mut hist) = CaptureHistory::global().lock() else {
            return false;
        };
        hist.load_from_disk_if_needed();
        let total = hist.len();
        if total == 0 {
            ov.loupe_toast_text = i18n.tr("暂无历史截图记录", "No capture history yet");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1200;
            return true;
        }
        let target_idx = if !ov.history_recall_active {
            0
        } else if let Some(d) = delta {
            let cur = ov.history_recall_index as isize;
            (cur + d).clamp(0, (total - 1) as isize) as usize
        } else {
            0
        };
        (total, hist.get(target_idx), target_idx)
    };

    let Some(entry) = entry_opt else {
        return false;
    };

    if !ov.history_recall_active {
        let _ = crate::capture::live_window::gpu_freeze::ensure_capture_frozen_cpu_materialized(ov);
        crate::capture::live_window::gpu_freeze::clear_active_gpu_frozen();
        ov.live_frozen_backup = ov.frozen_canvas.clone();
        ov.live_selection_backup = current_selection_rect(ov);
    }

    let mon = resolve_monitor_work_for_point(ov.cursor_pos, &ov.monitor_works, ov.virtual_bounds);
    let mw = mon.bounds.width().max(320.0) as i32;
    let mh = mon.bounds.height().max(240.0) as i32;
    let iw = (entry.image.width() as i32).min(mw);
    let ih = (entry.image.height() as i32).min(mh);
    let left = (mon.bounds.left as i32) + (mw - iw) / 2;
    let top = (mon.bounds.top as i32) + (mh - ih) / 2;
    let target_rect = RectI::from_xywh(left, top, iw.max(16), ih.max(16));

    // 将历史图贴合到当前虚拟桌面大小画布对应位置（保持现有冻结渲染路径 100% 统一）
    let vw = ov.virtual_bounds.width().max(1) as u32;
    let vh = ov.virtual_bounds.height().max(1) as u32;
    if let Some(mut canvas) =
        t3k_graphics::ImageBuf::new_zeroed(vw, vh, t3k_graphics::PixelFormat::Bgra8Premul)
    {
        let src_premul = entry.image.convert_to(t3k_graphics::PixelFormat::Bgra8Premul);
        let dst_x = (target_rect.left - ov.virtual_bounds.left).max(0) as u32;
        let dst_y = (target_rect.top - ov.virtual_bounds.top).max(0) as u32;
        let copy_w = src_premul.width().min(vw.saturating_sub(dst_x));
        let copy_h = src_premul.height().min(vh.saturating_sub(dst_y));
        for y in 0..copy_h {
            let srow = src_premul.row(y);
            let drow = canvas.row_mut(dst_y + y);
            let d_off = (dst_x as usize) * 4;
            let bytes = (copy_w as usize) * 4;
            drow[d_off..d_off + bytes].copy_from_slice(&srow[..bytes]);
        }
        ov.frozen_canvas = Some(std::sync::Arc::new(canvas));
    }

    ov.history_recall_active = true;
    ov.history_recall_index = target_idx;
    ov.history_total_count = total;
    ov.document.reset_hard();
    ov.selected_element_id = None;
    set_selection_rect(ov, target_rect);
    ov.loupe_toast_text = format!(
        "{} {}/{}",
        i18n.tr("历史截图", "History"),
        target_idx + 1,
        total
    );
    ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
    true
}

/// 键盘处理结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
    Ignored,
    Redraw,
    InvokeCommand(usize),
    CloseOverlay,
    CloseOverlayAfterColorCopy,
    ToggleHintExpand,
}

/// `WM_KEYUP` / `WM_SYSKEYUP` 处理：驱动 Tap-Only `Shift` 循环切换颜色格式并弹 1200ms 格式 Toast（[1.1]）。
pub fn handle_key_up(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    vk: u16,
    ctrl: bool,
    alt: bool,
) -> KeyOutcome {
    if !ov.active {
        return KeyOutcome::Ignored;
    }
    let allow_cycle = !ov.history_recall_active
        && ov.inline_text_edit.is_none()
        && !ov.size_inline_edit.active
        && !st.drawing_markup
        && !st.dragging_select
        && !ov.is_adjusting_selection
        && st.dragging_element_id.is_none()
        && ov.active_tool.is_none();
    if st.shift_tap.on_key_up(vk, ctrl, alt, allow_cycle) {
        ov.loupe_color_format = (ov.loupe_color_format + 1) % 8;
        let fmt_name = loupe_color_format_short_name(ov.loupe_color_format);
        let i18n = OverlayI18n::global();
        ov.loupe_toast_text = format!("{}: {fmt_name}", i18n.tr("取色格式", "Color Format"));
        ov.loupe_toast_until_ms = now_epoch_ms() + 1200;
        return KeyOutcome::Redraw;
    }
    KeyOutcome::Ignored
}

/// 兼容旧签名的 `WM_KEYDOWN` 入口（单测与不传 `INTERACTION_STATE` 场景使用）。
pub fn handle_key_down(ov: &mut CaptureOverlayMultiMonitor, vk: u16) -> KeyOutcome {
    let mut dummy = CaptureInteractionState::default();
    let ctrl = is_vk_down(VK_CONTROL.0);
    let shift = is_vk_down(VK_SHIFT.0);
    let alt = is_vk_down(VK_MENU.0);
    handle_key_down_ex(ov, &mut dummy, vk, ctrl, shift, alt, false, false)
}

/// 完整版 `WM_KEYDOWN` / `WM_SYSKEYDOWN` 路由（注入 `INTERACTION_STATE`、归一化修饰键与硬件连发标志）。
#[allow(clippy::too_many_arguments)]
pub fn handle_key_down_ex(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
    win: bool,
    is_auto_repeat: bool,
) -> KeyOutcome {
    st.shift_tap.on_key_down(vk, is_auto_repeat, ctrl, alt);

    // 0. SizeHUD 原地精确尺寸输入独占键盘
    if ov.size_inline_edit.active {
        match vk {
            x if x == VK_ESCAPE.0 => {
                ov.size_inline_edit.reset();
                return KeyOutcome::Redraw;
            }
            x if x == VK_RETURN.0 => {
                commit_size_inline_edit(ov);
                return KeyOutcome::Redraw;
            }
            x if x == VK_TAB.0 => {
                ov.size_inline_edit.editing_height = !ov.size_inline_edit.editing_height;
                ov.size_inline_edit.replace_on_first_digit = true;
                return KeyOutcome::Redraw;
            }
            x if x == VK_LEFT.0 => {
                ov.size_inline_edit.editing_height = false;
                ov.size_inline_edit.replace_on_first_digit = false;
                return KeyOutcome::Redraw;
            }
            x if x == VK_RIGHT.0 => {
                ov.size_inline_edit.editing_height = true;
                ov.size_inline_edit.replace_on_first_digit = false;
                return KeyOutcome::Redraw;
            }
            x if x == VK_BACK.0 => {
                let buf = if ov.size_inline_edit.editing_height {
                    &mut ov.size_inline_edit.height_buf
                } else {
                    &mut ov.size_inline_edit.width_buf
                };
                ov.size_inline_edit.replace_on_first_digit = false;
                if buf.pop().is_none() && ov.size_inline_edit.editing_height {
                    ov.size_inline_edit.editing_height = false;
                }
                return KeyOutcome::Redraw;
            }
            _ => return KeyOutcome::Ignored,
        }
    }

    // 1. 内联文本编辑态独占键盘：仅实际修改文本/光标/退出的控制键返回 Redraw，
    //    普通字符键与 VK_PROCESSKEY 返回 Ignored 避免 WM_KEYDOWN 触发双倍重绘（#110）
    if ov.inline_text_edit.is_some() {
        return if handle_inline_text_key_down(ov, vk, ctrl, shift) {
            KeyOutcome::Redraw
        } else {
            KeyOutcome::Ignored
        };
    }

    // 1.5 原位改字草稿编辑态独占键盘（非破坏性原位替换，支持 Ctrl+Z 完整恢复，[4.14]）
    if ov.active_tool == Some(MarkupTool::TextReplace)
        && let Some(active_idx) = ov.text_replace_session.as_ref().and_then(|s| s.active_index)
    {
        if vk == VK_ESCAPE.0 {
            if let Some(ref mut sess) = ov.text_replace_session {
                sess.active_index = None;
                sess.editing_rect = None;
                sess.draft_text.clear();
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_BACK.0 {
            if let Some(ref mut sess) = ov.text_replace_session {
                sess.draft_text.pop();
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_RETURN.0 {
            let (box_item, draft) = match ov.text_replace_session.as_ref() {
                Some(s) if active_idx < s.line_boxes.len() => {
                    (s.line_boxes[active_idx].clone(), s.draft_text.clone())
                }
                _ => return KeyOutcome::Redraw,
            };
            let origin = ov
                .modeless_base_rect
                .map(|r| (r.left, r.top))
                .unwrap_or((ov.virtual_bounds.left, ov.virtual_bounds.top));
            let box_local = OcrLineBox {
                rect: RectI::new(
                    box_item.rect.left - origin.0,
                    box_item.rect.top - origin.1,
                    box_item.rect.right - origin.0,
                    box_item.rect.bottom - origin.1,
                ),
                text: box_item.text.clone(),
                char_boxes: box_item
                    .char_boxes
                    .iter()
                    .map(|c| {
                        RectI::new(
                            c.left - origin.0,
                            c.top - origin.1,
                            c.right - origin.0,
                            c.bottom - origin.1,
                        )
                    })
                    .collect(),
                detected_lang: box_item.detected_lang.clone(),
            };
            let _ = crate::capture::live_window::gpu_freeze::ensure_capture_frozen_cpu_materialized(ov);
            if let Some(canvas) = ov.frozen_canvas.clone() {
                match run_text_replace_apply(
                    canvas.as_ref(),
                    &box_local,
                    &draft,
                    TextReplaceBgMode::Auto,
                ) {
                    Ok((mut elem, _updated_canvas)) => {
                        // 非破坏性合成：保留原始 frozen_canvas 不被永久覆写，Ctrl+Z 可完整恢复原字！
                        elem.translate(origin.0, origin.1);
                        ov.push_annotation(elem);
                        if let Some(ref mut sess) = ov.text_replace_session {
                            if active_idx < sess.line_boxes.len() {
                                sess.line_boxes[active_idx].text = draft;
                            }
                            sess.active_index = None;
                            sess.editing_rect = None;
                            sess.draft_text.clear();
                            sess.last_error = None;
                        }
                    }
                    Err(err) => {
                        if let Some(ref mut sess) = ov.text_replace_session {
                            sess.last_error = Some(err);
                        }
                    }
                }
            }
            return KeyOutcome::Redraw;
        }
        return KeyOutcome::Ignored;
    }

    let sel_opt = current_selection_rect(ov);
    let active_elem_tool = ov.selected_element_id.and_then(|eid| {
        ov.document
            .elements()
            .iter()
            .find(|e| e.id == eid)
            .map(|e| e.tool)
    });
    let region_cycle_vk =
        CaptureRegionHistory::parse_cycle_key_vk(&ov.runtime_prefs.region_cycle_key) as u16;

    let eval_ctx = CaptureKeyEvalContext {
        mode: ov.scene.mode,
        lifecycle: ov.scene.lifecycle,
        has_selection: sel_opt.is_some(),
        dragging: st.dragging_select || ov.scene.dragging,
        is_marking: st.drawing_markup || !st.multi_point_vertices.is_empty(),
        is_manipulating: st.resizing_handle != HitArea::None
            || st.dragging_element_id.is_some()
            || st.dragging_corner_radius.is_some()
            || is_customizer_dragging(),
        is_long_image: ov.is_long_canvas_session || ov.scene.mode == OverlayModeKind::LongImage,
        has_detected_hierarchy: !ov.element_candidates.is_empty(),
        is_markup_tool_active: ov.active_tool.is_some(),
        current_tool: ov.active_tool,
        active_element_tool: active_elem_tool,
        region_cycle_vk,
    };

    let action = resolve_capture_key_down(
        &eval_ctx,
        vk,
        ctrl,
        shift,
        alt,
        win,
        &ov.runtime_prefs.action_shortcuts,
    );

    let i18n = OverlayI18n::global();
    match action {
        CaptureKeyAction::None => KeyOutcome::Ignored,
        CaptureKeyAction::HierarchicalEscape => {
            if ov.active_popup.is_open() {
                ov.close_all_popups(true);
                return KeyOutcome::Redraw;
            }
            if !st.multi_point_vertices.is_empty() {
                st.multi_point_vertices.clear();
                return KeyOutcome::Redraw;
            }
            // D-18：1:1 对齐 main:CaptureShortcutPolicy.h:1030-1044「零沉没成本一键直退」
            // 仅当画布已有标注（保护用户劳动成果）时先退标注工具/清选；零标注时按 1 次 Esc 直接退出！
            let has_any_markup = !ov.document.is_empty();
            if has_any_markup && (ov.selected_element_id.is_some() || ov.active_tool.is_some()) {
                ov.deactivate_markup_tool();
                return KeyOutcome::Redraw;
            }
            if ov.history_recall_active {
                toggle_or_step_history_recall(ov, None);
                return KeyOutcome::Redraw;
            }
            KeyOutcome::CloseOverlay
        }
        CaptureKeyAction::ToggleHintExpand => KeyOutcome::ToggleHintExpand,
        CaptureKeyAction::ToggleHistoryMode => {
            toggle_or_step_history_recall(ov, None);
            KeyOutcome::Redraw
        }
        CaptureKeyAction::StepHistoryPrev => {
            toggle_or_step_history_recall(ov, Some(1));
            KeyOutcome::Redraw
        }
        CaptureKeyAction::StepHistoryNext => {
            toggle_or_step_history_recall(ov, Some(-1));
            KeyOutcome::Redraw
        }
        CaptureKeyAction::CycleRegionHistory { newer } => {
            let primary = ov
                .monitor_topology
                .as_ref()
                .and_then(|t| t.monitors.iter().find(|m| m.is_primary))
                .map(|m| m.monitor_rect);
            let applied = CaptureRegionHistory::global().lock().ok().and_then(|mut rh| {
                if newer {
                    rh.step_newer(ov.virtual_bounds, primary)
                } else {
                    rh.step_older(ov.virtual_bounds, primary)
                }
            });
            if let Some((rc, name)) = applied {
                set_selection_rect(ov, rc);
                ov.loupe_toast_text = if name.is_empty() {
                    format!(
                        "{}: {}x{}",
                        i18n.tr("历史选区", "History Region"),
                        rc.width(),
                        rc.height()
                    )
                } else {
                    format!("{}: {name}", i18n.tr("历史选区", "History Region"))
                };
                ov.loupe_toast_until_ms = now_epoch_ms() + 1200;
                KeyOutcome::Redraw
            } else {
                ov.loupe_toast_text = i18n.tr("暂无历史选区", "No region history");
                ov.loupe_toast_until_ms = now_epoch_ms() + 1000;
                KeyOutcome::Redraw
            }
        }
        CaptureKeyAction::PinSelection => KeyOutcome::InvokeCommand(12),
        CaptureKeyAction::ExtractTextFromSelection => KeyOutcome::InvokeCommand(17),
        CaptureKeyAction::TranslateSelection => KeyOutcome::InvokeCommand(18),
        CaptureKeyAction::ScanQrCodeSelection => {
            if sel_opt.is_none()
                && let Some(sr) = ov.hovered_snap_rect
            {
                set_selection_rect(ov, sr);
            }
            KeyOutcome::InvokeCommand(31)
        }
        CaptureKeyAction::StartScrollCapture => KeyOutcome::InvokeCommand(13),
        CaptureKeyAction::SelectFullScreen => {
            set_selection_rect(ov, ov.virtual_bounds);
            KeyOutcome::Redraw
        }
        CaptureKeyAction::CopySelectionAndFinish => {
            if sel_opt.is_none() {
                if let Some(sr) = ov.hovered_snap_rect {
                    set_selection_rect(ov, sr);
                } else {
                    return KeyOutcome::Ignored;
                }
            }
            KeyOutcome::InvokeCommand(25)
        }
        CaptureKeyAction::SaveSelectionAs => KeyOutcome::InvokeCommand(35),
        CaptureKeyAction::QuickSaveSelection => KeyOutcome::InvokeCommand(24),
        CaptureKeyAction::UndoMarkup => {
            ov.undo_annotation();
            KeyOutcome::Redraw
        }
        CaptureKeyAction::RedoMarkup => {
            ov.redo_annotation();
            KeyOutcome::Redraw
        }
        CaptureKeyAction::ClearAllMarkup => {
            ov.clear_annotations();
            KeyOutcome::Redraw
        }
        CaptureKeyAction::DeleteSelectedElement => {
            if ov.delete_selected_annotation() {
                KeyOutcome::Redraw
            } else {
                KeyOutcome::Ignored
            }
        }
        CaptureKeyAction::MoveCursorPixels { dx, dy } => {
            let next_pt = t3k_capture_grab::clamp_point_to_bounds(
                (ov.cursor_pos.0 + dx, ov.cursor_pos.1 + dy),
                ov.virtual_bounds,
            );
            ov.cursor_pos = next_pt;
            ov.scene.current_cursor = next_pt;
            unsafe {
                let _ = SetCursorPos(next_pt.0, next_pt.1);
            }
            KeyOutcome::Redraw
        }
        CaptureKeyAction::NudgeSelectionOrElement { dx, dy } => {
            // [4.7 P0] 有选中图元时优先微调图元（入 450ms 合并 Undo）；否则平移整个选区并清锚点
            if let Some(eid) = ov.selected_element_id
                && let Some(mut elem) = ov.document.elements().iter().find(|e| e.id == eid).cloned()
            {
                elem.translate(dx, dy);
                if ov.is_modeless_session() {
                    expand_modeless_selection_for_element(ov, &elem);
                }
                ov.document
                    .update_element_coalesced(eid, elem, now_epoch_ms(), 450);
                return KeyOutcome::Redraw;
            }
            if let Some(sel) = sel_opt {
                let mut s = (sel.left, sel.top);
                let mut e = (sel.right, sel.bottom);
                pan_selection_endpoints_clamped(&mut s, &mut e, dx, dy, ov.virtual_bounds);
                let next = RectI::new(s.0, s.1, e.0, e.1);
                let step_dx = next.left - sel.left;
                let step_dy = next.top - sel.top;
                set_selection_rect(ov, next);
                if ov.is_modeless_session() && (step_dx != 0 || step_dy != 0) {
                    if let Some(ref mut base_rc) = ov.modeless_base_rect {
                        base_rc.left += step_dx;
                        base_rc.top += step_dy;
                        base_rc.right += step_dx;
                        base_rc.bottom += step_dy;
                    }
                    ov.document.translate_all_silent(step_dx, step_dy);
                }
                KeyOutcome::Redraw
            } else {
                KeyOutcome::Ignored
            }
        }
        CaptureKeyAction::ResizeSelectionByKey { handle, dx, dy } => {
            if let Some(sel) = sel_opt {
                let next = resolve_adjusted_selection_rect(
                    sel,
                    handle,
                    dx,
                    dy,
                    ov.aspect_ratio,
                    ov.virtual_bounds,
                    16.0,
                );
                set_selection_rect(ov, next);
                KeyOutcome::Redraw
            } else {
                KeyOutcome::Ignored
            }
        }
        CaptureKeyAction::StepWindowHierarchy { delta } => {
            step_window_hierarchy_layer(ov, st, delta);
            KeyOutcome::Redraw
        }
        CaptureKeyAction::CopyPixelColor { alternate } => {
            let px = sample_frozen_pixel_bgra(
                ov.frozen_canvas.as_deref(),
                ov.virtual_bounds,
                ov.cursor_pos,
            );
            let fmt_idx = if alternate {
                alternate_loupe_color_format(ov.loupe_color_format)
            } else {
                ov.loupe_color_format
            };
            let (tag, _display_val, copy_val) = format_loupe_color_entry_full(px, fmt_idx);
            let copied = copy_text_to_clipboard(&copy_val);
            if sel_opt.is_some() {
                // 已选区态按 C/K 同步更新当前画笔色与已选图元色（[1.1]）
                let sampled_col = t3k_capture_markup::MarkupColor::rgba(px[2], px[1], px[0], 255);
                apply_user_pref_edit(ov, false, |p| {
                    if p.current_tool == MarkupTool::Magnifier {
                        p.current_magnifier_color = sampled_col;
                    }
                    p.current_color = sampled_col;
                });
            }
            if copied {
                let copied_prefix = i18n.tr("已复制", "Color Copied");
                let msg = format!("{copied_prefix} {tag}: {copy_val}");
                ov.loupe_toast_text = msg.clone();
                ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
                // 无选区纯取色态遵循 /capture/copyColorAutoExit（默认 true 自动退出并弹系统 Toast）
                if sel_opt.is_none() && ov.runtime_prefs.copy_color_auto_exit {
                    emit_overlay_completion_toast(
                        &msg,
                        RectI::from_xywh(ov.cursor_pos.0, ov.cursor_pos.1, 2, 2),
                    );
                    return KeyOutcome::CloseOverlayAfterColorCopy;
                }
            }
            KeyOutcome::Redraw
        }
        CaptureKeyAction::LockAspectRatio(preset) => {
            ov.aspect_ratio = preset;
            if let Some(sel) = sel_opt {
                let next = compute_selection_rect_for_aspect_ratio(
                    sel,
                    preset,
                    ov.virtual_bounds,
                    16.0,
                );
                set_selection_rect(ov, next);
            }
            KeyOutcome::Redraw
        }
        CaptureKeyAction::ConfirmOrCommitUi => {
            if sel_opt.is_none() {
                if let Some(sr) = ov.hovered_snap_rect {
                    set_selection_rect(ov, sr);
                } else {
                    return KeyOutcome::Ignored;
                }
            }
            let cmd_id = match (ov.selector.role, ov.scene.mode) {
                (SelectorClientRole::Ocr, _) => 17,
                (SelectorClientRole::Recording, _) | (_, OverlayModeKind::RecordRegion) => 12,
                (_, OverlayModeKind::LongImage) => 13,
                _ => 11,
            };
            KeyOutcome::InvokeCommand(cmd_id)
        }
        CaptureKeyAction::ReEditSelectedText { select_all } => {
            if let Some(eid) = ov.selected_element_id
                && let Some(elem) = ov.document.elements().iter().find(|e| e.id == eid)
            {
                let len = elem.text.chars().count();
                ov.inline_text_edit = Some(InlineTextEditState {
                    element_id: eid,
                    caret_pos: len,
                    sel_range: (select_all && len > 0).then_some((0, len)),
                    blink_start_ms: now_epoch_ms(),
                });
                return KeyOutcome::Redraw;
            }
            KeyOutcome::Ignored
        }
        CaptureKeyAction::ToggleBeautyShell => KeyOutcome::InvokeCommand(20),
        CaptureKeyAction::CycleBeautyShellTheme => {
            ov.beauty_shell.enabled = true;
            ov.beauty_shell.style = match ov.beauty_shell.style {
                BeautyShellStyle::Canvas => BeautyShellStyle::MacOsWindow,
                BeautyShellStyle::MacOsWindow => BeautyShellStyle::MinimalFrame,
                BeautyShellStyle::MinimalFrame => BeautyShellStyle::TornEdge,
                BeautyShellStyle::TornEdge => BeautyShellStyle::Canvas,
            };
            ov.prefs_dirty = true;
            let _ = save_all_capture_prefs_from_overlay(ov);
            KeyOutcome::Redraw
        }
        CaptureKeyAction::CycleBeautyShellPadding => {
            if ov.beauty_shell.enabled {
                ov.beauty_shell.padding = match ov.beauty_shell.padding {
                    p if p < 16 => 24,
                    p if p < 36 => 44,
                    p if p < 56 => 64,
                    _ => 12,
                };
                ov.prefs_dirty = true;
                let _ = save_all_capture_prefs_from_overlay(ov);
                return KeyOutcome::Redraw;
            }
            KeyOutcome::Ignored
        }
        CaptureKeyAction::AdjustNumberCounter { delta } => {
            // D-15：使用 set_next_number_for(fmt, next) 修复非阿拉伯制式（A,B,C / 罗马 / 中文）计数器不更新
            let fmt = ov.preferences.current_number_format;
            let cur = ov.document.peek_next_number_for(fmt);
            let next = (cur + delta).max(1);
            ov.document.set_next_number_for(fmt, next);
            ov.loupe_toast_text = format!("{}: {}", i18n.tr("当前序号", "Step"), fmt.format_value(next));
            ov.loupe_toast_until_ms = now_epoch_ms() + 1000;
            KeyOutcome::Redraw
        }
        CaptureKeyAction::AdjustCornerRadius { delta } => {
            let d = (delta as f32) * 2.0;
            if ov.beauty_shell.enabled {
                ov.beauty_shell.corner_radius = (ov.beauty_shell.corner_radius + d).clamp(0.0, 48.0);
            } else {
                ov.scene.corner_radius = (ov.scene.corner_radius + d).clamp(0.0, 48.0);
            }
            ov.mark_prefs_dirty(now_epoch_ms());
            KeyOutcome::Redraw
        }
        CaptureKeyAction::AdjustStrokeWidth { delta } => {
            let cur_w = ov.effective_preferences_for_ui().current_stroke_width;
            let next_w = (cur_w + delta).clamp(1, 32);
            apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(next_w));
            let eff_w = ov.effective_preferences_for_ui().current_stroke_width;
            ov.loupe_toast_text = format!("{}: {eff_w} px", i18n.tr("线条粗细", "Stroke Width"));
            ov.loupe_toast_until_ms = now_epoch_ms() + 950;
            KeyOutcome::Redraw
        }
        CaptureKeyAction::SelectPresetColor(col) => {
            apply_user_pref_edit(ov, false, |p| {
                if p.current_tool == MarkupTool::Magnifier {
                    p.current_magnifier_color = col;
                }
                p.current_color = col;
            });
            KeyOutcome::Redraw
        }
        CaptureKeyAction::ToggleMarkupTool(tool) => {
            ov.toggle_or_set_markup_tool(tool);
            KeyOutcome::Redraw
        }
    }
}

/// 路由 `WM_CHAR` 字符输入至 SizeHUD 原地尺寸编辑框、内联文本编辑器或原位改字草稿框（单源过滤 `\r` 防双插两行）。
pub fn handle_char_input(ov: &mut CaptureOverlayMultiMonitor, ch_u32: u32) -> bool {
    if ov.size_inline_edit.active {
        let Some(ch) = char::from_u32(ch_u32) else {
            return false;
        };
        if ch.is_ascii_digit() {
            let edit = &mut ov.size_inline_edit;
            let buf = if edit.editing_height {
                &mut edit.height_buf
            } else {
                &mut edit.width_buf
            };
            if edit.replace_on_first_digit {
                buf.clear();
                edit.replace_on_first_digit = false;
            }
            if buf.len() < 5 {
                buf.push(ch);
            }
            edit.last_input_ms = now_epoch_ms();
            return true;
        }
        if matches!(ch, 'x' | 'X' | '*' | '×' | ' ' | ',') && !ov.size_inline_edit.editing_height {
            ov.size_inline_edit.editing_height = true;
            ov.size_inline_edit.replace_on_first_digit = true;
            ov.size_inline_edit.last_input_ms = now_epoch_ms();
            return true;
        }
        return false;
    }

    handle_inline_text_char(ov, ch_u32)
}

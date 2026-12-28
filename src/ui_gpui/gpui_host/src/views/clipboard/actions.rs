// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/actions.rs — 剪贴板交互动作、过滤/分组/回收站、滚动/悬停/拖拽/键盘路由
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

use gpui_kit::{Context, Focusable as _, KeyDownEvent, Window};
use serde_json::json;
use t3k_clipboard_ui_core::hover_preview::{
    build_hover_hide_payload, build_hover_show_payload, HoverEnterDecision,
    HOVER_PREVIEW_HIDE_GRACE_MS, HOVER_PREVIEW_OPEN_DELAY_MS,
};
use t3k_clipboard_ui_core::pin_drag_out::{
    evaluate_pin_drag_eligibility, is_item_screen_pinnable, PinDragEligibility,
};
use t3k_clipboard_ui_core::pin_order::{
    build_move_pinned_item_payload, build_reorder_pinned_item_payload, can_reorder_pinned_list,
    compute_pin_drop_indicator, context_menu_pin_order_flags, pin_move_action_from_command,
    visible_pinned_count, visible_pinned_ids, PIN_MOVE_DOWN, PIN_MOVE_TOP, PIN_MOVE_UP,
};
use t3k_clipboard_ui_core::protocol::{
    apply_density_scope_hint_decision, cycle_list_density_for_state, page_step_for_density,
    resolve_next_group_id, should_show_density_scope_hint, should_trigger_group_switch_key,
    NavKeyPayload, UndoToastPayload,
};
use t3k_clipboard_ui_core::scroll_pool::SCROLL_FREEZE_DEBOUNCE_MS;
use t3k_clipboard_ui_core::selection::{
    apply_item_click_selection, apply_range_extend_by_keyboard, apply_select_all,
    apply_toggle_active_selection, ClickModifiers,
};
use t3k_clipboard_ui_core::state_helpers::{
    attach_was_focused_flag, build_paste_item_action, resolve_assign_group_item_ids,
    resolve_effective_plain_text, resolve_image_item_id_for_row,
};
use t3k_clipboard_ui_core::trash_ops::{
    classify_trash_key_command, TrashKeyDecision, EMPTY_CONFIRM_TIMEOUT_MS, UNDO_TOAST_DURATION_MS,
};
use t3k_clipboard_ui_core::win32_policy::{should_dispatch_enter_fallback, LocalWin32Event};

use super::role_host::emit_clipboard_action;
use super::{
    win32_bridge, ClipboardAppView, ContextMenuState, CLEAR_CONFIRM_TIMEOUT_MS, MERGE_SEPARATORS,
    SEARCH_DEBOUNCE_MS, TOAST_DURATION_MS,
};

impl ClipboardAppView {
    pub fn reset_ephemeral_ui_state(&mut self) {
        self.ctx_menu.open = false;
        self.group_picker_mode = 0;
        self.editing_note_item_id = 0;
        self.creating_group = false;
        self.renaming_group_id.clear();
        self.detail_is_editing = false;
        self.clear_history_confirm = false;
        self.density_scope_hint_visible = false;
        self.dragging_card = false;
        self.pending_card_drag = None;
        self.pin_order.reset_drag();
        self.scroll_freeze.reset();
        self.trash.reset_ephemeral();
        win32_bridge::set_undo_toast_active(false);
        self.tooltip = None;
        self.cancel_hover_preview_now();
    }

    pub fn request_interactive_focus(&mut self) {
        let hwnd = win32_bridge::active_hwnd();
        win32_bridge::activate_window_for_typing(hwnd);
        self.window_focused = true;
        emit_clipboard_action("requestFocus", json!({}));
    }

    pub fn request_hide_window(&mut self, cx: &mut Context<Self>) {
        self.apply_hide(cx);
        emit_clipboard_action("hideWindow", json!({ "showEpoch": self.show_epoch }));
    }

    pub fn on_search_text_changed(&mut self, q: String, cx: &mut Context<Self>) {
        if self.search_query == q {
            return;
        }
        self.search_query = q;
        self.search_debounce_gen = self.search_debounce_gen.wrapping_add(1);
        let target_gen = self.search_debounce_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.search_debounce_gen == target_gen {
                    v.dispatch_current_query();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn clear_search_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_query.clear();
        self.search_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.dispatch_current_query();
        cx.notify();
    }

    pub fn dispatch_current_query(&mut self) {
        self.query_seq = self.query_seq.wrapping_add(1);
        if self.trash.trash_mode {
            emit_clipboard_action(
                "queryTrash",
                json!({ "query": self.search_query, "requestSeq": self.query_seq }),
            );
            return;
        }
        let exclude_pinned =
            self.filter_kind != "pinned" && self.settings.hide_pinned_in_other_categories;
        emit_clipboard_action(
            "query",
            json!({
                "query": self.search_query,
                "kind": self.filter_kind,
                "groupId": self.active_group_id,
                "excludePinned": exclude_pinned,
                "requestSeq": self.query_seq,
            }),
        );
    }

    pub fn select_filter_kind(&mut self, kind: &str, cx: &mut Context<Self>) {
        if self.filter_kind == kind && !self.trash.trash_mode {
            return;
        }
        if self.trash.trash_mode {
            self.trash.exit_trash_mode();
        }
        self.filter_kind = kind.to_string();
        self.list_scroll_y = 0.0;
        self.dispatch_current_query();
        cx.notify();
    }

    pub fn toggle_hide_pinned(&mut self, cx: &mut Context<Self>) {
        self.settings.hide_pinned_in_other_categories =
            !self.settings.hide_pinned_in_other_categories;
        emit_clipboard_action(
            "updateHidePinned",
            json!({ "hidePinned": self.settings.hide_pinned_in_other_categories }),
        );
        self.dispatch_current_query();
        cx.notify();
    }

    pub fn cycle_list_density(&mut self, cx: &mut Context<Self>) {
        let show_hint = should_show_density_scope_hint(&self.settings);
        let (next_density, cat_opt) =
            cycle_list_density_for_state(&mut self.settings, &self.filter_kind);
        let mut payload = json!({ "density": next_density });
        if let Some(cat) = cat_opt {
            payload["category"] = json!(cat);
        }
        emit_clipboard_action("setListDensity", payload);
        if show_hint {
            self.density_scope_hint_visible = true;
        }
        self.clamp_list_scroll();
        self.prefetch_visible_thumbs();
        cx.notify();
    }

    pub fn resolve_density_scope_hint(&mut self, enable_per_category: bool, cx: &mut Context<Self>) {
        self.density_scope_hint_visible = false;
        let (enabled, persisted) = apply_density_scope_hint_decision(
            &mut self.settings,
            &self.filter_kind,
            enable_per_category,
        );
        let mut payload = json!({ "enablePerCategory": enabled });
        if let Some((cat, den)) = persisted {
            payload["category"] = json!(cat);
            payload["density"] = json!(den);
        }
        emit_clipboard_action("resolveDensityScopeHint", payload);
        cx.notify();
    }

    pub fn toggle_preview_pane(&mut self, cx: &mut Context<Self>) {
        let next = !self.show_preview_pane_effective();
        self.settings.show_preview_pane = next;
        if next {
            self.settings.minimal_mode = false;
        }
        self.cancel_hover_preview_now();
        emit_clipboard_action("setShowPreviewPane", json!({ "show": next }));
        cx.notify();
    }

    pub fn toggle_minimal_mode(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.minimal_mode;
        self.settings.minimal_mode = next;
        self.cancel_hover_preview_now();
        emit_clipboard_action("setMinimalMode", json!({ "minimal": next }));
        cx.notify();
    }

    pub fn click_clear_history(&mut self, cx: &mut Context<Self>) {
        if !self.clear_history_confirm {
            self.clear_history_confirm = true;
            self.clear_confirm_gen = self.clear_confirm_gen.wrapping_add(1);
            let generation = self.clear_confirm_gen;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(CLEAR_CONFIRM_TIMEOUT_MS))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    if v.clear_confirm_gen == generation && v.clear_history_confirm {
                        v.clear_history_confirm = false;
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.clear_history_confirm = false;
        self.clear_confirm_gen = self.clear_confirm_gen.wrapping_add(1);
        emit_clipboard_action("clearHistory", json!({ "keepPinned": true }));
        let msg = self.tr("historyClearedToast");
        self.show_toast(msg, cx);
        cx.notify();
    }

    pub fn toggle_trash_mode(&mut self, cx: &mut Context<Self>) {
        if self.trash.trash_mode {
            self.trash.exit_trash_mode();
            emit_clipboard_action("exitTrashMode", json!({ "requestSeq": self.query_seq + 1 }));
            self.dispatch_current_query();
        } else {
            self.trash.enter_trash_mode();
            win32_bridge::set_undo_toast_active(false);
            self.multi_select_mode = false;
            self.selection.selected_ids.clear();
            self.list_scroll_y = 0.0;
            self.dispatch_current_query();
        }
        cx.notify();
    }

    pub fn click_empty_trash(&mut self, cx: &mut Context<Self>) {
        if !self.trash.empty_confirm_armed {
            if let Some(generation) = self.trash.arm_empty_confirm() {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(EMPTY_CONFIRM_TIMEOUT_MS))
                        .await;
                    let _ = this.update(cx, |v, cx| {
                        if v.trash.try_expire_empty_confirm(generation) {
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            cx.notify();
            return;
        }
        self.trash.cancel_empty_confirm();
        emit_clipboard_action("emptyTrash", json!({}));
        let msg = self.tr("trashEmptiedToast");
        self.show_toast(msg, cx);
        cx.notify();
    }

    pub fn apply_undo_toast(&mut self, payload: UndoToastPayload, cx: &mut Context<Self>) {
        if let Some(generation) = self.trash.arm_undo_toast(payload.ids) {
            win32_bridge::set_undo_toast_active(true);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(UNDO_TOAST_DURATION_MS))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    if v.trash.try_expire_undo_toast(generation) {
                        win32_bridge::set_undo_toast_active(false);
                        emit_clipboard_action("undoToastDismissed", json!({}));
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
        }
    }

    pub fn trigger_undo_trash(&mut self, cx: &mut Context<Self>) {
        let ids = self.trash.take_undo_restore_ids();
        win32_bridge::set_undo_toast_active(false);
        if !ids.is_empty() {
            let cnt = ids.len();
            emit_clipboard_action("restoreTrashItems", json!({ "ids": ids }));
            let msg = self.tr_fmt("trashRestoredToast", &[("count", &cnt.to_string())]);
            self.show_toast(msg, cx);
        }
        cx.notify();
    }

    pub fn dismiss_undo_toast(&mut self, cx: &mut Context<Self>) {
        if self.trash.dismiss_undo_toast() {
            win32_bridge::set_undo_toast_active(false);
            emit_clipboard_action("undoToastDismissed", json!({}));
            cx.notify();
        }
    }

    pub fn show_toast(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.toast_text = text;
        self.toast_gen = self.toast_gen.wrapping_add(1);
        let generation = self.toast_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(TOAST_DURATION_MS))
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.toast_gen == generation {
                    v.toast_text.clear();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ── 分组管理 ──────────────────────────────────────────────────────────────

    pub fn select_group(&mut self, gid: String, cx: &mut Context<Self>) {
        if self.active_group_id == gid {
            return;
        }
        self.active_group_id = gid;
        self.list_scroll_y = 0.0;
        self.dispatch_current_query();
        cx.notify();
    }

    pub fn step_group(&mut self, step: i32, cx: &mut Context<Self>) {
        if let Some(next_id) = resolve_next_group_id(&self.groups, &self.active_group_id, step) {
            self.select_group(next_id, cx);
        }
    }

    pub fn submit_create_group(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = name.trim().to_string();
        self.creating_group = false;
        self.new_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        if !trimmed.is_empty() {
            emit_clipboard_action("createGroup", json!({ "name": trimmed }));
        }
        cx.notify();
    }

    pub fn start_rename_group(&mut self, gid: String, window: &mut Window, cx: &mut Context<Self>) {
        let cur_name = self.group_name_by_id(&gid);
        self.renaming_group_id = gid;
        self.request_interactive_focus();
        self.rename_group_input.update(cx, |s, cx| {
            s.set_value(cur_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub fn submit_rename_group(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gid = std::mem::take(&mut self.renaming_group_id);
        let trimmed = name.trim().to_string();
        self.rename_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        if !gid.is_empty() && !trimmed.is_empty() {
            emit_clipboard_action("renameGroup", json!({ "id": gid, "name": trimmed }));
        }
        cx.notify();
    }

    pub fn assign_group_picked(&mut self, group_id: String, cx: &mut Context<Self>) {
        let mode = self.group_picker_mode;
        self.group_picker_mode = 0;
        let ids = resolve_assign_group_item_ids(
            &self.items,
            &self.selection.selected_ids,
            self.selection.active_index,
            mode,
            self.ctx_menu.row as i32,
        );
        if !ids.is_empty() {
            emit_clipboard_action("setItemsGroup", json!({ "ids": ids, "groupId": group_id }));
        }
        cx.notify();
    }

    // ── 备注编辑 (#464 file-pen-line) ─────────────────────────────────────────

    pub fn open_note_editor_for_item(
        &mut self,
        item_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.find_item_by_id(item_id).cloned() else {
            return;
        };
        self.ctx_menu.open = false;
        self.group_picker_mode = 0;
        self.editing_note_item_id = item.id;
        self.cancel_hover_preview_now();
        self.request_interactive_focus();
        self.note_input.update(cx, |s, cx| {
            s.set_value(item.note, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub fn submit_editing_note(&mut self, note: String, cx: &mut Context<Self>) {
        let id = self.editing_note_item_id;
        self.editing_note_item_id = 0;
        if id != 0 {
            emit_clipboard_action("setItemNote", json!({ "id": id, "note": note.trim() }));
            let msg = self.tr("noteSavedToast");
            self.show_toast(msg, cx);
        }
        cx.notify();
    }

    // ── 详情文本内联编辑 ──────────────────────────────────────────────────────

    pub fn begin_detail_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.detail_item.as_ref().filter(|i| i.kind == "text") else {
            return;
        };
        let raw = item
            .text
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(item.preview.as_str())
            .to_string();
        self.detail_is_editing = true;
        self.request_interactive_focus();
        self.detail_editor.update(cx, |ed, cx| {
            ed.set_value(raw, window, cx);
            ed.focus(window, cx);
        });
        cx.notify();
    }

    pub fn commit_detail_text_edit(&mut self, cx: &mut Context<Self>) {
        if !self.detail_is_editing {
            return;
        }
        let text = self.detail_editor.read(cx).value().to_string();
        if let Some(it) = self.detail_item.as_ref() {
            emit_clipboard_action("updateItemText", json!({ "id": it.id, "text": text }));
        }
        self.detail_is_editing = false;
        cx.notify();
    }

    // ── 粘贴与条目动作 ────────────────────────────────────────────────────────

    pub fn activate_item_by_id(
        &mut self,
        id: u64,
        plain_override: Option<bool>,
        auto_paste_override: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.find_item_by_id(id).cloned() else {
            return;
        };
        if self.trash.trash_mode {
            emit_clipboard_action("restoreTrashItems", json!({ "ids": [id] }));
            let msg = self.tr_fmt("trashRestoredToast", &[("count", "1")]);
            self.show_toast(msg, cx);
            return;
        }
        let plain = resolve_effective_plain_text(
            &item.kind,
            plain_override,
            self.settings.plain_text_by_default,
        );
        let auto_paste = auto_paste_override.unwrap_or(self.settings.auto_paste);
        let hide_after = auto_paste && self.settings.hide_on_paste && !self.pinned;

        let hwnd = win32_bridge::active_hwnd();
        let was_focused = if hide_after {
            let _guard = win32_bridge::ScopedLocalHideGuard::enter();
            let fg = win32_bridge::hide_hwnd_fast_release_foreground(hwnd);
            self.visible = false;
            self.window_focused = false;
            fg
        } else {
            win32_bridge::allow_foreground_handoff_if_active(hwnd)
        };

        let mut payload = build_paste_item_action(id, plain, auto_paste, hide_after);
        attach_was_focused_flag(&mut payload, was_focused);
        emit_clipboard_action("pasteItem", payload);
        if !auto_paste {
            let msg = self.tr("copiedToast");
            self.show_toast(msg, cx);
        }
        cx.notify();
    }

    pub fn activate_selected_item(&mut self, plain_override: Option<bool>, cx: &mut Context<Self>) {
        if let Some(it) = self.active_item().cloned() {
            self.activate_item_by_id(it.id, plain_override, None, cx);
        }
    }

    pub fn batch_merge_paste(&mut self, cx: &mut Context<Self>) {
        if self.selection.selected_ids.is_empty() {
            return;
        }
        let sep = MERGE_SEPARATORS[self.merge_sep_index % MERGE_SEPARATORS.len()];
        let auto_paste = self.settings.auto_paste;
        let hide_after = auto_paste && self.settings.hide_on_paste && !self.pinned;
        let hwnd = win32_bridge::active_hwnd();
        let was_focused = if hide_after {
            let _guard = win32_bridge::ScopedLocalHideGuard::enter();
            let fg = win32_bridge::hide_hwnd_fast_release_foreground(hwnd);
            self.visible = false;
            fg
        } else {
            win32_bridge::allow_foreground_handoff_if_active(hwnd)
        };
        emit_clipboard_action(
            "pasteItemsBatch",
            json!({
                "ids": self.selection.selected_ids,
                "separator": sep,
                "autoPaste": auto_paste,
                "hideAfter": hide_after,
                "wasFocused": was_focused,
            }),
        );
        self.selection.selected_ids.clear();
        self.multi_select_mode = false;
        cx.notify();
    }

    pub fn batch_delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.selection.selected_ids.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.selection.selected_ids);
        self.multi_select_mode = false;
        emit_clipboard_action("deleteItems", json!({ "ids": ids, "skipPinned": false }));
        cx.notify();
    }

    pub fn trigger_reannotate_row(&mut self, row: usize) {
        if let Some(img_id) = resolve_image_item_id_for_row(&self.items, row) {
            emit_clipboard_action("editImage", json!({ "id": img_id }));
        }
    }

    pub fn move_pinned_item(&mut self, item_id: u64, move_action: i32) {
        let vis_ids = visible_pinned_ids(&self.items);
        if vis_ids.len() < 2 {
            return;
        }
        self.pin_order.pending_focus_item_id = Some(item_id);
        emit_clipboard_action(
            "movePinnedItem",
            build_move_pinned_item_payload(item_id, move_action, vis_ids),
        );
    }

    pub fn handle_card_click(
        &mut self,
        row: usize,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let ordered: Vec<u64> = self.items.iter().map(|i| i.id).collect();
        self.selection = apply_item_click_selection(
            &self.selection,
            &ordered,
            row,
            ClickModifiers {
                ctrl,
                shift,
                toggle_mode: self.multi_select_mode,
            },
        );
        self.ctx_menu.open = false;
        self.sync_active_preview_and_media(cx);

        let now = Instant::now();
        let is_double = self.last_click_row.is_some_and(|(prev_r, t)| {
            prev_r == row && now.duration_since(t) < Duration::from_millis(380)
        });
        self.last_click_row = Some((row, now));

        let can_instant_paste = !ctrl
            && !shift
            && !self.multi_select_mode
            && self.selection.selected_ids.is_empty()
            && (is_double || self.settings.single_click_paste);
        if let Some(it) = can_instant_paste
            .then(|| self.items.get(row).cloned())
            .flatten()
        {
            self.activate_item_by_id(it.id, None, None, cx);
            return;
        }
        cx.notify();
    }

    pub fn handle_card_checkbox_click(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.trash.trash_mode {
            return;
        }
        let ordered: Vec<u64> = self.items.iter().map(|i| i.id).collect();
        self.selection = apply_item_click_selection(
            &self.selection,
            &ordered,
            row,
            ClickModifiers {
                ctrl: false,
                shift: false,
                toggle_mode: true,
            },
        );
        if !self.selection.selected_ids.is_empty() {
            self.multi_select_mode = true;
        }
        self.sync_active_preview_and_media(cx);
        cx.notify();
    }

    pub fn handle_card_inline_action(&mut self, row: usize, action: &str, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(row).cloned() else {
            return;
        };
        match action {
            "copy" => self.activate_item_by_id(item.id, None, Some(false), cx),
            "pinItem" => emit_clipboard_action(
                "pinItem",
                json!({ "id": item.id, "autoOcr": false, "autoTranslate": false }),
            ),
            "reannotate" => self.trigger_reannotate_row(row),
            "pin" => emit_clipboard_action("togglePin", json!({ "id": item.id })),
            "delete" => emit_clipboard_action("deleteItem", json!({ "id": item.id })),
            "restore" => {
                emit_clipboard_action("restoreTrashItems", json!({ "ids": [item.id] }));
                let msg = self.tr_fmt("trashRestoredToast", &[("count", "1")]);
                self.show_toast(msg, cx);
            }
            "purge" => {
                emit_clipboard_action("purgeTrashItems", json!({ "ids": [item.id] }));
                let msg = self.tr("trashPurgedToast");
                self.show_toast(msg, cx);
            }
            _ => {}
        }
    }

    pub fn open_context_menu_for_row(&mut self, row: usize, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(row).cloned() else {
            return;
        };
        let (show_po, can_top, can_up, can_down) =
            context_menu_pin_order_flags(&self.items, row, self.trash.trash_mode);
        let menu_w = self.sc(204.0);
        let menu_h = self.sc(if show_po { 348.0 } else { 256.0 });
        let clamped_x = x.clamp(8.0, (self.window_width - menu_w - 8.0).max(8.0));
        let clamped_y = y.clamp(8.0, (self.window_height - menu_h - 8.0).max(8.0));
        self.ctx_menu = ContextMenuState {
            open: true,
            x: clamped_x,
            y: clamped_y,
            row: row as isize,
            item_id: item.id,
            has_rich: item.has_rich_text,
            pinned: item.pinned,
            can_pin_screen: is_item_screen_pinnable(&item),
            is_image: item.kind == "image",
            show_pin_order: show_po,
            can_pin_top: can_top,
            can_pin_up: can_up,
            can_pin_down: can_down,
        };
        self.cancel_hover_preview_now();
        cx.notify();
    }

    pub fn execute_context_menu_action(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.ctx_menu.row;
        let id = self.ctx_menu.item_id;
        self.ctx_menu.open = false;
        if id == 0 {
            cx.notify();
            return;
        }
        match action {
            "paste" => self.activate_item_by_id(id, Some(false), None, cx),
            "pastePlain" => self.activate_item_by_id(id, Some(true), None, cx),
            "copy" => self.activate_item_by_id(id, None, Some(false), cx),
            "pinScreen" => emit_clipboard_action(
                "pinItem",
                json!({ "id": id, "autoOcr": false, "autoTranslate": false }),
            ),
            "reannotate" => {
                if row >= 0 {
                    self.trigger_reannotate_row(row as usize);
                }
            }
            "queue" => emit_clipboard_action(
                "queueEnqueueIds",
                json!({ "ids": [id], "append": true, "hideAfter": false }),
            ),
            "editNote" => self.open_note_editor_for_item(id, window, cx),
            "pin" => emit_clipboard_action("togglePin", json!({ "id": id })),
            "pinMoveTop" => self.move_pinned_item(id, PIN_MOVE_TOP),
            "pinMoveUp" => self.move_pinned_item(id, PIN_MOVE_UP),
            "pinMoveDown" => self.move_pinned_item(id, PIN_MOVE_DOWN),
            "group" => {
                self.group_picker_mode = 3;
            }
            "delete" => emit_clipboard_action("deleteItem", json!({ "id": id })),
            "restore" => emit_clipboard_action("restoreTrashItems", json!({ "ids": [id] })),
            "purge" => emit_clipboard_action("purgeTrashItems", json!({ "ids": [id] })),
            _ => {}
        }
        cx.notify();
    }

    // ── 滚动 / 悬停放大预览 / 拖拽 / 置顶排序 ──────────────────────────────────

    pub fn max_list_scroll_y(&self) -> f32 {
        let total_h = (self.items.len() as f32) * self.row_height_px();
        (total_h - self.list_viewport_h).max(0.0)
    }

    pub fn clamp_list_scroll(&mut self) {
        self.list_scroll_y = self.list_scroll_y.clamp(0.0, self.max_list_scroll_y());
    }

    pub fn ensure_row_visible(&mut self, row: usize) {
        let rh = self.row_height_px();
        let top = (row as f32) * rh;
        let bottom = top + rh;
        if top < self.list_scroll_y {
            self.list_scroll_y = top;
        } else if bottom > self.list_scroll_y + self.list_viewport_h {
            self.list_scroll_y = (bottom - self.list_viewport_h).max(0.0);
        }
        self.clamp_list_scroll();
        self.prefetch_visible_thumbs();
    }

    pub fn on_list_scroll_delta(&mut self, delta_y: f32, cx: &mut Context<Self>) {
        if delta_y == 0.0 || !delta_y.is_finite() {
            return;
        }
        self.list_scroll_y = (self.list_scroll_y - delta_y).clamp(0.0, self.max_list_scroll_y());
        self.cancel_hover_preview_now();
        let generation = self.scroll_freeze.on_scroll_activity();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SCROLL_FREEZE_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.scroll_freeze.try_unfreeze(generation) {
                    cx.notify();
                }
            });
        })
        .detach();
        self.prefetch_visible_thumbs();
        cx.notify();
    }

    pub fn cancel_hover_preview_now(&mut self) {
        if self.hover_preview.reset_and_take_was_open() {
            emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
        }
    }

    pub fn on_card_hover_changed(
        &mut self,
        row: usize,
        hovered: bool,
        anchor_y_dip: f32,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            self.list_hover_row = Some(row);
        } else if self.list_hover_row == Some(row) {
            self.list_hover_row = None;
        }
        let item = self.items.get(row).cloned();
        let hwnd = win32_bridge::active_hwnd();
        let inside = win32_bridge::is_cursor_inside_client_area(hwnd);

        if hovered {
            let decision = self.hover_preview.plan_hover_enter_at(
                &self.settings,
                self.overlay_blocks_hover_preview(),
                self.dragging_card || self.pin_order.drag_source_row.is_some(),
                inside,
                Instant::now(),
                item.as_ref(),
            );
            match decision {
                HoverEnterDecision::Ignore => {}
                HoverEnterDecision::HideExisting => {
                    emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
                }
                HoverEnterDecision::ShowNow(id) => {
                    emit_clipboard_action(
                        "hoverPreviewShow",
                        build_hover_show_payload(id, anchor_y_dip),
                    );
                }
                HoverEnterDecision::ScheduleOpen { item_id, timer_gen } => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(HOVER_PREVIEW_OPEN_DELAY_MS))
                            .await;
                        let _ = this.update(cx, |v, _cx| {
                            let h = win32_bridge::active_hwnd();
                            let ok = v.hover_preview.try_commit_scheduled_open_with_gen(
                                timer_gen,
                                item_id,
                                &v.settings,
                                v.overlay_blocks_hover_preview(),
                                v.dragging_card || v.pin_order.drag_source_row.is_some(),
                                win32_bridge::is_cursor_inside_client_area(h),
                                v.visible,
                                Instant::now(),
                            );
                            if ok {
                                emit_clipboard_action(
                                    "hoverPreviewShow",
                                    build_hover_show_payload(item_id, anchor_y_dip),
                                );
                            }
                        });
                    })
                    .detach();
                }
            }
        } else {
            let id = item.map(|i| i.id).unwrap_or(0);
            if self.hover_preview.plan_hover_leave(id) {
                let hide_gen = self.hover_preview.arm_hide_grace_timer();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(HOVER_PREVIEW_HIDE_GRACE_MS))
                        .await;
                    let _ = this.update(cx, |v, _cx| {
                        if v.hover_preview.try_commit_scheduled_hide(hide_gen) {
                            emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub fn try_start_card_drag_on_move(&mut self, cur_x: f32, cur_y: f32, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_card_drag.clone() else {
            return;
        };
        let dx = cur_x - pending.start_x;
        let dy = cur_y - pending.start_y;
        let hwnd = win32_bridge::active_hwnd();

        if let Some(trigger) = pending.trigger {
            let threshold = trigger.threshold_px();
            if dx * dx + dy * dy < threshold * threshold {
                return;
            }
            let item = self.items.get(pending.row);
            let eligible = evaluate_pin_drag_eligibility(PinDragEligibility {
                trigger: Some(trigger),
                item_pinnable: item.is_some_and(is_item_screen_pinnable),
                trash_mode: self.trash.trash_mode,
                multi_select_mode: self.multi_select_mode,
                has_checked_items: !self.selection.selected_ids.is_empty(),
                editing_active: self.is_typing_in_editor(),
                already_dragging: self.dragging_card,
                pin_reorder_dragging: self.pin_order.drag_source_row.is_some(),
                within_double_click_guard: false,
            });
            self.pending_card_drag = None;
            if eligible
                && win32_bridge::request_begin_pin_drag(hwnd, pending.item_id, trigger.as_u32())
            {
                self.dragging_card = true;
                if self.hover_preview.arm_post_drag_suppression(Instant::now()) {
                    emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
                }
                cx.notify();
            }
            return;
        }

        if dx * dx + dy * dy < 25.0 {
            return;
        }
        self.pending_card_drag = None;
        if self.trash.trash_mode || self.is_typing_in_editor() || self.dragging_card {
            return;
        }
        if win32_bridge::request_begin_native_drag(hwnd, pending.item_id) {
            self.dragging_card = true;
            if self.hover_preview.arm_post_drag_suppression(Instant::now()) {
                emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
            }
            cx.notify();
        }
    }

    pub fn on_drag_ended(&mut self, cx: &mut Context<Self>) {
        self.dragging_card = false;
        self.pending_card_drag = None;
        self.pin_order.reset_drag();
        if self.hover_preview.arm_post_drag_suppression(Instant::now()) {
            emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
        }
        cx.notify();
    }

    pub fn start_pin_reorder_drag(&mut self, row: usize, cx: &mut Context<Self>) {
        if !can_reorder_pinned_list(
            &self.items,
            self.trash.trash_mode,
            self.multi_select_mode || !self.selection.selected_ids.is_empty(),
        ) {
            return;
        }
        if let Some(item) = self.items.get(row).filter(|i| i.pinned) {
            self.pin_order.drag_source_row = Some(row);
            self.pin_order.drag_source_id = item.id;
            self.pin_order.drop_target_id = None;
            self.pin_order.drop_indicator_slot = -1;
            self.cancel_hover_preview_now();
            cx.notify();
        }
    }

    pub fn update_pin_reorder_drag(&mut self, list_local_y: f32, cx: &mut Context<Self>) {
        let Some(drag_row) = self.pin_order.drag_source_row else {
            return;
        };
        let pinned_cnt = visible_pinned_count(&self.items);
        let rh = self.row_height_px();
        if let Some((target_row, insert_after, slot)) = compute_pin_drop_indicator(
            list_local_y,
            -self.list_scroll_y,
            rh,
            pinned_cnt,
            drag_row,
        ) {
            self.pin_order.drop_target_id = self.items.get(target_row).map(|i| i.id);
            self.pin_order.drop_insert_after = insert_after;
            self.pin_order.drop_indicator_slot = slot;
        } else {
            self.pin_order.drop_target_id = None;
            self.pin_order.drop_indicator_slot = -1;
        }
        cx.notify();
    }

    pub fn commit_pin_reorder_drag(&mut self, cx: &mut Context<Self>) {
        let drag_id = self.pin_order.drag_source_id;
        let target_id = self.pin_order.drop_target_id;
        let insert_after = self.pin_order.drop_insert_after;
        self.pin_order.reset_drag();
        if let Some(tid) = target_id
            && drag_id != 0 && tid != 0 && drag_id != tid {
                self.pin_order.pending_focus_item_id = Some(drag_id);
                emit_clipboard_action(
                    "reorderPinnedItem",
                    build_reorder_pinned_item_payload(drag_id, tid, insert_after),
                );
            }
        cx.notify();
    }

    // ── 键盘路由 & Win32 本地事件 ─────────────────────────────────────────────

    fn is_search_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.search_input.read(cx).focus_handle(cx).is_focused(window)
    }

    fn is_detail_viewer_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.detail_viewer
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    }

    pub fn handle_nav_key_payload(
        &mut self,
        nav: NavKeyPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_keyboard_command(&nav.key, nav.digit, nav.shift, window, cx);
    }

    pub fn handle_local_win32_event(
        &mut self,
        ev: LocalWin32Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            LocalWin32Event::FocusChanged(focused) => {
                self.window_focused = focused;
                cx.notify();
            }
            LocalWin32Event::ImeChanged(composing) => {
                self.ime_composing = composing;
                cx.notify();
            }
            LocalWin32Event::MaximizedChanged(maxd) => {
                self.maximized = maxd;
                cx.notify();
            }
            LocalWin32Event::DpiChanged(dpi) => {
                self.dpi = dpi.max(96);
                self.prefetch_visible_thumbs();
                cx.notify();
            }
            LocalWin32Event::PointerGrabCancel => {
                self.splitting_drag = false;
                self.scrollbar_dragging = false;
                self.pending_card_drag = None;
                self.pin_order.reset_drag();
                cx.notify();
            }
            LocalWin32Event::SystemCapabilitiesChanged => {
                self.high_contrast = tools3000_win32_shell::runtime_capabilities().high_contrast;
                self.recompute_effective_ui_scale();
                cx.notify();
            }
            LocalWin32Event::KeyCommand {
                key, digit, shift, ..
            } => {
                self.dispatch_keyboard_command(key, digit, shift, window, cx);
            }
            LocalWin32Event::GroupNavFallback {
                step,
                is_bare_arrow,
            } => {
                let search_focused = self.is_search_focused(window, cx);
                let viewer_focused = self.is_detail_viewer_focused(window, cx);
                if !viewer_focused
                    && should_trigger_group_switch_key(
                        self.is_typing_in_editor(),
                        !self.groups.is_empty(),
                        search_focused,
                        self.search_query.is_empty(),
                        !is_bare_arrow,
                    )
                    && !self.trash.trash_mode
                {
                    self.step_group(step, cx);
                }
            }
            LocalWin32Event::EnterFallback { shift } => {
                if !self.is_detail_viewer_focused(window, cx)
                    && should_dispatch_enter_fallback(
                        self.visible,
                        self.ime_composing,
                        false,
                        self.detail_is_editing,
                        self.creating_group,
                        !self.renaming_group_id.is_empty(),
                        self.group_picker_mode != 0,
                        self.ctx_menu.open,
                    )
                {
                    self.dispatch_keyboard_command("Enter", 0, shift, window, cx);
                }
            }
        }
    }

    pub fn dispatch_keyboard_command(
        &mut self,
        key: &str,
        digit: i32,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_higher_modal = self.ctx_menu.open
            || self.group_picker_mode != 0
            || self.editing_note_item_id != 0
            || self.detail_is_editing
            || self.creating_group
            || !self.renaming_group_id.is_empty();
        let search_focused = self.is_search_focused(window, cx);
        let trash_key = if key == "AltDigit" {
            format!("AltDigit:{digit}")
        } else {
            key.to_string()
        };

        match classify_trash_key_command(
            &trash_key,
            self.trash.trash_mode,
            self.trash.undo_toast_visible,
            self.trash.empty_confirm_armed,
            has_higher_modal,
            self.is_typing_in_editor(),
            search_focused,
            self.search_query.is_empty(),
            self.ctx_menu.open,
        ) {
            TrashKeyDecision::TriggerUndo => {
                self.trigger_undo_trash(cx);
                return;
            }
            TrashKeyDecision::CancelEmptyConfirm => {
                self.trash.cancel_empty_confirm();
                cx.notify();
                return;
            }
            TrashKeyDecision::ExitTrashMode => {
                self.toggle_trash_mode(cx);
                return;
            }
            TrashKeyDecision::RestoreActive => {
                if let Some(it) = self.active_item().cloned() {
                    emit_clipboard_action("restoreTrashItems", json!({ "ids": [it.id] }));
                    let msg = self.tr_fmt("trashRestoredToast", &[("count", "1")]);
                    self.show_toast(msg, cx);
                }
                return;
            }
            TrashKeyDecision::PurgeActive => {
                if let Some(it) = self.active_item().cloned() {
                    emit_clipboard_action("purgeTrashItems", json!({ "ids": [it.id] }));
                    let msg = self.tr("trashPurgedToast");
                    self.show_toast(msg, cx);
                }
                return;
            }
            TrashKeyDecision::Swallow => return,
            TrashKeyDecision::PassThrough => {}
        }

        if let Some(move_act) = pin_move_action_from_command(key) {
            if let Some(it) = self.active_item().filter(|i| i.pinned).cloned() {
                self.move_pinned_item(it.id, move_act);
            }
            return;
        }

        let ordered: Vec<u64> = self.items.iter().map(|i| i.id).collect();
        let step_page = page_step_for_density(self.effective_density());
        match key {
            "ArrowUp" => self.move_active_by(-1, shift, &ordered, cx),
            "ArrowDown" => self.move_active_by(1, shift, &ordered, cx),
            "PageUp" => self.move_active_by(-step_page, shift, &ordered, cx),
            "PageDown" => self.move_active_by(step_page, shift, &ordered, cx),
            "Enter" => {
                win32_bridge::mark_enter_handled();
                if !self.selection.selected_ids.is_empty() {
                    self.batch_merge_paste(cx);
                } else {
                    self.activate_selected_item(if shift { Some(true) } else { None }, cx);
                }
            }
            "Escape" => {
                win32_bridge::mark_escape_handled();
                if self.ctx_menu.open {
                    self.ctx_menu.open = false;
                } else if self.group_picker_mode != 0 {
                    self.group_picker_mode = 0;
                } else if self.editing_note_item_id != 0 {
                    self.editing_note_item_id = 0;
                } else if self.detail_is_editing {
                    self.detail_is_editing = false;
                } else if self.creating_group {
                    self.creating_group = false;
                } else if !self.renaming_group_id.is_empty() {
                    self.renaming_group_id.clear();
                } else if !self.selection.selected_ids.is_empty() || self.multi_select_mode {
                    self.selection.selected_ids.clear();
                    self.multi_select_mode = false;
                } else {
                    self.request_hide_window(cx);
                    return;
                }
                cx.notify();
            }
            "FocusSearch" => self.focus_search_input(window, cx),
            "TogglePin" => {
                if let Some(it) = self.active_item().cloned() {
                    emit_clipboard_action("togglePin", json!({ "id": it.id }));
                }
            }
            "EditNote" => {
                if let Some(it) = self.active_item().cloned() {
                    self.open_note_editor_for_item(it.id, window, cx);
                }
            }
            "AltDigit" => {
                if (1..=9).contains(&digit)
                    && let Some(it) = self.items.get((digit - 1) as usize).cloned() {
                        self.activate_item_by_id(
                            it.id,
                            if shift { Some(true) } else { None },
                            None,
                            cx,
                        );
                    }
            }
            "SelectAll" => {
                if !self.is_typing_in_editor()
                    && !search_focused
                    && !self.is_detail_viewer_focused(window, cx)
                {
                    self.selection = apply_select_all(&self.selection, &ordered);
                    if !self.selection.selected_ids.is_empty() {
                        self.multi_select_mode = true;
                    }
                    cx.notify();
                }
            }
            "Space" => {
                if !self.is_typing_in_editor()
                    && !search_focused
                    && !self.is_detail_viewer_focused(window, cx)
                {
                    self.selection = apply_toggle_active_selection(&self.selection, &ordered);
                    if !self.selection.selected_ids.is_empty() {
                        self.multi_select_mode = true;
                    }
                    cx.notify();
                }
            }
            "Delete"
                if !self.is_typing_in_editor()
                    && !search_focused
                    && !self.is_detail_viewer_focused(window, cx) =>
            {
                if !self.selection.selected_ids.is_empty() {
                    self.batch_delete_selected(cx);
                } else if let Some(it) = self.active_item().cloned() {
                    emit_clipboard_action("deleteItem", json!({ "id": it.id }));
                }
            }
            _ => {}
        }
    }

    fn move_active_by(
        &mut self,
        delta: i32,
        shift: bool,
        ordered: &[u64],
        cx: &mut Context<Self>,
    ) {
        if ordered.is_empty() {
            return;
        }
        if shift && !self.trash.trash_mode {
            self.selection = apply_range_extend_by_keyboard(
                &self.selection,
                ordered,
                delta,
                self.multi_select_mode,
            );
            if !self.selection.selected_ids.is_empty() {
                self.multi_select_mode = true;
            }
        } else {
            let last = (ordered.len() - 1) as i32;
            let cur = self.selection.active_index.min(ordered.len() - 1) as i32;
            let next = (cur + delta).clamp(0, last) as usize;
            self.selection.active_index = next;
            self.selection.anchor_id = ordered.get(next).copied();
        }
        self.ensure_row_visible(self.selection.active_index);
        self.sync_active_preview_and_media(cx);
        cx.notify();
    }

    pub(crate) fn on_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ime_composing {
            return;
        }
        let k = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let alt = ev.keystroke.modifiers.alt;
        let shift = ev.keystroke.modifiers.shift;
        if self.detail_is_editing && ctrl && k.eq_ignore_ascii_case("enter") {
            self.commit_detail_text_edit(cx);
            return;
        }
        let viewer_focused = self.is_detail_viewer_focused(window, cx);
        if !ctrl && !alt {
            match k {
                "up" => {
                    if !viewer_focused || !shift {
                        if viewer_focused {
                            window.focus(&self.focus_handle, cx);
                        }
                        self.dispatch_keyboard_command("ArrowUp", 0, shift, window, cx);
                    }
                }
                "down" => {
                    if !viewer_focused || !shift {
                        if viewer_focused {
                            window.focus(&self.focus_handle, cx);
                        }
                        self.dispatch_keyboard_command("ArrowDown", 0, shift, window, cx);
                    }
                }
                "pageup" => {
                    if !viewer_focused || !shift {
                        self.dispatch_keyboard_command("PageUp", 0, shift, window, cx);
                    }
                }
                "pagedown" => {
                    if !viewer_focused || !shift {
                        self.dispatch_keyboard_command("PageDown", 0, shift, window, cx);
                    }
                }
                "enter" => {
                    if !self.is_typing_in_editor() && !viewer_focused {
                        self.dispatch_keyboard_command("Enter", 0, shift, window, cx);
                    }
                }
                "escape" => self.dispatch_keyboard_command("Escape", 0, false, window, cx),
                "space" => {
                    if !viewer_focused {
                        self.dispatch_keyboard_command("Space", 0, false, window, cx);
                    }
                }
                "delete" => {
                    if !viewer_focused {
                        self.dispatch_keyboard_command("Delete", 0, false, window, cx);
                    }
                }
                "left" | "right" if !viewer_focused => {
                    win32_bridge::mark_group_nav_handled();
                    let search_focused = self.is_search_focused(window, cx);
                    if should_trigger_group_switch_key(
                        self.is_typing_in_editor(),
                        !self.groups.is_empty(),
                        search_focused,
                        self.search_query.is_empty(),
                        false,
                    ) && !self.trash.trash_mode
                    {
                        self.step_group(if k == "left" { -1 } else { 1 }, cx);
                    }
                }
                _ => {}
            }
        } else if ctrl && !alt && !shift && k.eq_ignore_ascii_case("a") && !viewer_focused {
            self.dispatch_keyboard_command("SelectAll", 0, false, window, cx);
        } else if ctrl
            && !alt
            && !shift
            && k.eq_ignore_ascii_case("z")
            && self.trash.undo_toast_visible
        {
            self.dispatch_keyboard_command("UndoTrash", 0, false, window, cx);
        }
    }
}

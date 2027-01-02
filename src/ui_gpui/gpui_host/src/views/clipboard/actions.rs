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
    PIN_MOVE_DOWN, PIN_MOVE_TOP, PIN_MOVE_UP,
};
use t3k_clipboard_ui_core::protocol::{
    apply_density_scope_hint_decision, cycle_list_density_for_state, page_step_for_density,
    should_show_density_scope_hint, NavKeyPayload, UndoToastPayload,
};
use t3k_clipboard_ui_core::scroll_pool::SCROLL_FREEZE_DEBOUNCE_MS;
use t3k_clipboard_ui_core::selection::{
    apply_item_click_selection, apply_range_extend_by_keyboard, apply_select_all,
    apply_toggle_active_selection, ClickModifiers,
};
use t3k_clipboard_ui_core::state_helpers::{
    attach_was_focused_flag, build_paste_item_action, resolve_effective_plain_text,
};
use t3k_clipboard_ui_core::viewport_cache::CLIPBOARD_SAFE_SELECT_ALL_CAP;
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
        self.editing_note_item_id = 0;
        self.detail_is_editing = false;
        self.clear_history_confirm = false;
        self.density_scope_hint_visible = false;
        self.dragging_card = false;
        self.pending_card_drag = None;
        self.suppress_next_click_item_id = None;
        self.last_mouse_down_double_row = None;
        self.pin_order.reset_drag();
        self.scroll_freeze.reset();
        self.trash.reset_ephemeral();
        win32_bridge::set_undo_toast_active(false);
        self.tooltip = None;
        self.cancel_hover_preview_now();
    }

    pub fn request_interactive_focus(&mut self) {
        let hwnd = win32_bridge::active_hwnd();
        // 严禁在 GPUI MouseDown / InputEvent::Focus 持锁栈中调用阻塞 50ms 的 SendMessageTimeoutW 或 SwitchToThisWindow；
        // 优先经去重 IPC 委托高权限 P1 破除 UIPI/前景锁，本地仅走非阻塞快路径。
        win32_bridge::emit_request_focus_coalesced(hwnd, "interactiveFocus", false);
        let _ = win32_bridge::activate_window_for_typing_fast(hwnd);
        self.window_focused = true;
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
                "groupId": "",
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
        self.editing_note_item_id = item.id;
        self.cancel_hover_preview_now();
        self.request_interactive_focus();
        self.note_input.update(cx, |s, cx| {
            s.set_value(item.note, window, cx);
            s.focus(window, cx);
            if !s.value().is_empty() {
                s.select_all(window, cx);
            }
        });
        cx.notify();
    }

    pub fn submit_editing_note(&mut self, note: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.editing_note_item_id;
        self.editing_note_item_id = 0;
        if id != 0 {
            emit_clipboard_action("setItemNote", json!({ "id": id, "note": note.trim() }));
            let msg = self.tr("noteSavedToast");
            self.show_toast(msg, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    // ── 详情文本内联编辑（对齐 main：支持 text 与 color 条目编辑） ────────────

    pub fn begin_detail_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .detail_item
            .as_ref()
            .filter(|i| i.kind == "text" || i.kind == "color")
        else {
            return;
        };
        let raw = item
            .text
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(if item.kind == "color" && !item.color_hex.is_empty() {
                item.color_hex.as_str()
            } else {
                item.preview.as_str()
            })
            .to_string();
        self.detail_is_editing = true;
        self.request_interactive_focus();
        self.detail_editor.update(cx, |ed, cx| {
            ed.set_value(raw, window, cx);
            ed.focus(window, cx);
        });
        cx.notify();
    }

    pub fn commit_detail_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.detail_is_editing {
            return;
        }
        let text = self.detail_editor.read(cx).value().to_string();
        if let Some(it) = self.detail_item.as_ref() {
            emit_clipboard_action("updateItemText", json!({ "id": it.id, "text": text }));
        }
        self.detail_is_editing = false;
        window.focus(&self.focus_handle, cx);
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
        if let Some(img_id) = self
            .item_at(row)
            .filter(|i| i.kind == "image")
            .map(|i| i.id)
        {
            emit_clipboard_action("editImage", json!({ "id": img_id }));
        }
    }

    pub fn move_pinned_item(&mut self, item_id: u64, move_action: i32) {
        let vis_ids = self.viewport.visible_pinned_ids();
        if vis_ids.len() < 2 {
            return;
        }
        self.pin_order.pending_focus_item_id = Some(item_id);
        emit_clipboard_action(
            "movePinnedItem",
            build_move_pinned_item_payload(item_id, move_action, vis_ids),
        );
    }

    /// 构造局部已加载窗口有序 ID 切片及行号偏移映射，确保百万级列表点击/范围选 O(1) 不建百万数组。
    fn build_selection_window_ids(&self, focus_row: usize) -> (usize, Vec<u64>) {
        let total = self.total_rows();
        if total == 0 {
            return (0, Vec::new());
        }
        let anchor_row = self
            .selection
            .anchor_id
            .and_then(|aid| self.viewport.find_row_by_id(aid))
            .unwrap_or(focus_row);
        let lo = anchor_row.min(focus_row).saturating_sub(32);
        let hi = anchor_row
            .max(focus_row)
            .saturating_add(32)
            .min(total - 1);
        let capped_hi = hi.min(lo.saturating_add(CLIPBOARD_SAFE_SELECT_ALL_CAP * 2));
        let mut ids = Vec::with_capacity(capped_hi - lo + 1);
        for r in lo..=capped_hi {
            ids.push(self.item_at(r).map(|i| i.id).unwrap_or(0));
        }
        (lo, ids)
    }

    /// 左键按下即时高亮该行并刷新右侧预览（0 抬起延迟，对齐 main 手感）；记录原生 click_count>=2 双击
    pub fn handle_card_left_mouse_down(
        &mut self,
        row: usize,
        ctrl: bool,
        shift: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suppress_next_click_item_id = None;
        self.last_mouse_down_double_row = (click_count >= 2).then_some(row);
        self.ctx_menu.open = false;
        if !ctrl
            && !shift
            && !self.multi_select_mode
            && self.selection.selected_ids.is_empty()
            && let Some(item_id) = self.item_at(row).map(|item| item.id)
        {
            let changed = self.selection.active_index != row;
            self.selection.active_index = row;
            self.selection.anchor_id = Some(item_id);
            if changed {
                self.sync_active_preview_and_media(cx);
                cx.notify();
            }
        }
        // 若此前焦点停留在搜索框或详情只读区，点击卡片时归还根焦点以便直接按 Space/Delete/Ctrl+C/Home/End
        if self.window_focused
            && (self.is_search_focused(window, cx) || self.is_detail_viewer_focused(window, cx))
        {
            window.focus(&self.focus_handle, cx);
        }
    }

    pub fn handle_card_click(
        &mut self,
        row: usize,
        ctrl: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clicked_item_id = self.item_at(row).map(|i| i.id);
        // 拖拽触发或取消后的抬起事件严禁误触单击/双击粘贴
        if let Some(sup_id) = self.suppress_next_click_item_id.take()
            && clicked_item_id == Some(sup_id)
        {
            self.last_mouse_down_double_row = None;
            return;
        }

        let (base_row, window_ids) = self.build_selection_window_ids(row);
        if row >= base_row && row - base_row < window_ids.len() {
            let mut rel_sel = self.selection.clone();
            rel_sel.active_index = self.selection.active_index.saturating_sub(base_row);
            let mut next_sel = apply_item_click_selection(
                &rel_sel,
                &window_ids,
                row - base_row,
                ClickModifiers {
                    ctrl,
                    shift,
                    toggle_mode: self.multi_select_mode,
                },
            );
            next_sel.selected_ids.retain(|&id| id != 0);
            next_sel.active_index = row;
            self.selection = next_sel;
        }
        self.ctx_menu.open = false;
        self.sync_active_preview_and_media(cx);

        let now = Instant::now();
        let dbl_ms = win32_bridge::system_double_click_time_ms();
        let native_double = self.last_mouse_down_double_row.take() == Some(row);
        let timed_double = self.last_click_row.is_some_and(|(prev_r, t)| {
            prev_r == row && now.duration_since(t) <= Duration::from_millis(dbl_ms)
        });
        let is_double = native_double || timed_double;
        if is_double {
            // 消费双击后清零，避免三连击重复双贴
            self.last_click_row = None;
        } else {
            self.last_click_row = Some((row, now));
        }

        let can_instant_paste = !ctrl
            && !shift
            && !self.multi_select_mode
            && self.selection.selected_ids.is_empty()
            && (is_double || self.settings.single_click_paste);
        if let Some(it) = can_instant_paste
            .then(|| self.item_at(row).cloned())
            .flatten()
        {
            self.activate_item_by_id(it.id, None, None, cx);
            return;
        }
        if self.window_focused && !self.is_typing_in_editor() {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub fn handle_card_checkbox_click(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.trash.trash_mode {
            return;
        }
        let (base_row, window_ids) = self.build_selection_window_ids(row);
        if row >= base_row && row - base_row < window_ids.len() {
            let mut rel_sel = self.selection.clone();
            rel_sel.active_index = self.selection.active_index.saturating_sub(base_row);
            let mut next_sel = apply_item_click_selection(
                &rel_sel,
                &window_ids,
                row - base_row,
                ClickModifiers {
                    ctrl: false,
                    shift: false,
                    toggle_mode: true,
                },
            );
            next_sel.selected_ids.retain(|&id| id != 0);
            next_sel.active_index = row;
            self.selection = next_sel;
        }
        if !self.selection.selected_ids.is_empty() {
            self.multi_select_mode = true;
        }
        self.sync_active_preview_and_media(cx);
        cx.notify();
    }

    pub fn handle_card_inline_action(&mut self, row: usize, action: &str, cx: &mut Context<Self>) {
        let Some(item) = self.item_at(row).cloned() else {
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

    /// 命中测试：按窗口局部坐标反推命中的列表行号（供右键菜单打开期间单次右键切换目标卡片使用）
    pub fn hit_test_list_row_at_window_pos(&self, x: f32, y: f32) -> Option<usize> {
        let top = self.compute_top_chrome_height_px();
        let bottom = top + self.list_viewport_h;
        if y < top || y >= bottom {
            return None;
        }
        let show_preview = self.show_preview_pane_effective();
        let split_w = if show_preview {
            (self.window_width * self.split_ratio.clamp(0.34, 0.72)).round()
        } else {
            self.window_width
        };
        let (list_left, list_right) = if self.is_rtl() && show_preview {
            (self.window_width - split_w, self.window_width)
        } else {
            (0.0, split_w)
        };
        if x < list_left || x >= list_right {
            return None;
        }
        let rh = self.row_height_px() as f64;
        if rh <= 0.0 {
            return None;
        }
        let row = (((y - top) as f64 + self.list_scroll_y) / rh).floor() as isize;
        if row >= 0 && (row as usize) < self.total_rows() {
            Some(row as usize)
        } else {
            None
        }
    }

    pub fn open_context_menu_for_row(&mut self, row: usize, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(item) = self.item_at(row).cloned() else {
            return;
        };
        // 对齐 main:ui_runtime.rs:2466：右键某行同时选中该行并同步右侧详情预览
        if self.selection.active_index != row {
            self.selection.active_index = row;
            self.selection.anchor_id = Some(item.id);
            self.sync_active_preview_and_media(cx);
        }
        let (show_po, can_top, can_up, can_down) = context_menu_pin_order_flags(
            self.viewport.first_page_slice(),
            row,
            self.trash.trash_mode,
        );
        let menu_w = self.sc(236.0);
        let menu_h = self.sc(if show_po { 340.0 } else { 252.0 });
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
            "delete" => emit_clipboard_action("deleteItem", json!({ "id": id })),
            "restore" => emit_clipboard_action("restoreTrashItems", json!({ "ids": [id] })),
            "purge" => emit_clipboard_action("purgeTrashItems", json!({ "ids": [id] })),
            _ => {}
        }
        if action != "editNote" && self.window_focused {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    // ── 滚动 / 悬停放大预览 / 拖拽 / 置顶排序 ──────────────────────────────────

    pub fn max_list_scroll_y(&self) -> f64 {
        let total_h = (self.total_rows() as f64) * (self.row_height_px() as f64);
        (total_h - self.list_viewport_h as f64).max(0.0)
    }

    pub fn clamp_list_scroll(&mut self) {
        self.list_scroll_y = self.list_scroll_y.clamp(0.0, self.max_list_scroll_y());
    }

    pub fn ensure_row_visible(&mut self, row: usize) {
        let rh = self.row_height_px() as f64;
        let top = (row as f64) * rh;
        let bottom = top + rh;
        let vp_h = self.list_viewport_h as f64;
        if top < self.list_scroll_y {
            self.list_scroll_y = top;
        } else if bottom > self.list_scroll_y + vp_h {
            self.list_scroll_y = (bottom - vp_h).max(0.0);
        }
        self.clamp_list_scroll();
        self.ensure_viewport_pages_loaded();
        self.prefetch_visible_thumbs();
    }

    pub fn on_list_scroll_delta(&mut self, delta_y: f32, cx: &mut Context<Self>) {
        if delta_y == 0.0 || !delta_y.is_finite() {
            return;
        }
        self.list_scroll_y =
            (self.list_scroll_y - delta_y as f64).clamp(0.0, self.max_list_scroll_y());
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
        self.ensure_viewport_pages_loaded();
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
        let item = self.item_at(row).cloned();
        let hwnd = win32_bridge::active_hwnd();
        let inside = win32_bridge::is_cursor_inside_client_area(hwnd);

        if hovered {
            let preview_pane_visible = self.show_preview_pane_effective();
            let decision = self.hover_preview.plan_hover_enter_effective_at(
                &self.settings,
                preview_pane_visible,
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
                            let ok = v.hover_preview.try_commit_scheduled_open_effective_with_gen(
                                timer_gen,
                                item_id,
                                &v.settings,
                                v.show_preview_pane_effective(),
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
            let item = self.item_at(pending.row);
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
                self.suppress_next_click_item_id = Some(pending.item_id);
                if self.hover_preview.arm_post_drag_suppression(Instant::now()) {
                    emit_clipboard_action("hoverPreviewHide", build_hover_hide_payload());
                }
                cx.notify();
            }
            return;
        }

        // 对齐 main 拖拽启动阈值：7px (7*7 = 49.0)，防双击微晃误触发拖放
        if dx * dx + dy * dy < 49.0 {
            return;
        }
        self.pending_card_drag = None;
        if self.trash.trash_mode || self.is_typing_in_editor() || self.dragging_card {
            return;
        }
        let drag_ids = resolve_ordered_drag_item_ids(pending.item_id, &self.selection.selected_ids);
        if win32_bridge::request_begin_native_drag_items(hwnd, drag_ids) {
            self.dragging_card = true;
            self.suppress_next_click_item_id = Some(pending.item_id);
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
            self.viewport.first_page_slice(),
            self.trash.trash_mode,
            self.multi_select_mode || !self.selection.selected_ids.is_empty(),
        ) {
            return;
        }
        if let Some(item_id) = self.item_at(row).filter(|i| i.pinned).map(|i| i.id) {
            self.pin_order.drag_source_row = Some(row);
            self.pin_order.drag_source_id = item_id;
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
        let pinned_cnt = self.viewport.visible_pinned_count();
        let rh = self.row_height_px();
        if let Some((target_row, insert_after, slot)) = compute_pin_drop_indicator(
            list_local_y,
            -(self.list_scroll_y as f32),
            rh,
            pinned_cnt,
            drag_row,
        ) {
            self.pin_order.drop_target_id = self.item_at(target_row).map(|i| i.id);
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
                self.sync_window_material_chrome(window);
                cx.notify();
            }
            LocalWin32Event::MouseLeave => {
                let had_hover = self.list_hover_row.take().is_some();
                self.cancel_hover_preview_now();
                if had_hover {
                    cx.notify();
                }
            }
            LocalWin32Event::KeyCommand {
                key, digit, shift, ..
            } => {
                self.dispatch_keyboard_command(key, digit, shift, window, cx);
            }
            LocalWin32Event::GroupNavFallback { .. } => {
                // 白名单 #4 已移除分组管理，忽略旧事件
            }
            LocalWin32Event::EnterFallback { shift } => {
                if !self.is_detail_viewer_focused(window, cx)
                    && !self.is_ime_composing_any(cx)
                    && self.editing_note_item_id == 0
                    && should_dispatch_enter_fallback(
                        self.visible,
                        self.ime_composing,
                        false,
                        self.detail_is_editing,
                        false,
                        false,
                        false,
                        self.ctx_menu.open,
                    )
                {
                    self.dispatch_keyboard_command("Enter", 0, shift, window, cx);
                }
            }
        }
    }

    /// 窗口级全链路按键捕获（`cx.intercept_keystrokes` 回调）：
    /// 保障即使焦点在搜索框内，Up/Down/PageUp/PageDown/Enter/Shift+Enter/Esc/Ctrl+C/Tab 仍 100% 顺滑直达列表，
    /// 同时完整避让 IME 组字态、内联编辑、备注弹窗与划词选区复制。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn handle_intercepted_keystroke(
        &mut self,
        key: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.visible || platform || self.is_ime_composing_any(cx) {
            return false;
        }
        // 1. 详情内联编辑态：仅接管 Ctrl+Enter 保存与 Esc 取消，其余全部放行给文本域
        if self.detail_is_editing {
            if ctrl && !alt && !shift && key.eq_ignore_ascii_case("enter") {
                self.commit_detail_text_edit(window, cx);
                return true;
            }
            if !ctrl && !alt && !shift && key.eq_ignore_ascii_case("escape") {
                self.dispatch_keyboard_command("Escape", 0, false, window, cx);
                return true;
            }
            return false;
        }
        // 2. 备注编辑弹窗态：仅接管 Esc 取消，Enter 交由 note_input 订阅提交
        if self.editing_note_item_id != 0 {
            if !ctrl && !alt && !shift && key.eq_ignore_ascii_case("escape") {
                self.dispatch_keyboard_command("Escape", 0, false, window, cx);
                return true;
            }
            return false;
        }

        let search_focused = self.is_search_focused(window, cx);
        let viewer_focused = self.is_detail_viewer_focused(window, cx);

        // 3. 全局 Esc 分层退出（右键菜单 -> 清空确认 -> 回收站 -> 多选 -> 清搜索词 -> 关窗）
        if !ctrl && !alt && !shift && key.eq_ignore_ascii_case("escape") {
            self.dispatch_keyboard_command("Escape", 0, false, window, cx);
            return true;
        }

        // 4. 上下导航 / 翻页：即使搜索框获焦也直接操作列表，绝不被 Input 吞掉！
        if !ctrl && !alt {
            match key {
                "up" => {
                    if !viewer_focused || !shift {
                        if viewer_focused {
                            window.focus(&self.focus_handle, cx);
                        }
                        self.dispatch_keyboard_command("ArrowUp", 0, shift, window, cx);
                        return true;
                    }
                }
                "down" => {
                    if !viewer_focused || !shift {
                        if viewer_focused {
                            window.focus(&self.focus_handle, cx);
                        }
                        self.dispatch_keyboard_command("ArrowDown", 0, shift, window, cx);
                        return true;
                    }
                }
                "pageup" => {
                    if !viewer_focused || !shift {
                        self.dispatch_keyboard_command("PageUp", 0, shift, window, cx);
                        return true;
                    }
                }
                "pagedown" => {
                    if !viewer_focused || !shift {
                        self.dispatch_keyboard_command("PageDown", 0, shift, window, cx);
                        return true;
                    }
                }
                "enter" => {
                    if !self.ctx_menu.open && !viewer_focused {
                        self.dispatch_keyboard_command("Enter", 0, shift, window, cx);
                        return true;
                    }
                }
                "tab" if !shift && !self.ctx_menu.open => {
                    if search_focused {
                        window.focus(&self.focus_handle, cx);
                    } else {
                        self.focus_search_input(window, cx);
                    }
                    return true;
                }
                "home" if !shift && !viewer_focused && (!search_focused || self.search_query.is_empty()) => {
                    self.dispatch_keyboard_command("Home", 0, false, window, cx);
                    return true;
                }
                "end" if !shift && !viewer_focused && (!search_focused || self.search_query.is_empty()) => {
                    self.dispatch_keyboard_command("End", 0, false, window, cx);
                    return true;
                }
                "space" if !shift && !search_focused && !viewer_focused => {
                    self.dispatch_keyboard_command("Space", 0, false, window, cx);
                    return true;
                }
                "delete" if !shift && !search_focused && !viewer_focused => {
                    self.dispatch_keyboard_command("Delete", 0, false, window, cx);
                    return true;
                }
                "q" | "Q" if !shift && !search_focused && !viewer_focused => {
                    self.dispatch_keyboard_command("QueueSelected", 0, false, window, cx);
                    return true;
                }
                d if !shift
                    && !search_focused
                    && !viewer_focused
                    && d.len() == 1
                    && d.as_bytes()[0].is_ascii_digit()
                    && d != "0" =>
                {
                    let digit = (d.as_bytes()[0] - b'0') as i32;
                    self.dispatch_keyboard_command("Digit", digit, false, window, cx);
                    return true;
                }
                _ => {}
            }
        }

        // 5. Ctrl 组合快捷键（Ctrl+C 仅复制当前条目 / Ctrl+A 全选 / Ctrl+Z 撤销删除）
        if ctrl && !alt && !shift {
            if key.eq_ignore_ascii_case("c") {
                // 搜索框存在划词选区 -> 放行让输入框复制所选文字
                if search_focused && !self.search_input.read(cx).selected_range().is_empty() {
                    return false;
                }
                // 详情只读区处于划词焦点态 -> 放行保护正文局部划词复制
                if viewer_focused {
                    return false;
                }
                self.dispatch_keyboard_command("CopySelected", 0, false, window, cx);
                return true;
            }
            if key.eq_ignore_ascii_case("a") && !search_focused && !viewer_focused {
                self.dispatch_keyboard_command("SelectAll", 0, false, window, cx);
                return true;
            }
            if key.eq_ignore_ascii_case("z") && self.trash.undo_toast_visible {
                self.dispatch_keyboard_command("UndoTrash", 0, false, window, cx);
                return true;
            }
        }

        false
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
            || self.editing_note_item_id != 0
            || self.detail_is_editing
            || self.clear_history_confirm;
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

        let total_rows = self.total_rows();
        let step_page = page_step_for_density(self.effective_density());
        match key {
            "ArrowUp" => self.move_active_by(-1, shift, true, cx),
            "ArrowDown" => self.move_active_by(1, shift, true, cx),
            "PageUp" => self.move_active_by(-step_page, shift, false, cx),
            "PageDown" => self.move_active_by(step_page, shift, false, cx),
            "Home" => self.jump_active_to(0, cx),
            "End" => {
                if let Some(last) = total_rows.checked_sub(1) {
                    self.jump_active_to(last, cx);
                }
            }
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
                } else if self.editing_note_item_id != 0 {
                    self.editing_note_item_id = 0;
                } else if self.detail_is_editing {
                    self.detail_is_editing = false;
                } else if self.clear_history_confirm {
                    self.clear_history_confirm = false;
                } else if !self.selection.selected_ids.is_empty() || self.multi_select_mode {
                    self.selection.selected_ids.clear();
                    self.multi_select_mode = false;
                } else if !self.search_query.is_empty() {
                    // 核心顺手度（对齐 #18 第 2 条）：有搜索词时首次 Esc 优先清搜索词并刷新列表，二次 Esc 才关窗
                    self.clear_search_query(window, cx);
                    if self.window_focused {
                        window.focus(&self.focus_handle, cx);
                    }
                    return;
                } else {
                    self.request_hide_window(cx);
                    return;
                }
                if self.window_focused {
                    window.focus(&self.focus_handle, cx);
                }
                cx.notify();
            }
            "FocusSearch" => self.focus_search_input(window, cx),
            "CopySelected" => {
                if let Some(it) = self.active_item().cloned() {
                    self.activate_item_by_id(it.id, None, Some(false), cx);
                }
            }
            "TogglePin" => {
                if let Some(it) = self.active_item().cloned() {
                    emit_clipboard_action("togglePin", json!({ "id": it.id }));
                }
            }
            "EditNote" => {
                if !self.is_typing_in_editor()
                    && let Some(it) = self.active_item().cloned()
                {
                    self.open_note_editor_for_item(it.id, window, cx);
                }
            }
            "AltDigit" => {
                if (1..=9).contains(&digit)
                    && let Some(it) = self.item_at((digit - 1) as usize).cloned()
                {
                    self.activate_item_by_id(
                        it.id,
                        if shift { Some(true) } else { None },
                        None,
                        cx,
                    );
                }
            }
            "Digit" => {
                if (1..=9).contains(&digit) {
                    let target = (digit - 1) as usize;
                    if target < total_rows {
                        self.jump_active_to(target, cx);
                    }
                }
            }
            "QueueSelected" => {
                if !self.trash.trash_mode {
                    if !self.selection.selected_ids.is_empty() {
                        emit_clipboard_action(
                            "queueEnqueueIds",
                            json!({
                                "ids": self.selection.selected_ids,
                                "append": false,
                                "hideAfter": !self.pinned,
                            }),
                        );
                        self.selection.selected_ids.clear();
                        self.multi_select_mode = false;
                        cx.notify();
                    } else if let Some(it) = self.active_item().cloned() {
                        emit_clipboard_action(
                            "queueEnqueueIds",
                            json!({ "ids": [it.id], "append": true, "hideAfter": false }),
                        );
                    }
                }
            }
            "SelectAll" => {
                if !self.is_typing_in_editor()
                    && !search_focused
                    && !self.is_detail_viewer_focused(window, cx)
                {
                    let ordered = self.viewport.collect_loaded_ids_in_range(
                        0,
                        total_rows.saturating_sub(1),
                        CLIPBOARD_SAFE_SELECT_ALL_CAP,
                    );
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
                    // 对齐 main:ui_runtime.rs:3042：若当前正显示图片悬停放大预览则所见即所得优先打开该图，
                    // 否则在非多选态且选中项为图片时按 Space 一键打开看图预览
                    if self.hover_preview.active_id != 0
                        && let Some(hover_img_id) = self
                            .viewport
                            .find_by_id(self.hover_preview.active_id)
                            .filter(|it| it.kind == "image")
                            .map(|it| it.id)
                    {
                        emit_clipboard_action("openImageViewer", json!({ "id": hover_img_id }));
                        return;
                    }
                    if !self.multi_select_mode
                        && self.selection.selected_ids.is_empty()
                        && let Some(img_id) = self
                            .active_item()
                            .filter(|it| it.kind == "image")
                            .map(|it| it.id)
                    {
                        emit_clipboard_action("openImageViewer", json!({ "id": img_id }));
                        return;
                    }
                    let (base_row, window_ids) =
                        self.build_selection_window_ids(self.selection.active_index);
                    if self.selection.active_index >= base_row
                        && self.selection.active_index - base_row < window_ids.len()
                    {
                        let mut rel_sel = self.selection.clone();
                        rel_sel.active_index -= base_row;
                        let mut next_sel = apply_toggle_active_selection(&rel_sel, &window_ids);
                        next_sel.selected_ids.retain(|&id| id != 0);
                        next_sel.active_index = self.selection.active_index;
                        self.selection = next_sel;
                    }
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

    fn jump_active_to(&mut self, target: usize, cx: &mut Context<Self>) {
        if target >= self.total_rows() {
            return;
        }
        self.selection.active_index = target;
        self.selection.anchor_id = self.item_at(target).map(|i| i.id);
        self.ensure_row_visible(target);
        self.sync_active_preview_and_media(cx);
        cx.notify();
    }

    fn move_active_by(
        &mut self,
        delta: i32,
        shift: bool,
        wrap_single_step: bool,
        cx: &mut Context<Self>,
    ) {
        let len = self.total_rows();
        if len == 0 {
            return;
        }
        if shift && !self.trash.trash_mode {
            let target_hint = ((self.selection.active_index as i64) + (delta as i64))
                .clamp(0, (len - 1) as i64) as usize;
            let (base_row, window_ids) = self.build_selection_window_ids(target_hint);
            if self.selection.active_index >= base_row
                && self.selection.active_index - base_row < window_ids.len()
            {
                let mut rel_sel = self.selection.clone();
                rel_sel.active_index -= base_row;
                let mut next_sel = apply_range_extend_by_keyboard(
                    &rel_sel,
                    &window_ids,
                    delta,
                    self.multi_select_mode,
                );
                next_sel.selected_ids.retain(|&id| id != 0);
                next_sel.active_index = (base_row + next_sel.active_index).min(len - 1);
                self.selection = next_sel;
            }
            if !self.selection.selected_ids.is_empty() {
                self.multi_select_mode = true;
            }
        } else {
            let cur = self.selection.active_index.min(len - 1);
            let next = if wrap_single_step && delta == -1 {
                // 对齐 main:ui_runtime.rs:2978 首尾循环
                if cur == 0 { len - 1 } else { cur - 1 }
            } else if wrap_single_step && delta == 1 {
                (cur + 1) % len
            } else {
                ((cur as i64) + (delta as i64)).clamp(0, (len - 1) as i64) as usize
            };
            self.selection.active_index = next;
            self.selection.anchor_id = self.item_at(next).map(|i| i.id);
        }
        self.ensure_row_visible(self.selection.active_index);
        self.sync_active_preview_and_media(cx);
        cx.notify();
    }

    pub(crate) fn on_key_down(
        &mut self,
        _ev: &KeyDownEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        // 核心键盘导航与快捷键已由窗口级 `intercept_keystrokes` + Win32 硬件 VK 子类统一闭环处理，
        // 避免与子控件冒泡阶段发生双重触发或焦点断层。
    }
}

/// 纯函数：解析卡片拖拽应携带的保序条目 ID 列表。
/// - 当多选集合非空且被拖卡片已处于勾选集合中时，严格按用户勾选序号 (`selected_ids`) 整批拖出；
/// - 否则仅拖出当前被拖拽的单张卡片。
pub fn resolve_ordered_drag_item_ids(dragged_item_id: u64, selected_ids: &[u64]) -> Vec<u64> {
    if dragged_item_id == 0 {
        return Vec::new();
    }
    if !selected_ids.is_empty() && selected_ids.contains(&dragged_item_id) {
        let mut ordered = Vec::with_capacity(selected_ids.len());
        for &id in selected_ids {
            if id != 0 && !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        if !ordered.is_empty() {
            return ordered;
        }
    }
    vec![dragged_item_id]
}

#[cfg(test)]
mod drag_selection_tests {
    use super::resolve_ordered_drag_item_ids;

    #[test]
    fn ordered_drag_preserves_exact_user_check_sequence_when_dragging_checked_item() {
        // 用户按 ①40 -> ②12 -> ③99 -> ④7 顺序勾选后，无论拖其中哪一项，都必须严格保序输出 [40, 12, 99, 7]
        let selected = vec![40, 12, 99, 7];
        assert_eq!(resolve_ordered_drag_item_ids(40, &selected), vec![40, 12, 99, 7]);
        assert_eq!(resolve_ordered_drag_item_ids(99, &selected), vec![40, 12, 99, 7]);
        assert_eq!(resolve_ordered_drag_item_ids(7, &selected), vec![40, 12, 99, 7]);
        // 拖拽未勾选的卡片 88 时，仅拖单条 [88]
        assert_eq!(resolve_ordered_drag_item_ids(88, &selected), vec![88]);
        // 无多选时仅拖单条
        assert_eq!(resolve_ordered_drag_item_ids(12, &[]), vec![12]);
        assert!(resolve_ordered_drag_item_ids(0, &selected).is_empty());
    }
}

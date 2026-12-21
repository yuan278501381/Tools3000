// ─────────────────────────────────────────────────────────────────────────────
// trash_ops.rs — 剪贴板原生浮窗回收站模式与 5 秒即时撤销条控制器（高内聚模块）
// ─────────────────────────────────────────────────────────────────────────────

use crate::i18n::LocaleBundle;
use crate::protocol::{TrashSnapshotDto, UndoToastPayload};
use crate::selection::prune_selection_state;
use crate::ui_runtime::{
    clear_multi_selection_state, clone_window, emit_host_action, is_runtime_started,
    restore_root_focus_if_interactive, show_transient_toast, sync_detail_pane_to_window,
    with_state, ClipboardPopupWindow, I18nStrings,
};
use crate::win32_host;

use serde_json::json;
use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use std::time::Duration;

pub const UNDO_TOAST_DURATION_MS: u64 = 5000;
pub const EMPTY_CONFIRM_TIMEOUT_MS: u64 = 3000;
pub const MS_PER_HOUR: i64 = 3_600_000;
pub const MS_PER_DAY: i64 = 86_400_000;

pub struct TrashUiState {
    pub trash_mode: bool,
    pub trash_count: u64,
    pub retention_days: u32,
    pub last_trashed_ids: Vec<u64>,
    pub undo_timer: Option<Timer>,
    pub empty_confirm_timer: Option<Timer>,
}

impl Default for TrashUiState {
    fn default() -> Self {
        Self {
            trash_mode: false,
            trash_count: 0,
            retention_days: 7,
            last_trashed_ids: Vec::new(),
            undo_timer: None,
            empty_confirm_timer: None,
        }
    }
}

impl TrashUiState {
    pub fn reset_ephemeral(&mut self) {
        self.trash_mode = false;
        self.last_trashed_ids.clear();
        self.undo_timer = None;
        self.empty_confirm_timer = None;
    }
}

/// 格式化回收站入口胶囊的轻数字角标（0 为空串安静不抢眼，超过 99 展示 99+）
pub fn format_trash_badge_text(count: u64) -> String {
    if count == 0 {
        String::new()
    } else if count > 99 {
        "99+".to_string()
    } else {
        count.to_string()
    }
}

/// 计算并格式化回收站单条距自动彻底清理的剩余时间（按 16 语种文案输出）
pub fn format_trash_remaining_label(
    deleted_at_ms: i64,
    retention_days: u32,
    now_ms: u64,
    locale: &LocaleBundle,
) -> String {
    if deleted_at_ms <= 0 || retention_days == 0 {
        return locale.tr("trashRemainSoon");
    }
    let ttl_ms = (retention_days as i64).saturating_mul(MS_PER_DAY);
    let expires_at = deleted_at_ms.saturating_add(ttl_ms);
    let remain_ms = expires_at.saturating_sub(now_ms as i64);
    if remain_ms < MS_PER_HOUR {
        return locale.tr("trashRemainSoon");
    }
    if remain_ms < MS_PER_DAY {
        let hours = ((remain_ms + MS_PER_HOUR - 1) / MS_PER_HOUR).clamp(1, 23);
        return locale.tr_fmt("trashRemainHours", &[("n", &hours.to_string())]);
    }
    let days = ((remain_ms + MS_PER_DAY - 1) / MS_PER_DAY).clamp(1, retention_days as i64);
    locale.tr_fmt("trashRemainDays", &[("n", &days.to_string())])
}

/// 格式化底部即时撤销条文案
pub fn format_undo_toast_text(count: usize, locale: &LocaleBundle) -> String {
    if count <= 1 {
        locale.tr("undoTrashedSingle")
    } else {
        locale.tr_fmt("undoTrashedMulti", &[("count", &count.to_string())])
    }
}

/// 格式化回收站模式顶部状态摘要
pub fn format_trash_status_summary(
    count: u64,
    retention_days: u32,
    locale: &LocaleBundle,
) -> String {
    locale.tr_fmt(
        "trashStatusSummary",
        &[
            ("count", &count.to_string()),
            ("days", &retention_days.to_string()),
        ],
    )
}

/// 纯函数：判定 Ctrl+Z 是否应由剪贴板撤销条消费（严防干扰编辑器或搜索词输入撤销）
pub fn should_allow_undo_shortcut(
    undo_visible: bool,
    is_typing_in_editor: bool,
    search_focused: bool,
    search_query_empty: bool,
) -> bool {
    undo_visible && !is_typing_in_editor && (!search_focused || search_query_empty)
}

pub fn sync_trash_i18n_and_chrome(win: &ClipboardPopupWindow) {
    let Some((locale, trash_mode, trash_count, retention_days, undo_count)) = with_state(|st| {
        (
            st.locale.clone(),
            st.trash.trash_mode,
            st.trash.trash_count,
            st.trash.retention_days,
            st.trash.last_trashed_ids.len(),
        )
    }) else {
        return;
    };

    let tr = win.global::<I18nStrings>();
    tr.set_trash_title(SharedString::from(locale.tr("trashTitle")));
    tr.set_trash_tooltip(SharedString::from(locale.tr("trashTooltip")));
    tr.set_trash_exit_tooltip(SharedString::from(locale.tr("trashExitTooltip")));
    tr.set_trash_restore_btn(SharedString::from(locale.tr("trashRestoreBtn")));
    tr.set_trash_restore_all_btn(SharedString::from(locale.tr("trashRestoreAllBtn")));
    tr.set_trash_purge_btn(SharedString::from(locale.tr("trashPurgeBtn")));
    tr.set_trash_empty_btn(SharedString::from(locale.tr("trashEmptyBtn")));
    tr.set_trash_confirm_empty_btn(SharedString::from(locale.tr("trashConfirmEmptyBtn")));
    tr.set_trash_empty_hint(SharedString::from(locale.tr("trashEmptyHint")));
    tr.set_undo_action_btn(SharedString::from(locale.tr("undoActionBtn")));

    win.set_trash_mode(trash_mode);
    win.set_trash_count(trash_count.min(i32::MAX as u64) as i32);
    win.set_trash_retention_days(retention_days as i32);
    win.set_trash_badge_text(SharedString::from(format_trash_badge_text(trash_count)));
    win.set_trash_status_summary(SharedString::from(format_trash_status_summary(
        trash_count,
        retention_days,
        &locale,
    )));
    if undo_count > 0 && win.get_undo_toast_visible() {
        win.set_undo_toast_text(SharedString::from(format_undo_toast_text(
            undo_count, &locale,
        )));
    }
}

pub fn sync_trash_badge_to_window(win: &ClipboardPopupWindow) {
    let Some((locale, trash_count, retention_days)) =
        with_state(|st| (st.locale.clone(), st.trash.trash_count, st.trash.retention_days))
    else {
        return;
    };
    win.set_trash_count(trash_count.min(i32::MAX as u64) as i32);
    win.set_trash_retention_days(retention_days as i32);
    win.set_trash_badge_text(SharedString::from(format_trash_badge_text(trash_count)));
    win.set_trash_status_summary(SharedString::from(format_trash_status_summary(
        trash_count,
        retention_days,
        &locale,
    )));
    if trash_count == 0 {
        win.set_empty_trash_confirm(false);
    }
}

pub fn sync_trash_settings(win: &ClipboardPopupWindow, retention_days: u32) {
    let should_exit = with_state(|st| {
        st.trash.retention_days = retention_days;
        st.list_model.inner.borrow_mut().trash_retention_days = retention_days;
        st.trash.trash_mode && retention_days == 0
    })
    .unwrap_or(false);
    if should_exit {
        exit_trash_mode(win, true);
    } else {
        sync_trash_badge_to_window(win);
    }
}

/// 若处于回收站模式，代发 `queryTrash` 动作并返回 `true`
pub fn dispatch_query_if_trash_mode() -> bool {
    let payload = with_state(|st| {
        if !st.trash.trash_mode {
            return None;
        }
        st.latest_query_seq = st.latest_query_seq.wrapping_add(1).max(1);
        Some(json!({
            "action": "queryTrash",
            "requestSeq": st.latest_query_seq,
            "query": st.search_query
        }))
    })
    .flatten();
    if let Some(p) = payload {
        emit_host_action(p);
        true
    } else {
        false
    }
}

pub fn enter_trash_mode(win: &ClipboardPopupWindow) {
    dismiss_undo_toast(win, true);
    clear_multi_selection_state(win);
    win.set_ctx_menu_open(false);
    win.set_group_picker_mode(0);
    win.set_clear_history_confirm(false);
    win.set_empty_trash_confirm(false);
    win.set_detail_is_editing(false);
    let payload = with_state(|st| {
        st.trash.trash_mode = true;
        st.trash.empty_confirm_timer = None;
        st.clear_confirm_timer = None;
        {
            let mut inner = st.list_model.inner.borrow_mut();
            inner.trash_mode = true;
            inner.trash_retention_days = st.trash.retention_days;
            inner.selection.active_index = 0;
            inner.selection.anchor_id = None;
        }
        st.latest_query_seq = st.latest_query_seq.wrapping_add(1).max(1);
        json!({
            "action": "queryTrash",
            "requestSeq": st.latest_query_seq,
            "query": st.search_query
        })
    });
    win.set_trash_mode(true);
    win.invoke_scroll_list_to_row(0);
    restore_root_focus_if_interactive(win);
    if let Some(p) = payload {
        emit_host_action(p);
    }
}

pub fn exit_trash_mode(win: &ClipboardPopupWindow, trigger_host_refresh: bool) {
    win.set_ctx_menu_open(false);
    win.set_empty_trash_confirm(false);
    let payload = with_state(|st| {
        if !st.trash.trash_mode {
            return None;
        }
        st.trash.trash_mode = false;
        st.trash.empty_confirm_timer = None;
        {
            let mut inner = st.list_model.inner.borrow_mut();
            inner.trash_mode = false;
            inner.selection.active_index = 0;
            inner.selection.anchor_id = None;
        }
        if trigger_host_refresh {
            st.latest_query_seq = st.latest_query_seq.wrapping_add(1).max(1);
            Some(json!({
                "action": "exitTrashMode",
                "requestSeq": st.latest_query_seq
            }))
        } else {
            None
        }
    })
    .flatten();
    win.set_trash_mode(false);
    win.invoke_scroll_list_to_row(0);
    restore_root_focus_if_interactive(win);
    if let Some(p) = payload {
        emit_host_action(p);
    }
}

pub fn reset_on_hide(win: &ClipboardPopupWindow) {
    win.set_trash_mode(false);
    win.set_empty_trash_confirm(false);
    win.set_undo_toast_visible(false);
    win.set_undo_toast_text(SharedString::default());
    win32_host::set_undo_toast_active(false);
    with_state(|st| {
        st.trash.reset_ephemeral();
        st.list_model.inner.borrow_mut().trash_mode = false;
    });
}

pub fn dismiss_undo_toast(win: &ClipboardPopupWindow, notify_host: bool) {
    let was_active = win.get_undo_toast_visible();
    win.set_undo_toast_visible(false);
    win.set_undo_toast_text(SharedString::default());
    win32_host::set_undo_toast_active(false);
    with_state(|st| {
        st.trash.last_trashed_ids.clear();
        st.trash.undo_timer = None;
    });
    if notify_host && was_active {
        emit_host_action(json!({"action": "undoToastDismissed"}));
    }
}

pub fn trigger_undo_trash(win: &ClipboardPopupWindow) {
    let plan = with_state(|st| {
        if st.trash.last_trashed_ids.is_empty() {
            return None;
        }
        let ids = std::mem::take(&mut st.trash.last_trashed_ids);
        st.trash.undo_timer = None;
        let toast = st.locale.tr_fmt("trashRestoredToast", &[("count", &ids.len().to_string())]);
        Some((ids, toast))
    })
    .flatten();

    win.set_undo_toast_visible(false);
    win.set_undo_toast_text(SharedString::default());
    win32_host::set_undo_toast_active(false);

    if let Some((ids, toast)) = plan {
        emit_host_action(json!({"action": "restoreTrashItems", "ids": ids}));
        show_transient_toast(win, toast);
        restore_root_focus_if_interactive(win);
    }
}

fn trash_item_id_at(idx: usize) -> Option<u64> {
    with_state(|st| {
        if !st.trash.trash_mode {
            return None;
        }
        st.list_model.inner.borrow().items.get(idx).map(|i| i.id)
    })
    .flatten()
}

pub fn restore_row(idx: usize) {
    let Some(id) = trash_item_id_at(idx) else { return };
    emit_host_action(json!({"action": "restoreTrashItems", "ids": [id]}));
    if let (Some(msg), Some(w)) = (
        with_state(|st| st.locale.tr_fmt("trashRestoredToast", &[("count", "1")])),
        clone_window(),
    ) {
        show_transient_toast(&w, msg);
        restore_root_focus_if_interactive(&w);
    }
}

pub fn purge_row(idx: usize) {
    let Some(id) = trash_item_id_at(idx) else { return };
    emit_host_action(json!({"action": "purgeTrashItems", "ids": [id]}));
    if let (Some(msg), Some(w)) = (
        with_state(|st| st.locale.tr("trashPurgedToast")),
        clone_window(),
    ) {
        show_transient_toast(&w, msg);
        restore_root_focus_if_interactive(&w);
    }
}

pub fn handle_trash_row_action(idx: usize, act: &str) -> bool {
    match act {
        "restore" => {
            restore_row(idx);
            true
        }
        "purge" => {
            purge_row(idx);
            true
        }
        _ => false,
    }
}

pub fn wire_trash_callbacks(win: &ClipboardPopupWindow) {
    win.on_toggle_trash_mode(|| {
        let Some(w) = clone_window() else { return };
        if w.get_trash_mode() {
            exit_trash_mode(&w, true);
        } else {
            enter_trash_mode(&w);
        }
    });

    win.on_trash_restore_all(|| {
        let Some((count, toast)) = with_state(|st| {
            if st.trash.trash_count == 0 {
                return None;
            }
            let c = st.trash.trash_count;
            Some((
                c,
                st.locale.tr_fmt("trashRestoredToast", &[("count", &c.to_string())]),
            ))
        })
        .flatten() else {
            return;
        };
        if count == 0 {
            return;
        }
        emit_host_action(json!({"action": "restoreAllTrash"}));
        if let Some(w) = clone_window() {
            w.set_empty_trash_confirm(false);
            show_transient_toast(&w, toast);
            restore_root_focus_if_interactive(&w);
        }
    });

    win.on_trash_empty_clicked(|| {
        let Some(w) = clone_window() else { return };
        if !w.get_empty_trash_confirm() {
            let has_trash = with_state(|st| st.trash.trash_count > 0).unwrap_or(false);
            if !has_trash {
                return;
            }
            w.set_empty_trash_confirm(true);
            let weak = w.as_weak();
            let timer = Timer::default();
            timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(EMPTY_CONFIRM_TIMEOUT_MS),
                move || {
                    if let Some(win_up) = weak.upgrade() {
                        win_up.set_empty_trash_confirm(false);
                    }
                    with_state(|st| {
                        st.trash.empty_confirm_timer = None;
                    });
                },
            );
            with_state(|st| {
                st.trash.empty_confirm_timer = Some(timer);
            });
            return;
        }
        w.set_empty_trash_confirm(false);
        let toast = with_state(|st| {
            st.trash.empty_confirm_timer = None;
            st.locale.tr("trashEmptiedToast")
        });
        emit_host_action(json!({"action": "emptyTrash"}));
        if let Some(msg) = toast {
            show_transient_toast(&w, msg);
        }
        restore_root_focus_if_interactive(&w);
    });

    win.on_trash_restore_active(|| {
        if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
            restore_row(idx);
        }
    });

    win.on_trash_purge_active(|| {
        if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
            purge_row(idx);
        }
    });

    win.on_undo_trash_clicked(|| {
        if let Some(w) = clone_window() {
            trigger_undo_trash(&w);
        }
    });

    win.on_undo_toast_close(|| {
        if let Some(w) = clone_window() {
            dismiss_undo_toast(&w, true);
        }
    });
}

/// 键盘命令前置拦截（撤销快捷键 Ctrl+Z、回收站 Esc 返回、Enter 一键还原、Delete 彻底删除与互斥隔离）
pub fn intercept_keyboard_command(
    win: &ClipboardPopupWindow,
    key: &str,
    _alt: bool,
    _ctrl: bool,
    _shift: bool,
) -> bool {
    if key == "UndoTrash" {
        let is_typing = win.get_detail_is_editing()
            || win.get_creating_group()
            || !win.get_renaming_group_id().is_empty()
            || !win.get_editing_note_item_id().is_empty();
        if should_allow_undo_shortcut(
            win.get_undo_toast_visible(),
            is_typing,
            win.get_search_input_focused(),
            win.get_search_query().is_empty(),
        ) {
            trigger_undo_trash(win);
            return true;
        }
        return false;
    }

    if !win.get_trash_mode() {
        return false;
    }

    if key == "Escape" {
        let has_higher_modal = win.get_ctx_menu_open()
            || win.get_group_picker_mode() != 0
            || win.get_detail_is_editing()
            || win.get_creating_group()
            || !win.get_editing_note_item_id().is_empty()
            || !win.get_renaming_group_id().is_empty();
        if has_higher_modal {
            return false;
        }
        win32_host::mark_escape_handled_by_slint();
        if win.get_empty_trash_confirm() {
            win.set_empty_trash_confirm(false);
            with_state(|st| {
                st.trash.empty_confirm_timer = None;
            });
            restore_root_focus_if_interactive(win);
            return true;
        }
        exit_trash_mode(win, true);
        return true;
    }

    match key {
        "Enter" => {
            win32_host::mark_enter_handled_by_slint();
            if win.get_ctx_menu_open() {
                return true;
            }
            if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
                restore_row(idx);
            }
            true
        }
        "Delete" => {
            if let Some(idx) = with_state(|st| st.list_model.inner.borrow().selection.active_index) {
                purge_row(idx);
            }
            true
        }
        "TogglePin" | "EditNote" | "QueueSelected" | "SelectAll" | "Space" | "GroupPrev"
        | "GroupNext" | "ArrowLeft" | "ArrowRight" => true,
        k if k.starts_with("AltDigit:") => true,
        _ => false,
    }
}

/// 由 C++ 宿主推送的回收站快照更新（供 ffi.rs 调用）
pub fn set_trash_snapshot(snapshot: TrashSnapshotDto, request_seq: u64) {
    if !is_runtime_started() {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let should_sync = with_state(|st| {
            if request_seq != 0 && request_seq < st.latest_query_seq {
                return false;
            }
            st.trash.trash_count = snapshot.trash_count;
            st.trash.retention_days = snapshot.retention_days;
            if !st.trash.trash_mode {
                return true;
            }
            let ordered: Vec<u64> = snapshot.items.iter().map(|i| i.id).collect();
            {
                let mut inner = st.list_model.inner.borrow_mut();
                inner.trash_mode = true;
                inner.trash_retention_days = snapshot.retention_days;
                let prev_sel = inner.selection.clone();
                inner.items = snapshot.items;
                inner.selection = prune_selection_state(&prev_sel, &ordered);
                inner.selection.selected_ids.clear();
            }
            st.list_model.reset_all();
            true
        })
        .unwrap_or(false);

        if should_sync {
            if let Some(w) = clone_window() {
                w.set_is_loading(false);
                sync_trash_badge_to_window(&w);
                if w.get_trash_mode() {
                    sync_detail_pane_to_window(&w);
                }
            }
        }
    });
}

/// 由 C++ 宿主推送的 5 秒即时撤销条展示指令（供 ffi.rs 调用）
pub fn show_undo_toast_from_host(payload: UndoToastPayload) {
    if !is_runtime_started() || payload.ids.is_empty() {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let Some(w) = clone_window() else { return };
        if w.get_trash_mode() {
            return;
        }
        let display_count = payload.count.max(payload.ids.len());
        let text = with_state(|st| {
            st.trash.last_trashed_ids = payload.ids;
            format_undo_toast_text(display_count, &st.locale)
        })
        .unwrap_or_default();

        w.set_toast_text(SharedString::default());
        w.set_undo_toast_text(SharedString::from(text));
        w.set_undo_toast_visible(true);
        win32_host::set_undo_toast_active(true);

        let weak = w.as_weak();
        let timer = Timer::default();
        timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(UNDO_TOAST_DURATION_MS),
            move || {
                if let Some(win_up) = weak.upgrade() {
                    dismiss_undo_toast(&win_up, true);
                } else {
                    win32_host::set_undo_toast_active(false);
                }
            },
        );
        with_state(|st| {
            st.trash.undo_timer = Some(timer);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn formats_trash_badge_and_remaining_time_accurately() {
        assert_eq!(format_trash_badge_text(0), "");
        assert_eq!(format_trash_badge_text(1), "1");
        assert_eq!(format_trash_badge_text(99), "99");
        assert_eq!(format_trash_badge_text(100), "99+");

        let zh = LocaleBundle::new("zh-CN", None, HashMap::new());
        let en = LocaleBundle::new("en-US", None, HashMap::new());
        let deleted_at = 1_000_000_000_i64;
        // 刚刚删除 -> 剩余 7 天
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, (deleted_at + 10_000) as u64, &zh),
            "剩余 7 天"
        );
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, (deleted_at + 10_000) as u64, &en),
            "7d left"
        );
        // 过了 6 天 12 小时 -> 剩余 12 小时
        let after_6d12h = (deleted_at + 6 * MS_PER_DAY + 12 * MS_PER_HOUR) as u64;
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, after_6d12h, &zh),
            "剩余 12 小时"
        );
        // 剩余不足 1 小时 -> 即将清理
        let after_6d23h30m = (deleted_at + 6 * MS_PER_DAY + 23 * MS_PER_HOUR + 1_800_000) as u64;
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, after_6d23h30m, &zh),
            "即将清理"
        );
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, after_6d23h30m, &en),
            "< 1h left"
        );
    }

    #[test]
    fn formats_undo_toast_and_guards_shortcut_in_typing_contexts() {
        let zh = LocaleBundle::new("zh-CN", None, HashMap::new());
        assert_eq!(format_undo_toast_text(1, &zh), "已移入回收站");
        assert_eq!(format_undo_toast_text(5, &zh), "已将 5 项移入回收站");
        assert_eq!(
            format_trash_status_summary(12, 7, &zh),
            "共 12 项 · 7 天后自动清理"
        );

        assert!(should_allow_undo_shortcut(true, false, false, false));
        assert!(should_allow_undo_shortcut(true, false, true, true));
        // 搜索框正在输入非空词或编辑器输入态绝不抢占 Ctrl+Z
        assert!(!should_allow_undo_shortcut(true, false, true, false));
        assert!(!should_allow_undo_shortcut(true, true, false, true));
        assert!(!should_allow_undo_shortcut(false, false, false, true));
    }
}

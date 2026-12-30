// ─────────────────────────────────────────────────────────────────────────────
// trash_ops.rs — 剪贴板回收站模式与 5 秒即时撤销条纯领域状态机与格式化策略
// ─────────────────────────────────────────────────────────────────────────────

use crate::i18n::LocaleBundle;

pub const UNDO_TOAST_DURATION_MS: u64 = 5000;
pub const EMPTY_CONFIRM_TIMEOUT_MS: u64 = 3000;
pub const MS_PER_HOUR: i64 = 3_600_000;
pub const MS_PER_DAY: i64 = 86_400_000;

/// 零框架依赖的回收站核心状态机（以单调 `undo_timer_gen` / `empty_confirm_timer_gen` 驱动定时到期）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashCoreState {
    pub trash_mode: bool,
    pub trash_count: u64,
    pub retention_days: u32,
    pub last_trashed_ids: Vec<u64>,
    pub undo_toast_visible: bool,
    pub empty_confirm_armed: bool,
    pub undo_timer_gen: u64,
    pub empty_confirm_timer_gen: u64,
}

impl Default for TrashCoreState {
    fn default() -> Self {
        Self {
            trash_mode: false,
            trash_count: 0,
            retention_days: 7,
            last_trashed_ids: Vec::new(),
            undo_toast_visible: false,
            empty_confirm_armed: false,
            undo_timer_gen: 0,
            empty_confirm_timer_gen: 0,
        }
    }
}

impl TrashCoreState {
    /// 窗口隐藏或重置时清空全部临时态并作废所有在途定时器
    pub fn reset_ephemeral(&mut self) {
        self.trash_mode = false;
        self.last_trashed_ids.clear();
        self.undo_toast_visible = false;
        self.empty_confirm_armed = false;
        self.undo_timer_gen = self.undo_timer_gen.wrapping_add(1);
        self.empty_confirm_timer_gen = self.empty_confirm_timer_gen.wrapping_add(1);
    }

    /// 进入回收站模式时同步关闭撤销条与清空二次确认态
    pub fn enter_trash_mode(&mut self) {
        self.trash_mode = true;
        self.dismiss_undo_toast();
        self.cancel_empty_confirm();
    }

    /// 退出回收站模式，返回此前是否确实处于回收站模式
    pub fn exit_trash_mode(&mut self) -> bool {
        self.cancel_empty_confirm();
        let was_trash = self.trash_mode;
        self.trash_mode = false;
        was_trash
    }

    /// 同步保留天数配置；当回收站已关闭（`retention_days == 0`）且当前正处于回收站视图时返回 `true` 提示上层退出
    pub fn sync_retention_days(&mut self, retention_days: u32) -> bool {
        self.retention_days = retention_days;
        if retention_days == 0 && self.trash_mode {
            self.exit_trash_mode();
            true
        } else {
            false
        }
    }

    /// 武装 5 秒撤销条：若 `ids` 非空且不在回收站视图，返回新 `undo_timer_gen` 供宿主调度 5 秒超时
    pub fn arm_undo_toast(&mut self, ids: Vec<u64>) -> Option<u64> {
        if self.trash_mode || ids.is_empty() {
            return None;
        }
        self.last_trashed_ids = ids;
        self.undo_toast_visible = true;
        self.undo_timer_gen = self.undo_timer_gen.wrapping_add(1);
        Some(self.undo_timer_gen)
    }

    /// 主动关闭撤销条并作废定时器，返回先前是否可见
    pub fn dismiss_undo_toast(&mut self) -> bool {
        let was_visible = self.undo_toast_visible;
        self.undo_toast_visible = false;
        self.last_trashed_ids.clear();
        self.undo_timer_gen = self.undo_timer_gen.wrapping_add(1);
        was_visible
    }

    /// 5 秒定时到期回调核验：仅当 `timer_gen` 与当前代际一致且撤销条仍可见时关闭并返回 `true`
    pub fn try_expire_undo_toast(&mut self, timer_gen: u64) -> bool {
        if timer_gen != self.undo_timer_gen || !self.undo_toast_visible {
            return false;
        }
        self.dismiss_undo_toast()
    }

    /// 用户点击「撤销」或按下 Ctrl+Z：取出待恢复 ID 并关闭撤销条
    pub fn take_undo_restore_ids(&mut self) -> Vec<u64> {
        let ids = std::mem::take(&mut self.last_trashed_ids);
        self.undo_toast_visible = false;
        self.undo_timer_gen = self.undo_timer_gen.wrapping_add(1);
        ids
    }

    /// 第一步点击「清空回收站」：若回收站非空则武装 3 秒二次确认并返回新代际号
    pub fn arm_empty_confirm(&mut self) -> Option<u64> {
        if self.trash_count == 0 {
            self.cancel_empty_confirm();
            return None;
        }
        self.empty_confirm_armed = true;
        self.empty_confirm_timer_gen = self.empty_confirm_timer_gen.wrapping_add(1);
        Some(self.empty_confirm_timer_gen)
    }

    /// 取消二次确认态并作废超时定时器
    pub fn cancel_empty_confirm(&mut self) {
        self.empty_confirm_armed = false;
        self.empty_confirm_timer_gen = self.empty_confirm_timer_gen.wrapping_add(1);
    }

    /// 3 秒二次确认超时到期核验
    pub fn try_expire_empty_confirm(&mut self, timer_gen: u64) -> bool {
        if timer_gen != self.empty_confirm_timer_gen || !self.empty_confirm_armed {
            return false;
        }
        self.cancel_empty_confirm();
        true
    }
}

/// 回收站模式下键盘快捷键裁决结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashKeyDecision {
    /// 不归回收站模式管辖，交由常规管线继续处理
    PassThrough,
    /// 触发 5 秒撤销条恢复
    TriggerUndo,
    /// 取消清空回收站二次确认态
    CancelEmptyConfirm,
    /// 退出回收站返回历史视图
    ExitTrashMode,
    /// 还原当前激活行
    RestoreActive,
    /// 彻底删除当前激活行
    PurgeActive,
    /// 在回收站模式下显式吞掉互斥快捷键（如置顶/编辑备注/切组/Alt+数字等）
    Swallow,
}

/// 纯函数：回收站与撤销条键盘前置裁决（100% 等价原 `intercept_keyboard_command` 策略）
#[allow(clippy::too_many_arguments)]
pub fn classify_trash_key_command(
    key: &str,
    trash_mode: bool,
    undo_visible: bool,
    empty_confirm_armed: bool,
    has_higher_modal: bool,
    is_typing_in_editor: bool,
    search_focused: bool,
    search_query_empty: bool,
    ctx_menu_open: bool,
) -> TrashKeyDecision {
    if key == "UndoTrash" {
        if should_allow_undo_shortcut(
            undo_visible,
            is_typing_in_editor,
            search_focused,
            search_query_empty,
        ) {
            return TrashKeyDecision::TriggerUndo;
        }
        return TrashKeyDecision::PassThrough;
    }

    if !trash_mode {
        return TrashKeyDecision::PassThrough;
    }

    if key == "Escape" {
        if has_higher_modal {
            return TrashKeyDecision::PassThrough;
        }
        if empty_confirm_armed {
            return TrashKeyDecision::CancelEmptyConfirm;
        }
        return TrashKeyDecision::ExitTrashMode;
    }

    match key {
        "Enter" => {
            if ctx_menu_open {
                TrashKeyDecision::Swallow
            } else {
                TrashKeyDecision::RestoreActive
            }
        }
        "Delete" => TrashKeyDecision::PurgeActive,
        "TogglePin" | "EditNote" | "QueueSelected" | "SelectAll" | "Space" | "GroupPrev"
        | "GroupNext" | "ArrowLeft" | "ArrowRight" => TrashKeyDecision::Swallow,
        k if k.starts_with("AltDigit:") => TrashKeyDecision::Swallow,
        _ => TrashKeyDecision::PassThrough,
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
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, (deleted_at + 10_000) as u64, &zh),
            "剩余 7 天"
        );
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, (deleted_at + 10_000) as u64, &en),
            "7d left"
        );
        let after_6d12h = (deleted_at + 6 * MS_PER_DAY + 12 * MS_PER_HOUR) as u64;
        assert_eq!(
            format_trash_remaining_label(deleted_at, 7, after_6d12h, &zh),
            "剩余 12 小时"
        );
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
        assert!(!should_allow_undo_shortcut(true, false, true, false));
        assert!(!should_allow_undo_shortcut(true, true, false, true));
        assert!(!should_allow_undo_shortcut(false, false, false, true));
    }

    #[test]
    fn trash_core_state_tracks_timer_generations_undo_and_two_step_empty_confirm() {
        let mut st = TrashCoreState::default();
        assert_eq!(st.retention_days, 7);
        assert_eq!(st.arm_undo_toast(vec![]), None);

        let g1 = st.arm_undo_toast(vec![11, 22]).expect("arm undo 1");
        assert!(st.undo_toast_visible);
        let g2 = st.arm_undo_toast(vec![33]).expect("arm undo 2");
        assert!(g2 > g1);
        // 旧代际超时绝不得关闭新撤销条
        assert!(!st.try_expire_undo_toast(g1));
        assert!(st.undo_toast_visible);
        assert_eq!(st.take_undo_restore_ids(), vec![33]);
        assert!(!st.undo_toast_visible);
        assert!(!st.try_expire_undo_toast(g2));

        // 回收站模式下不再弹出撤销条，且 retention_days=0 自动退出
        st.trash_count = 3;
        st.enter_trash_mode();
        assert!(st.trash_mode);
        assert_eq!(st.arm_undo_toast(vec![99]), None);

        let eg1 = st.arm_empty_confirm().expect("arm empty confirm");
        assert!(st.empty_confirm_armed);
        assert!(st.try_expire_empty_confirm(eg1));
        assert!(!st.empty_confirm_armed);

        assert!(st.sync_retention_days(0));
        assert!(!st.trash_mode);
    }

    #[test]
    fn trash_key_classifier_isolates_modals_and_mutually_exclusive_shortcuts() {
        assert_eq!(
            classify_trash_key_command("UndoTrash", false, true, false, false, false, false, true, false),
            TrashKeyDecision::TriggerUndo
        );
        assert_eq!(
            classify_trash_key_command("Escape", true, false, true, false, false, false, true, false),
            TrashKeyDecision::CancelEmptyConfirm
        );
        assert_eq!(
            classify_trash_key_command("Escape", true, false, false, false, false, false, true, false),
            TrashKeyDecision::ExitTrashMode
        );
        assert_eq!(
            classify_trash_key_command("Escape", true, false, false, true, false, false, true, false),
            TrashKeyDecision::PassThrough
        );
        assert_eq!(
            classify_trash_key_command("Enter", true, false, false, false, false, false, true, false),
            TrashKeyDecision::RestoreActive
        );
        assert_eq!(
            classify_trash_key_command("Enter", true, false, false, false, false, false, true, true),
            TrashKeyDecision::Swallow
        );
        assert_eq!(
            classify_trash_key_command("Delete", true, false, false, false, false, false, true, false),
            TrashKeyDecision::PurgeActive
        );
        assert_eq!(
            classify_trash_key_command("AltDigit:1", true, false, false, false, false, false, true, false),
            TrashKeyDecision::Swallow
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// todo/selection_state.rs — Master-Detail 上下文单一事实源 (Context-Scoped Selection SSOT)
//
// 职责：
//   1. 纯函数策略层：裁决列表/智能视图切换与上下文变更（搜索过滤、移动清单、取消星标、
//      移出我的一天、清除截止日/跟进人、解决异常、取消已完成、删除、外部同步）下的详情收敛行为；
//   2. 未保存草稿零丢失落盘：关闭详情或切换选中任务前，先把标题、备注、未回车子步骤及记账本草稿
//      原子写入 TodoStore，再切断 selected_task_id，彻底杜绝旧输入串台或丢稿；
//   3. 绑定旧任务的临时 UI 态全量清零：同步关闭任务级弹出层、清空步骤/记账本/AI 拆解/筛选残留，
//      且仅在焦点位于详情输入框时精准归还根焦点，绝不打断左侧搜索框连续打字。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::{Context, Focusable as _, Window};
use tools3000_todo_engine::{
    normalize_line_breaks, now_unix_ms, LedgerReportParams, TodoStore, LIST_ALL,
};

use crate::i18n;

use super::{ActivePopover, TodoAppView, COMPLETED_PAGE_STEP};

/// 异步路径（无 Window 引用）挂起的输入控件重置意图，在下一帧 Render 入口第一时间原子消费
#[derive(Debug, Clone, Copy, Default)]
pub struct PendingTodoInputResets {
    pub detail_inputs: bool,
    pub search_input: bool,
}

/// 显式切换左侧列表/智能视图时对右侧任务详情面板的裁决策略
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewSwitchSelectionPlan {
    /// 目标列表即当前已激活列表（且未处于搜索态），或本就没有打开详情：保持现状防误关
    KeepDetail,
    /// 切换到了不同列表/视图（或退出搜索态切回列表）：必须先落盘草稿，再关闭右侧详情面板
    FlushAndCloseDetail,
}

/// 纯函数：判定显式切换左侧列表/智能视图时是否应关闭右侧任务详情
pub fn plan_view_switch_selection(
    current_view: &str,
    current_search_query: &str,
    target_view: &str,
    selected_task_id: Option<&str>,
) -> ViewSwitchSelectionPlan {
    if selected_task_id.is_none() {
        return ViewSwitchSelectionPlan::KeepDetail;
    }
    let in_search_mode = !current_search_query.trim().is_empty();
    if !in_search_mode && current_view == target_view {
        ViewSwitchSelectionPlan::KeepDetail
    } else {
        ViewSwitchSelectionPlan::FlushAndCloseDetail
    }
}

/// 数据过滤/变更/外部刷新后对当前选中任务的上下文收敛动作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReconcileAction {
    /// 未选中任务，或当前选中任务仍存在于本视图有效任务集合中（含同列表内打勾移入已完成区）
    Keep,
    /// 任务仍存在于存储中，但已不在当前上下文有效任务集合中（如移出列表/取消星标/搜索不命中）：先落盘再关闭
    FlushAndClose,
    /// 任务已从存储中被彻底删除：直接关闭并清理残留态，严禁写回草稿
    CloseWithoutFlush,
}

/// 纯函数：检查当前选中任务是否仍有效归属于当前视图任务集合
pub fn reconcile_selected_task_for_context<I, S>(
    selected_task_id: Option<&str>,
    task_exists_in_store: bool,
    visible_task_ids: I,
) -> SelectionReconcileAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let Some(sel_id) = selected_task_id else {
        return SelectionReconcileAction::Keep;
    };
    if !task_exists_in_store {
        return SelectionReconcileAction::CloseWithoutFlush;
    }
    let still_in_context = visible_task_ids
        .into_iter()
        .any(|id| id.as_ref() == sel_id);
    if still_in_context {
        SelectionReconcileAction::Keep
    } else {
        SelectionReconcileAction::FlushAndClose
    }
}

/// 纯函数：直接以 TodoStore 的权威查询结果为事实源，计算当前上下文的选中任务收敛动作
pub fn reconcile_selected_task_in_store(
    store: &TodoStore,
    active_view: &str,
    search_query: &str,
    selected_task_id: Option<&str>,
) -> SelectionReconcileAction {
    let Some(sel_id) = selected_task_id else {
        return SelectionReconcileAction::Keep;
    };
    let exists = store.get_task(sel_id).is_some();
    if !exists {
        return SelectionReconcileAction::CloseWithoutFlush;
    }
    let q = search_query.trim();
    let effective_view = if !q.is_empty() || active_view == super::overview::LIST_OVERVIEW {
        LIST_ALL
    } else {
        active_view
    };
    let visible = store.query_tasks(effective_view, q);
    reconcile_selected_task_for_context(Some(sel_id), true, visible.iter().map(|t| t.id.as_str()))
}

/// 纯函数：判断某弹出层是否绑定于当前选中的具体任务
pub(super) fn is_task_bound_popover(popover: &ActivePopover) -> bool {
    matches!(
        popover,
        ActivePopover::Reminder
            | ActivePopover::DueDate { .. }
            | ActivePopover::Recurrence
            | ActivePopover::Assignee
            | ActivePopover::MoveToList
            | ActivePopover::TaskContextMenu { .. }
    )
}

/// 待提交的详情未落盘草稿汇总
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftCommitDecision {
    pub title_to_save: Option<String>,
    pub note_to_save: Option<String>,
    pub new_step_to_add: Option<String>,
    pub ledger_summary_to_add: Option<String>,
}

impl DraftCommitDecision {
    pub fn is_empty(&self) -> bool {
        self.title_to_save.is_none()
            && self.note_to_save.is_none()
            && self.new_step_to_add.is_none()
            && self.ledger_summary_to_add.is_none()
    }
}

/// 纯函数：从详情输入控件草稿与已存储任务快照计算出需要落盘的最小变更集
pub fn plan_detail_draft_commit(
    stored_title: &str,
    stored_note: &str,
    draft_title: &str,
    draft_note: &str,
    draft_new_step: &str,
    draft_ledger_compose: &str,
) -> DraftCommitDecision {
    let norm_stored_title = normalize_line_breaks(stored_title);
    let norm_draft_title = normalize_line_breaks(draft_title);
    let trimmed_title = norm_draft_title.trim();
    let title_to_save = if !trimmed_title.is_empty() && trimmed_title != norm_stored_title.trim() {
        Some(trimmed_title.to_string())
    } else {
        None
    };

    let norm_stored_note = normalize_line_breaks(stored_note);
    let norm_draft_note = normalize_line_breaks(draft_note);
    let note_to_save = if norm_draft_note != norm_stored_note {
        Some(norm_draft_note)
    } else {
        None
    };

    let trimmed_step = draft_new_step.trim();
    let new_step_to_add = if !trimmed_step.is_empty() {
        Some(trimmed_step.to_string())
    } else {
        None
    };

    let trimmed_ledger = draft_ledger_compose.trim();
    let ledger_summary_to_add = if !trimmed_ledger.is_empty() {
        Some(trimmed_ledger.to_string())
    } else {
        None
    };

    DraftCommitDecision {
        title_to_save,
        note_to_save,
        new_step_to_add,
        ledger_summary_to_add,
    }
}

impl TodoAppView {
    /// 精准判定当前焦点是否停留在右侧任务详情相关输入控件上（绝不误伤左侧搜索框/底部快速添加栏/重命名框）
    pub(super) fn is_detail_input_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.detail_title_input.focus_handle(cx).is_focused(window)
            || self.detail_note_input.focus_handle(cx).is_focused(window)
            || self.new_step_input.focus_handle(cx).is_focused(window)
            || self.assignee_input.focus_handle(cx).is_focused(window)
            || self.move_list_search_input.focus_handle(cx).is_focused(window)
            || self.rem_date_input.focus_handle(cx).is_focused(window)
            || self.rem_time_input.focus_handle(cx).is_focused(window)
            || self.ledger_state.is_focused(window, cx)
    }

    /// 将当前选中任务在详情抽屉中尚未落盘的所有草稿（标题、备注、未回车步骤、记账本记录）原子写入 TodoStore
    pub(super) fn flush_selected_task_drafts(
        &mut self,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(tid) = self.selected_task_id.clone() else {
            return;
        };
        let Some(stored) = self.store.get_task(&tid).cloned() else {
            return;
        };

        let draft_title = self.detail_title_input.read(cx).value().to_string();
        let draft_note = self.detail_note_input.read(cx).value().to_string();
        let draft_step = self.new_step_input.read(cx).value().to_string();
        let draft_ledger = self.ledger_state.compose_input.read(cx).value().to_string();

        let plan = plan_detail_draft_commit(
            &stored.title,
            &stored.note,
            &draft_title,
            &draft_note,
            &draft_step,
            &draft_ledger,
        );
        if plan.is_empty() {
            return;
        }

        if plan.title_to_save.is_some() || plan.note_to_save.is_some() {
            if let Err(e) = self.store.update_task_details(
                &tid,
                plan.title_to_save.as_deref(),
                plan.note_to_save.as_deref(),
                None,
                None,
            ) {
                self.report_store_error(&e);
            }
        }

        if let Some(step_title) = plan.new_step_to_add {
            match self.store.add_step(&tid, &step_title) {
                Ok(_) => {
                    if let Some(w) = window.as_deref_mut() {
                        self.new_step_input.update(cx, |s, cx| s.set_value("", w, cx));
                    }
                }
                Err(e) => self.report_store_error(&e),
            }
        }

        if let Some(summary) = plan.ledger_summary_to_add {
            let params = LedgerReportParams {
                step_id: self.ledger_state.compose_step_id.clone(),
                kind: self.ledger_state.compose_kind,
                actor: i18n::tr_zh_str("我"),
                summary,
                detail: String::new(),
                artifacts: Vec::new(),
                mark_step_done: false,
                resolve_entry_id: None,
                now_ms: now_unix_ms(),
            };
            match self.store.add_ledger_entry(&tid, params) {
                Ok(_) => {
                    if let Some(w) = window.as_deref_mut() {
                        self.ledger_state
                            .compose_input
                            .update(cx, |s, cx| s.set_value("", w, cx));
                    }
                }
                Err(e) => self.report_store_error(&e),
            }
        }
    }

    /// 彻底清理绑定到旧选中任务的临时状态（须在 selected_task_id 切断之后调用，防止 Change 事件串台写回）
    fn clear_detail_ephemeral_state(
        &mut self,
        clear_title_and_note: bool,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.detail_sync_dirty = false;
        if is_task_bound_popover(&self.active_popover) {
            self.active_popover = ActivePopover::None;
        }
        self.rem_input_error = None;
        self.move_list_filter.clear();
        self.ledger_state.compose_step_id = None;
        self.ledger_state.expanded_step_id = None;
        self.ledger_state.resolving_entry_id = None;
        self.ai_state.breakdown_task_id = None;
        self.ai_state.breakdown_loading = false;
        self.ai_state.breakdown_steps.clear();
        self.ai_state.breakdown_error = None;
        self.ai_state.breakdown_not_configured = false;
        self.ai_state.breakdown_model_badge = None;

        if let Some(w) = window.as_deref_mut() {
            self.new_step_input.update(cx, |s, cx| s.set_value("", w, cx));
            self.assignee_input.update(cx, |s, cx| s.set_value("", w, cx));
            self.move_list_search_input
                .update(cx, |s, cx| s.set_value("", w, cx));
            self.ledger_state
                .compose_input
                .update(cx, |s, cx| s.set_value("", w, cx));
            self.ledger_state
                .resolve_input
                .update(cx, |s, cx| s.set_value("", w, cx));
            if clear_title_and_note {
                self.detail_title_input
                    .update(cx, |s, cx| s.set_value("", w, cx));
                self.detail_note_input
                    .update(cx, |s, cx| s.set_value("", w, cx));
            }
            self.pending_input_resets.detail_inputs = false;
        } else {
            self.pending_input_resets.detail_inputs = true;
        }
    }

    /// 统一关闭右侧任务详情面板（遵循铁律时序：先落盘 -> 切断 selected_task_id -> 清理残留态 -> 精准释放详情焦点）
    pub(super) fn close_detail_pane(
        &mut self,
        flush_drafts: bool,
        release_focus_if_detail: bool,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.selected_task_id.is_none() {
            return;
        }
        if flush_drafts {
            self.flush_selected_task_drafts(window.as_deref_mut(), cx);
        }
        self.selected_task_id = None;
        self.clear_detail_ephemeral_state(true, window.as_deref_mut(), cx);
        if release_focus_if_detail {
            if let Some(w) = window {
                if self.is_detail_input_focused(w, cx) {
                    w.focus(&self.root_focus, cx);
                }
            }
        }
        cx.notify();
    }

    /// 在下一帧渲染顶部消费异步路径挂起的搜索框/详情输入框清空与焦点归还
    pub(super) fn apply_pending_detail_inputs_reset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_input_resets.search_input {
            self.pending_input_resets.search_input = false;
            self.search_query.clear();
            self.search_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        if !self.pending_input_resets.detail_inputs {
            return;
        }
        self.pending_input_resets.detail_inputs = false;
        if self.selected_task_id.is_none() {
            self.new_step_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.assignee_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.move_list_search_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.ledger_state
                .compose_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.ledger_state
                .resolve_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.detail_title_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.detail_note_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            if self.is_detail_input_focused(window, cx) {
                window.focus(&self.root_focus, cx);
            }
        }
    }

    /// 安全选中指定任务并在同一列表内切换详情：先落盘旧任务草稿，切断旧绑定，清理旧残留，再载入新任务
    pub(super) fn select_task_safely(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_task_id.as_deref() == Some(id) {
            if is_task_bound_popover(&self.active_popover) {
                self.active_popover = ActivePopover::None;
            }
            self.rem_input_error = None;
            self.release_input_focus(window, cx);
            return;
        }
        if self.selected_task_id.is_some() {
            self.flush_selected_task_drafts(Some(window), cx);
        }
        // 先切断旧 ID，确保下面重置/写入输入框期间不会触发旧任务或新任务串台
        self.selected_task_id = None;
        self.clear_detail_ephemeral_state(false, Some(window), cx);
        self.active_popover = ActivePopover::None;

        if let Some(task) = self.store.get_task(id).cloned() {
            let title = normalize_line_breaks(&task.title);
            let note = normalize_line_breaks(&task.note);
            self.detail_title_input
                .update(cx, |s, cx| s.set_value(title, window, cx));
            self.detail_note_input
                .update(cx, |s, cx| s.set_value(note, window, cx));
            self.selected_task_id = Some(id.to_string());
        }
        // #284 根治：点击选中任务行后将焦点归还根容器，使 Delete / Ctrl+T / Ctrl+V / F2 立即可用
        self.release_input_focus(window, cx);
    }

    /// 唯一权威视图切换入口：点击/键盘/菜单/新建/删除清单切换左侧列表或智能视图时统一调用
    /// - 切换至不同列表或退出搜索态：先落盘当前详情草稿 -> 立即关闭右侧详情 -> 切换 active_view；
    /// - 点击当前已激活的同一列表（非搜索态）：保留右侧正在查看的详情不误关。
    pub(super) fn activate_view(
        &mut self,
        target_view: impl Into<String>,
        clear_status_notice: bool,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let target = target_view.into();
        let in_search_mode = !self.search_query.trim().is_empty();
        let switch_plan = plan_view_switch_selection(
            &self.active_view,
            &self.search_query,
            &target,
            self.selected_task_id.as_deref(),
        );

        if matches!(switch_plan, ViewSwitchSelectionPlan::FlushAndCloseDetail) {
            self.close_detail_pane(true, true, window.as_deref_mut(), cx);
        }

        if in_search_mode {
            self.search_query.clear();
            if let Some(w) = window.as_deref_mut() {
                self.search_input
                    .update(cx, |s, cx| s.set_value("", w, cx));
                self.pending_input_resets.search_input = false;
            } else {
                self.pending_input_resets.search_input = true;
            }
        }

        let view_changed = self.active_view != target || in_search_mode;
        if target == super::overview::LIST_OVERVIEW && self.active_view != super::overview::LIST_OVERVIEW {
            self.overview_state.return_view = self.active_view.clone();
        }
        self.active_view = target;
        if view_changed {
            self.completed_visible_limit = COMPLETED_PAGE_STEP;
        }
        self.active_popover = ActivePopover::None;
        self.more_menu_delete_confirm = false;
        self.ctx_menu_group_expanded = false;
        self.renaming_list_id = None;
        self.renaming_group_id = None;
        if clear_status_notice {
            self.status_notice = None;
        }
        if self.sidebar_drawer_open {
            self.sidebar_drawer_open = false;
        }
        if let Some(w) = window {
            self.release_input_focus(w, cx);
        } else {
            cx.notify();
        }
    }

    /// 统一上下文收敛守卫：搜索关键词变化、任务属性变更或外部同步刷新后校验 Master-Detail 一致性
    pub(super) fn reconcile_selected_task_context(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match reconcile_selected_task_in_store(
            &self.store,
            &self.active_view,
            &self.search_query,
            self.selected_task_id.as_deref(),
        ) {
            SelectionReconcileAction::Keep => {}
            SelectionReconcileAction::FlushAndClose => {
                self.close_detail_pane(true, true, window, cx);
            }
            SelectionReconcileAction::CloseWithoutFlush => {
                self.close_detail_pane(false, true, window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tools3000_todo_engine::{
        LedgerKind, QuickAddParams, LIST_ASSIGNED, LIST_ATTENTION, LIST_COMPLETED, LIST_IMPORTANT,
        LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
    };

    fn temp_store(tag: &str) -> (TodoStore, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_selection_test_{}_{}_{}",
            tag,
            std::process::id(),
            now_unix_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = TodoStore::open(&dir).expect("open temp todo store");
        (store, dir)
    }

    #[test]
    fn switching_to_different_list_closes_detail_while_clicking_same_list_keeps_it() {
        // 痛点 2 核心回归：从「自己」切换到「成本Addon」，必须先落盘并关闭右侧旧详情
        assert_eq!(
            plan_view_switch_selection("list_self", "", "list_cost", Some("task_1")),
            ViewSwitchSelectionPlan::FlushAndCloseDetail
        );
        // 切换不同智能视图（我的一天 -> 重要 / 全部任务 -> 自定义列表）同样立即关闭
        assert_eq!(
            plan_view_switch_selection(LIST_MY_DAY, "", LIST_IMPORTANT, Some("task_1")),
            ViewSwitchSelectionPlan::FlushAndCloseDetail
        );
        assert_eq!(
            plan_view_switch_selection(LIST_ALL, "", "list_self", Some("task_1")),
            ViewSwitchSelectionPlan::FlushAndCloseDetail
        );
        // 点击当前已激活的同一个列表：保留正在查看的详情（防误关）
        assert_eq!(
            plan_view_switch_selection("list_self", "", "list_self", Some("task_1")),
            ViewSwitchSelectionPlan::KeepDetail
        );
        assert_eq!(
            plan_view_switch_selection(LIST_MY_DAY, "", LIST_MY_DAY, Some("task_1")),
            ViewSwitchSelectionPlan::KeepDetail
        );
        // 处于搜索态时点击侧栏列表（哪怕列表 ID 相同）：退出搜索回到列表，应关闭搜索态详情
        assert_eq!(
            plan_view_switch_selection("list_self", "成本", "list_self", Some("task_1")),
            ViewSwitchSelectionPlan::FlushAndCloseDetail
        );
        // 本来没有选中任务时无需关闭
        assert_eq!(
            plan_view_switch_selection("list_self", "", "list_cost", None),
            ViewSwitchSelectionPlan::KeepDetail
        );
    }

    #[test]
    fn reconcile_handles_context_membership_search_and_deletion_precisely() {
        assert_eq!(
            reconcile_selected_task_for_context(None, false, ["t1"]),
            SelectionReconcileAction::Keep
        );
        assert_eq!(
            reconcile_selected_task_for_context(Some("t1"), true, ["t1", "t2"]),
            SelectionReconcileAction::Keep
        );
        assert_eq!(
            reconcile_selected_task_for_context(Some("t1"), true, ["t2", "t3"]),
            SelectionReconcileAction::FlushAndClose
        );
        assert_eq!(
            reconcile_selected_task_for_context(Some("t1"), false, ["t2", "t3"]),
            SelectionReconcileAction::CloseWithoutFlush
        );
    }

    #[test]
    fn store_reconcile_covers_all_smart_views_custom_lists_completion_and_search() {
        let (mut store, dir) = temp_store("full_matrix");
        let list_self = store.create_list("自己", "blue", "list").unwrap();
        let list_cost = store.create_list("成本Addon", "green", "list").unwrap();

        let task = store
            .add_task(QuickAddParams {
                title: "核对成本分摊明细".to_string(),
                list_id: list_self.id.clone(),
                in_my_day: true,
                important: true,
                due_date: "2026-12-30".to_string(),
                assignee: "张三".to_string(),
                ..Default::default()
            })
            .unwrap();

        // 1. 初始在「自己」列表有效
        assert_eq!(
            reconcile_selected_task_in_store(&store, &list_self.id, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        // 2. 在同一列表打勾完成 -> 任务仍在列表下方「已完成」区，保持详情打开
        store.toggle_completed(&task.id).unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, &list_self.id, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        // 在「已完成」视图中可见；取消勾选后离开「已完成」视图 -> 自动落盘并关闭
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_COMPLETED, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        store.toggle_completed(&task.id).unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_COMPLETED, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 3. 在「重要」视图取消星标 -> 立即 FlushAndClose
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_IMPORTANT, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        store.toggle_important(&task.id).unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_IMPORTANT, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 4. 在「我的一天」移出我的一天 -> 立即 FlushAndClose
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_MY_DAY, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        store.toggle_my_day(&task.id).unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_MY_DAY, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 5. 在「已计划」清除截止日期 -> 立即 FlushAndClose
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_PLANNED, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        store
            .update_task_details(&task.id, None, None, Some(""), None)
            .unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_PLANNED, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 6. 在「委派跟进」清除跟进人 -> 立即 FlushAndClose
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_ASSIGNED, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        store.set_task_assignee(&task.id, "").unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_ASSIGNED, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 7. 在「异常与待定」中解决最后一条异常 -> 立即 FlushAndClose
        let (_, entry) = store
            .add_ledger_entry(
                &task.id,
                LedgerReportParams {
                    step_id: None,
                    kind: LedgerKind::Error,
                    actor: "我".to_string(),
                    summary: "接口超时".to_string(),
                    detail: String::new(),
                    artifacts: Vec::new(),
                    mark_step_done: false,
                    resolve_entry_id: None,
                    now_ms: now_unix_ms(),
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_ATTENTION, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        store
            .resolve_ledger_entry(&task.id, &entry.id, "我", Some("已修复"))
            .unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_ATTENTION, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 8. 将任务从「自己」移到「成本Addon」 -> 原列表立即 FlushAndClose，目标列表有效
        store.move_task_to_list(&task.id, &list_cost.id).unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, &list_self.id, "", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );
        assert_eq!(
            reconcile_selected_task_in_store(&store, &list_cost.id, "", Some(&task.id)),
            SelectionReconcileAction::Keep
        );

        // 9. 搜索关键词命中时 Keep，不命中时 FlushAndClose
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_TASKS, "成本分摊", Some(&task.id)),
            SelectionReconcileAction::Keep
        );
        assert_eq!(
            reconcile_selected_task_in_store(&store, LIST_TASKS, "无关关键字XYZ", Some(&task.id)),
            SelectionReconcileAction::FlushAndClose
        );

        // 9.5 汇总驾驶舱视图中全库任务均视为有效上下文（保持原位点开详情不误关），删除任务立即 CloseWithoutFlush
        assert_eq!(
            reconcile_selected_task_in_store(
                &store,
                super::super::overview::LIST_OVERVIEW,
                "",
                Some(&task.id)
            ),
            SelectionReconcileAction::Keep
        );

        // 10. 删除任务后立即 CloseWithoutFlush（严禁对已删任务写草稿）
        store.delete_task(&task.id).unwrap();
        assert_eq!(
            reconcile_selected_task_in_store(&store, &list_cost.id, "", Some(&task.id)),
            SelectionReconcileAction::CloseWithoutFlush
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detail_draft_commit_planner_preserves_unsaved_edits_and_skips_noops() {
        // 无改动时返回空决策，避免无谓写盘
        let noop = plan_detail_draft_commit("原标题", "原备注\n第二行", "原标题", "原备注\r\n第二行", "   ", "");
        assert!(noop.is_empty());

        // 标题/备注/未回车步骤/记账本草稿同时有修改时全部提取
        let full = plan_detail_draft_commit(
            "原标题",
            "原备注",
            "  新标题\r\n附注  ",
            "更新后的备注",
            "  待提交子步骤  ",
            "  客户已确认方案  ",
        );
        assert_eq!(full.title_to_save.as_deref(), Some("新标题\n附注"));
        assert_eq!(full.note_to_save.as_deref(), Some("更新后的备注"));
        assert_eq!(full.new_step_to_add.as_deref(), Some("待提交子步骤"));
        assert_eq!(full.ledger_summary_to_add.as_deref(), Some("客户已确认方案"));

        // 空标题绝不覆盖已有标题，而清空备注允许落盘
        let empty_title = plan_detail_draft_commit("原标题", "有备注", "   ", "", "", "");
        assert_eq!(empty_title.title_to_save, None);
        assert_eq!(empty_title.note_to_save.as_deref(), Some(""));
    }

    #[test]
    fn task_bound_popover_classification_separates_task_vs_list_popovers() {
        assert!(is_task_bound_popover(&ActivePopover::Reminder));
        assert!(is_task_bound_popover(&ActivePopover::DueDate { year: 2026, month: 12 }));
        assert!(is_task_bound_popover(&ActivePopover::Recurrence));
        assert!(is_task_bound_popover(&ActivePopover::Assignee));
        assert!(is_task_bound_popover(&ActivePopover::MoveToList));
        assert!(is_task_bound_popover(&ActivePopover::TaskContextMenu {
            task_id: "t1".to_string(),
            anchor: (0.0, 0.0),
            move_sub_open: false,
        }));

        assert!(!is_task_bound_popover(&ActivePopover::None));
        assert!(!is_task_bound_popover(&ActivePopover::ListMoreMenu));
        assert!(!is_task_bound_popover(&ActivePopover::BackupMenu));
        assert!(!is_task_bound_popover(&ActivePopover::SidebarListMenu {
            list_id: "l1".to_string(),
            list_name: "清单".to_string(),
            anchor: (0.0, 0.0),
        }));
        assert!(!is_task_bound_popover(&ActivePopover::SidebarGroupMenu {
            group_id: "g1".to_string(),
            group_name: "分组".to_string(),
            anchor: (0.0, 0.0),
        }));
    }

    #[test]
    fn master_detail_ssot_guards_all_view_switches_and_mutations() {
        let mod_src = include_str!("mod.rs");
        let detail_src = include_str!("detail_pane.rs");
        let popovers_src = include_str!("popovers.rs");
        let ledger_src = include_str!("ledger_view.rs");

        // 严禁在视图事件中裸赋值 active_view 绕过 activate_view 统一上下文收敛入口
        assert!(!mod_src.contains("this.active_view = "));
        assert!(!mod_src.contains("self.active_view = "));
        assert!(!popovers_src.contains("this.active_view = "));
        assert!(!detail_src.contains("this.selected_task_id = None"));
        assert!(!popovers_src.contains("this.selected_task_id = None"));

        // 核心路径必须接入统一收敛守卫
        assert!(mod_src.contains("this.activate_view("));
        assert!(mod_src.contains("this.reconcile_selected_task_context("));
        assert!(detail_src.contains("this.close_detail_pane("));
        assert!(detail_src.contains("this.reconcile_selected_task_context("));
        assert!(popovers_src.contains("this.activate_view("));
        assert!(popovers_src.contains("this.reconcile_selected_task_context("));
        assert!(ledger_src.contains("self.reconcile_selected_task_context("));
    }
}

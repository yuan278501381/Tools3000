// ─────────────────────────────────────────────────────────────────────────────
// ledger.rs — 人机协同任务/步骤状态自动向上 Roll-up 引擎与记账本查询纯函数
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    normalize_line_breaks, now_unix_ms, LedgerKind, StepStatus, TaskLedgerEntry, TodoStep,
    TodoTask, WorkState,
};
use crate::store::{next_unique_id, TodoStore, WalRecord};

/// 新增记账本汇报参数（支持任务级或步骤级汇报、可选一步完成步骤或解决历史异常）
#[derive(Debug, Clone, Default)]
pub struct LedgerReportParams {
    pub step_id: Option<String>,
    pub kind: LedgerKind,
    pub actor: String,
    pub summary: String,
    pub detail: String,
    pub artifacts: Vec<String>,
    pub mark_step_done: bool,
    pub resolve_entry_id: Option<String>,
    pub now_ms: i64,
}

/// 统计任务下尚未解决的异常条目数
pub fn unresolved_error_count(task: &TodoTask) -> usize {
    task.ledger
        .iter()
        .filter(|e| e.kind == LedgerKind::Error && !e.resolved)
        .count()
}

/// 统计任务下尚未拍板的待定条目数
pub fn unresolved_pending_count(task: &TodoTask) -> usize {
    task.ledger
        .iter()
        .filter(|e| e.kind == LedgerKind::Pending && !e.resolved)
        .count()
}

/// 判断该任务是否应当出现在侧边栏「异常与待定」聚合视图中
pub fn task_needs_attention(task: &TodoTask) -> bool {
    if task.completed {
        return false;
    }
    matches!(
        task.work_state,
        WorkState::Blocked | WorkState::PendingDecision | WorkState::ReadyForReview
    ) || unresolved_error_count(task) > 0
        || unresolved_pending_count(task) > 0
}

/// 关注优先级权重（越大越靠前：阻塞异常 > 待拍板 > 待验收）
pub fn attention_priority(task: &TodoTask) -> u8 {
    if task.completed {
        return 0;
    }
    if task.work_state == WorkState::Blocked || unresolved_error_count(task) > 0 {
        return 3;
    }
    if task.work_state == WorkState::PendingDecision || unresolved_pending_count(task) > 0 {
        return 2;
    }
    if task.work_state == WorkState::ReadyForReview {
        return 1;
    }
    0
}

/// 提取某一步骤关联的全部记账条目（按时间正序）
pub fn step_ledger_entries<'a>(task: &'a TodoTask, step_id: &str) -> Vec<&'a TaskLedgerEntry> {
    task.ledger
        .iter()
        .filter(|e| e.step_id.as_deref() == Some(step_id))
        .collect()
}

/// 提取某任务全部未解决的异常/待定告警条目（按时间倒序，最新置顶）
pub fn unresolved_alert_entries(task: &TodoTask) -> Vec<&TaskLedgerEntry> {
    let mut alerts: Vec<&TaskLedgerEntry> = task
        .ledger
        .iter()
        .filter(|e| !e.resolved && matches!(e.kind, LedgerKind::Error | LedgerKind::Pending))
        .collect();
    alerts.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    alerts
}

/// 归一化单个步骤的 completed 与 status 双向一致性，并由关联记账自动推导最新步骤态
fn reconcile_step_from_ledger(step: &mut TodoStep, ledger: &[TaskLedgerEntry]) {
    if step.completed {
        step.status = StepStatus::Done;
        return;
    }
    if step.status == StepStatus::Done {
        step.completed = true;
        return;
    }
    let has_open_error = ledger.iter().any(|e| {
        e.step_id.as_deref() == Some(step.id.as_str())
            && e.kind == LedgerKind::Error
            && !e.resolved
    });
    let has_open_pending = ledger.iter().any(|e| {
        e.step_id.as_deref() == Some(step.id.as_str())
            && e.kind == LedgerKind::Pending
            && !e.resolved
    });
    if has_open_error {
        step.status = StepStatus::Blocked;
    } else if has_open_pending {
        step.status = StepStatus::PendingDecision;
    } else if matches!(step.status, StepStatus::Blocked | StepStatus::PendingDecision) {
        // 之前挂在该步骤下的异常/待定均已解决，自动平滑恢复为进行中或待办
        let had_progress = ledger.iter().any(|e| {
            e.step_id.as_deref() == Some(step.id.as_str())
                && matches!(e.kind, LedgerKind::Progress | LedgerKind::Decision | LedgerKind::Review)
        });
        step.status = if had_progress {
            StepStatus::InProgress
        } else {
            StepStatus::Todo
        };
    }

    if let Some(latest) = ledger
        .iter()
        .rev()
        .find(|e| e.step_id.as_deref() == Some(step.id.as_str()) && !e.summary.trim().is_empty())
    {
        step.status_summary = latest.summary.clone();
    }
}

/// 核心纯函数：根据步骤状态 + 记账本未解决条目自动向上 Roll-up 计算整项任务的 WorkState 与最近汇报快照
pub fn recompute_task_rollup(task: &mut TodoTask) {
    for step in &mut task.steps {
        reconcile_step_from_ledger(step, &task.ledger);
    }

    if let Some(latest) = task.ledger.last() {
        task.last_report_summary = latest.summary.clone();
        task.last_report_actor = latest.actor.clone();
        task.last_report_at = latest.created_at;
    } else {
        task.last_report_summary.clear();
        task.last_report_actor.clear();
        task.last_report_at = 0;
    }

    if task.completed {
        task.work_state = WorkState::Done;
        return;
    }

    let any_open_error = unresolved_error_count(task) > 0
        || task.steps.iter().any(|s| !s.completed && s.status == StepStatus::Blocked);
    if any_open_error {
        task.work_state = WorkState::Blocked;
        return;
    }

    let any_open_pending = unresolved_pending_count(task) > 0
        || task.steps.iter().any(|s| !s.completed && s.status == StepStatus::PendingDecision);
    if any_open_pending {
        task.work_state = WorkState::PendingDecision;
        return;
    }

    let latest_is_open_review = task
        .ledger
        .iter()
        .rev()
        .find(|e| !e.resolved)
        .map(|e| e.kind == LedgerKind::Review)
        .unwrap_or(false);
    if latest_is_open_review {
        task.work_state = WorkState::ReadyForReview;
        return;
    }

    let any_progress = task.steps.iter().any(|s| s.completed || s.status == StepStatus::InProgress)
        || task
            .ledger
            .iter()
            .any(|e| matches!(e.kind, LedgerKind::Progress | LedgerKind::Decision | LedgerKind::Review));
    task.work_state = if any_progress {
        WorkState::InProgress
    } else {
        WorkState::Todo
    };
}

impl TodoStore {
    /// 追加一条任务级或步骤级来龙去脉/异常记账条目，并自动向上 Roll-up 任务与步骤状态
    pub fn add_ledger_entry(
        &mut self,
        task_id: &str,
        params: LedgerReportParams,
    ) -> Result<Option<(TodoTask, TaskLedgerEntry)>, String> {
        let clean_summary = normalize_line_breaks(&params.summary).trim().to_string();
        if clean_summary.is_empty() {
            return Err("ledger_summary_empty".to_string());
        }
        let clean_detail = normalize_line_breaks(&params.detail).trim().to_string();
        let clean_actor = {
            let a = params.actor.trim();
            if a.is_empty() {
                "user".to_string()
            } else {
                a.to_string()
            }
        };
        let tid = task_id.to_string();
        let now = if params.now_ms > 0 {
            params.now_ms
        } else {
            now_unix_ms()
        };

        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let mut step_title_snapshot = String::new();
            let mut matched_step_id = None;
            if let Some(ref sid) = params.step_id {
                if let Some(step) = task.steps.iter_mut().find(|s| s.id == *sid) {
                    matched_step_id = Some(step.id.clone());
                    step_title_snapshot = step.title.clone();
                    step.updated_at = now;
                    step.status_summary = clean_summary.clone();
                    if params.mark_step_done {
                        step.completed = true;
                        step.status = StepStatus::Done;
                    } else if !step.completed {
                        step.status = match params.kind {
                            LedgerKind::Error => StepStatus::Blocked,
                            LedgerKind::Pending => StepStatus::PendingDecision,
                            LedgerKind::Progress | LedgerKind::Review | LedgerKind::Decision => {
                                StepStatus::InProgress
                            }
                            LedgerKind::Note => step.status,
                        };
                    }
                }
            }

            if let Some(ref res_id) = params.resolve_entry_id {
                if let Some(old) = task.ledger.iter_mut().find(|e| e.id == *res_id) {
                    old.resolved = true;
                    old.resolved_at = Some(now);
                    old.resolved_by = clean_actor.clone();
                }
            }

            let auto_resolved = !matches!(
                params.kind,
                LedgerKind::Error | LedgerKind::Pending | LedgerKind::Review
            );
            let entry = TaskLedgerEntry {
                id: next_unique_id("ldg"),
                step_id: matched_step_id,
                step_title_snapshot,
                kind: params.kind,
                actor: clean_actor,
                summary: clean_summary,
                detail: clean_detail,
                artifacts: params
                    .artifacts
                    .into_iter()
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect(),
                resolved: auto_resolved,
                resolved_at: if auto_resolved { Some(now) } else { None },
                resolved_by: String::new(),
                created_at: now,
            };
            task.ledger.push(entry.clone());
            recompute_task_rollup(task);
            task.updated_at = now;
            let cloned = task.clone();
            Ok((
                Some((cloned.clone(), entry)),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    /// 一键标记异常已解决或待定事项已拍板（可选追加一条 Decision 决策审计记录），自动重新 Roll-up 任务状态
    pub fn resolve_ledger_entry(
        &mut self,
        task_id: &str,
        entry_id: &str,
        actor: &str,
        decision_summary: Option<&str>,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let eid = entry_id.to_string();
        let clean_actor = {
            let a = actor.trim();
            if a.is_empty() {
                "user".to_string()
            } else {
                a.to_string()
            }
        };
        let dec = decision_summary
            .map(|s| normalize_line_breaks(s).trim().to_string())
            .filter(|s| !s.is_empty());

        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let now = now_unix_ms();
            let mut target_step_id = None;
            let mut target_step_title = String::new();
            let mut found = false;
            if let Some(entry) = task.ledger.iter_mut().find(|e| e.id == eid) {
                entry.resolved = true;
                entry.resolved_at = Some(now);
                entry.resolved_by = clean_actor.clone();
                target_step_id = entry.step_id.clone();
                target_step_title = entry.step_title_snapshot.clone();
                found = true;
            }
            if !found {
                return Ok((None, Vec::new()));
            }
            if let Some(note) = dec {
                task.ledger.push(TaskLedgerEntry {
                    id: next_unique_id("ldg"),
                    step_id: target_step_id,
                    step_title_snapshot: target_step_title,
                    kind: LedgerKind::Decision,
                    actor: clean_actor,
                    summary: note,
                    detail: format!("resolved:{eid}"),
                    artifacts: Vec::new(),
                    resolved: true,
                    resolved_at: Some(now),
                    resolved_by: String::new(),
                    created_at: now,
                });
            }
            recompute_task_rollup(task);
            task.updated_at = now;
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RecurrenceRule, LIST_TASKS};

    fn sample_task_with_steps() -> TodoTask {
        TodoTask {
            id: "t1".into(),
            list_id: LIST_TASKS.into(),
            title: "发布 v1.8".into(),
            note: String::new(),
            completed: false,
            important: false,
            in_my_day: false,
            my_day_date: String::new(),
            due_date: String::new(),
            reminder_at: String::new(),
            reminder_dismissed_at: String::new(),
            recurrence: RecurrenceRule::None,
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: String::new(),
            steps: vec![
                TodoStep {
                    id: "s1".into(),
                    title: "运行单元测试".into(),
                    completed: false,
                    status: StepStatus::Todo,
                    status_summary: String::new(),
                    updated_at: 0,
                },
                TodoStep {
                    id: "s2".into(),
                    title: "打包并签名".into(),
                    completed: false,
                    status: StepStatus::Todo,
                    status_summary: String::new(),
                    updated_at: 0,
                },
            ],
            tags: Vec::new(),
            attached_path: String::new(),
            source_app: String::new(),
            created_at: 1,
            updated_at: 1,
            completed_at: None,
            position: String::new(),
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments: Vec::new(),
            work_state: WorkState::Todo,
            ledger: Vec::new(),
            last_report_summary: String::new(),
            last_report_actor: String::new(),
            last_report_at: 0,
        }
    }

    #[test]
    fn step_error_and_pending_rollup_and_recover_cleanly_on_resolve() {
        let mut task = sample_task_with_steps();

        // 1. 步骤 1 汇报异常 -> 步骤 1 Blocked，整项任务自动 Roll-up 为 Blocked
        task.ledger.push(TaskLedgerEntry {
            id: "l1".into(),
            step_id: Some("s1".into()),
            step_title_snapshot: "运行单元测试".into(),
            kind: LedgerKind::Error,
            actor: "claude-code".into(),
            summary: "支付接口超时 504".into(),
            detail: "HTTP 504".into(),
            artifacts: vec!["logs/test.log".into()],
            resolved: false,
            resolved_at: None,
            resolved_by: String::new(),
            created_at: 100,
        });
        recompute_task_rollup(&mut task);
        assert_eq!(task.steps[0].status, StepStatus::Blocked);
        assert_eq!(task.work_state, WorkState::Blocked);
        assert!(task_needs_attention(&task));

        // 2. 步骤 2 同时汇报待定 -> 任务仍以更严重的 Blocked 优先
        task.ledger.push(TaskLedgerEntry {
            id: "l2".into(),
            step_id: Some("s2".into()),
            step_title_snapshot: "打包并签名".into(),
            kind: LedgerKind::Pending,
            actor: "claude-code".into(),
            summary: "是否同时发布 portable 版？".into(),
            detail: String::new(),
            artifacts: Vec::new(),
            resolved: false,
            resolved_at: None,
            resolved_by: String::new(),
            created_at: 200,
        });
        recompute_task_rollup(&mut task);
        assert_eq!(task.work_state, WorkState::Blocked);
        assert_eq!(task.steps[1].status, StepStatus::PendingDecision);

        // 3. 解决步骤 1 异常 -> 任务自然降级为 PendingDecision（因步骤 2 仍待拍板）
        task.ledger[0].resolved = true;
        task.ledger[0].resolved_at = Some(300);
        recompute_task_rollup(&mut task);
        assert_eq!(task.steps[0].status, StepStatus::Todo);
        assert_eq!(task.work_state, WorkState::PendingDecision);

        // 4. 拍板步骤 2 并提交 Review 汇报 -> 升格为 ReadyForReview
        task.ledger[1].resolved = true;
        task.ledger.push(TaskLedgerEntry {
            id: "l3".into(),
            step_id: None,
            step_title_snapshot: String::new(),
            kind: LedgerKind::Review,
            actor: "claude-code".into(),
            summary: "全套产物已就绪待验收".into(),
            detail: String::new(),
            artifacts: Vec::new(),
            resolved: false,
            resolved_at: None,
            resolved_by: String::new(),
            created_at: 400,
        });
        recompute_task_rollup(&mut task);
        assert_eq!(task.work_state, WorkState::ReadyForReview);
        assert_eq!(task.last_report_summary, "全套产物已就绪待验收");
    }
}

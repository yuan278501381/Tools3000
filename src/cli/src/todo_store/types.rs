// ─────────────────────────────────────────────────────────────────────────────
// todo_store/types.rs — 待办常量、错误模型、领域实体与查询/变更 DTO
// ─────────────────────────────────────────────────────────────────────────────

use super::datetime::{days_in_month, now_unix_ms, truncate_single_line, SimpleDate};
use crate::constants::{
    TODO_AMBIGUOUS_CANDIDATE_LIMIT, TODO_DEFAULT_LIST_LIMIT, TODO_SCHEMA_VERSION,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub const LIST_MY_DAY: &str = "my_day";
pub const LIST_IMPORTANT: &str = "important";
pub const LIST_PLANNED: &str = "planned";
pub const LIST_ASSIGNED: &str = "assigned";
pub const LIST_ALL: &str = "all";
pub const LIST_TASKS: &str = "tasks";
pub const LIST_COMPLETED: &str = "completed";
pub const LIST_ATTENTION: &str = "attention";

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn next_unique_id(prefix: &str) -> String {
    let ts = now_unix_ms().max(0) as u64;
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid_salt = (std::process::id() as u64) & 0xFFFF;
    format!("{prefix}_{ts:x}_{:x}", (pid_salt << 12) | (seq & 0x0FFF))
}

// ─────────────────────────────────────────────────────────────────────────────
// 错误模型
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoStoreError {
    InvalidInput(String),
    NotFound(String),
    Ambiguous {
        kind: &'static str,
        input: String,
        candidates: Vec<(String, String)>,
    },
    Storage(String),
}

impl TodoStoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::NotFound(_) => "NOT_FOUND",
            Self::Ambiguous { .. } => "AMBIGUOUS_ID",
            Self::Storage(_) => "STORAGE_ERROR",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::InvalidInput(m) | Self::NotFound(m) | Self::Storage(m) => m.clone(),
            Self::Ambiguous {
                kind,
                input,
                candidates,
            } => {
                let preview: Vec<String> = candidates
                    .iter()
                    .take(TODO_AMBIGUOUS_CANDIDATE_LIMIT)
                    .map(|(id, label)| format!("{} ({})", id, truncate_single_line(label, 36)))
                    .collect();
                let suffix = if candidates.len() > TODO_AMBIGUOUS_CANDIDATE_LIMIT {
                    format!(" ... (+{} more)", candidates.len() - TODO_AMBIGUOUS_CANDIDATE_LIMIT)
                } else {
                    String::new()
                };
                format!(
                    "ambiguous {} prefix '{}'; matches: {}{}",
                    kind,
                    input,
                    preview.join(", "),
                    suffix
                )
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 领域模型（与 todo_engine/src/model.rs 100% 字段级同构）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecurrenceRule {
    #[default]
    None,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Yearly,
}

impl RecurrenceRule {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "daily" => Self::Daily,
            "weekdays" | "workdays" => Self::Weekdays,
            "weekly" => Self::Weekly,
            "monthly" => Self::Monthly,
            "yearly" | "annual" | "annually" => Self::Yearly,
            _ => Self::None,
        }
    }

    pub fn parse_strict(s: &str) -> Result<Self, TodoStoreError> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "clear" | "off" => Ok(Self::None),
            "daily" => Ok(Self::Daily),
            "weekdays" | "workdays" => Ok(Self::Weekdays),
            "weekly" => Ok(Self::Weekly),
            "monthly" => Ok(Self::Monthly),
            "yearly" | "annual" | "annually" => Ok(Self::Yearly),
            other => Err(TodoStoreError::InvalidInput(format!(
                "invalid recurrence '{}' (expected none|daily|weekdays|weekly|monthly|yearly)",
                other
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Daily => "daily",
            Self::Weekdays => "weekdays",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Yearly => "yearly",
        }
    }

    pub fn next_due_date_with_options(
        self,
        base_date: SimpleDate,
        interval: u32,
        weekdays: &[u8],
    ) -> Option<SimpleDate> {
        let step = interval.max(1) as i64;
        match self {
            Self::None => None,
            Self::Daily => Some(base_date.add_days(step)),
            Self::Weekdays => {
                let mut next = base_date;
                let mut remaining = step;
                while remaining > 0 {
                    next = next.add_days(1);
                    let wd = next.weekday_iso();
                    if wd != 6 && wd != 7 {
                        remaining -= 1;
                    }
                }
                Some(next)
            }
            Self::Weekly => {
                let mut days: Vec<u8> = weekdays
                    .iter()
                    .copied()
                    .filter(|&d| (1..=7).contains(&d))
                    .collect();
                days.sort_unstable();
                days.dedup();
                if !days.is_empty() {
                    let cur_wd = base_date.weekday_iso();
                    if let Some(&later_wd) = days.iter().find(|&&d| d > cur_wd) {
                        return Some(base_date.add_days((later_wd - cur_wd) as i64));
                    }
                    let days_to_next_monday = (8 - cur_wd) as i64;
                    let first_wd = days[0];
                    let extra_weeks = (step - 1) * 7;
                    return Some(
                        base_date.add_days(days_to_next_monday + extra_weeks + (first_wd - 1) as i64),
                    );
                }
                Some(base_date.add_days(7 * step))
            }
            Self::Monthly => {
                let total_months =
                    (base_date.year as i64 * 12) + (base_date.month as i64 - 1) + step;
                let y = total_months.div_euclid(12) as i32;
                let m = (total_months.rem_euclid(12) + 1) as u32;
                let max_day = days_in_month(y, m);
                let day = base_date.day.min(max_day);
                SimpleDate::from_ymd(y, m, day)
            }
            Self::Yearly => {
                let y = base_date.year + step as i32;
                let m = base_date.month;
                let max_day = days_in_month(y, m);
                let day = base_date.day.min(max_day);
                SimpleDate::from_ymd(y, m, day)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TodoSortBy {
    #[default]
    Default,
    Importance,
    DueDate,
    MyDay,
    Alphabetical,
    CreatedAt,
}

impl TodoSortBy {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "importance" => Self::Importance,
            "due_date" => Self::DueDate,
            "my_day" => Self::MyDay,
            "alphabetical" => Self::Alphabetical,
            "created_at" => Self::CreatedAt,
            _ => Self::Default,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Importance => "importance",
            Self::DueDate => "due_date",
            Self::MyDay => "my_day",
            Self::Alphabetical => "alphabetical",
            Self::CreatedAt => "created_at",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KanbanStatusKind {
    Backlog,
    #[default]
    Todo,
    Doing,
    Done,
}

impl KanbanStatusKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Done => "done",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "backlog" | "icebox" | "triage" => Self::Backlog,
            "doing" | "in_progress" | "progress" => Self::Doing,
            "done" | "completed" | "complete" => Self::Done,
            _ => Self::Todo,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanbanStatus {
    pub id: String,
    pub name: String,
    pub color: String,
    pub kind: KanbanStatusKind,
    pub collapsed: bool,
    pub created_at: i64,
}

pub fn default_kanban_statuses() -> Vec<KanbanStatus> {
    vec![
        KanbanStatus {
            id: "backlog".to_string(),
            name: "待规划".to_string(),
            color: "slate".to_string(),
            kind: KanbanStatusKind::Backlog,
            collapsed: false,
            created_at: 0,
        },
        KanbanStatus {
            id: "todo".to_string(),
            name: "待处理".to_string(),
            color: "amber".to_string(),
            kind: KanbanStatusKind::Todo,
            collapsed: false,
            created_at: 0,
        },
        KanbanStatus {
            id: "doing".to_string(),
            name: "进行中".to_string(),
            color: "blue".to_string(),
            kind: KanbanStatusKind::Doing,
            collapsed: false,
            created_at: 0,
        },
        KanbanStatus {
            id: "done".to_string(),
            name: "已完成".to_string(),
            color: "green".to_string(),
            kind: KanbanStatusKind::Done,
            collapsed: true,
            created_at: 0,
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListViewPref {
    pub theme_id: String,
    pub sort_by: TodoSortBy,
    pub sort_asc: bool,
    pub view_mode: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkState {
    #[default]
    Todo,
    InProgress,
    Blocked,
    PendingDecision,
    ReadyForReview,
    Done,
}

impl WorkState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::PendingDecision => "pending_decision",
            Self::ReadyForReview => "ready_for_review",
            Self::Done => "done",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "in_progress" | "running" | "progress" => Self::InProgress,
            "blocked" | "error" => Self::Blocked,
            "pending_decision" | "pending" => Self::PendingDecision,
            "ready_for_review" | "review" => Self::ReadyForReview,
            "done" | "completed" => Self::Done,
            _ => Self::Todo,
        }
    }

    pub fn parse_strict(s: &str) -> Result<Self, TodoStoreError> {
        match s.trim().to_ascii_lowercase().as_str() {
            "todo" => Ok(Self::Todo),
            "in_progress" | "running" | "progress" => Ok(Self::InProgress),
            "blocked" | "error" => Ok(Self::Blocked),
            "pending_decision" | "pending" => Ok(Self::PendingDecision),
            "ready_for_review" | "review" => Ok(Self::ReadyForReview),
            "done" | "completed" => Ok(Self::Done),
            other => Err(TodoStoreError::InvalidInput(format!(
                "invalid --work-state '{}' (expected todo|in_progress|blocked|pending_decision|ready_for_review|done)",
                other
            ))),
        }
    }

    pub fn tag_label(self) -> Option<&'static str> {
        match self {
            Self::Todo | Self::Done => None,
            Self::InProgress => Some("IN_PROGRESS"),
            Self::Blocked => Some("BLOCKED"),
            Self::PendingDecision => Some("PENDING"),
            Self::ReadyForReview => Some("REVIEW"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepStatus {
    #[default]
    Todo,
    InProgress,
    Blocked,
    PendingDecision,
    Done,
    Skipped,
}

impl StepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::PendingDecision => "pending_decision",
            Self::Done => "done",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "in_progress" | "running" | "progress" => Self::InProgress,
            "blocked" | "error" => Self::Blocked,
            "pending_decision" | "pending" => Self::PendingDecision,
            "done" | "completed" => Self::Done,
            "skipped" | "skip" => Self::Skipped,
            _ => Self::Todo,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LedgerKind {
    #[default]
    Progress,
    Error,
    Pending,
    Decision,
    Review,
    Note,
}

impl LedgerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Error => "error",
            Self::Pending => "pending",
            Self::Decision => "decision",
            Self::Review => "review",
            Self::Note => "note",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "error" | "blocked" | "fail" => Self::Error,
            "pending" | "pending_decision" | "question" => Self::Pending,
            "decision" | "resolved" => Self::Decision,
            "review" | "ready_for_review" => Self::Review,
            "note" | "memo" => Self::Note,
            _ => Self::Progress,
        }
    }

    pub fn parse_strict(s: &str) -> Result<Self, TodoStoreError> {
        match s.trim().to_ascii_lowercase().as_str() {
            "progress" => Ok(Self::Progress),
            "error" | "blocked" => Ok(Self::Error),
            "pending" | "pending_decision" => Ok(Self::Pending),
            "decision" => Ok(Self::Decision),
            "review" | "ready_for_review" => Ok(Self::Review),
            "note" => Ok(Self::Note),
            other => Err(TodoStoreError::InvalidInput(format!(
                "invalid --kind '{}' (expected progress|error|pending|decision|review|note)",
                other
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskLedgerEntry {
    pub id: String,
    pub step_id: Option<String>,
    pub step_title_snapshot: String,
    pub kind: LedgerKind,
    pub actor: String,
    pub summary: String,
    pub detail: String,
    pub artifacts: Vec<String>,
    pub resolved: bool,
    pub resolved_at: Option<i64>,
    pub resolved_by: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoStep {
    pub id: String,
    pub title: String,
    pub completed: bool,
    pub status: StepStatus,
    pub status_summary: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoAttachment {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub is_managed_copy: bool,
    pub added_at: i64,
}

impl TodoAttachment {
    pub fn from_local_path_ref(raw_path: &str) -> Result<Self, TodoStoreError> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "attachment path cannot be empty".into(),
            ));
        }
        let p = Path::new(trimmed);
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| trimmed.to_string());
        let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            id: next_unique_id("att"),
            name,
            path: trimmed.to_string(),
            size_bytes,
            is_managed_copy: false,
            added_at: now_unix_ms(),
        })
    }

    pub fn dedup_key(&self) -> String {
        if !self.path.trim().is_empty() {
            self.path.trim().to_ascii_lowercase()
        } else {
            self.name.trim().to_ascii_lowercase()
        }
    }

    pub(super) fn from_legacy_name(id: String, raw: String) -> Self {
        let trimmed = raw.trim().to_string();
        let looks_like_path = trimmed.contains('\\')
            || trimmed.contains('/')
            || (trimmed.len() >= 3 && trimmed.as_bytes()[1] == b':');
        if looks_like_path {
            let p = Path::new(&trimmed);
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| trimmed.clone());
            let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            Self {
                id,
                name,
                path: trimmed,
                size_bytes,
                is_managed_copy: false,
                added_at: 0,
            }
        } else {
            Self {
                id,
                name: trimmed,
                path: String::new(),
                size_bytes: 0,
                is_managed_copy: false,
                added_at: 0,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoListGroup {
    pub id: String,
    pub name: String,
    pub position: String,
    pub collapsed: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoList {
    pub id: String,
    pub name: String,
    pub color: String,
    pub icon: String,
    pub created_at: i64,
    pub position: String,
    pub theme_id: String,
    pub sort_by: TodoSortBy,
    pub sort_asc: bool,
    pub group_id: String,
    pub kanban_statuses: Vec<KanbanStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoTask {
    pub id: String,
    pub list_id: String,
    pub title: String,
    pub note: String,
    pub completed: bool,
    pub important: bool,
    pub in_my_day: bool,
    pub my_day_date: String,
    pub due_date: String,
    pub reminder_at: String,
    pub reminder_dismissed_at: String,
    pub recurrence: RecurrenceRule,
    pub recurrence_interval: u32,
    pub recurrence_weekdays: Vec<u8>,
    pub assignee: String,
    pub steps: Vec<TodoStep>,
    pub tags: Vec<String>,
    pub attached_path: String,
    pub source_app: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
    pub position: String,
    pub project_status_id: String,
    pub global_status_id: String,
    pub attachments: Vec<TodoAttachment>,
    pub work_state: WorkState,
    pub ledger: Vec<TaskLedgerEntry>,
    pub last_report_summary: String,
    pub last_report_actor: String,
    pub last_report_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoDatabase {
    pub schema_version: u32,
    pub groups: Vec<TodoListGroup>,
    pub lists: Vec<TodoList>,
    pub tasks: Vec<TodoTask>,
    pub view_prefs: BTreeMap<String, ListViewPref>,
    pub global_kanban_statuses: Vec<KanbanStatus>,
    pub kanban_done_collapsed_default: bool,
}

impl Default for TodoDatabase {
    fn default() -> Self {
        Self {
            schema_version: TODO_SCHEMA_VERSION,
            groups: Vec::new(),
            lists: Vec::new(),
            tasks: Vec::new(),
            view_prefs: BTreeMap::new(),
            global_kanban_statuses: Vec::new(),
            kanban_done_collapsed_default: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalRecord {
    UpsertGroup {
        group: TodoListGroup,
    },
    DeleteGroup {
        group_id: String,
    },
    UpsertList {
        list: TodoList,
    },
    DeleteList {
        list_id: String,
    },
    DeleteListWithTasks {
        list_id: String,
        delete_tasks: bool,
    },
    UpsertTask {
        task: TodoTask,
    },
    DeleteTask {
        task_id: String,
    },
    UpsertViewPref {
        view_id: String,
        pref: ListViewPref,
    },
    UpsertBoardStatuses {
        board_id: String,
        statuses: Vec<KanbanStatus>,
    },
    SetKanbanDoneCollapsedDefault {
        collapsed: bool,
    },
    ReplaceAll {
        db: TodoDatabase,
    },
}

impl TodoTask {
    pub fn steps_done_count(&self) -> usize {
        self.steps.iter().filter(|s| s.completed).count()
    }

    pub fn unresolved_error_count(&self) -> usize {
        self.ledger
            .iter()
            .filter(|e| e.kind == LedgerKind::Error && !e.resolved)
            .count()
    }

    pub fn unresolved_pending_count(&self) -> usize {
        self.ledger
            .iter()
            .filter(|e| e.kind == LedgerKind::Pending && !e.resolved)
            .count()
    }

    pub fn needs_attention(&self) -> bool {
        if self.completed {
            return false;
        }
        matches!(
            self.work_state,
            WorkState::Blocked | WorkState::PendingDecision | WorkState::ReadyForReview
        ) || self.unresolved_error_count() > 0
            || self.unresolved_pending_count() > 0
    }

    pub fn attention_priority(&self) -> u8 {
        if self.completed {
            return 0;
        }
        if self.work_state == WorkState::Blocked || self.unresolved_error_count() > 0 {
            return 3;
        }
        if self.work_state == WorkState::PendingDecision || self.unresolved_pending_count() > 0 {
            return 2;
        }
        if self.work_state == WorkState::ReadyForReview {
            return 1;
        }
        0
    }

    /// 与 todo_engine/src/ledger.rs::recompute_task_rollup 100% 同构的自动向上 Roll-up 计算
    pub fn recompute_rollup(&mut self) {
        for step in &mut self.steps {
            if step.completed {
                step.status = StepStatus::Done;
            } else if step.status == StepStatus::Done {
                step.completed = true;
            } else {
                let has_open_error = self.ledger.iter().any(|e| {
                    e.step_id.as_deref() == Some(step.id.as_str())
                        && e.kind == LedgerKind::Error
                        && !e.resolved
                });
                let has_open_pending = self.ledger.iter().any(|e| {
                    e.step_id.as_deref() == Some(step.id.as_str())
                        && e.kind == LedgerKind::Pending
                        && !e.resolved
                });
                if has_open_error {
                    step.status = StepStatus::Blocked;
                } else if has_open_pending {
                    step.status = StepStatus::PendingDecision;
                } else if matches!(step.status, StepStatus::Blocked | StepStatus::PendingDecision) {
                    let had_progress = self.ledger.iter().any(|e| {
                        e.step_id.as_deref() == Some(step.id.as_str())
                            && matches!(
                                e.kind,
                                LedgerKind::Progress | LedgerKind::Decision | LedgerKind::Review
                            )
                    });
                    step.status = if had_progress {
                        StepStatus::InProgress
                    } else {
                        StepStatus::Todo
                    };
                }
            }
            if let Some(latest) = self.ledger.iter().rev().find(|e| {
                e.step_id.as_deref() == Some(step.id.as_str()) && !e.summary.trim().is_empty()
            }) {
                step.status_summary = latest.summary.clone();
            }
        }

        if let Some(latest) = self.ledger.last() {
            self.last_report_summary = latest.summary.clone();
            self.last_report_actor = latest.actor.clone();
            self.last_report_at = latest.created_at;
        } else {
            self.last_report_summary.clear();
            self.last_report_actor.clear();
            self.last_report_at = 0;
        }

        if self.completed {
            self.work_state = WorkState::Done;
            return;
        }

        let any_open_error = self.unresolved_error_count() > 0
            || self
                .steps
                .iter()
                .any(|s| !s.completed && s.status == StepStatus::Blocked);
        if any_open_error {
            self.work_state = WorkState::Blocked;
            return;
        }

        let any_open_pending = self.unresolved_pending_count() > 0
            || self
                .steps
                .iter()
                .any(|s| !s.completed && s.status == StepStatus::PendingDecision);
        if any_open_pending {
            self.work_state = WorkState::PendingDecision;
            return;
        }

        let latest_is_open_review = self
            .ledger
            .iter()
            .rev()
            .find(|e| !e.resolved)
            .map(|e| e.kind == LedgerKind::Review)
            .unwrap_or(false);
        if latest_is_open_review {
            self.work_state = WorkState::ReadyForReview;
            return;
        }

        let any_progress = self
            .steps
            .iter()
            .any(|s| s.completed || s.status == StepStatus::InProgress)
            || self.ledger.iter().any(|e| {
                matches!(
                    e.kind,
                    LedgerKind::Progress | LedgerKind::Decision | LedgerKind::Review
                )
            });
        self.work_state = if any_progress {
            WorkState::InProgress
        } else {
            WorkState::Todo
        };
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 查询与变更参数 / 结果结构
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmartCounts {
    pub my_day: usize,
    pub important: usize,
    pub planned: usize,
    pub assigned: usize,
    pub all_active: usize,
    pub tasks_inbox: usize,
    pub completed: usize,
    pub attention: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListSummary {
    pub list: TodoList,
    pub open_count: usize,
    pub completed_count: usize,
    pub total_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSummary {
    pub group: TodoListGroup,
    pub lists: Vec<ListSummary>,
    pub open_task_count: usize,
    pub total_task_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoStats {
    pub smart_counts: SmartCounts,
    pub groups_count: usize,
    pub lists_count: usize,
    pub tasks_total: usize,
    pub tasks_open: usize,
    pub tasks_completed: usize,
    pub steps_total: usize,
    pub steps_done: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatusFilter {
    Open,
    Done,
    All,
}

#[derive(Debug, Clone)]
pub struct TaskQueryFilter {
    pub view: String,
    pub status: TaskStatusFilter,
    pub work_state: Option<WorkState>,
    pub tag: Option<String>,
    pub query: Option<String>,
    pub limit: usize,
}

impl Default for TaskQueryFilter {
    fn default() -> Self {
        Self {
            view: LIST_ALL.to_string(),
            status: TaskStatusFilter::Open,
            work_state: None,
            tag: None,
            query: None,
            limit: TODO_DEFAULT_LIST_LIMIT,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskQueryResult {
    pub view_id: String,
    pub view_name: String,
    pub total_matched: usize,
    pub truncated: bool,
    pub tasks: Vec<TodoTask>,
}

#[derive(Debug, Clone, Default)]
pub struct AddTaskRequest {
    pub title: String,
    pub list: Option<String>,
    pub note: Option<String>,
    pub due_expr: Option<String>,
    pub remind_expr: Option<String>,
    pub important: bool,
    pub my_day: bool,
    pub steps: Vec<String>,
    pub assignee: Option<String>,
    pub recurrence: Option<RecurrenceRule>,
    pub recurrence_interval: Option<u32>,
    pub recurrence_weekdays: Vec<u8>,
    pub attach_paths: Vec<String>,
    pub extra_tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteMutation {
    Set(String),
    Append(String),
}

#[derive(Debug, Clone, Default)]
pub struct UpdateTaskPatch {
    pub title: Option<String>,
    pub due: Option<Option<String>>,
    pub remind: Option<Option<String>>,
    pub important: Option<bool>,
    pub my_day: Option<bool>,
    pub list: Option<String>,
    pub assignee: Option<Option<String>>,
    pub recurrence: Option<RecurrenceRule>,
    pub recurrence_interval: Option<u32>,
    pub recurrence_weekdays: Option<Vec<u8>>,
    pub attach_paths: Vec<String>,
    pub tags_add: Vec<String>,
    pub tags_rm: Vec<String>,
}

impl UpdateTaskPatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.due.is_none()
            && self.remind.is_none()
            && self.important.is_none()
            && self.my_day.is_none()
            && self.list.is_none()
            && self.assignee.is_none()
            && self.recurrence.is_none()
            && self.recurrence_interval.is_none()
            && self.recurrence_weekdays.is_none()
            && self.attach_paths.is_empty()
            && self.tags_add.is_empty()
            && self.tags_rm.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct DoneTaskResult {
    pub task: TodoTask,
    pub already_completed: bool,
    pub next_task: Option<TodoTask>,
}

#[derive(Debug, Clone)]
pub struct ReopenTaskResult {
    pub task: TodoTask,
    pub already_open: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LedgerReportRequest {
    pub step_ref: Option<String>,
    pub kind: LedgerKind,
    pub actor: Option<String>,
    pub summary: String,
    pub detail: Option<String>,
    pub artifacts: Vec<String>,
    pub mark_step_done: bool,
    pub resolve_entry_ref: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LedgerReportResult {
    pub task: TodoTask,
    pub entry: TaskLedgerEntry,
    pub resolved_entry_id: Option<String>,
}

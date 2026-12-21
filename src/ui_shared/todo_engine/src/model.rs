// ─────────────────────────────────────────────────────────────────────────────
// model.rs — 纯 Rust 待办领域模型（完整覆盖并超越 Microsoft To Do 核心数据结构）
// ─────────────────────────────────────────────────────────────────────────────

use chrono::{Datelike, DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc, Weekday};
use serde::de::{self, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::Path;

pub const LIST_MY_DAY: &str = "my_day";
pub const LIST_IMPORTANT: &str = "important";
pub const LIST_PLANNED: &str = "planned";
pub const LIST_ASSIGNED: &str = "assigned";
pub const LIST_ALL: &str = "all";
pub const LIST_TASKS: &str = "tasks";
pub const LIST_COMPLETED: &str = "completed";
/// 全局看板虚拟视图 ID（跨项目聚合全部任务，使用独立的全局状态列）
pub const LIST_GLOBAL_BOARD: &str = "global_board";
pub const LIST_ATTENTION: &str = "attention";

pub const KANBAN_VIEW_MODE_LIST: &str = "list";
pub const KANBAN_VIEW_MODE_KANBAN: &str = "kanban";

pub const KANBAN_STATUS_BACKLOG_ID: &str = "backlog";
pub const KANBAN_STATUS_TODO_ID: &str = "todo";
pub const KANBAN_STATUS_DOING_ID: &str = "doing";
pub const KANBAN_STATUS_DONE_ID: &str = "done";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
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

    pub fn next_due_date(self, base_date: NaiveDate) -> Option<NaiveDate> {
        self.next_due_date_with_options(base_date, 1, &[])
    }

    /// 支持自定义间隔（每 N 天/周/月/年）及每周指定星期几（1=周一 .. 7=周日）的精确下次截止日推导
    pub fn next_due_date_with_options(
        self,
        base_date: NaiveDate,
        interval: u32,
        weekdays: &[u8],
    ) -> Option<NaiveDate> {
        let step = interval.max(1) as i64;
        match self {
            Self::None => None,
            Self::Daily => Some(base_date + Duration::days(step)),
            Self::Weekdays => {
                let mut next = base_date;
                let mut remaining = step;
                while remaining > 0 {
                    next += Duration::days(1);
                    if !matches!(next.weekday(), Weekday::Sat | Weekday::Sun) {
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
                    let cur_wd = base_date.weekday().number_from_monday() as u8;
                    if let Some(&later_wd) = days.iter().find(|&&d| d > cur_wd) {
                        return Some(base_date + Duration::days((later_wd - cur_wd) as i64));
                    }
                    let days_to_next_monday = (8 - cur_wd) as i64;
                    let first_wd = days[0];
                    let extra_weeks = (step - 1) * 7;
                    return Some(
                        base_date + Duration::days(days_to_next_monday + extra_weeks + (first_wd - 1) as i64),
                    );
                }
                Some(base_date + Duration::days(7 * step))
            }
            Self::Monthly => {
                let total_months = (base_date.year() as i64 * 12) + (base_date.month() as i64 - 1) + step;
                let y = total_months.div_euclid(12) as i32;
                let m = (total_months.rem_euclid(12) + 1) as u32;
                let max_day = days_in_month(y, m);
                let day = base_date.day().min(max_day);
                NaiveDate::from_ymd_opt(y, m, day)
            }
            Self::Yearly => {
                let y = base_date.year() + step as i32;
                let m = base_date.month();
                let max_day = days_in_month(y, m);
                let day = base_date.day().min(max_day);
                NaiveDate::from_ymd_opt(y, m, day)
            }
        }
    }
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let next_month_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let this_month_first = NaiveDate::from_ymd_opt(year, month, 1);
    match (this_month_first, next_month_first) {
        (Some(a), Some(b)) => (b - a).num_days() as u32,
        _ => 30,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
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

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Default => "默认顺序",
            Self::Importance => "重要性",
            Self::DueDate => "截止日期",
            Self::MyDay => "已添加到「我的一天」",
            Self::Alphabetical => "按字母顺序",
            Self::CreatedAt => "创建日期",
        }
    }
}

/// 看板状态列语义类型：用于与现有 completed 完成勾选联动（完成列 ↔ completed = true）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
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

/// 看板状态列（每个自定义清单项目看板独立一份，全局看板独立一份）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanStatus {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub kind: KanbanStatusKind,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub created_at: i64,
}

impl KanbanStatus {
    pub fn is_done(&self) -> bool {
        self.kind == KanbanStatusKind::Done
    }
}

/// 新建清单/全局看板时的默认四列状态（待规划 → 待处理 → 进行中 → 已完成，支持配置「已完成」默认收起为窄条）
pub fn default_kanban_statuses_with_done_collapsed(done_collapsed: bool) -> Vec<KanbanStatus> {
    vec![
        KanbanStatus {
            id: KANBAN_STATUS_BACKLOG_ID.to_string(),
            name: "待规划".to_string(),
            color: "slate".to_string(),
            kind: KanbanStatusKind::Backlog,
            collapsed: false,
            created_at: 0,
        },
        KanbanStatus {
            id: KANBAN_STATUS_TODO_ID.to_string(),
            name: "待处理".to_string(),
            color: "amber".to_string(),
            kind: KanbanStatusKind::Todo,
            collapsed: false,
            created_at: 0,
        },
        KanbanStatus {
            id: KANBAN_STATUS_DOING_ID.to_string(),
            name: "进行中".to_string(),
            color: "blue".to_string(),
            kind: KanbanStatusKind::Doing,
            collapsed: false,
            created_at: 0,
        },
        KanbanStatus {
            id: KANBAN_STATUS_DONE_ID.to_string(),
            name: "已完成".to_string(),
            color: "green".to_string(),
            kind: KanbanStatusKind::Done,
            collapsed: done_collapsed,
            created_at: 0,
        },
    ]
}

/// 新建清单/全局看板时的默认四列状态（默认「已完成」收起为仅显示数量的窄条，点击可随时展开）
pub fn default_kanban_statuses() -> Vec<KanbanStatus> {
    default_kanban_statuses_with_done_collapsed(true)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ListViewPref {
    #[serde(default)]
    pub theme_id: String,
    #[serde(default)]
    pub sort_by: TodoSortBy,
    #[serde(default)]
    pub sort_asc: bool,
    /// "list"（默认）或 "kanban"
    #[serde(default)]
    pub view_mode: String,
}

/// 任务级人机协同执行状态（由子步骤与记账本自动向上 Roll-up 推导）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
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

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Todo => "待办",
            Self::InProgress => "进行中",
            Self::Blocked => "有异常",
            Self::PendingDecision => "待拍板",
            Self::ReadyForReview => "待验收",
            Self::Done => "已完成",
        }
    }
}

/// 子步骤级执行状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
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

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Todo => "待办",
            Self::InProgress => "进行中",
            Self::Blocked => "有异常",
            Self::PendingDecision => "待拍板",
            Self::Done => "已完成",
            Self::Skipped => "已跳过",
        }
    }
}

/// 任务/步骤来龙去脉记账条目类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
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

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Progress => "进度汇报",
            Self::Error => "异常阻塞",
            Self::Pending => "待定决策",
            Self::Decision => "已拍板",
            Self::Review => "待验收",
            Self::Note => "补充记录",
        }
    }
}

/// 单条来龙去脉/异常记账条目（既可挂整项任务，也可精准挂到任意子步骤 step_id）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TaskLedgerEntry {
    pub id: String,
    #[serde(default)]
    pub step_id: Option<String>,
    #[serde(default)]
    pub step_title_snapshot: String,
    #[serde(default)]
    pub kind: LedgerKind,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub resolved_at: Option<i64>,
    #[serde(default)]
    pub resolved_by: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TodoStep {
    pub id: String,
    pub title: String,
    pub completed: bool,
    #[serde(default)]
    pub status: StepStatus,
    #[serde(default)]
    pub status_summary: String,
    #[serde(default)]
    pub updated_at: i64,
}

/// 结构化本地/托管/导入附件实体（向下 100% 兼容历史纯文件名字符串反序列化）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoAttachment {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub is_managed_copy: bool,
    #[serde(default)]
    pub added_at: i64,
}

impl TodoAttachment {
    pub fn from_local_path(id: String, path: &Path, is_managed_copy: bool) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| path.display().to_string());
        let size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Self {
            id,
            name,
            path: path.display().to_string(),
            size_bytes,
            is_managed_copy,
            added_at: now_unix_ms(),
        }
    }

    pub fn from_legacy_name(id: String, raw: String) -> Self {
        let trimmed = raw.trim().to_string();
        let looks_like_path =
            trimmed.contains('\\') || trimmed.contains('/') || (trimmed.len() >= 3 && trimmed.as_bytes()[1] == b':');
        if looks_like_path {
            let p = Path::new(&trimmed);
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| trimmed.clone());
            let size_bytes = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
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

    pub fn is_image(&self) -> bool {
        let ext = Path::new(&self.name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif")
    }

    pub fn exists_locally(&self) -> bool {
        !self.path.trim().is_empty() && Path::new(&self.path).is_file()
    }

    pub fn dedup_key(&self) -> String {
        if !self.path.trim().is_empty() {
            self.path.trim().to_ascii_lowercase()
        } else {
            self.name.trim().to_ascii_lowercase()
        }
    }
}

fn deserialize_attachments<'de, D>(deserializer: D) -> Result<Vec<TodoAttachment>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum AttachmentItem {
        Legacy(String),
        Rich(TodoAttachment),
    }

    struct AttSeqVisitor;

    impl<'de> Visitor<'de> for AttSeqVisitor {
        type Value = Vec<TodoAttachment>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a sequence of attachment strings or objects")
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut out = Vec::new();
            let mut idx = 0usize;
            while let Some(item) = seq.next_element::<AttachmentItem>()? {
                idx += 1;
                match item {
                    AttachmentItem::Legacy(s) => {
                        if !s.trim().is_empty() {
                            out.push(TodoAttachment::from_legacy_name(
                                format!("att_legacy_{idx}"),
                                s,
                            ));
                        }
                    }
                    AttachmentItem::Rich(mut att) => {
                        if att.id.trim().is_empty() {
                            att.id = format!("att_{idx}");
                        }
                        if att.name.trim().is_empty() && !att.path.trim().is_empty() {
                            att.name = Path::new(&att.path)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| att.path.clone());
                        }
                        if !att.name.trim().is_empty() {
                            out.push(att);
                        }
                    }
                }
            }
            Ok(out)
        }
    }

    deserializer
        .deserialize_seq(AttSeqVisitor)
        .or_else(|e| Err(de::Error::custom(e)))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoListGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoList {
    pub id: String,
    pub name: String,
    #[serde(default = "default_list_color")]
    pub color: String,
    #[serde(default = "default_list_icon")]
    pub icon: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub theme_id: String,
    #[serde(default)]
    pub sort_by: TodoSortBy,
    #[serde(default)]
    pub sort_asc: bool,
    /// 所属清单分组 ID（空字符串表示顶层独立清单）
    #[serde(default)]
    pub group_id: String,
    /// 此项目看板独立的状态列配置（空数组表示使用默认三列）
    #[serde(default)]
    pub kanban_statuses: Vec<KanbanStatus>,
}

fn default_list_color() -> String {
    "blue".to_string()
}

fn default_list_icon() -> String {
    "list".to_string()
}

fn default_recurrence_interval() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoTask {
    pub id: String,
    #[serde(default = "default_tasks_list_id")]
    pub list_id: String,
    pub title: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub important: bool,
    #[serde(default)]
    pub in_my_day: bool,
    #[serde(default)]
    pub my_day_date: String,
    #[serde(default)]
    pub due_date: String,
    #[serde(default)]
    pub reminder_at: String,
    #[serde(default)]
    pub reminder_dismissed_at: String,
    #[serde(default)]
    pub recurrence: RecurrenceRule,
    #[serde(default = "default_recurrence_interval")]
    pub recurrence_interval: u32,
    #[serde(default)]
    pub recurrence_weekdays: Vec<u8>,
    #[serde(default)]
    pub assignee: String,
    #[serde(default)]
    pub steps: Vec<TodoStep>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub attached_path: String,
    #[serde(default)]
    pub source_app: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub position: String,
    /// 项目看板（所属自定义清单）中的状态列 ID（空字符串按完成态自动落位）
    #[serde(default)]
    pub project_status_id: String,
    /// 全局看板中的全局状态列 ID（与项目状态相互独立）
    #[serde(default)]
    pub global_status_id: String,
    #[serde(default, deserialize_with = "deserialize_attachments")]
    pub attachments: Vec<TodoAttachment>,
    #[serde(default)]
    pub work_state: WorkState,
    #[serde(default)]
    pub ledger: Vec<TaskLedgerEntry>,
    #[serde(default)]
    pub last_report_summary: String,
    #[serde(default)]
    pub last_report_actor: String,
    #[serde(default)]
    pub last_report_at: i64,
}

fn default_tasks_list_id() -> String {
    LIST_TASKS.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoDatabase {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub groups: Vec<TodoListGroup>,
    #[serde(default)]
    pub lists: Vec<TodoList>,
    #[serde(default)]
    pub tasks: Vec<TodoTask>,
    #[serde(default)]
    pub view_prefs: HashMap<String, ListViewPref>,
    /// 全局看板独立状态列配置（空数组表示使用默认四列）
    #[serde(default)]
    pub global_kanban_statuses: Vec<KanbanStatus>,
    /// 看板「已完成」列默认收起为窄条（默认 true，可在设置中配置，点击窄条可随时展开）
    #[serde(default = "default_kanban_done_collapsed")]
    pub kanban_done_collapsed_default: bool,
}

fn default_schema_version() -> u32 {
    3
}

fn default_kanban_done_collapsed() -> bool {
    true
}

impl Default for TodoDatabase {
    fn default() -> Self {
        Self {
            schema_version: 3,
            groups: Vec::new(),
            lists: Vec::new(),
            tasks: Vec::new(),
            view_prefs: HashMap::new(),
            global_kanban_statuses: Vec::new(),
            kanban_done_collapsed_default: true,
        }
    }
}

/// 解析任务在某块看板上的有效状态列 ID：
/// - 已存储且存在于当前状态列表 → 直接采用；
/// - 空值或指向已删除列 → 按完成态回退（完成→首个完成列，未完成→首个待处理列，其次首列）。
pub fn resolve_effective_status_id(
    task: &TodoTask,
    statuses: &[KanbanStatus],
    global_board: bool,
) -> String {
    let stored = if global_board {
        task.global_status_id.trim()
    } else {
        task.project_status_id.trim()
    };
    if let Some(found) = statuses.iter().find(|s| s.id == stored) {
        // 兼容 CLI/外部写入仅改 completed 而未同步状态列的场景：保证完成态与列语义一致
        if task.completed && !found.is_done() {
            if let Some(done) = statuses.iter().find(|s| s.kind == KanbanStatusKind::Done) {
                return done.id.clone();
            }
        } else if !task.completed && found.is_done() {
            if let Some(open) = statuses
                .iter()
                .find(|s| s.kind == KanbanStatusKind::Todo)
                .or_else(|| statuses.iter().find(|s| !s.is_done()))
            {
                return open.id.clone();
            }
        }
        return stored.to_string();
    }
    if task.completed {
        if let Some(s) = statuses.iter().find(|s| s.kind == KanbanStatusKind::Done) {
            return s.id.clone();
        }
    } else if let Some(s) = statuses.iter().find(|s| s.kind == KanbanStatusKind::Todo) {
        return s.id.clone();
    }
    statuses
        .first()
        .map(|s| s.id.clone())
        .unwrap_or_default()
}

/// 取某组状态列中第一个指定语义类型的列 ID（用于完成/取消完成时自动联动）
pub fn first_kanban_status_id_of_kind(
    statuses: &[KanbanStatus],
    kind: KanbanStatusKind,
) -> Option<String> {
    statuses
        .iter()
        .find(|s| s.kind == kind)
        .map(|s| s.id.clone())
}

/// 取某组状态列中第一个非完成列 ID（优先待处理/进行中；取消完成时回退）
pub fn first_open_kanban_status_id(statuses: &[KanbanStatus]) -> Option<String> {
    statuses
        .iter()
        .find(|s| s.kind == KanbanStatusKind::Todo)
        .or_else(|| statuses.iter().find(|s| !s.is_done()))
        .or_else(|| statuses.first())
        .map(|s| s.id.clone())
}

#[derive(Debug, Clone, Default)]
pub struct SmartCounts {
    pub my_day: usize,
    pub important: usize,
    pub planned: usize,
    pub assigned: usize,
    pub attention: usize,
    pub all_active: usize,
    pub tasks_inbox: usize,
    pub completed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueUrgency {
    None,
    Overdue,
    Today,
    Tomorrow,
    Upcoming,
    /// 已完成任务的历史原定截止日期：仅作平静归档参考，绝不报红或提示「逾期」
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarDayCell {
    pub date: NaiveDate,
    pub iso: String,
    pub day: u32,
    pub in_current_month: bool,
    pub is_today: bool,
}

pub fn today_iso_date() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn offset_iso_date(days: i64) -> String {
    (Local::now().date_naive() + Duration::days(days))
        .format("%Y-%m-%d")
        .to_string()
}

pub fn now_unix_ms() -> i64 {
    Local::now().timestamp_millis()
}

pub fn now_utc_rfc3339() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// 解析本地或 RFC3339 格式的提醒时间为本地 DateTime<Local>
pub fn parse_reminder_local_dt(raw: &str) -> Option<DateTime<Local>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Local));
    }
    const LOCAL_FMTS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ];
    for fmt in LOCAL_FMTS {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(dt) = Local.from_local_datetime(&ndt).earliest() {
                return Some(dt);
            }
        }
    }
    None
}

pub fn parse_reminder_unix_ms(raw: &str) -> Option<i64> {
    parse_reminder_local_dt(raw).map(|dt| dt.timestamp_millis())
}

pub fn format_reminder_local_input(dt: DateTime<Local>) -> String {
    dt.format("%Y-%m-%d %H:%M").to_string()
}

/// 人性化提醒展示文案与是否已到点/逾期状态
pub fn format_reminder_display(raw: &str, now: DateTime<Local>) -> Option<(String, bool)> {
    let dt = parse_reminder_local_dt(raw)?;
    let today = now.date_naive();
    let target_day = dt.date_naive();
    let hm = dt.format("%H:%M").to_string();
    let day_label = if target_day == today {
        format!("今天 {hm}")
    } else if target_day == today + Duration::days(1) {
        format!("明天 {hm}")
    } else if target_day == today - Duration::days(1) {
        format!("昨天 {hm}")
    } else if target_day.year() == today.year() {
        format!("{}月{}日 {hm}", target_day.month(), target_day.day())
    } else {
        format!("{} {hm}", target_day.format("%Y-%m-%d"))
    };
    Some((day_label, dt <= now))
}

/// 生成「今天晚些时候」默认提醒时间（向上取整点 + 2 小时；若已晚于 20:00 则顺延至明天 09:00）
pub fn suggested_later_today_reminder(now: DateTime<Local>) -> String {
    let cur_hour = now.hour();
    let target = if cur_hour < 20 {
        let next_hour = (cur_hour + 2).min(21);
        now.date_naive().and_hms_opt(next_hour, 0, 0)
    } else {
        (now.date_naive() + Duration::days(1)).and_hms_opt(9, 0, 0)
    };
    if let Some(ndt) = target {
        if let Some(dt) = Local.from_local_datetime(&ndt).earliest() {
            return format_reminder_local_input(dt);
        }
    }
    format_reminder_local_input(now + Duration::hours(2))
}

/// 生成下一个指定星期几的 09:00 提醒（如“下周一 09:00”）
pub fn suggested_next_monday_reminder(now: DateTime<Local>) -> String {
    let cur_wd = now.date_naive().weekday().number_from_monday() as i64;
    let delta = 8 - cur_wd;
    let mon = now.date_naive() + Duration::days(delta);
    format!("{} 09:00", mon.format("%Y-%m-%d"))
}

pub fn snooze_reminder_from(now: DateTime<Local>, minutes: i64) -> String {
    format_reminder_local_input(now + Duration::minutes(minutes.max(1)))
}

/// 重复任务滚出下一期时，保持原提醒时刻 (HH:MM) 顺延到下一期截止日
pub fn shift_reminder_for_next_due(old_reminder_at: &str, next_due: NaiveDate) -> String {
    let Some(dt) = parse_reminder_local_dt(old_reminder_at) else {
        return String::new();
    };
    format!("{} {:02}:{:02}", next_due.format("%Y-%m-%d"), dt.hour(), dt.minute())
}

/// 人性化截止日期描述与紧急程度分级（面向未完成任务的默认便捷入口）
pub fn describe_due_date(due_date: &str, today: NaiveDate) -> (String, DueUrgency) {
    describe_due_date_for_task(due_date, today, false)
}

/// 按任务完成状态分级描述截止日期（单一事实源）：
/// - 未完成 (`completed == false`)：计算真实逾期/今天/明天/本周紧迫度；
/// - 已完成 (`completed == true`)：语义降级为平静历史归档日期 (`DueUrgency::Archived`)，
///   当年显示 `M月D日`、跨年显示 `YYYY-MM-DD`，绝不标红或显示「逾期 N 天」。
pub fn describe_due_date_for_task(
    due_date: &str,
    today: NaiveDate,
    completed: bool,
) -> (String, DueUrgency) {
    let trimmed = due_date.trim();
    if trimmed.is_empty() {
        return (String::new(), DueUrgency::None);
    }
    let Some(due) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok() else {
        return (
            trimmed.to_string(),
            if completed {
                DueUrgency::Archived
            } else {
                DueUrgency::Upcoming
            },
        );
    };
    if completed {
        let label = if due.year() == today.year() {
            format!("{}月{}日", due.month(), due.day())
        } else {
            due.format("%Y-%m-%d").to_string()
        };
        return (label, DueUrgency::Archived);
    }
    let delta = (due - today).num_days();
    if delta < 0 {
        let label = if delta == -1 {
            "昨天逾期".to_string()
        } else {
            format!("逾期 {} 天 · {}", -delta, due.format("%m/%d"))
        };
        (label, DueUrgency::Overdue)
    } else if delta == 0 {
        ("今天".to_string(), DueUrgency::Today)
    } else if delta == 1 {
        ("明天".to_string(), DueUrgency::Tomorrow)
    } else if delta <= 6 {
        let wd = match due.weekday() {
            Weekday::Mon => "周一",
            Weekday::Tue => "周二",
            Weekday::Wed => "周三",
            Weekday::Thu => "周四",
            Weekday::Fri => "周五",
            Weekday::Sat => "周六",
            Weekday::Sun => "周日",
        };
        (format!("{wd} ({})", due.format("%m/%d")), DueUrgency::Upcoming)
    } else if due.year() == today.year() {
        (format!("{}月{}日", due.month(), due.day()), DueUrgency::Upcoming)
    } else {
        (trimmed.to_string(), DueUrgency::Upcoming)
    }
}

/// 构建 6×7 周一为首日的标准月历网格（共 42 格）
pub fn build_month_calendar(year: i32, month: u32, today: NaiveDate) -> Vec<CalendarDayCell> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month.clamp(1, 12), 1) else {
        return Vec::new();
    };
    let leading = (first.weekday().number_from_monday() - 1) as i64;
    let start = first - Duration::days(leading);
    (0..42)
        .map(|offset| {
            let d = start + Duration::days(offset);
            CalendarDayCell {
                date: d,
                iso: d.format("%Y-%m-%d").to_string(),
                day: d.day(),
                in_current_month: d.year() == year && d.month() == month,
                is_today: d == today,
            }
        })
        .collect()
}

/// 自动从任务标题中提取 #标签（中英文与数字/连字符）
pub fn extract_hashtags(title: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for token in title.split_whitespace() {
        if let Some(rest) = token.strip_prefix('#') {
            let clean: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !clean.is_empty() && !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(&clean)) {
                tags.push(clean);
            }
        }
    }
    tags
}

/// 格式化重复规则自然中文说明（支持自定义间隔与每周星期组合）
pub fn format_recurrence_summary_zh(
    rule: RecurrenceRule,
    interval: u32,
    weekdays: &[u8],
) -> String {
    let n = interval.max(1);
    match rule {
        RecurrenceRule::None => "不重复".to_string(),
        RecurrenceRule::Daily => {
            if n == 1 {
                "每天".to_string()
            } else {
                format!("每 {n} 天")
            }
        }
        RecurrenceRule::Weekdays => "工作日".to_string(),
        RecurrenceRule::Weekly => {
            let wd_str = if weekdays.is_empty() {
                String::new()
            } else {
                let mut sorted: Vec<u8> = weekdays
                    .iter()
                    .copied()
                    .filter(|&d| (1..=7).contains(&d))
                    .collect();
                sorted.sort_unstable();
                sorted.dedup();
                let labels: Vec<&str> = sorted
                    .into_iter()
                    .map(|d| match d {
                        1 => "一",
                        2 => "二",
                        3 => "三",
                        4 => "四",
                        5 => "五",
                        6 => "六",
                        _ => "日",
                    })
                    .collect();
                if labels.is_empty() {
                    String::new()
                } else {
                    format!("（周{}）", labels.join("、"))
                }
            };
            if n == 1 {
                format!("每周{wd_str}")
            } else {
                format!("每 {n} 周{wd_str}")
            }
        }
        RecurrenceRule::Monthly => {
            if n == 1 {
                "每月".to_string()
            } else {
                format!("每 {n} 月")
            }
        }
        RecurrenceRule::Yearly => {
            if n == 1 {
                "每年".to_string()
            } else {
                format!("每 {n} 年")
            }
        }
    }
}

/// 统一规范化多行文本换行符：
/// Microsoft To Do UWP RichEditBox 底层存储孤立 CR (`\r`, U+000D)，
/// 直接喂给现代跨平台 Textarea 会触发行首回退叠字；统一规范为标准 LF (`\n`)。
pub fn normalize_line_breaks(raw: &str) -> String {
    if !raw.contains(['\r', '\u{000B}', '\u{0085}', '\u{2028}', '\u{2029}']) {
        return raw.to_string();
    }
    raw.replace("\r\n", "\n")
        .replace(['\r', '\u{000B}', '\u{0085}', '\u{2028}', '\u{2029}'], "\n")
}

/// 纯函数：生成严格介于 `low` 与可选 `high` 之间的 ASCII 字典序排序键 (`low < key < high`)
pub fn compute_between_position_key(low: &str, high: Option<&str>) -> String {
    let p = low.as_bytes();
    let Some(n_str) = high else {
        return format!("{low}~");
    };
    let n = n_str.as_bytes();
    if p >= n {
        return format!("{low}~");
    }
    const MIN_B: u8 = b'!';
    const MAX_B: u8 = b'~';
    let max_len = p.len().max(n.len());
    let mut out: Vec<u8> = Vec::with_capacity(max_len + 2);
    for i in 0..max_len {
        let pb = if i < p.len() { p[i] } else { MIN_B };
        let nb = if i < n.len() { n[i] } else { MAX_B };
        if pb == nb {
            out.push(pb);
            continue;
        }
        if nb > pb.saturating_add(1) {
            let mid = pb + (nb - pb) / 2;
            if mid >= MIN_B && mid <= MAX_B {
                out.push(mid);
                if let Ok(s) = String::from_utf8(out.clone()) {
                    if s.as_str() > low && s.as_str() < n_str {
                        return s;
                    }
                }
            }
        }
        out.push(pb);
        let mut tail = out.clone();
        tail.push(b'm');
        if let Ok(s) = String::from_utf8(tail) {
            if s.as_str() > low && s.as_str() < n_str {
                return s;
            }
        }
    }
    format!("{low}m")
}

/// 纯函数：生成非空且字典序严格小于 `upper` 的排序键（用于 `DESC` 降序侧栏中落在末尾项正下方）
pub fn compute_position_key_before(upper: &str) -> String {
    const MIN_B: u8 = b'!';
    let bytes = upper.as_bytes();
    if bytes.is_empty() {
        return "0".to_string();
    }
    for i in (0..bytes.len()).rev() {
        if bytes[i] > MIN_B {
            let mut out = bytes[..i].to_vec();
            out.push(bytes[i] - 1);
            out.push(b'm');
            if let Ok(s) = String::from_utf8(out) {
                if !s.is_empty() && s.as_str() < upper {
                    return s;
                }
            }
        }
    }
    if bytes.len() > 1 {
        return upper[..bytes.len() - 1].to_string();
    }
    "!".to_string()
}

/// 单一事实源：侧栏顶层节点（分组 + 未分组清单）排序比较器。
/// 严格对齐 Microsoft To Do 原生契约：非空 `position` 排前且按 `DESC` 降序（大在上、小在下），
/// 空 `position` 排后；相等时按原始下标稳定保序，确保重复导入 100% 幂等无跳序。
pub fn compare_sidebar_top_key_desc(
    a_pos: &str,
    a_ord: usize,
    b_pos: &str,
    b_ord: usize,
) -> std::cmp::Ordering {
    let a_trim = a_pos.trim();
    let b_trim = b_pos.trim();
    a_trim
        .is_empty()
        .cmp(&b_trim.is_empty())
        .then_with(|| b_trim.cmp(a_trim))
        .then_with(|| a_ord.cmp(&b_ord))
}

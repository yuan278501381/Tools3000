// ─────────────────────────────────────────────────────────────────────────────
// model.rs — 纯 Rust 待办领域模型（完整覆盖 Microsoft To Do 核心数据结构）
// ─────────────────────────────────────────────────────────────────────────────

use chrono::{Datelike, Duration, Local, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};

pub const LIST_MY_DAY: &str = "my_day";
pub const LIST_IMPORTANT: &str = "important";
pub const LIST_PLANNED: &str = "planned";
pub const LIST_ALL: &str = "all";
pub const LIST_TASKS: &str = "tasks";
pub const LIST_COMPLETED: &str = "completed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceRule {
    #[default]
    None,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
}

impl RecurrenceRule {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "daily" => Self::Daily,
            "weekdays" | "workdays" => Self::Weekdays,
            "weekly" => Self::Weekly,
            "monthly" => Self::Monthly,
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
        }
    }

    pub fn next_due_date(self, base_date: NaiveDate) -> Option<NaiveDate> {
        match self {
            Self::None => None,
            Self::Daily => Some(base_date + Duration::days(1)),
            Self::Weekdays => {
                let mut next = base_date + Duration::days(1);
                while matches!(next.weekday(), Weekday::Sat | Weekday::Sun) {
                    next += Duration::days(1);
                }
                Some(next)
            }
            Self::Weekly => Some(base_date + Duration::days(7)),
            Self::Monthly => {
                let (y, m) = if base_date.month() == 12 {
                    (base_date.year() + 1, 1)
                } else {
                    (base_date.year(), base_date.month() + 1)
                };
                let max_day = days_in_month(y, m);
                let day = base_date.day().min(max_day);
                NaiveDate::from_ymd_opt(y, m, day)
            }
        }
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoStep {
    pub id: String,
    pub title: String,
    pub completed: bool,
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
}

fn default_list_color() -> String {
    "blue".to_string()
}

fn default_list_icon() -> String {
    "list".to_string()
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
    pub recurrence: RecurrenceRule,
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
    #[serde(default)]
    pub attachments: Vec<String>,
}

fn default_tasks_list_id() -> String {
    LIST_TASKS.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoDatabase {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub lists: Vec<TodoList>,
    #[serde(default)]
    pub tasks: Vec<TodoTask>,
}

fn default_schema_version() -> u32 {
    1
}

impl Default for TodoDatabase {
    fn default() -> Self {
        Self {
            schema_version: 1,
            lists: Vec::new(),
            tasks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SmartCounts {
    pub my_day: usize,
    pub important: usize,
    pub planned: usize,
    pub all_active: usize,
    pub tasks_inbox: usize,
    pub completed: usize,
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

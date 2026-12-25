// ─────────────────────────────────────────────────────────────────────────────
// summary_export.rs — 面向 AI 周报 / 月报场景的结构化 Markdown 周期总结导出引擎
//
// 设计原则：
//   1. 纯数据函数 + 显式注入 `today: NaiveDate`，100% 确定性、零系统时钟耦合、易于单元测试；
//   2. 严格按自然周（周一 ~ 周日）与自然月（1 日 ~ 当月最后一天）精确筛选归属任务；
//   3. 清晰分桶输出（已完成事项 / 进行中 / 已逾期未完成），附完成日、重要标记、进度与备注摘要，
//      可直接粘贴至 DeepSeek / 豆包 / ChatGPT 等大模型生成高质量周报或月报；
//   4. 全程零 Unicode Emoji，空态优雅友好，不输出空章节残缺模板。
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    days_in_month, normalize_line_breaks, TodoDatabase, TodoTask, WorkState, LIST_TASKS,
};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use std::collections::{HashMap, HashSet};

const MAX_NOTE_SUMMARY_LINES: usize = 6;
const MAX_NOTE_SUMMARY_CHARS: usize = 360;

/// 周期总结时间范围枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoSummaryPeriod {
    /// 当前自然周（周一至周日）
    ThisWeek,
    /// 当前自然月（当月 1 日至月底）
    ThisMonth,
}

/// 计算指定周期的自然起止日期 `(start, end)`（闭区间）
pub fn resolve_summary_period_range(
    period: TodoSummaryPeriod,
    today: NaiveDate,
) -> (NaiveDate, NaiveDate) {
    match period {
        TodoSummaryPeriod::ThisWeek => {
            let days_from_monday = today.weekday().num_days_from_monday() as i64;
            let start = today - Duration::days(days_from_monday);
            let end = start + Duration::days(6);
            (start, end)
        }
        TodoSummaryPeriod::ThisMonth => {
            let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
            let last_day = days_in_month(today.year(), today.month());
            let end =
                NaiveDate::from_ymd_opt(today.year(), today.month(), last_day).unwrap_or(today);
            (start, end)
        }
    }
}

fn unix_ms_to_local_date(ms: i64) -> Option<NaiveDate> {
    if ms <= 0 {
        return None;
    }
    Local
        .timestamp_millis_opt(ms)
        .earliest()
        .map(|dt| dt.date_naive())
}

fn parse_iso_date(raw: &str) -> Option<NaiveDate> {
    let trimmed = raw.trim();
    if trimmed.len() < 10 {
        return None;
    }
    let prefix = trimmed.get(..10)?;
    NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok()
}

fn date_in_range(date: Option<NaiveDate>, start: NaiveDate, end: NaiveDate) -> bool {
    date.is_some_and(|d| d >= start && d <= end)
}

#[derive(Debug, Clone, Copy)]
struct TaskDateFacts {
    completed_date: Option<NaiveDate>,
    due_date: Option<NaiveDate>,
    updated_date: Option<NaiveDate>,
    created_date: Option<NaiveDate>,
    my_day_date: Option<NaiveDate>,
}

impl TaskDateFacts {
    fn from_task(task: &TodoTask) -> Self {
        Self {
            completed_date: task.completed_at.and_then(unix_ms_to_local_date),
            due_date: parse_iso_date(&task.due_date),
            updated_date: unix_ms_to_local_date(task.updated_at),
            created_date: unix_ms_to_local_date(task.created_at),
            my_day_date: if task.in_my_day {
                parse_iso_date(&task.my_day_date)
            } else {
                None
            },
        }
    }

    fn effective_completed_date(&self) -> Option<NaiveDate> {
        self.completed_date
            .or(self.updated_date)
            .or(self.due_date)
            .or(self.created_date)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SummaryBucket {
    Completed,
    Active,
    Overdue,
}

fn classify_task_for_period(
    task: &TodoTask,
    facts: &TaskDateFacts,
    start: NaiveDate,
    end: NaiveDate,
    today: NaiveDate,
) -> Option<SummaryBucket> {
    if task.completed {
        let belongs = if facts.completed_date.is_some() {
            date_in_range(facts.completed_date, start, end)
        } else {
            date_in_range(facts.updated_date, start, end)
                || date_in_range(facts.due_date, start, end)
                || date_in_range(facts.created_date, start, end)
        };
        return belongs.then_some(SummaryBucket::Completed);
    }

    let belongs = date_in_range(facts.due_date, start, end)
        || date_in_range(facts.updated_date, start, end)
        || date_in_range(facts.created_date, start, end)
        || date_in_range(facts.my_day_date, start, end);
    if !belongs {
        return None;
    }

    if facts.due_date.is_some_and(|d| d < today) {
        Some(SummaryBucket::Overdue)
    } else {
        Some(SummaryBucket::Active)
    }
}

fn format_note_summary(raw_note: &str) -> Vec<String> {
    let normalized = normalize_line_breaks(raw_note);
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut out_lines = Vec::new();
    let mut used_chars = 0usize;
    let mut truncated = false;

    for raw_line in trimmed.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() && out_lines.is_empty() {
            continue;
        }
        if out_lines.len() >= MAX_NOTE_SUMMARY_LINES {
            truncated = true;
            break;
        }
        let line_chars = line.chars().count();
        if used_chars + line_chars > MAX_NOTE_SUMMARY_CHARS {
            let remain = MAX_NOTE_SUMMARY_CHARS.saturating_sub(used_chars);
            if remain > 0 {
                let clipped: String = line.chars().take(remain).collect();
                out_lines.push(format!("{clipped}...（备注已截断）"));
            } else if let Some(last) = out_lines.last_mut() {
                last.push_str("...（备注已截断）");
            }
            truncated = false;
            break;
        }
        used_chars += line_chars;
        out_lines.push(line.to_string());
    }

    if truncated {
        out_lines.push("...（备注已截断）".to_string());
    }
    out_lines
}

fn append_steps_and_note(md: &mut String, task: &TodoTask) {
    for step in &task.steps {
        let mark = if step.completed { "x" } else { " " };
        let title = normalize_line_breaks(&step.title).replace('\n', " ");
        md.push_str(&format!("  - [{mark}] {}\n", title.trim()));
    }
    for note_line in format_note_summary(&task.note) {
        md.push_str(&format!("  > {note_line}\n"));
    }
}

fn single_line_title(raw: &str) -> String {
    normalize_line_breaks(raw)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
}

fn step_progress_badge(task: &TodoTask) -> Option<String> {
    if task.steps.is_empty() {
        return None;
    }
    let done = task.steps.iter().filter(|s| s.completed).count();
    Some(format!("步骤进度: {done}/{}", task.steps.len()))
}

fn resolve_list_name<'a>(
    list_id: &str,
    list_names: &'a HashMap<&str, &'a str>,
) -> (&'static str, Option<&'a str>) {
    if list_id == LIST_TASKS {
        return ("任务", None);
    }
    if let Some(&name) = list_names.get(list_id) {
        return ("", Some(name));
    }
    ("任务", None)
}

/// 导出结构清晰、AI 友好的周/月待办总结 Markdown 文档（可直接粘贴给 DeepSeek / 豆包 / ChatGPT 生成周报或月报）
pub fn export_period_summary_markdown(
    db: &TodoDatabase,
    period: TodoSummaryPeriod,
    today: NaiveDate,
) -> String {
    let (start, end) = resolve_summary_period_range(period, today);
    let start_str = start.format("%Y-%m-%d").to_string();
    let end_str = end.format("%Y-%m-%d").to_string();
    let today_str = today.format("%Y-%m-%d").to_string();

    // 构建清单有序表与 ID -> (排序序号, 清单名称) 映射
    let mut list_order: Vec<(String, String)> = Vec::with_capacity(db.lists.len() + 1);
    list_order.push((LIST_TASKS.to_string(), "任务".to_string()));
    let mut list_names: HashMap<&str, &str> = HashMap::new();
    for list in &db.lists {
        list_order.push((list.id.clone(), list.name.clone()));
        list_names.insert(list.id.as_str(), list.name.as_str());
    }

    let mut completed_items: Vec<(&TodoTask, TaskDateFacts)> = Vec::new();
    let mut active_items: Vec<(&TodoTask, TaskDateFacts)> = Vec::new();
    let mut overdue_items: Vec<(&TodoTask, TaskDateFacts)> = Vec::new();
    let mut involved_lists: HashSet<String> = HashSet::new();

    for task in &db.tasks {
        let facts = TaskDateFacts::from_task(task);
        let Some(bucket) = classify_task_for_period(task, &facts, start, end, today) else {
            continue;
        };
        let canonical_list_id = if list_names.contains_key(task.list_id.as_str()) {
            task.list_id.clone()
        } else {
            LIST_TASKS.to_string()
        };
        involved_lists.insert(canonical_list_id);

        match bucket {
            SummaryBucket::Completed => completed_items.push((task, facts)),
            SummaryBucket::Active => active_items.push((task, facts)),
            SummaryBucket::Overdue => overdue_items.push((task, facts)),
        }
    }

    let mut md = String::with_capacity(4096);
    match period {
        TodoSummaryPeriod::ThisWeek => {
            md.push_str(&format!("# 本周待办总结（{start_str} ~ {end_str}）\n\n"));
        }
        TodoSummaryPeriod::ThisMonth => {
            md.push_str(&format!(
                "# 本月待办总结（{:04}-{:02} · {start_str} ~ {end_str}）\n\n",
                today.year(),
                today.month()
            ));
        }
    }

    md.push_str(&format!(
        "> 统计日期：{today_str} | 周期范围：{start_str} ~ {end_str} | 数据来源：Tools3000 To Do\n"
    ));
    md.push_str(&format!(
        "> 统计概览：已完成 {} 项 | 进行中 {} 项 | 已逾期 {} 项 | 涉及清单 {} 个\n\n",
        completed_items.len(),
        active_items.len(),
        overdue_items.len(),
        involved_lists.len()
    ));

    if completed_items.is_empty() && active_items.is_empty() && overdue_items.is_empty() {
        md.push_str(&format!(
            "本周期（{start_str} ~ {end_str}）暂无相关的待办记录。\n"
        ));
        return md;
    }

    // 1. 已完成事项（按清单分组）
    if !completed_items.is_empty() {
        md.push_str(&format!("## 已完成事项（{} 项）\n\n", completed_items.len()));
        for (list_id, list_name) in &list_order {
            let mut group: Vec<(&TodoTask, TaskDateFacts)> = completed_items
                .iter()
                .copied()
                .filter(|(t, _)| {
                    let cid = if list_names.contains_key(t.list_id.as_str()) {
                        t.list_id.as_str()
                    } else {
                        LIST_TASKS
                    };
                    cid == list_id.as_str()
                })
                .collect();
            if group.is_empty() {
                continue;
            }
            group.sort_by(|(ta, fa), (tb, fb)| {
                fb.effective_completed_date()
                    .cmp(&fa.effective_completed_date())
                    .then_with(|| tb.updated_at.cmp(&ta.updated_at))
                    .then_with(|| ta.title.cmp(&tb.title))
            });

            md.push_str(&format!("### {list_name}\n\n"));
            for (task, facts) in group {
                let title = single_line_title(&task.title);
                let important_tag = if task.important { " [重要]" } else { "" };
                let mut meta = Vec::new();
                if let Some(cd) = facts.effective_completed_date() {
                    meta.push(format!("完成: {}", cd.format("%Y-%m-%d")));
                }
                if let Some(dd) = facts.due_date {
                    meta.push(format!("截止: {}", dd.format("%Y-%m-%d")));
                }
                if let Some(prog) = step_progress_badge(task) {
                    meta.push(prog);
                }
                if !task.assignee.trim().is_empty() {
                    meta.push(format!("跟进人: {}", task.assignee.trim()));
                }
                let suffix = if meta.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", meta.join(" | "))
                };
                md.push_str(&format!("- [x] {title}{important_tag}{suffix}\n"));
                append_steps_and_note(&mut md, task);
            }
            md.push('\n');
        }
    }

    // 2. 进行中 / 待办事项（按清单分组）
    if !active_items.is_empty() {
        md.push_str(&format!(
            "## 进行中 / 待办事项（{} 项）\n\n",
            active_items.len()
        ));
        for (list_id, list_name) in &list_order {
            let mut group: Vec<(&TodoTask, TaskDateFacts)> = active_items
                .iter()
                .copied()
                .filter(|(t, _)| {
                    let cid = if list_names.contains_key(t.list_id.as_str()) {
                        t.list_id.as_str()
                    } else {
                        LIST_TASKS
                    };
                    cid == list_id.as_str()
                })
                .collect();
            if group.is_empty() {
                continue;
            }
            group.sort_by(|(ta, fa), (tb, fb)| {
                tb.important
                    .cmp(&ta.important)
                    .then_with(|| fa.due_date.is_none().cmp(&fb.due_date.is_none()))
                    .then_with(|| fa.due_date.cmp(&fb.due_date))
                    .then_with(|| tb.updated_at.cmp(&ta.updated_at))
                    .then_with(|| ta.title.cmp(&tb.title))
            });

            md.push_str(&format!("### {list_name}\n\n"));
            for (task, facts) in group {
                let title = single_line_title(&task.title);
                let important_tag = if task.important { " [重要]" } else { "" };
                let state_tag = if task.work_state != WorkState::Todo {
                    format!(" [{}]", task.work_state.label_zh())
                } else {
                    String::new()
                };
                let mut meta = Vec::new();
                if let Some(dd) = facts.due_date {
                    meta.push(format!("截止: {}", dd.format("%Y-%m-%d")));
                }
                if let Some(prog) = step_progress_badge(task) {
                    meta.push(prog);
                }
                if !task.assignee.trim().is_empty() {
                    meta.push(format!("跟进人: {}", task.assignee.trim()));
                }
                let suffix = if meta.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", meta.join(" | "))
                };
                md.push_str(&format!(
                    "- [ ] {title}{important_tag}{state_tag}{suffix}\n"
                ));
                append_steps_and_note(&mut md, task);
            }
            md.push('\n');
        }
    }

    // 3. 已逾期未完成（若有）
    if !overdue_items.is_empty() {
        md.push_str(&format!(
            "## 已逾期未完成（{} 项）\n\n",
            overdue_items.len()
        ));
        overdue_items.sort_by(|(ta, fa), (tb, fb)| {
            fa.due_date
                .cmp(&fb.due_date)
                .then_with(|| tb.important.cmp(&ta.important))
                .then_with(|| ta.title.cmp(&tb.title))
        });

        for (task, facts) in overdue_items {
            let (fallback_name, resolved_name) = resolve_list_name(&task.list_id, &list_names);
            let list_label = resolved_name.unwrap_or(fallback_name);
            let title = single_line_title(&task.title);
            let important_tag = if task.important { " [重要]" } else { "" };
            let state_tag = if task.work_state != WorkState::Todo {
                format!(" [{}]", task.work_state.label_zh())
            } else {
                String::new()
            };
            let mut meta = Vec::new();
            if let Some(dd) = facts.due_date {
                let overdue_days = (today - dd).num_days().max(1);
                meta.push(format!(
                    "原定截止: {}，已逾期 {} 天",
                    dd.format("%Y-%m-%d"),
                    overdue_days
                ));
            }
            if let Some(prog) = step_progress_badge(task) {
                meta.push(prog);
            }
            if !task.assignee.trim().is_empty() {
                meta.push(format!("跟进人: {}", task.assignee.trim()));
            }
            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!(" ({})", meta.join(" | "))
            };
            md.push_str(&format!(
                "- [ ] [{list_label}] {title}{important_tag}{state_tag}{suffix}\n"
            ));
            append_steps_and_note(&mut md, task);
        }
        md.push('\n');
    }

    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RecurrenceRule, StepStatus, TodoList, TodoSortBy, TodoStep};

    fn local_noon_ms(year: i32, month: u32, day: u32) -> i64 {
        Local
            .with_ymd_and_hms(year, month, day, 12, 0, 0)
            .earliest()
            .expect("valid local noon")
            .timestamp_millis()
    }

    fn make_list(id: &str, name: &str) -> TodoList {
        TodoList {
            id: id.to_string(),
            name: name.to_string(),
            color: "blue".to_string(),
            icon: "list".to_string(),
            created_at: 0,
            position: String::new(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
        }
    }

    fn make_task(id: &str, list_id: &str, title: &str) -> TodoTask {
        TodoTask {
            id: id.to_string(),
            list_id: list_id.to_string(),
            title: title.to_string(),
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
            steps: Vec::new(),
            tags: Vec::new(),
            attached_path: String::new(),
            source_app: String::new(),
            created_at: 0,
            updated_at: 0,
            completed_at: None,
            position: String::new(),
            attachments: Vec::new(),
            work_state: WorkState::Todo,
            ledger: Vec::new(),
            last_report_summary: String::new(),
            last_report_actor: String::new(),
            last_report_at: 0,
        }
    }

    #[test]
    fn week_period_range_handles_monday_sunday_cross_month_and_cross_year() {
        // 标准周中（2026-12-23 周三 -> 2026-12-21 ~ 2026-12-27）
        let (s, e) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisWeek,
            NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(),
        );
        assert_eq!(s, NaiveDate::from_ymd_opt(2026, 12, 21).unwrap());
        assert_eq!(e, NaiveDate::from_ymd_opt(2026, 12, 27).unwrap());

        // 周一边界
        let (s_mon, e_mon) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisWeek,
            NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(),
        );
        assert_eq!(s_mon, NaiveDate::from_ymd_opt(2026, 12, 21).unwrap());
        assert_eq!(e_mon, NaiveDate::from_ymd_opt(2026, 12, 27).unwrap());

        // 周日边界
        let (s_sun, e_sun) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisWeek,
            NaiveDate::from_ymd_opt(2026, 12, 27).unwrap(),
        );
        assert_eq!(s_sun, NaiveDate::from_ymd_opt(2026, 12, 21).unwrap());
        assert_eq!(e_sun, NaiveDate::from_ymd_opt(2026, 12, 27).unwrap());

        // 跨月周（2026-04-02 周四 -> 2026-03-30 ~ 2026-04-05）
        let (s_cm, e_cm) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisWeek,
            NaiveDate::from_ymd_opt(2026, 4, 2).unwrap(),
        );
        assert_eq!(s_cm, NaiveDate::from_ymd_opt(2026, 3, 30).unwrap());
        assert_eq!(e_cm, NaiveDate::from_ymd_opt(2026, 4, 5).unwrap());

        // 跨年周（年初 2026-01-01 周四 -> 2025-12-29 ~ 2026-01-04）
        let (s_ny1, e_ny1) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisWeek,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
        );
        assert_eq!(s_ny1, NaiveDate::from_ymd_opt(2025, 12, 29).unwrap());
        assert_eq!(e_ny1, NaiveDate::from_ymd_opt(2026, 1, 4).unwrap());

        // 跨年周（年末 2026-12-31 周四 -> 2026-12-28 ~ 2027-01-03）
        let (s_ny2, e_ny2) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisWeek,
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        );
        assert_eq!(s_ny2, NaiveDate::from_ymd_opt(2026, 12, 28).unwrap());
        assert_eq!(e_ny2, NaiveDate::from_ymd_opt(2027, 1, 3).unwrap());
    }

    #[test]
    fn month_period_range_handles_standard_and_leap_february() {
        let (s_leap, e_leap) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisMonth,
            NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        );
        assert_eq!(s_leap, NaiveDate::from_ymd_opt(2024, 2, 1).unwrap());
        assert_eq!(e_leap, NaiveDate::from_ymd_opt(2024, 2, 29).unwrap());

        let (s_feb, e_feb) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisMonth,
            NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(),
        );
        assert_eq!(s_feb, NaiveDate::from_ymd_opt(2026, 2, 1).unwrap());
        assert_eq!(e_feb, NaiveDate::from_ymd_opt(2026, 2, 28).unwrap());

        let (s_dec, e_dec) = resolve_summary_period_range(
            TodoSummaryPeriod::ThisMonth,
            NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(),
        );
        assert_eq!(s_dec, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        assert_eq!(e_dec, NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
    }

    #[test]
    fn empty_database_and_out_of_period_tasks_render_clean_empty_state() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let empty_db = TodoDatabase::default();
        let md = export_period_summary_markdown(&empty_db, TodoSummaryPeriod::ThisWeek, today);
        assert!(md.contains("# 本周待办总结（2026-12-21 ~ 2026-12-27）"));
        assert!(md.contains("已完成 0 项 | 进行中 0 项 | 已逾期 0 项 | 涉及清单 0 个"));
        assert!(md.contains("本周期（2026-12-21 ~ 2026-12-27）暂无相关的待办记录。"));
        assert!(!md.contains("## 已完成事项"));
        assert!(!md.contains("## 进行中 / 待办事项"));
        assert!(!md.contains("## 已逾期未完成"));

        // 含非本周期旧任务时同样干净输出空态
        let mut old_db = TodoDatabase::default();
        let mut old_task = make_task("t_old", LIST_TASKS, "两年前的旧待办");
        old_task.due_date = "2024-05-01".to_string();
        old_task.created_at = local_noon_ms(2024, 4, 20);
        old_task.updated_at = local_noon_ms(2024, 4, 21);
        old_db.tasks.push(old_task);

        let md_old = export_period_summary_markdown(&old_db, TodoSummaryPeriod::ThisWeek, today);
        assert!(md_old.contains("暂无相关的待办记录"));
        assert!(!md_old.contains("两年前的旧待办"));
    }

    #[test]
    fn period_summary_buckets_completed_active_and_overdue_accurately() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(); // 周五，本周 2026-12-21 ~ 2026-12-27
        let mut db = TodoDatabase::default();
        db.lists.push(make_list("list_dev", "研发交付"));
        db.lists.push(make_list("list_ops", "运营与产品"));
        db.lists.push(make_list("list_unused", "空清单"));

        // 1. 本周完成任务（带重要标记、子步骤、备注）
        let mut t_done = make_task("t1", "list_dev", "完成 To Do 备份直达架构");
        t_done.completed = true;
        t_done.important = true;
        t_done.completed_at = Some(local_noon_ms(2026, 12, 24));
        t_done.due_date = "2026-12-25".to_string();
        t_done.note = "已完成全链路测试\n支持自定义文件管理器".to_string();
        t_done.steps = vec![
            TodoStep {
                id: "s1".into(),
                title: "编写周/月导出引擎".into(),
                completed: true,
                status: StepStatus::Done,
                ..Default::default()
            },
            TodoStep {
                id: "s2".into(),
                title: "接入设置页快捷卡片".into(),
                completed: true,
                status: StepStatus::Done,
                ..Default::default()
            },
        ];
        db.tasks.push(t_done);

        // 2. 本周完成任务（缺失 completed_at，按 updated_at 兜底）
        let mut t_done_fallback = make_task("t2", LIST_TASKS, "整理客户需求纪要");
        t_done_fallback.completed = true;
        t_done_fallback.completed_at = None;
        t_done_fallback.updated_at = local_noon_ms(2026, 12, 22);
        db.tasks.push(t_done_fallback);

        // 3. 本周进行中任务（未到期，带进度与工作状态）
        let mut t_active = make_task("t3", "list_dev", "回归 16 语种静态门禁");
        t_active.important = true;
        t_active.due_date = "2026-12-26".to_string();
        t_active.work_state = WorkState::InProgress;
        t_active.assignee = "张三".to_string();
        t_active.created_at = local_noon_ms(2026, 12, 21);
        t_active.steps = vec![
            TodoStep {
                id: "s3".into(),
                title: "核对中文与英文词典".into(),
                completed: true,
                status: StepStatus::Done,
                ..Default::default()
            },
            TodoStep {
                id: "s4".into(),
                title: "校验其余 14 语种".into(),
                completed: false,
                status: StepStatus::Todo,
                ..Default::default()
            },
        ];
        db.tasks.push(t_active);

        // 4. 本周已逾期未完成任务（2026-12-22 到期，已逾期 3 天）
        let mut t_overdue_week = make_task("t4", "list_ops", "发布版本更新公告");
        t_overdue_week.due_date = "2026-12-22".to_string();
        t_overdue_week.created_at = local_noon_ms(2026, 12, 18);
        db.tasks.push(t_overdue_week);

        // 5. 上周到期但本周仍在更新推进的逾期任务（2026-12-19 到期，已逾期 6 天）
        let mut t_overdue_touched = make_task("t5", "list_ops", "补齐压测报告");
        t_overdue_touched.due_date = "2026-12-19".to_string();
        t_overdue_touched.updated_at = local_noon_ms(2026, 12, 23);
        db.tasks.push(t_overdue_touched);

        // 6. 上周已完成任务（不应混入本周周报）
        let mut t_last_week_done = make_task("t6", "list_dev", "上周完成的旧特性");
        t_last_week_done.completed = true;
        t_last_week_done.completed_at = Some(local_noon_ms(2026, 12, 18));
        db.tasks.push(t_last_week_done);

        let md = export_period_summary_markdown(&db, TodoSummaryPeriod::ThisWeek, today);
        assert!(md.contains("已完成 2 项 | 进行中 1 项 | 已逾期 2 项 | 涉及清单 3 个"));
        assert!(md.contains("## 已完成事项（2 项）"));
        assert!(md.contains("### 任务"));
        assert!(md.contains("### 研发交付"));
        assert!(md.contains("- [x] 完成 To Do 备份直达架构 [重要] (完成: 2026-12-24 | 截止: 2026-12-25 | 步骤进度: 2/2)"));
        assert!(md.contains("  - [x] 编写周/月导出引擎"));
        assert!(md.contains("  > 已完成全链路测试"));
        assert!(md.contains("- [x] 整理客户需求纪要 (完成: 2026-12-22)"));

        assert!(md.contains("## 进行中 / 待办事项（1 项）"));
        assert!(md.contains("- [ ] 回归 16 语种静态门禁 [重要] [进行中] (截止: 2026-12-26 | 步骤进度: 1/2 | 跟进人: 张三)"));

        assert!(md.contains("## 已逾期未完成（2 项）"));
        assert!(md.contains("- [ ] [运营与产品] 补齐压测报告 (原定截止: 2026-12-19，已逾期 6 天)"));
        assert!(md.contains("- [ ] [运营与产品] 发布版本更新公告 (原定截止: 2026-12-22，已逾期 3 天)"));

        // 排除上周已完成项与空清单
        assert!(!md.contains("上周完成的旧特性"));
        assert!(!md.contains("空清单"));
    }

    #[test]
    fn monthly_summary_includes_earlier_weeks_and_truncates_multibyte_notes_safely() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let mut db = TodoDatabase::default();

        // 同月第一周完成的任务：月报应收录
        let mut t_early_dec = make_task("m1", LIST_TASKS, "12 月初版本里程碑");
        t_early_dec.completed = true;
        t_early_dec.completed_at = Some(local_noon_ms(2026, 12, 3));
        t_early_dec.note = (0..10)
            .map(|i| format!("第{}行中文总结详情：{}", i + 1, "核心交付记录".repeat(8)))
            .collect::<Vec<_>>()
            .join("\n");
        db.tasks.push(t_early_dec);

        // 上月完成的任务：月报应排除
        let mut t_nov = make_task("m2", LIST_TASKS, "11 月历史事项");
        t_nov.completed = true;
        t_nov.completed_at = Some(local_noon_ms(2026, 11, 30));
        db.tasks.push(t_nov);

        let md = export_period_summary_markdown(&db, TodoSummaryPeriod::ThisMonth, today);
        assert!(md.contains("# 本月待办总结（2026-12 · 2026-12-01 ~ 2026-12-31）"));
        assert!(md.contains("已完成 1 项 | 进行中 0 项 | 已逾期 0 项 | 涉及清单 1 个"));
        assert!(md.contains("12 月初版本里程碑"));
        assert!(md.contains("...（备注已截断）"));
        assert!(!md.contains("11 月历史事项"));
    }
}

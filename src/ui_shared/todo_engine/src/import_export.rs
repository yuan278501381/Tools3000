// ─────────────────────────────────────────────────────────────────────────────
// import_export.rs — Microsoft To Do 全通道无损导入 & Markdown/JSON 备份导出
//
// 支持四大导入通路（统一幂等去重，零外部第三方 C 库依赖）:
//   1. 本机 Windows Microsoft To Do UWP SQLite 自动探测与零锁快照直读
//      (动态加载系统自带 winsqlite3.dll，自适应内省不同版本表/列结构)
//   2. Microsoft To Do / Graph API / Microsoft 隐私门户导出 JSON（单列表 & 多清单嵌套）
//      及 Tools3000 原生 TodoDatabase JSON 备份
//   3. Microsoft To Do / Outlook 中英文 CSV（RFC 4180 + UTF-8 BOM）
//   4. Markdown 清单文档（.md，100% 兼容 export_to_markdown 无损往返）
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    extract_hashtags, today_iso_date, RecurrenceRule, TodoDatabase, TodoTask, LIST_TASKS,
};
use crate::store::{QuickAddParams, TodoStore};
use chrono::{DateTime, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SQLITE_MAGIC_HEADER: &[u8; 16] = b"SQLite format 3\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedMicrosoftTodoDb {
    pub path: PathBuf,
    pub account_hint: String,
    pub size_bytes: u64,
    pub modified_unix_s: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSummary {
    pub source_label: String,
    pub lists_imported: usize,
    pub tasks_imported: usize,
    pub steps_imported: usize,
    pub skipped_duplicates: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct ParsedStep {
    title: String,
    completed: bool,
}

#[derive(Debug, Clone, Default)]
struct ParsedTask {
    list_name: String,
    title: String,
    note: String,
    completed: bool,
    important: bool,
    in_my_day: bool,
    due_date: String,
    recurrence: RecurrenceRule,
    steps: Vec<ParsedStep>,
    attached_path: String,
    source_app: String,
}

/// 导出全量待办为结构清晰、人类可读的 Markdown 清单文档
pub fn export_to_markdown(db: &TodoDatabase) -> String {
    let mut md = String::with_capacity(4096);
    md.push_str("# Tools3000 To Do Export\n\n");

    let mut append_section = |title: &str, tasks: &[&TodoTask]| {
        if tasks.is_empty() {
            return;
        }
        md.push_str(&format!("## {title}\n\n"));
        for t in tasks {
            let mark = if t.completed { "x" } else { " " };
            let star = if t.important { " [IMPORTANT]" } else { "" };
            let due = if t.due_date.is_empty() {
                String::new()
            } else {
                format!(" (due: {})", t.due_date)
            };
            md.push_str(&format!("- [{mark}] {}{star}{due}\n", t.title));
            if !t.note.trim().is_empty() {
                for line in t.note.lines() {
                    md.push_str(&format!("  > {line}\n"));
                }
            }
            for step in &t.steps {
                let sm = if step.completed { "x" } else { " " };
                md.push_str(&format!("  - [{sm}] {}\n", step.title));
            }
        }
        md.push('\n');
    };

    let inbox: Vec<&TodoTask> = db.tasks.iter().filter(|t| t.list_id == LIST_TASKS).collect();
    append_section("Tasks", &inbox);

    for list in &db.lists {
        let list_tasks: Vec<&TodoTask> = db.tasks.iter().filter(|t| t.list_id == list.id).collect();
        append_section(&list.name, &list_tasks);
    }
    md
}

pub fn export_to_json(db: &TodoDatabase) -> Result<String, String> {
    serde_json::to_string_pretty(db).map_err(|e| format!("export json failed: {e}"))
}

// ─────────────────────────────────────────────────────────────────────────────
// 统一落库与幂等去重管线
// ─────────────────────────────────────────────────────────────────────────────

fn normalize_list_key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

fn is_default_inbox_list_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower == "tasks"
        || lower == "task"
        || lower == "defaultlist"
        || lower == "default"
        || lower == "inbox"
        || lower == "任务"
        || lower == "待办"
        || lower == "默认清单"
}

fn normalize_dedup_key(list_id: &str, title: &str) -> (String, String) {
    (
        list_id.trim().to_ascii_lowercase(),
        title.trim().to_ascii_lowercase(),
    )
}

fn pick_list_palette_color(index: usize) -> &'static str {
    const PALETTE: &[&str] = &["blue", "emerald", "amber", "violet", "cyan", "rose"];
    PALETTE[index % PALETTE.len()]
}

fn commit_parsed_batch(
    store: &mut TodoStore,
    source_label: &str,
    explicit_list_names: &[String],
    tasks: Vec<ParsedTask>,
    mut warnings: Vec<String>,
) -> Result<ImportSummary, String> {
    let mut summary = ImportSummary {
        source_label: source_label.to_string(),
        ..Default::default()
    };

    // 现有清单名 -> 真实 list_id 映射（大小写不敏感）
    let mut list_name_to_id: HashMap<String, String> = HashMap::new();
    for existing in &store.database().lists {
        list_name_to_id.insert(normalize_list_key(&existing.name), existing.id.clone());
    }

    // 现有任务幂等去重集合
    let mut existing_keys: HashSet<(String, String)> = store
        .database()
        .tasks
        .iter()
        .map(|t| normalize_dedup_key(&t.list_id, &t.title))
        .collect();

    let mut ensure_list = |store: &mut TodoStore, raw_name: &str, summary: &mut ImportSummary| -> String {
        let trimmed = raw_name.trim();
        if is_default_inbox_list_name(trimmed) {
            return LIST_TASKS.to_string();
        }
        let key = normalize_list_key(trimmed);
        if let Some(id) = list_name_to_id.get(&key) {
            return id.clone();
        }
        let color = pick_list_palette_color(list_name_to_id.len());
        match store.create_list(trimmed, color, "list") {
            Ok(created) => {
                list_name_to_id.insert(key, created.id.clone());
                summary.lists_imported += 1;
                created.id
            }
            Err(_) => LIST_TASKS.to_string(),
        }
    };

    // 先创建显式声明的清单（包含暂无任务的空清单）
    for name in explicit_list_names {
        let _ = ensure_list(store, name, &mut summary);
    }

    for parsed in tasks {
        let title = parsed.title.trim();
        if title.is_empty() {
            continue;
        }
        let target_list_id = ensure_list(store, &parsed.list_name, &mut summary);
        let dedup_key = normalize_dedup_key(&target_list_id, title);
        if existing_keys.contains(&dedup_key) {
            summary.skipped_duplicates += 1;
            continue;
        }

        let created = store.add_task(QuickAddParams {
            title: title.to_string(),
            list_id: target_list_id.clone(),
            note: parsed.note,
            important: parsed.important,
            in_my_day: parsed.in_my_day,
            due_date: parsed.due_date,
            attached_path: parsed.attached_path,
            source_app: if parsed.source_app.is_empty() {
                source_label.to_string()
            } else {
                parsed.source_app
            },
        })?;

        if parsed.recurrence != RecurrenceRule::None {
            let _ = store.update_task_details(&created.id, None, None, None, Some(parsed.recurrence));
        }

        for step in parsed.steps {
            let st = step.title.trim();
            if st.is_empty() {
                continue;
            }
            if let Ok(Some(updated)) = store.add_step(&created.id, st) {
                summary.steps_imported += 1;
                if step.completed {
                    if let Some(last) = updated.steps.last() {
                        let _ = store.toggle_step(&created.id, &last.id);
                    }
                }
            }
        }

        if parsed.completed {
            // 若是已完成的重复任务，导入时不额外滚出新未来任务，先记为已完成后再恢复重复属性
            if parsed.recurrence != RecurrenceRule::None {
                let _ = store.update_task_details(&created.id, None, None, None, Some(RecurrenceRule::None));
                let _ = store.toggle_completed(&created.id);
                let _ = store.update_task_details(&created.id, None, None, None, Some(parsed.recurrence));
            } else {
                let _ = store.toggle_completed(&created.id);
            }
        }

        existing_keys.insert(dedup_key);
        let _ = extract_hashtags(title);
        summary.tasks_imported += 1;
    }

    summary.warnings.append(&mut warnings);
    let _ = store.compact_snapshot();
    Ok(summary)
}

// ─────────────────────────────────────────────────────────────────────────────
// 日期 / HTML 备注 / 重复规则标准化工具
// ─────────────────────────────────────────────────────────────────────────────

fn strip_simple_html(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !trimmed.contains('<') || !trimmed.contains('>') {
        return trimmed.to_string();
    }
    let normalized = trimmed
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("<BR>", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n")
        .replace("</li>", "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut in_tag = false;
    for ch in normalized.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// 将 Microsoft To Do / Outlook / SQLite 中多种日期表示统一转为 `YYYY-MM-DD`
pub fn normalize_loose_date(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "0" || s.eq_ignore_ascii_case("null") || s.eq_ignore_ascii_case("none") {
        return String::new();
    }

    // 1. 直接匹配 ISO 前缀 YYYY-MM-DD
    if s.len() >= 10 {
        let prefix = &s[..10];
        if NaiveDate::parse_from_str(prefix, "%Y-%m-%d").is_ok() {
            return prefix.to_string();
        }
        let slash_prefix = prefix.replace('/', "-");
        if NaiveDate::parse_from_str(&slash_prefix, "%Y-%m-%d").is_ok() {
            return slash_prefix;
        }
    }

    // 2. 尝试常见文本日期格式（Outlook / 中英文 CSV 常见）
    const FORMATS: &[&str] = &[
        "%Y-%m-%d",
        "%Y/%m/%d",
        "%Y/%-m/%-d",
        "%Y-%-m-%-d",
        "%m/%d/%Y",
        "%d/%m/%Y",
        "%Y.%m.%d",
        "%Y年%m月%d日",
    ];
    let first_token = s.split_whitespace().next().unwrap_or(s);
    for fmt in FORMATS {
        if let Ok(d) = NaiveDate::parse_from_str(first_token, fmt) {
            return d.format("%Y-%m-%d").to_string();
        }
    }

    // 3. 纯数字时间戳：支持 Unix 秒 / Unix 毫秒 / Windows FILETIME / .NET Ticks
    if let Ok(num) = s.parse::<i64>() {
        if num > 0 {
            let unix_secs_opt = if (1_000_000_000..=4_102_444_800).contains(&num) {
                // Unix seconds (2001 ~ 2100)
                Some(num)
            } else if (1_000_000_000_000..=4_102_444_800_000).contains(&num) {
                // Unix milliseconds
                Some(num / 1000)
            } else if (126_000_000_000_000_000..=158_000_000_000_000_000).contains(&num) {
                // Windows FILETIME (100ns ticks since 1601-01-01)
                Some((num / 10_000_000) - 11_644_473_600)
            } else if (630_000_000_000_000_000..=670_000_000_000_000_000).contains(&num) {
                // .NET DateTime Ticks (100ns ticks since 0001-01-01)
                Some((num / 10_000_000) - 62_135_596_800)
            } else {
                None
            };
            if let Some(secs) = unix_secs_opt {
                if let Some(dt) = DateTime::from_timestamp(secs, 0) {
                    return dt.format("%Y-%m-%d").to_string();
                }
            }
        }
    }

    // 4. 尝试完整 RFC3339 解析
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return dt.format("%Y-%m-%d").to_string();
    }

    String::new()
}

fn parse_ms_recurrence(val: Option<&Value>) -> RecurrenceRule {
    let Some(v) = val else {
        return RecurrenceRule::None;
    };
    if let Some(s) = v.as_str() {
        return parse_recurrence_str(s);
    }
    if let Some(pattern) = v.get("pattern") {
        let ptype = pattern
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if ptype == "weekly" {
            if let Some(days) = pattern.get("daysOfWeek").and_then(Value::as_array) {
                if days.len() == 5 {
                    let has_weekend = days.iter().any(|d| {
                        let ds = d.as_str().unwrap_or("").to_ascii_lowercase();
                        ds == "saturday" || ds == "sunday"
                    });
                    if !has_weekend {
                        return RecurrenceRule::Weekdays;
                    }
                }
            }
            return RecurrenceRule::Weekly;
        }
        return parse_recurrence_str(&ptype);
    }
    RecurrenceRule::None
}

fn parse_recurrence_str(raw: &str) -> RecurrenceRule {
    let s = raw.trim().to_ascii_lowercase();
    if s.contains("weekday") || s.contains("workday") || s.contains("工作日") {
        RecurrenceRule::Weekdays
    } else if s.contains("daily") || s == "day" || s.contains("每天") {
        RecurrenceRule::Daily
    } else if s.contains("weekly") || s == "week" || s.contains("每周") {
        RecurrenceRule::Weekly
    } else if s.contains("monthly") || s.contains("month") || s.contains("每月") {
        RecurrenceRule::Monthly
    } else {
        RecurrenceRule::None
    }
}

fn parse_bool_loose(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    matches!(
        s.as_str(),
        "1" | "true" | "yes" | "y" | "high" | "completed" | "done" | "checked" | "是" | "高" | "已完成" | "重要"
    )
}

// ─────────────────────────────────────────────────────────────────────────────
// 通路 2：JSON 智能导入（Tools3000 备份 & Microsoft Graph / 隐私门户 JSON）
// ─────────────────────────────────────────────────────────────────────────────

fn parse_ms_graph_task_item(item: &Value, default_list_name: &str) -> Option<ParsedTask> {
    let title = item
        .get("title")
        .or_else(|| item.get("subject"))
        .or_else(|| item.get("displayName"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if title.is_empty() {
        return None;
    }

    let list_name = item
        .get("listName")
        .or_else(|| item.get("list_name"))
        .or_else(|| item.get("folderName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_list_name)
        .to_string();

    let important = item
        .get("importance")
        .and_then(Value::as_str)
        .map(|s| s.eq_ignore_ascii_case("high") || s == "2")
        .or_else(|| item.get("important").and_then(Value::as_bool))
        .or_else(|| item.get("isImportant").and_then(Value::as_bool))
        .unwrap_or(false);

    let completed = item
        .get("status")
        .and_then(Value::as_str)
        .map(|s| s.eq_ignore_ascii_case("completed") || s.eq_ignore_ascii_case("done"))
        .or_else(|| item.get("completed").and_then(Value::as_bool))
        .or_else(|| item.get("isCompleted").and_then(Value::as_bool))
        .unwrap_or(false);

    let note_raw = item
        .get("body")
        .and_then(|b| b.get("content").and_then(Value::as_str).or_else(|| b.as_str()))
        .or_else(|| item.get("note").and_then(Value::as_str))
        .or_else(|| item.get("notes").and_then(Value::as_str))
        .unwrap_or("");
    let note = strip_simple_html(note_raw);

    let due_raw = item
        .get("dueDateTime")
        .and_then(|d| d.get("dateTime").and_then(Value::as_str).or_else(|| d.as_str()))
        .or_else(|| item.get("dueDate").and_then(Value::as_str))
        .or_else(|| item.get("due_date").and_then(Value::as_str))
        .unwrap_or("");
    let due_date = normalize_loose_date(due_raw);

    let today = today_iso_date();
    let in_my_day = item
        .get("inMyDay")
        .or_else(|| item.get("in_my_day"))
        .or_else(|| item.get("isInMyDay"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            item.get("committedDay")
                .and_then(Value::as_str)
                .map(|d| normalize_loose_date(d) == today)
                .unwrap_or(false)
        });

    let recurrence = parse_ms_recurrence(item.get("recurrence"));

    let mut steps = Vec::new();
    let raw_steps = item
        .get("checklistItems")
        .or_else(|| item.get("steps"))
        .or_else(|| item.get("subtasks"))
        .and_then(Value::as_array);
    if let Some(checks) = raw_steps {
        for c in checks {
            let st = c
                .get("displayName")
                .or_else(|| c.get("title"))
                .or_else(|| c.get("subject"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if !st.is_empty() {
                let done = c
                    .get("isChecked")
                    .or_else(|| c.get("completed"))
                    .or_else(|| c.get("isCompleted"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                steps.push(ParsedStep {
                    title: st.to_string(),
                    completed: done,
                });
            }
        }
    }

    Some(ParsedTask {
        list_name,
        title: title.to_string(),
        note,
        completed,
        important,
        in_my_day,
        due_date,
        recurrence,
        steps,
        attached_path: item
            .get("attached_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        source_app: "Microsoft To Do JSON".to_string(),
    })
}

/// 智能导入 JSON：同时兼容 Tools3000 原生备份格式、Microsoft To Do / Graph API 扁平与多清单嵌套导出格式
pub fn import_from_json_str(store: &mut TodoStore, raw_json: &str) -> Result<ImportSummary, String> {
    let clean = raw_json.trim_start_matches('\u{feff}');
    let val: Value = serde_json::from_str(clean).map_err(|e| format!("invalid json: {e}"))?;

    // 1. 识别 Tools3000 原生 TodoDatabase 备份格式（按真实清单名重映射，避免 list_id 悬空）
    if val.get("schema_version").is_some() && val.get("tasks").and_then(Value::as_array).is_some() {
        if let Ok(parsed) = serde_json::from_value::<TodoDatabase>(val.clone()) {
            let id_to_name: HashMap<String, String> = parsed
                .lists
                .iter()
                .map(|l| (l.id.clone(), l.name.clone()))
                .collect();
            let list_names: Vec<String> = parsed.lists.iter().map(|l| l.name.clone()).collect();
            let tasks: Vec<ParsedTask> = parsed
                .tasks
                .into_iter()
                .map(|t| ParsedTask {
                    list_name: id_to_name.get(&t.list_id).cloned().unwrap_or_default(),
                    title: t.title,
                    note: t.note,
                    completed: t.completed,
                    important: t.important,
                    in_my_day: t.in_my_day,
                    due_date: t.due_date,
                    recurrence: t.recurrence,
                    steps: t
                        .steps
                        .into_iter()
                        .map(|s| ParsedStep {
                            title: s.title,
                            completed: s.completed,
                        })
                        .collect(),
                    attached_path: t.attached_path,
                    source_app: if t.source_app.is_empty() {
                        "Tools3000 Backup".to_string()
                    } else {
                        t.source_app
                    },
                })
                .collect();
            return commit_parsed_batch(store, "Tools3000 JSON Backup", &list_names, tasks, Vec::new());
        }
    }

    // 2. 识别多清单嵌套结构（Microsoft 隐私门户 / Graph 批量导出）:
    //    { "lists": [ { "displayName": "Work", "tasks": [...] } ] }
    //    或 { "taskLists": [...] } 或 { "value": [ { "displayName": "...", "tasks": [...] } ] }
    let nested_lists = val
        .get("lists")
        .or_else(|| val.get("taskLists"))
        .or_else(|| val.get("folders"))
        .and_then(Value::as_array)
        .or_else(|| {
            val.get("value")
                .and_then(Value::as_array)
                .filter(|arr| {
                    arr.iter()
                        .any(|el| el.get("tasks").and_then(Value::as_array).is_some())
                })
        });

    if let Some(lists_arr) = nested_lists {
        let mut list_names = Vec::new();
        let mut tasks = Vec::new();
        for list_obj in lists_arr {
            let lname = list_obj
                .get("displayName")
                .or_else(|| list_obj.get("name"))
                .or_else(|| list_obj.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if !lname.is_empty() && !is_default_inbox_list_name(lname) {
                list_names.push(lname.to_string());
            }
            if let Some(t_arr) = list_obj
                .get("tasks")
                .or_else(|| list_obj.get("items"))
                .and_then(Value::as_array)
            {
                for item in t_arr {
                    if let Some(pt) = parse_ms_graph_task_item(item, lname) {
                        tasks.push(pt);
                    }
                }
            }
        }
        return commit_parsed_batch(store, "Microsoft To Do JSON", &list_names, tasks, Vec::new());
    }

    // 3. Microsoft Graph 单列表任务数组：{ "value": [ ... ] } / { "tasks": [ ... ] } / [ ... ]
    let items_arr = val
        .get("value")
        .or_else(|| val.get("tasks"))
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| "unsupported_todo_json_structure".to_string())?;

    let mut tasks = Vec::new();
    for item in items_arr {
        if let Some(pt) = parse_ms_graph_task_item(item, "") {
            tasks.push(pt);
        }
    }
    commit_parsed_batch(store, "Microsoft To Do JSON", &[], tasks, Vec::new())
}

// ─────────────────────────────────────────────────────────────────────────────
// 通路 3：Microsoft To Do / Outlook 中英文 CSV 无损解析（RFC 4180）
// ─────────────────────────────────────────────────────────────────────────────

fn parse_csv_rows(raw: &str, delimiter: char) -> Vec<Vec<String>> {
    let clean = raw.trim_start_matches('\u{feff}');
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_field = String::new();
    let mut in_quotes = false;
    let mut chars = clean.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current_field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current_field.push(ch);
            }
        } else if ch == '"' && current_field.is_empty() {
            in_quotes = true;
        } else if ch == delimiter {
            current_row.push(current_field.trim().to_string());
            current_field.clear();
        } else if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            current_row.push(current_field.trim().to_string());
            current_field.clear();
            if current_row.iter().any(|c| !c.is_empty()) {
                rows.push(std::mem::take(&mut current_row));
            } else {
                current_row.clear();
            }
        } else if ch == '\n' {
            current_row.push(current_field.trim().to_string());
            current_field.clear();
            if current_row.iter().any(|c| !c.is_empty()) {
                rows.push(std::mem::take(&mut current_row));
            } else {
                current_row.clear();
            }
        } else {
            current_field.push(ch);
        }
    }

    if !current_field.is_empty() || !current_row.is_empty() {
        current_row.push(current_field.trim().to_string());
        if current_row.iter().any(|c| !c.is_empty()) {
            rows.push(current_row);
        }
    }
    rows
}

fn find_csv_column(headers: &[String], candidates: &[&str]) -> Option<usize> {
    for (idx, h) in headers.iter().enumerate() {
        let norm = h
            .trim()
            .trim_matches('"')
            .to_ascii_lowercase()
            .replace(['_', '-'], " ");
        if candidates.iter().any(|c| norm == *c) {
            return Some(idx);
        }
    }
    for (idx, h) in headers.iter().enumerate() {
        let norm = h
            .trim()
            .trim_matches('"')
            .to_ascii_lowercase()
            .replace(['_', '-'], " ");
        if candidates.iter().any(|c| norm.contains(*c)) {
            return Some(idx);
        }
    }
    None
}

/// 智能导入 CSV（兼容 Microsoft To Do / Outlook 中英文导出表头）
pub fn import_from_csv_str(store: &mut TodoStore, raw_csv: &str) -> Result<ImportSummary, String> {
    let first_line = raw_csv.lines().next().unwrap_or("");
    let delimiter = if first_line.matches('\t').count() > first_line.matches(',').count() {
        '\t'
    } else if first_line.matches(';').count() > first_line.matches(',').count() {
        ';'
    } else {
        ','
    };

    let rows = parse_csv_rows(raw_csv, delimiter);
    if rows.len() < 2 {
        return Err("csv_empty_or_missing_rows".to_string());
    }

    let headers = &rows[0];
    let col_title = find_csv_column(
        headers,
        &["title", "subject", "task name", "task", "name", "主题", "标题", "任务名称", "任务"],
    )
    .ok_or_else(|| "csv_missing_title_column".to_string())?;
    let col_list = find_csv_column(
        headers,
        &["list name", "list", "folder", "categories", "category", "清单", "列表", "分类", "文件夹"],
    );
    let col_status = find_csv_column(
        headers,
        &["status", "completed", "is completed", "done", "状态", "已完成", "完成"],
    );
    let col_importance = find_csv_column(
        headers,
        &["importance", "important", "priority", "starred", "重要性", "重要", "优先级"],
    );
    let col_due = find_csv_column(
        headers,
        &["due date", "due", "duedate", "deadline", "截止日期", "到期日", "到期时间"],
    );
    let col_note = find_csv_column(
        headers,
        &["note", "notes", "body", "description", "content", "备注", "说明", "正文"],
    );
    let col_my_day = find_csv_column(headers, &["my day", "in my day", "我的一天"]);
    let col_steps = find_csv_column(headers, &["steps", "subtasks", "checklist", "步骤", "子任务"]);
    let col_recur = find_csv_column(headers, &["recurrence", "repeat", "重复"]);

    fn cell<'a>(row: &'a [String], col: Option<usize>) -> &'a str {
        col.and_then(|i| row.get(i)).map(String::as_str).unwrap_or("")
    }

    let mut tasks = Vec::new();
    for row in rows.iter().skip(1) {
        let title = cell(row, Some(col_title)).trim();
        if title.is_empty() {
            continue;
        }
        let list_name = cell(row, col_list)
            .split([';', ','])
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let completed = parse_bool_loose(cell(row, col_status));
        let important = parse_bool_loose(cell(row, col_importance));
        let in_my_day = parse_bool_loose(cell(row, col_my_day));
        let due_date = normalize_loose_date(cell(row, col_due));
        let note = strip_simple_html(cell(row, col_note));
        let recurrence = parse_recurrence_str(cell(row, col_recur));

        let mut steps = Vec::new();
        let raw_steps = cell(row, col_steps);
        if !raw_steps.trim().is_empty() {
            for part in raw_steps.split(['\n', ';', '|']) {
                let p = part.trim();
                if p.is_empty() {
                    continue;
                }
                let (done, st) = if let Some(rest) = p.strip_prefix("[x]").or_else(|| p.strip_prefix("[X]")) {
                    (true, rest.trim())
                } else if let Some(rest) = p.strip_prefix("[ ]") {
                    (false, rest.trim())
                } else {
                    (false, p)
                };
                if !st.is_empty() {
                    steps.push(ParsedStep {
                        title: st.to_string(),
                        completed: done,
                    });
                }
            }
        }

        tasks.push(ParsedTask {
            list_name,
            title: title.to_string(),
            note,
            completed,
            important,
            in_my_day,
            due_date,
            recurrence,
            steps,
            attached_path: String::new(),
            source_app: "Microsoft To Do / Outlook CSV".to_string(),
        });
    }

    commit_parsed_batch(store, "Microsoft To Do CSV", &[], tasks, Vec::new())
}

// ─────────────────────────────────────────────────────────────────────────────
// 通路 4：Markdown 清单无损导入（100% 闭环 export_to_markdown）
// ─────────────────────────────────────────────────────────────────────────────

pub fn import_from_markdown_str(store: &mut TodoStore, raw_md: &str) -> Result<ImportSummary, String> {
    let clean = raw_md.trim_start_matches('\u{feff}');
    let mut current_list = String::new();
    let mut list_names = Vec::new();
    let mut tasks: Vec<ParsedTask> = Vec::new();

    for line in clean.lines() {
        let trimmed_end = line.trim_end();
        let indent = trimmed_end.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let trimmed = trimmed_end.trim();

        if let Some(heading) = trimmed.strip_prefix("## ") {
            let name = heading.trim().to_string();
            if !name.is_empty() && !is_default_inbox_list_name(&name) {
                list_names.push(name.clone());
            }
            current_list = name;
            continue;
        }

        // 子步骤（缩进的 checkbox 项）
        if indent >= 2 {
            if let Some(rest) = trimmed
                .strip_prefix("- [x] ")
                .or_else(|| trimmed.strip_prefix("- [X] "))
            {
                if let Some(last) = tasks.last_mut() {
                    last.steps.push(ParsedStep {
                        title: rest.trim().to_string(),
                        completed: true,
                    });
                    continue;
                }
            } else if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
                if let Some(last) = tasks.last_mut() {
                    last.steps.push(ParsedStep {
                        title: rest.trim().to_string(),
                        completed: false,
                    });
                    continue;
                }
            } else if let Some(note_line) = trimmed.strip_prefix("> ") {
                if let Some(last) = tasks.last_mut() {
                    if !last.note.is_empty() {
                        last.note.push('\n');
                    }
                    last.note.push_str(note_line);
                    continue;
                }
            }
        }

        // 顶层任务
        let task_spec = if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            Some((true, rest))
        } else if let Some(rest) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            Some((false, rest))
        } else {
            None
        };

        if let Some((completed, raw_body)) = task_spec {
            let mut body = raw_body.trim().to_string();
            let mut due_date = String::new();
            if let Some(due_idx) = body.rfind("(due:") {
                if body.ends_with(')') {
                    let inner = &body[due_idx + 5..body.len() - 1];
                    due_date = normalize_loose_date(inner);
                    body = body[..due_idx].trim().to_string();
                }
            }
            let important = body.contains("[IMPORTANT]");
            if important {
                body = body.replace("[IMPORTANT]", "").trim().to_string();
            }
            if !body.is_empty() {
                tasks.push(ParsedTask {
                    list_name: current_list.clone(),
                    title: body,
                    note: String::new(),
                    completed,
                    important,
                    in_my_day: false,
                    due_date,
                    recurrence: RecurrenceRule::None,
                    steps: Vec::new(),
                    attached_path: String::new(),
                    source_app: "Markdown Checklist".to_string(),
                });
            }
        }
    }

    if tasks.is_empty() {
        return Err("markdown_no_tasks_found".to_string());
    }
    commit_parsed_batch(store, "Markdown Checklist", &list_names, tasks, Vec::new())
}

// ─────────────────────────────────────────────────────────────────────────────
// 通路 1：本机 Windows Microsoft To Do UWP SQLite 自动探测与零锁动态直读
// ─────────────────────────────────────────────────────────────────────────────

fn collect_sqlite_candidates(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect_sqlite_candidates(&path, depth + 1, out);
        } else if meta.is_file() && meta.len() >= 4096 {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if fname.ends_with("-wal") || fname.ends_with("-shm") || fname.ends_with("-journal") {
                continue;
            }
            if matches!(ext.as_str(), "db" | "sqlite" | "sqlite3") || fname.contains("todo") {
                if is_sqlite_file(&path) {
                    out.push(path);
                }
            }
        }
    }
}

fn is_sqlite_file(path: &Path) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let mut header = [0u8; 16];
    file.read_exact(&mut header).is_ok() && &header == SQLITE_MAGIC_HEADER
}

fn derive_account_hint(db_path: &Path, local_state_root: &Path) -> String {
    if let Ok(rel) = db_path.strip_prefix(local_state_root) {
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str().map(str::to_string))
            .collect();
        if parts.len() >= 2 {
            let folder = &parts[0];
            if folder.len() > 14 {
                return format!("{}.../{}", &folder[..10], parts.last().cloned().unwrap_or_default());
            }
            return format!("{folder}/{}", parts.last().cloned().unwrap_or_default());
        }
    }
    db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("todosqlite.db")
        .to_string()
}

/// 自动探测本机 Windows Microsoft To Do (UWP) 客户端 SQLite 数据库
pub fn detect_microsoft_todo_local_dbs() -> Vec<DetectedMicrosoftTodoDb> {
    let Ok(local_app_data) = std::env::var("LOCALAPPDATA") else {
        return Vec::new();
    };
    let packages_dir = PathBuf::from(local_app_data).join("Packages");
    let Ok(entries) = fs::read_dir(&packages_dir) else {
        return Vec::new();
    };

    let mut detected = Vec::new();
    for entry in entries.flatten() {
        let pkg_name = entry.file_name().to_string_lossy().to_string();
        if !pkg_name.to_ascii_lowercase().starts_with("microsoft.todos") {
            continue;
        }
        let local_state = entry.path().join("LocalState");
        if !local_state.is_dir() {
            continue;
        }
        let mut candidates = Vec::new();
        collect_sqlite_candidates(&local_state, 0, &mut candidates);
        for db_path in candidates {
            let Ok(meta) = fs::metadata(&db_path) else {
                continue;
            };
            let modified_unix_s = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            detected.push(DetectedMicrosoftTodoDb {
                account_hint: derive_account_hint(&db_path, &local_state),
                path: db_path,
                size_bytes: meta.len(),
                modified_unix_s,
            });
        }
    }

    // 优先展示 todosqlite.db，其次按最新修改时间与体积降序排列
    detected.sort_by(|a, b| {
        let a_primary = a
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_ascii_lowercase().contains("todo"))
            .unwrap_or(false);
        let b_primary = b
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_ascii_lowercase().contains("todo"))
            .unwrap_or(false);
        b_primary
            .cmp(&a_primary)
            .then_with(|| b.modified_unix_s.cmp(&a.modified_unix_s))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    detected
}

#[cfg(windows)]
mod win_sqlite_bridge {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::Path;

    const SQLITE_OK: c_int = 0;
    const SQLITE_ROW: c_int = 100;
    const SQLITE_NULL: c_int = 5;
    const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
    #[cfg(test)]
    const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
    #[cfg(test)]
    const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(lpLibFileName: *const u16) -> *mut c_void;
        fn GetProcAddress(hModule: *mut c_void, lpProcName: *const c_char) -> *const c_void;
        fn FreeLibrary(hLibModule: *mut c_void) -> c_int;
    }

    type FnOpenV2 = unsafe extern "C" fn(
        filename: *const c_char,
        pp_db: *mut *mut c_void,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    type FnClose = unsafe extern "C" fn(db: *mut c_void) -> c_int;
    type FnPrepareV2 = unsafe extern "C" fn(
        db: *mut c_void,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut c_void,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    type FnStep = unsafe extern "C" fn(stmt: *mut c_void) -> c_int;
    type FnFinalize = unsafe extern "C" fn(stmt: *mut c_void) -> c_int;
    type FnColumnCount = unsafe extern "C" fn(stmt: *mut c_void) -> c_int;
    type FnColumnName = unsafe extern "C" fn(stmt: *mut c_void, n: c_int) -> *const c_char;
    type FnColumnType = unsafe extern "C" fn(stmt: *mut c_void, i_col: c_int) -> c_int;
    type FnColumnText = unsafe extern "C" fn(stmt: *mut c_void, i_col: c_int) -> *const u8;
    #[cfg(test)]
    type FnExec = unsafe extern "C" fn(
        db: *mut c_void,
        sql: *const c_char,
        callback: *const c_void,
        arg: *mut c_void,
        errmsg: *mut *mut c_char,
    ) -> c_int;
    #[cfg(test)]
    type FnFree = unsafe extern "C" fn(ptr: *mut c_void);

    pub struct DynSqlite {
        module: *mut c_void,
        open_v2: FnOpenV2,
        close: FnClose,
        prepare_v2: FnPrepareV2,
        step: FnStep,
        finalize: FnFinalize,
        column_count: FnColumnCount,
        column_name: FnColumnName,
        column_type: FnColumnType,
        column_text: FnColumnText,
        #[cfg(test)]
        exec: Option<FnExec>,
        #[cfg(test)]
        free: Option<FnFree>,
    }

    impl DynSqlite {
        pub fn load() -> Result<Self, String> {
            let candidates = ["winsqlite3.dll", "sqlite3.dll"];
            let mut module: *mut c_void = std::ptr::null_mut();
            for name in candidates {
                let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                let h = unsafe { LoadLibraryW(wide.as_ptr()) };
                if !h.is_null() {
                    module = h;
                    break;
                }
            }
            if module.is_null() {
                return Err("winsqlite3_dll_unavailable".to_string());
            }

            unsafe fn load_sym<T>(module: *mut c_void, name: &[u8]) -> Result<T, String> {
                let ptr = GetProcAddress(module, name.as_ptr() as *const c_char);
                if ptr.is_null() {
                    let sym = String::from_utf8_lossy(name);
                    return Err(format!("missing_sqlite_symbol:{sym}"));
                }
                Ok(std::mem::transmute_copy(&ptr))
            }

            unsafe {
                let res = (|| -> Result<Self, String> {
                    Ok(Self {
                        module,
                        open_v2: load_sym(module, b"sqlite3_open_v2\0")?,
                        close: load_sym(module, b"sqlite3_close\0")?,
                        prepare_v2: load_sym(module, b"sqlite3_prepare_v2\0")?,
                        step: load_sym(module, b"sqlite3_step\0")?,
                        finalize: load_sym(module, b"sqlite3_finalize\0")?,
                        column_count: load_sym(module, b"sqlite3_column_count\0")?,
                        column_name: load_sym(module, b"sqlite3_column_name\0")?,
                        column_type: load_sym(module, b"sqlite3_column_type\0")?,
                        column_text: load_sym(module, b"sqlite3_column_text\0")?,
                        #[cfg(test)]
                        exec: load_sym(module, b"sqlite3_exec\0").ok(),
                        #[cfg(test)]
                        free: load_sym(module, b"sqlite3_free\0").ok(),
                    })
                })();
                if res.is_err() {
                    FreeLibrary(module);
                }
                res
            }
        }

        pub fn open_readonly(&self, path: &Path) -> Result<SqliteConn<'_>, String> {
            self.open_with_flags(path, SQLITE_OPEN_READONLY)
        }

        #[cfg(test)]
        pub fn open_readwrite_create(&self, path: &Path) -> Result<SqliteConn<'_>, String> {
            self.open_with_flags(path, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE)
        }

        fn open_with_flags(&self, path: &Path, flags: c_int) -> Result<SqliteConn<'_>, String> {
            let path_str = path.to_string_lossy();
            let c_path = CString::new(path_str.as_ref()).map_err(|_| "invalid_db_path".to_string())?;
            let mut db: *mut c_void = std::ptr::null_mut();
            let rc = unsafe { (self.open_v2)(c_path.as_ptr(), &mut db, flags, std::ptr::null()) };
            if rc != SQLITE_OK || db.is_null() {
                if !db.is_null() {
                    unsafe { (self.close)(db) };
                }
                return Err(format!("sqlite_open_failed:{rc}"));
            }
            Ok(SqliteConn { api: self, db })
        }
    }

    impl Drop for DynSqlite {
        fn drop(&mut self) {
            if !self.module.is_null() {
                unsafe {
                    FreeLibrary(self.module);
                }
            }
        }
    }

    pub struct SqliteConn<'a> {
        api: &'a DynSqlite,
        db: *mut c_void,
    }

    impl<'a> SqliteConn<'a> {
        pub fn query_rows(&self, sql: &str) -> Result<(Vec<String>, Vec<Vec<String>>), String> {
            let c_sql = CString::new(sql).map_err(|_| "invalid_sql".to_string())?;
            let mut stmt: *mut c_void = std::ptr::null_mut();
            let rc = unsafe {
                (self.api.prepare_v2)(self.db, c_sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
            };
            if rc != SQLITE_OK || stmt.is_null() {
                return Err(format!("sqlite_prepare_failed:{rc}"));
            }

            let col_count = unsafe { (self.api.column_count)(stmt) }.max(0) as usize;
            let mut cols = Vec::with_capacity(col_count);
            for i in 0..col_count {
                let name_ptr = unsafe { (self.api.column_name)(stmt, i as c_int) };
                let name = if name_ptr.is_null() {
                    format!("col_{i}")
                } else {
                    unsafe { CStr::from_ptr(name_ptr) }.to_string_lossy().to_string()
                };
                cols.push(name);
            }

            let mut rows = Vec::new();
            loop {
                let step_rc = unsafe { (self.api.step)(stmt) };
                if step_rc == SQLITE_ROW {
                    let mut row = Vec::with_capacity(col_count);
                    for i in 0..col_count {
                        let ctype = unsafe { (self.api.column_type)(stmt, i as c_int) };
                        if ctype == SQLITE_NULL {
                            row.push(String::new());
                        } else {
                            let text_ptr = unsafe { (self.api.column_text)(stmt, i as c_int) };
                            if text_ptr.is_null() {
                                row.push(String::new());
                            } else {
                                let text = unsafe { CStr::from_ptr(text_ptr as *const c_char) }
                                    .to_string_lossy()
                                    .to_string();
                                row.push(text);
                            }
                        }
                    }
                    rows.push(row);
                } else {
                    break;
                }
            }

            unsafe { (self.api.finalize)(stmt) };
            Ok((cols, rows))
        }

        #[cfg(test)]
        pub fn exec_batch(&self, sql: &str) -> Result<(), String> {
            let exec_fn = self.api.exec.ok_or_else(|| "missing_sqlite3_exec".to_string())?;
            let c_sql = CString::new(sql).map_err(|_| "invalid_sql".to_string())?;
            let mut errmsg: *mut c_char = std::ptr::null_mut();
            let rc = unsafe {
                exec_fn(
                    self.db,
                    c_sql.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    &mut errmsg,
                )
            };
            if rc != SQLITE_OK {
                let msg = if !errmsg.is_null() {
                    let s = unsafe { CStr::from_ptr(errmsg) }.to_string_lossy().to_string();
                    if let Some(free_fn) = self.api.free {
                        unsafe { free_fn(errmsg as *mut c_void) };
                    }
                    s
                } else {
                    format!("rc={rc}")
                };
                return Err(format!("sqlite_exec_failed:{msg}"));
            }
            Ok(())
        }
    }

    impl Drop for SqliteConn<'_> {
        fn drop(&mut self) {
            if !self.db.is_null() {
                unsafe {
                    (self.api.close)(self.db);
                }
            }
        }
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn find_col_idx(cols: &[String], candidates: &[&str]) -> Option<usize> {
    for candidate in candidates {
        if let Some(pos) = cols.iter().position(|c| c.eq_ignore_ascii_case(candidate)) {
            return Some(pos);
        }
    }
    None
}

fn quote_sqlite_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// 从本机 Microsoft To Do UWP SQLite 数据库零锁无损导入清单、任务与子步骤
pub fn import_from_microsoft_todo_sqlite(
    store: &mut TodoStore,
    db_path: &Path,
) -> Result<ImportSummary, String> {
    if !db_path.is_file() {
        return Err("sqlite_db_not_found".to_string());
    }
    if !is_sqlite_file(db_path) {
        return Err("not_a_sqlite_database".to_string());
    }

    #[cfg(not(windows))]
    {
        let _ = (store, db_path);
        return Err("microsoft_todo_local_sqlite_windows_only".to_string());
    }

    #[cfg(windows)]
    {
        // 1. 将目标库连同 -wal/-shm 拷贝至独立只读临时快照目录，彻底避免与正在运行的 Microsoft To Do 锁冲突
        let temp_dir = std::env::temp_dir().join(format!(
            "tools3000_mstodo_import_{}_{}",
            std::process::id(),
            crate::model::now_unix_ms()
        ));
        fs::create_dir_all(&temp_dir).map_err(|e| format!("create temp dir failed: {e}"))?;
        let _guard = TempDirGuard(temp_dir.clone());

        let snapshot_db = temp_dir.join("snapshot.db");
        fs::copy(db_path, &snapshot_db).map_err(|e| format!("copy sqlite snapshot failed: {e}"))?;
        let base_str = db_path.to_string_lossy();
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{base_str}{suffix}"));
            if sidecar.is_file() {
                let dst = PathBuf::from(format!("{}{suffix}", snapshot_db.to_string_lossy()));
                let _ = fs::copy(&sidecar, &dst);
            }
        }

        // 2. 动态加载系统自带 winsqlite3.dll 并只读打开快照
        let sqlite = win_sqlite_bridge::DynSqlite::load()?;
        let conn = sqlite.open_readonly(&snapshot_db)?;

        // 3. 自适应内省所有表及其列结构
        let (_, table_rows) = conn.query_rows(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let mut table_schemas: Vec<(String, Vec<String>)> = Vec::new();
        for row in table_rows {
            if let Some(tname) = row.first().filter(|s| !s.is_empty()) {
                let pragma = format!("PRAGMA table_info({})", quote_sqlite_ident(tname));
                if let Ok((pcols, prows)) = conn.query_rows(&pragma) {
                    let name_col = find_col_idx(&pcols, &["name"]).unwrap_or(1);
                    let cols: Vec<String> = prows
                        .into_iter()
                        .filter_map(|r| r.get(name_col).cloned())
                        .collect();
                    table_schemas.push((tname.clone(), cols));
                }
            }
        }

        let pick_table = |preferred_names: &[&str], required_any_col: &[&str], exclude: &[&str]| -> Option<(String, Vec<String>)> {
            for pref in preferred_names {
                if let Some(found) = table_schemas.iter().find(|(t, cols)| {
                    !exclude.iter().any(|e| e.eq_ignore_ascii_case(t))
                        && t.eq_ignore_ascii_case(pref)
                        && required_any_col
                            .iter()
                            .any(|rc| cols.iter().any(|c| c.eq_ignore_ascii_case(rc)))
                }) {
                    return Some(found.clone());
                }
            }
            for pref in preferred_names {
                if let Some(found) = table_schemas.iter().find(|(t, cols)| {
                    !exclude.iter().any(|e| e.eq_ignore_ascii_case(t))
                        && t.to_ascii_lowercase().contains(&pref.to_ascii_lowercase())
                        && required_any_col
                            .iter()
                            .any(|rc| cols.iter().any(|c| c.eq_ignore_ascii_case(rc)))
                }) {
                    return Some(found.clone());
                }
            }
            None
        };

        let list_table = pick_table(
            &["task_folders", "task_lists", "lists", "folders", "tasklists"],
            &["name", "display_name", "title", "subject"],
            &[],
        );
        let mut excluded: Vec<&str> = Vec::new();
        if let Some((ref t, _)) = list_table {
            excluded.push(t.as_str());
        }

        let step_table = pick_table(
            &["steps", "subtasks", "checklist_items", "task_steps"],
            &["subject", "title", "display_name"],
            &excluded,
        );
        if let Some((ref t, _)) = step_table {
            excluded.push(t.as_str());
        }

        let task_table = pick_table(
            &["tasks", "todo_tasks", "task_items", "items"],
            &["subject", "title"],
            &excluded,
        );

        let mut warnings = Vec::new();
        let Some((task_table_name, _)) = task_table else {
            return Err("microsoft_todo_tasks_table_not_found".to_string());
        };

        // 4. 解析清单表
        let mut folder_id_to_name: HashMap<String, String> = HashMap::new();
        let mut explicit_list_names: Vec<String> = Vec::new();
        if let Some((ref lt_name, _)) = list_table {
            let sql = format!("SELECT * FROM {}", quote_sqlite_ident(lt_name));
            if let Ok((cols, rows)) = conn.query_rows(&sql) {
                let col_id = find_col_idx(&cols, &["local_id", "id", "server_id", "list_id", "folder_id"]);
                let col_alt_id = find_col_idx(&cols, &["server_id", "id", "local_id"]);
                let col_name = find_col_idx(&cols, &["name", "display_name", "title", "subject"]);
                let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);
                let col_wellknown = find_col_idx(&cols, &["wellknown_list_name", "wellknown_name", "is_default"]);

                for row in rows {
                    if let Some(di) = col_del {
                        if parse_bool_loose(row.get(di).map(String::as_str).unwrap_or("")) {
                            continue;
                        }
                    }
                    let raw_name = col_name
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim();
                    if raw_name.is_empty() {
                        continue;
                    }
                    let wk = col_wellknown
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let mapped_name = if wk == "defaultlist" || wk == "1" || wk == "true" {
                        String::new()
                    } else {
                        explicit_list_names.push(raw_name.to_string());
                        raw_name.to_string()
                    };
                    if let Some(id_val) = col_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                        folder_id_to_name.insert(id_val.clone(), mapped_name.clone());
                    }
                    if let Some(alt_val) = col_alt_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                        folder_id_to_name.insert(alt_val.clone(), mapped_name);
                    }
                }
            }
        }

        // 5. 解析子步骤表（按外键分组）
        let mut steps_by_task: HashMap<String, Vec<ParsedStep>> = HashMap::new();
        if let Some((ref st_name, _)) = step_table {
            let sql = format!("SELECT * FROM {}", quote_sqlite_ident(st_name));
            if let Ok((cols, rows)) = conn.query_rows(&sql) {
                let col_parent = find_col_idx(
                    &cols,
                    &["task_local_id", "task_id", "parent_id", "task_server_id"],
                );
                let col_title = find_col_idx(&cols, &["subject", "title", "display_name"]);
                let col_done = find_col_idx(&cols, &["completed", "is_completed", "is_checked", "status"]);
                let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);

                if let (Some(pi), Some(ti)) = (col_parent, col_title) {
                    for row in rows {
                        if let Some(di) = col_del {
                            if parse_bool_loose(row.get(di).map(String::as_str).unwrap_or("")) {
                                continue;
                            }
                        }
                        let parent_id = row.get(pi).map(String::as_str).unwrap_or("").trim();
                        let st_title = row.get(ti).map(String::as_str).unwrap_or("").trim();
                        if parent_id.is_empty() || st_title.is_empty() {
                            continue;
                        }
                        let done = col_done
                            .and_then(|i| row.get(i))
                            .map(|v| parse_bool_loose(v))
                            .unwrap_or(false);
                        steps_by_task
                            .entry(parent_id.to_string())
                            .or_default()
                            .push(ParsedStep {
                                title: st_title.to_string(),
                                completed: done,
                            });
                    }
                }
            }
        }

        // 6. 解析任务主表
        let task_sql = format!("SELECT * FROM {}", quote_sqlite_ident(&task_table_name));
        let (cols, rows) = conn.query_rows(&task_sql)?;
        let col_id = find_col_idx(&cols, &["local_id", "id", "server_id"]);
        let col_alt_id = find_col_idx(&cols, &["server_id", "id", "local_id"]);
        let col_folder = find_col_idx(
            &cols,
            &[
                "task_folder_local_id",
                "task_folder_id",
                "list_local_id",
                "list_id",
                "folder_id",
                "parent_folder_id",
            ],
        );
        let col_title = find_col_idx(&cols, &["subject", "title"]);
        let col_note = find_col_idx(&cols, &["body_content", "note", "notes", "body"]);
        let col_done = find_col_idx(&cols, &["completed", "is_completed", "status"]);
        let col_imp = find_col_idx(&cols, &["importance", "is_important", "starred", "priority"]);
        let col_due = find_col_idx(&cols, &["due_date", "due_datetime", "due_date_time", "due"]);
        let col_my_day = find_col_idx(&cols, &["committed_day", "is_in_my_day", "my_day_date"]);
        let col_recur = find_col_idx(&cols, &["recurrence_type", "recurrence"]);
        let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);

        let Some(ti) = col_title else {
            return Err("microsoft_todo_title_column_missing".to_string());
        };

        let today = today_iso_date();
        let mut parsed_tasks = Vec::new();
        for row in rows {
            if let Some(di) = col_del {
                if parse_bool_loose(row.get(di).map(String::as_str).unwrap_or("")) {
                    continue;
                }
            }
            let title = row.get(ti).map(String::as_str).unwrap_or("").trim();
            if title.is_empty() {
                continue;
            }
            let folder_key = col_folder
                .and_then(|i| row.get(i))
                .map(String::as_str)
                .unwrap_or("")
                .trim();
            let list_name = folder_id_to_name.get(folder_key).cloned().unwrap_or_default();

            let completed = col_done
                .and_then(|i| row.get(i))
                .map(|v| parse_bool_loose(v))
                .unwrap_or(false);
            let important = col_imp
                .and_then(|i| row.get(i))
                .map(|v| v.trim() == "2" || parse_bool_loose(v))
                .unwrap_or(false);
            let note = col_note
                .and_then(|i| row.get(i))
                .map(|v| strip_simple_html(v))
                .unwrap_or_default();
            let due_date = col_due
                .and_then(|i| row.get(i))
                .map(|v| normalize_loose_date(v))
                .unwrap_or_default();
            let in_my_day = col_my_day
                .and_then(|i| row.get(i))
                .map(|v| {
                    let norm_d = normalize_loose_date(v);
                    if !norm_d.is_empty() {
                        norm_d == today
                    } else {
                        parse_bool_loose(v)
                    }
                })
                .unwrap_or(false);
            let recurrence = col_recur
                .and_then(|i| row.get(i))
                .map(|v| parse_recurrence_str(v))
                .unwrap_or(RecurrenceRule::None);

            let mut steps = Vec::new();
            if let Some(tid) = col_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                if let Some(s) = steps_by_task.remove(tid) {
                    steps.extend(s);
                }
            }
            if steps.is_empty() {
                if let Some(tid) = col_alt_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                    if let Some(s) = steps_by_task.remove(tid) {
                        steps.extend(s);
                    }
                }
            }

            parsed_tasks.push(ParsedTask {
                list_name,
                title: title.to_string(),
                note,
                completed,
                important,
                in_my_day,
                due_date,
                recurrence,
                steps,
                attached_path: String::new(),
                source_app: "Microsoft To Do Local".to_string(),
            });
        }

        if parsed_tasks.is_empty() {
            warnings.push(format!(
                "sqlite_table_empty:{task_table_name}"
            ));
        }

        commit_parsed_batch(
            store,
            "Microsoft To Do (本机数据库)",
            &explicit_list_names,
            parsed_tasks,
            warnings,
        )
    }
}

/// 统一文件导入入口：按魔数与扩展名自动识别 SQLite / JSON / CSV / Markdown
pub fn import_from_file(store: &mut TodoStore, path: &Path) -> Result<ImportSummary, String> {
    if !path.is_file() {
        return Err("import_file_not_found".to_string());
    }
    if is_sqlite_file(path) {
        return import_from_microsoft_todo_sqlite(store, path);
    }

    let raw = fs::read_to_string(path).map_err(|e| format!("read_import_file_failed:{e}"))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "json" => import_from_json_str(store, &raw),
        "csv" | "tsv" => import_from_csv_str(store, &raw),
        "md" | "markdown" => import_from_markdown_str(store, &raw),
        _ => {
            let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                import_from_json_str(store, &raw)
            } else if trimmed.contains("- [ ] ") || trimmed.contains("- [x] ") || trimmed.contains("- [X] ") {
                import_from_markdown_str(store, &raw)
            } else {
                import_from_csv_str(store, &raw)
            }
        }
    }
}

#[cfg(all(test, windows))]
pub(crate) fn create_mock_microsoft_todo_sqlite(path: &Path) -> Result<(), String> {
    let sqlite = win_sqlite_bridge::DynSqlite::load()?;
    let conn = sqlite.open_readwrite_create(path)?;
    conn.exec_batch(
        r#"
        CREATE TABLE task_folders (
            local_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            wellknown_list_name TEXT,
            deleted INTEGER DEFAULT 0
        );
        CREATE TABLE tasks (
            local_id TEXT PRIMARY KEY,
            task_folder_local_id TEXT,
            subject TEXT NOT NULL,
            body_content TEXT,
            completed INTEGER DEFAULT 0,
            importance INTEGER DEFAULT 1,
            due_date TEXT,
            recurrence_type TEXT,
            deleted INTEGER DEFAULT 0
        );
        CREATE TABLE steps (
            local_id TEXT PRIMARY KEY,
            task_local_id TEXT NOT NULL,
            subject TEXT NOT NULL,
            completed INTEGER DEFAULT 0,
            deleted INTEGER DEFAULT 0
        );
        INSERT INTO task_folders VALUES ('f_default', 'Tasks', 'defaultList', 0);
        INSERT INTO task_folders VALUES ('f_work', 'Q4 Sprint', '', 0);
        INSERT INTO task_folders VALUES ('f_deleted', 'Old Archive', '', 1);
        INSERT INTO tasks VALUES ('t1', 'f_work', 'Ship GPUI v1.7', '<p>Zero WebView2<br/>100% Native</p>', 0, 2, '2026-12-25T00:00:00Z', 'weekly', 0);
        INSERT INTO tasks VALUES ('t2', 'f_default', 'Buy coffee beans', '', 1, 1, '', '', 0);
        INSERT INTO tasks VALUES ('t3', 'f_work', 'Deleted draft', '', 0, 1, '', '', 1);
        INSERT INTO steps VALUES ('s1', 't1', 'Finish 24-page audit', 1, 0);
        INSERT INTO steps VALUES ('s2', 't1', 'Install local build', 0, 0);
        "#,
    )?;
    Ok(())
}

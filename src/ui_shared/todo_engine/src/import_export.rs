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
    default_kanban_statuses, extract_hashtags, format_recurrence_summary_zh, normalize_line_breaks,
    now_unix_ms, now_utc_rfc3339, today_iso_date, RecurrenceRule, TodoAttachment, TodoDatabase,
    TodoList, TodoListGroup, TodoSortBy, TodoStep, TodoTask, LIST_TASKS,
};
use crate::store::{next_unique_id, TodoStore};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

static NEXT_SQLITE_SNAPSHOT_SEQ: AtomicU64 = AtomicU64::new(1);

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
    #[serde(default)]
    pub tasks_updated: usize,
    #[serde(default)]
    pub attachments_imported: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct ExplicitGroupSpec {
    name: String,
    position: String,
    collapsed: bool,
}

#[derive(Debug, Clone, Default)]
struct ExplicitListSpec {
    name: String,
    position: String,
    theme_id: String,
    group_name: String,
}

#[derive(Debug, Clone, Default)]
struct ParsedStep {
    title: String,
    completed: bool,
    position: String,
}

#[derive(Debug, Clone, Default)]
struct ParsedTask {
    list_name: String,
    title: String,
    note: String,
    completed: bool,
    important: bool,
    in_my_day: bool,
    my_day_date: String,
    due_date: String,
    reminder_at: String,
    recurrence: RecurrenceRule,
    recurrence_interval: u32,
    recurrence_weekdays: Vec<u8>,
    assignee: String,
    steps: Vec<ParsedStep>,
    attached_path: String,
    attachments: Vec<String>,
    position: String,
    created_at: Option<i64>,
    updated_at: Option<i64>,
    completed_at: Option<i64>,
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

/// 导出单个清单为清爽工整的纯文本/日报清单（适用于邮件 mailto: 与微信/飞书/钉钉一键复制）
pub fn export_list_to_plain_text(list_title: &str, tasks: &[TodoTask]) -> String {
    let mut out = String::with_capacity(2048);
    let active_count = tasks.iter().filter(|t| !t.completed).count();
    let done_count = tasks.len().saturating_sub(active_count);
    out.push_str(&format!(
        "{list_title} ({})\n进行中 {} 项 · 已完成 {} 项\n",
        today_iso_date(),
        active_count,
        done_count
    ));
    out.push_str("----------------------------------------\n");

    let mut append_items = |heading: &str, items: &[&TodoTask]| {
        if items.is_empty() {
            return;
        }
        if !heading.is_empty() {
            out.push_str(&format!("\n[{heading}]\n"));
        }
        for t in items {
            let mark = if t.completed { "[x]" } else { "[ ]" };
            let mut tags = Vec::new();
            if t.important {
                tags.push("重要".to_string());
            }
            if !t.due_date.is_empty() {
                tags.push(format!("截止 {}", t.due_date));
            }
            if !t.assignee.trim().is_empty() {
                tags.push(format!("跟进人: {}", t.assignee.trim()));
            }
            if t.recurrence != RecurrenceRule::None {
                tags.push(format_recurrence_summary_zh(
                    t.recurrence,
                    t.recurrence_interval,
                    &t.recurrence_weekdays,
                ));
            }
            let suffix = if tags.is_empty() {
                String::new()
            } else {
                format!(" ({})", tags.join(" | "))
            };
            out.push_str(&format!("{mark} {}{suffix}\n", t.title));
            for step in &t.steps {
                let sm = if step.completed { "[x]" } else { "[ ]" };
                out.push_str(&format!("    {sm} {}\n", step.title));
            }
            if !t.note.trim().is_empty() {
                for line in t.note.trim().lines() {
                    out.push_str(&format!("    > {line}\n"));
                }
            }
        }
    };

    let active: Vec<&TodoTask> = tasks.iter().filter(|t| !t.completed).collect();
    let done: Vec<&TodoTask> = tasks.iter().filter(|t| t.completed).collect();
    append_items("进行中", &active);
    append_items("已完成", &done);
    out
}

fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 导出单个清单为高雅可打印/另存 PDF 的自包含 HTML 文档（自带 @media print 样式，零外链依赖）
pub fn export_list_to_printable_html(
    list_title: &str,
    tasks: &[TodoTask],
    accent_hex: &str,
) -> String {
    let safe_accent = if accent_hex.starts_with('#') && accent_hex.len() == 7 {
        accent_hex
    } else {
        "#2563EB"
    };
    let active: Vec<&TodoTask> = tasks.iter().filter(|t| !t.completed).collect();
    let done: Vec<&TodoTask> = tasks.iter().filter(|t| t.completed).collect();
    let title_esc = html_escape(list_title);
    let today = today_iso_date();

    let mut html = String::with_capacity(8192);
    html.push_str(&format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<title>{title_esc} - Tools3000 To Do</title>
<style>
  :root {{ --accent: {safe_accent}; }}
  * {{ box-sizing: border-box; }}
  body {{
    font-family: "Noto Sans SC", "Segoe UI Variable Text", "Microsoft YaHei UI", sans-serif;
    color: #18181B; background: #F8FAFC; margin: 0; padding: 32px;
    line-height: 1.55;
  }}
  .sheet {{
    max-width: 820px; margin: 0 auto; background: #FFFFFF;
    border: 1px solid #E4E4E7; border-radius: 12px; padding: 32px 36px;
    box-shadow: 0 8px 30px rgba(0,0,0,0.04);
  }}
  .header {{
    display: flex; align-items: flex-end; justify-content: space-between;
    border-bottom: 2px solid var(--accent); padding-bottom: 14px; margin-bottom: 22px;
  }}
  .header h1 {{ margin: 0; font-size: 24px; font-weight: 700; color: #09090B; }}
  .meta {{ color: #71717A; font-size: 13px; margin-top: 4px; }}
  .print-btn {{
    background: var(--accent); color: #FFF; border: none; border-radius: 6px;
    padding: 8px 16px; font-size: 13px; font-weight: 600; cursor: pointer;
  }}
  .section-title {{
    font-size: 13px; font-weight: 700; color: #52525B; letter-spacing: 0.02em;
    margin: 20px 0 10px; text-transform: uppercase;
  }}
  .task {{
    display: flex; gap: 12px; padding: 10px 4px;
    border-bottom: 1px solid #F1F5F9; align-items: flex-start;
  }}
  .box {{
    width: 16px; height: 16px; margin-top: 3px; flex-shrink: 0;
    border: 1.8px solid #94A3B8; border-radius: 99px;
    display: inline-flex; align-items: center; justify-content: center;
    font-size: 11px; font-weight: 700; color: #FFF;
  }}
  .box.done {{ background: #10B981; border-color: #10B981; }}
  .body {{ flex: 1; min-width: 0; }}
  .title {{ font-size: 14.5px; font-weight: 600; color: #18181B; }}
  .title.done {{ color: #94A3B8; text-decoration: line-through; font-weight: 500; }}
  .badges {{ display: flex; flex-wrap: wrap; gap: 6px; margin-top: 4px; }}
  .badge {{
    font-size: 11.5px; padding: 1px 7px; border-radius: 4px;
    background: #F4F4F5; color: #3F3F46; border: 1px solid #E4E4E7;
  }}
  .badge.imp {{ background: #FEF3C7; color: #92400E; border-color: #FDE68A; }}
  .steps {{ margin: 6px 0 0 2px; padding-left: 14px; color: #52525B; font-size: 13px; }}
  .steps li.done {{ text-decoration: line-through; color: #A1A1AA; }}
  .note {{
    margin-top: 6px; padding: 6px 10px; background: #F8FAFC;
    border-left: 3px solid #CBD5E1; color: #475569; font-size: 12.5px;
    white-space: pre-wrap;
  }}
  .footer {{
    margin-top: 28px; padding-top: 12px; border-top: 1px solid #E4E4E7;
    font-size: 11.5px; color: #A1A1AA; display: flex; justify-content: space-between;
  }}
  @media print {{
    body {{ background: #FFF; padding: 0; }}
    .sheet {{ border: none; box-shadow: none; padding: 0; max-width: none; }}
    .print-btn {{ display: none; }}
  }}
</style>
</head>
<body>
<div class="sheet">
  <div class="header">
    <div>
      <h1>{title_esc}</h1>
      <div class="meta">打印日期：{today} · 进行中 {} 项 · 已完成 {} 项</div>
    </div>
    <button class="print-btn" onclick="window.print()">打印 / 另存为 PDF</button>
  </div>
"#,
        active.len(),
        done.len()
    ));

    let append_group = |html: &mut String, heading: &str, items: &[&TodoTask]| {
        if items.is_empty() {
            return;
        }
        html.push_str(&format!(
            "  <div class=\"section-title\">{} ({})</div>\n",
            html_escape(heading),
            items.len()
        ));
        for t in items {
            let done_cls = if t.completed { " done" } else { "" };
            let box_mark = if t.completed { "&#10003;" } else { "" };
            html.push_str(&format!(
                "  <div class=\"task\"><div class=\"box{done_cls}\">{box_mark}</div><div class=\"body\">\n"
            ));
            html.push_str(&format!(
                "    <div class=\"title{done_cls}\">{}</div>\n",
                html_escape(&t.title)
            ));
            let mut badges = Vec::new();
            if t.important {
                badges.push("<span class=\"badge imp\">重要</span>".to_string());
            }
            if !t.due_date.is_empty() {
                badges.push(format!(
                    "<span class=\"badge\">截止 {}</span>",
                    html_escape(&t.due_date)
                ));
            }
            if !t.assignee.trim().is_empty() {
                badges.push(format!(
                    "<span class=\"badge\">跟进人: {}</span>",
                    html_escape(t.assignee.trim())
                ));
            }
            if t.recurrence != RecurrenceRule::None {
                badges.push(format!(
                    "<span class=\"badge\">{}</span>",
                    html_escape(&format_recurrence_summary_zh(
                        t.recurrence,
                        t.recurrence_interval,
                        &t.recurrence_weekdays
                    ))
                ));
            }
            if !badges.is_empty() {
                html.push_str("    <div class=\"badges\">");
                html.push_str(&badges.join(""));
                html.push_str("</div>\n");
            }
            if !t.steps.is_empty() {
                html.push_str("    <ul class=\"steps\">\n");
                for st in &t.steps {
                    let scls = if st.completed { " class=\"done\"" } else { "" };
                    html.push_str(&format!("      <li{scls}>{}</li>\n", html_escape(&st.title)));
                }
                html.push_str("    </ul>\n");
            }
            if !t.note.trim().is_empty() {
                html.push_str(&format!(
                    "    <div class=\"note\">{}</div>\n",
                    html_escape(t.note.trim())
                ));
            }
            html.push_str("  </div></div>\n");
        }
    };

    append_group(&mut html, "进行中", &active);
    append_group(&mut html, "已完成", &done);

    html.push_str(
        r#"  <div class="footer">
    <span>Tools3000 To Do</span>
    <span>本地原生待办引擎导出</span>
  </div>
</div>
<script>window.addEventListener('load', function(){ setTimeout(function(){ window.print(); }, 180); });</script>
</body>
</html>
"#,
    );
    html
}

fn map_ms_theme_to_theme_id(raw_theme: &str) -> String {
    let s = raw_theme.trim().to_ascii_lowercase();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with("solid:") || s.starts_with("tint:") || s.starts_with("art:") || s.starts_with("image:") {
        return raw_theme.trim().to_string();
    }
    if s.contains("purple") || s.contains("violet") || s.contains("plum") || s.contains("lavender") {
        "solid:plum".to_string()
    } else if s.contains("pink") || s.contains("magenta") || s.contains("rose") || s.contains("berry") {
        "solid:berry".to_string()
    } else if s.contains("red") || s.contains("coral") || s.contains("orange") {
        "solid:coral".to_string()
    } else if s.contains("green") || s.contains("emerald") || s.contains("forest") {
        "solid:emerald".to_string()
    } else if s.contains("teal") || s.contains("cyan") || s.contains("aqua") || s.contains("ocean") {
        "solid:teal".to_string()
    } else if s.contains("gray") || s.contains("grey") || s.contains("slate") || s.contains("dark") {
        "solid:slate".to_string()
    } else if s.contains("blue") || s.contains("cobalt") || s.contains("sky") {
        "solid:cobalt".to_string()
    } else {
        String::new()
    }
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
        normalize_line_breaks(title).trim().to_ascii_lowercase(),
    )
}

fn pick_list_palette_color(index: usize) -> &'static str {
    const PALETTE: &[&str] = &["blue", "emerald", "amber", "violet", "cyan", "rose"];
    PALETTE[index % PALETTE.len()]
}

fn dedup_nonempty_strings(items: Vec<String>) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for raw in items {
        let clean = raw.trim();
        if clean.is_empty() {
            continue;
        }
        let key = clean.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(clean.to_string());
        }
    }
    out
}

fn commit_parsed_batch(
    store: &mut TodoStore,
    source_label: &str,
    explicit_lists: &[ExplicitListSpec],
    preserve_list_order: bool,
    tasks: Vec<ParsedTask>,
    warnings: Vec<String>,
) -> Result<ImportSummary, String> {
    commit_parsed_batch_with_groups(
        store,
        source_label,
        &[],
        explicit_lists,
        preserve_list_order,
        tasks,
        warnings,
    )
}

fn commit_parsed_batch_with_groups(
    store: &mut TodoStore,
    source_label: &str,
    explicit_groups: &[ExplicitGroupSpec],
    explicit_lists: &[ExplicitListSpec],
    preserve_list_order: bool,
    tasks: Vec<ParsedTask>,
    mut warnings: Vec<String>,
) -> Result<ImportSummary, String> {
    let mut summary = ImportSummary {
        source_label: source_label.to_string(),
        ..Default::default()
    };

    let mut db = store.database().clone();
    let now = now_unix_ms();
    let today = today_iso_date();

    // 先处理显式清单分组（大小写不敏感幂等合并）
    let mut group_name_to_id: HashMap<String, String> = HashMap::new();
    for g in &db.groups {
        group_name_to_id.insert(normalize_list_key(&g.name), g.id.clone());
    }
    for gspec in explicit_groups {
        let gname = gspec.name.trim();
        if gname.is_empty() {
            continue;
        }
        let gkey = normalize_list_key(gname);
        if !group_name_to_id.contains_key(&gkey) {
            let new_group = TodoListGroup {
                id: next_unique_id("grp"),
                name: gname.to_string(),
                position: if gspec.position.is_empty() {
                    now_utc_rfc3339()
                } else {
                    gspec.position.clone()
                },
                collapsed: gspec.collapsed,
                created_at: now,
            };
            let gid = new_group.id.clone();
            db.groups.push(new_group);
            group_name_to_id.insert(gkey, gid);
        }
    }

    // 现有清单名 -> db.lists 下标映射（大小写不敏感）
    let mut list_name_to_idx: HashMap<String, usize> = HashMap::new();
    for (idx, existing) in db.lists.iter().enumerate() {
        list_name_to_idx.insert(normalize_list_key(&existing.name), idx);
    }

    let mut ordered_list_ids: Vec<String> = Vec::new();
    let mut ordered_list_id_set: HashSet<String> = HashSet::new();

    // 先处理显式声明清单（包含空清单、原始 position 与分组归属），确保已存在清单同步更新
    for spec in explicit_lists {
        let trimmed = spec.name.trim();
        if is_default_inbox_list_name(trimmed) {
            continue;
        }
        let resolved_group_id = if spec.group_name.trim().is_empty() {
            String::new()
        } else {
            let gkey = normalize_list_key(&spec.group_name);
            if let Some(gid) = group_name_to_id.get(&gkey) {
                gid.clone()
            } else {
                let new_group = TodoListGroup {
                    id: next_unique_id("grp"),
                    name: spec.group_name.trim().to_string(),
                    position: now_utc_rfc3339(),
                    collapsed: false,
                    created_at: now,
                };
                let gid = new_group.id.clone();
                db.groups.push(new_group);
                group_name_to_id.insert(gkey, gid.clone());
                gid
            }
        };
        let key = normalize_list_key(trimmed);
        let list_id = if let Some(&idx) = list_name_to_idx.get(&key) {
            if !spec.position.is_empty() {
                db.lists[idx].position = spec.position.clone();
            }
            if db.lists[idx].theme_id.is_empty() && !spec.theme_id.is_empty() {
                db.lists[idx].theme_id = spec.theme_id.clone();
            }
            if db.lists[idx].group_id.is_empty() && !resolved_group_id.is_empty() {
                db.lists[idx].group_id = resolved_group_id;
            }
            db.lists[idx].id.clone()
        } else {
            let color = pick_list_palette_color(db.lists.len());
            let new_list = TodoList {
                id: next_unique_id("list"),
                name: trimmed.to_string(),
                color: color.to_string(),
                icon: "list".to_string(),
                created_at: now,
                position: if spec.position.is_empty() {
                    now_utc_rfc3339()
                } else {
                    spec.position.clone()
                },
                theme_id: spec.theme_id.clone(),
                sort_by: TodoSortBy::Default,
                sort_asc: false,
                group_id: resolved_group_id,
                kanban_statuses: default_kanban_statuses(),
            };
            let id = new_list.id.clone();
            let idx = db.lists.len();
            db.lists.push(new_list);
            list_name_to_idx.insert(key, idx);
            summary.lists_imported += 1;
            id
        };
        if ordered_list_id_set.insert(list_id.clone()) {
            ordered_list_ids.push(list_id);
        }
    }

    // 若导入源提供明确清单顺序，原地将匹配到的清单按导入源顺序重排在前，用户自建清单保留原相对顺序在后
    if preserve_list_order && !ordered_list_ids.is_empty() {
        let mut by_id: HashMap<String, TodoList> = db
            .lists
            .iter()
            .cloned()
            .map(|l| (l.id.clone(), l))
            .collect();
        let mut reordered: Vec<TodoList> = Vec::with_capacity(db.lists.len());
        for id in &ordered_list_ids {
            if let Some(list) = by_id.remove(id) {
                reordered.push(list);
            }
        }
        for orig in &db.lists {
            if !ordered_list_id_set.contains(&orig.id) {
                if let Some(list) = by_id.remove(&orig.id) {
                    reordered.push(list);
                }
            }
        }
        db.lists = reordered;
        list_name_to_idx.clear();
        for (idx, existing) in db.lists.iter().enumerate() {
            list_name_to_idx.insert(normalize_list_key(&existing.name), idx);
        }
    }

    // 现有任务幂等去重索引：(list_id, title) -> db.tasks 下标
    let mut existing_task_idx: HashMap<(String, String), usize> = HashMap::new();
    for (idx, t) in db.tasks.iter().enumerate() {
        existing_task_idx
            .entry(normalize_dedup_key(&t.list_id, &t.title))
            .or_insert(idx);
    }

    for parsed in tasks {
        let normalized_title = normalize_line_breaks(&parsed.title);
        let title = normalized_title.trim();
        if title.is_empty() {
            continue;
        }
        let normalized_note = normalize_line_breaks(&parsed.note);
        let target_list_id = {
            let trimmed = parsed.list_name.trim();
            if is_default_inbox_list_name(trimmed) {
                LIST_TASKS.to_string()
            } else {
                let key = normalize_list_key(trimmed);
                if let Some(&idx) = list_name_to_idx.get(&key) {
                    db.lists[idx].id.clone()
                } else {
                    let color = pick_list_palette_color(db.lists.len());
                    let new_list = TodoList {
                        id: next_unique_id("list"),
                        name: trimmed.to_string(),
                        color: color.to_string(),
                        icon: "list".to_string(),
                        created_at: now,
                        position: now_utc_rfc3339(),
                        theme_id: String::new(),
                        sort_by: TodoSortBy::Default,
                        sort_asc: false,
                        group_id: String::new(),
                        kanban_statuses: default_kanban_statuses(),
                    };
                    let id = new_list.id.clone();
                    let idx = db.lists.len();
                    db.lists.push(new_list);
                    list_name_to_idx.insert(key, idx);
                    summary.lists_imported += 1;
                    id
                }
            }
        };

        let dedup_key = normalize_dedup_key(&target_list_id, title);
        if let Some(&idx) = existing_task_idx.get(&dedup_key) {
            // 命中已存在任务：不重复创建，原地同步/补齐关键字段（修复旧导入缺失的顺序、备注、步骤与附件）
            summary.skipped_duplicates += 1;
            let existing = &mut db.tasks[idx];
            let mut changed = false;

            if existing.title != title {
                existing.title = title.to_string();
                changed = true;
            }
            if !parsed.position.is_empty() && existing.position != parsed.position {
                existing.position = parsed.position;
                changed = true;
            }
            if existing.note.trim().is_empty() && !normalized_note.trim().is_empty() {
                existing.note = normalized_note;
                changed = true;
            }

            let clean_steps: Vec<ParsedStep> = parsed
                .steps
                .into_iter()
                .filter(|s| !s.title.trim().is_empty())
                .collect();
            if existing.steps.is_empty() && !clean_steps.is_empty() {
                for step in clean_steps {
                    existing.steps.push(TodoStep {
                        id: next_unique_id("step"),
                        title: step.title.trim().to_string(),
                        completed: step.completed,
                        status: if step.completed { crate::model::StepStatus::Done } else { crate::model::StepStatus::Todo },
                        ..Default::default()
                    });
                    summary.steps_imported += 1;
                }
                changed = true;
            } else if !existing.steps.is_empty() && existing.steps.len() == clean_steps.len() {
                // 若既有步骤与源步骤标题完全同集合但顺序错乱，原地按源顺序修正（保留已完成态与 ID）
                let already_aligned = existing
                    .steps
                    .iter()
                    .zip(clean_steps.iter())
                    .all(|(a, b)| a.title.trim().eq_ignore_ascii_case(b.title.trim()));
                if !already_aligned {
                    let mut pool: Vec<Option<TodoStep>> =
                        existing.steps.iter().cloned().map(Some).collect();
                    let mut reordered = Vec::with_capacity(existing.steps.len());
                    let mut all_matched = true;
                    for want in &clean_steps {
                        let wkey = want.title.trim();
                        if let Some(slot) = pool.iter_mut().find(|item| {
                            item.as_ref()
                                .is_some_and(|s| s.title.trim().eq_ignore_ascii_case(wkey))
                        }) {
                            if let Some(st) = slot.take() {
                                reordered.push(st);
                            }
                        } else {
                            all_matched = false;
                            break;
                        }
                    }
                    if all_matched && reordered.len() == existing.steps.len() {
                        existing.steps = reordered;
                        changed = true;
                    }
                }
            }

            let incoming_attachments = dedup_nonempty_strings(parsed.attachments);
            for att_raw in incoming_attachments {
                let candidate = TodoAttachment::from_legacy_name(next_unique_id("att"), att_raw);
                let cand_key = candidate.dedup_key();
                let exists = existing
                    .attachments
                    .iter()
                    .any(|cur| cur.dedup_key() == cand_key || cur.name.eq_ignore_ascii_case(&candidate.name));
                if !exists {
                    existing.attachments.push(candidate);
                    summary.attachments_imported += 1;
                    changed = true;
                }
            }
            if existing.assignee.trim().is_empty() && !parsed.assignee.trim().is_empty() {
                existing.assignee = parsed.assignee;
                changed = true;
            }

            if existing.due_date.is_empty() && !parsed.due_date.is_empty() {
                existing.due_date = parsed.due_date;
                changed = true;
            }
            if existing.reminder_at.is_empty() && !parsed.reminder_at.is_empty() {
                existing.reminder_at = parsed.reminder_at;
                changed = true;
            }
            if existing.my_day_date.is_empty() && !parsed.my_day_date.is_empty() {
                existing.my_day_date = parsed.my_day_date;
                changed = true;
            }
            if !existing.in_my_day && parsed.in_my_day {
                existing.in_my_day = true;
                if existing.my_day_date.is_empty() {
                    existing.my_day_date = today.clone();
                }
                changed = true;
            }
            if !existing.important && parsed.important {
                existing.important = true;
                changed = true;
            }
            if existing.recurrence == RecurrenceRule::None
                && parsed.recurrence != RecurrenceRule::None
            {
                existing.recurrence = parsed.recurrence;
                changed = true;
            }
            if let Some(ts) = parsed.created_at.filter(|&v| v > 0) {
                if existing.created_at != ts {
                    existing.created_at = ts;
                    changed = true;
                }
            }
            if existing.completed_at.is_none() {
                if let Some(cts) = parsed.completed_at.filter(|&v| v > 0) {
                    existing.completed_at = Some(cts);
                    changed = true;
                }
            }
            if existing.updated_at <= 0 {
                if let Some(uts) = parsed.updated_at.filter(|&v| v > 0) {
                    existing.updated_at = uts;
                    changed = true;
                }
            }
            if existing.attached_path.is_empty() && !parsed.attached_path.is_empty() {
                existing.attached_path = parsed.attached_path;
                changed = true;
            }

            if changed {
                summary.tasks_updated += 1;
            }
            continue;
        }

        // 新任务直接构建完整领域实体，保留全部真实时间戳、排序键、备注、步骤与附件
        let created_at = parsed.created_at.filter(|&v| v > 0).unwrap_or(now);
        let updated_at = parsed.updated_at.filter(|&v| v > 0).unwrap_or(created_at);
        let completed_at = if parsed.completed {
            parsed.completed_at.filter(|&v| v > 0).or(Some(updated_at))
        } else {
            None
        };
        let my_day_date = if !parsed.my_day_date.is_empty() {
            parsed.my_day_date
        } else if parsed.in_my_day {
            today.clone()
        } else {
            String::new()
        };

        let mut steps = Vec::new();
        for step in parsed.steps {
            let st = step.title.trim();
            if st.is_empty() {
                continue;
            }
            steps.push(TodoStep {
                id: next_unique_id("step"),
                title: st.to_string(),
                completed: step.completed,
                status: if step.completed { crate::model::StepStatus::Done } else { crate::model::StepStatus::Todo },
                ..Default::default()
            });
            summary.steps_imported += 1;
        }

        let attachments: Vec<TodoAttachment> = dedup_nonempty_strings(parsed.attachments)
            .into_iter()
            .map(|raw| TodoAttachment::from_legacy_name(next_unique_id("att"), raw))
            .collect();
        summary.attachments_imported += attachments.len();

        let task = TodoTask {
            id: next_unique_id("task"),
            list_id: target_list_id,
            title: title.to_string(),
            note: normalized_note,
            completed: parsed.completed,
            important: parsed.important,
            in_my_day: parsed.in_my_day,
            my_day_date,
            due_date: parsed.due_date,
            reminder_at: parsed.reminder_at,
            reminder_dismissed_at: String::new(),
            recurrence: parsed.recurrence,
            recurrence_interval: parsed.recurrence_interval.max(1),
            recurrence_weekdays: parsed.recurrence_weekdays,
            assignee: parsed.assignee,
            steps,
            tags: extract_hashtags(title),
            attached_path: parsed.attached_path,
            source_app: if parsed.source_app.is_empty() {
                source_label.to_string()
            } else {
                parsed.source_app
            },
            created_at,
            updated_at,
            completed_at,
            position: parsed.position,
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments,
            work_state: if parsed.completed { crate::model::WorkState::Done } else { crate::model::WorkState::Todo },
            ledger: Vec::new(),
            last_report_summary: String::new(),
            last_report_actor: String::new(),
            last_report_at: 0,
        };

        let new_idx = db.tasks.len();
        db.tasks.push(task);
        existing_task_idx.insert(dedup_key, new_idx);
        summary.tasks_imported += 1;
    }

    summary.warnings.append(&mut warnings);
    store.replace_all_and_compact(db)?;
    Ok(summary)
}

// ─────────────────────────────────────────────────────────────────────────────
// 日期 / HTML 备注 / 重复规则标准化工具
// ─────────────────────────────────────────────────────────────────────────────

fn looks_like_html_markup(s: &str) -> bool {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'<' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if next == b'/' || next.is_ascii_alphabetic() {
                if bytes[i + 2..].contains(&b'>') {
                    return true;
                }
            }
        }
    }
    false
}

fn strip_simple_html(raw: &str) -> String {
    let line_normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = line_normalized.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !looks_like_html_markup(trimmed) {
        return trimmed
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
    }
    let normalized = trimmed
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("<BR/>", "\n")
        .replace("<BR />", "\n")
        .replace("<BR>", "\n")
        .replace("</p>", "\n")
        .replace("</P>", "\n")
        .replace("</div>", "\n")
        .replace("</DIV>", "\n")
        .replace("</li>", "\n")
        .replace("</LI>", "\n");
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
        .replace("&#x27;", "'")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// 将 Microsoft To Do / SQLite / Graph API 中的 ISO-8601 或数值时间戳解析为 Unix 毫秒
fn parse_iso_timestamp_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() || s == "0" || s.eq_ignore_ascii_case("null") || s.eq_ignore_ascii_case("none")
    {
        return None;
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp_millis());
    }

    const NAIVE_FORMATS: &[&str] = &[
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ];
    for fmt in NAIVE_FORMATS {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(ndt.and_utc().timestamp_millis());
        }
    }

    if let Ok(num) = s.parse::<i64>() {
        if num > 0 {
            if (1_000_000_000..=4_102_444_800).contains(&num) {
                return Some(num * 1000);
            } else if (1_000_000_000_000..=4_102_444_800_000).contains(&num) {
                return Some(num);
            } else if (126_000_000_000_000_000..=158_000_000_000_000_000).contains(&num) {
                return Some((num / 10_000) - 11_644_473_600_000);
            } else if (630_000_000_000_000_000..=670_000_000_000_000_000).contains(&num) {
                return Some((num / 10_000) - 62_135_596_800_000);
            }
        }
    }

    None
}

fn normalize_reminder_at(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "0" || s.eq_ignore_ascii_case("null") || s.eq_ignore_ascii_case("none")
    {
        return String::new();
    }
    if s.chars().all(|c| c.is_ascii_digit()) {
        if let Some(ms) = parse_iso_timestamp_ms(s) {
            if let Some(dt) = DateTime::from_timestamp_millis(ms) {
                return dt.format("%Y-%m-%dT%H:%M:%SZ").to_string();
            }
        }
        return String::new();
    }
    s.to_string()
}

/// 微软 To Do importance 列语义：非 0 整数（1/2）或 high/true/重要 均视为重要星标
fn parse_ms_importance(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty()
        || matches!(
            s.as_str(),
            "0" | "false" | "normal" | "low" | "none" | "普通" | "低" | "否"
        )
    {
        return false;
    }
    if let Ok(num) = s.parse::<i64>() {
        return num != 0;
    }
    matches!(
        s.as_str(),
        "high" | "true" | "yes" | "y" | "important" | "高" | "重要" | "是"
    )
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
    } else if s.contains("yearly") || s.contains("annual") || s.contains("year") || s.contains("每年") {
        RecurrenceRule::Yearly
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
        .and_then(|v| {
            v.as_str()
                .map(parse_ms_importance)
                .or_else(|| v.as_i64().map(|n| n != 0))
                .or_else(|| v.as_bool())
        })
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
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            item.get("original_body_content")
                .or_else(|| item.get("originalBodyContent"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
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

    let reminder_raw = item
        .get("reminderDateTime")
        .and_then(|d| d.get("dateTime").and_then(Value::as_str).or_else(|| d.as_str()))
        .or_else(|| item.get("reminder_at").and_then(Value::as_str))
        .unwrap_or("");
    let reminder_at = normalize_reminder_at(reminder_raw);

    let today = today_iso_date();
    let my_day_date = item
        .get("committedDate")
        .or_else(|| item.get("committed_date"))
        .or_else(|| item.get("committedDay"))
        .or_else(|| item.get("my_day_date"))
        .and_then(Value::as_str)
        .map(normalize_loose_date)
        .unwrap_or_default();
    let in_my_day = item
        .get("inMyDay")
        .or_else(|| item.get("in_my_day"))
        .or_else(|| item.get("isInMyDay"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| !my_day_date.is_empty() && my_day_date == today);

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
                    position: c
                        .get("position")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                });
            }
        }
    }

    let mut attachments = Vec::new();
    if let Some(att_arr) = item
        .get("attachments")
        .or_else(|| item.get("linkedResources"))
        .and_then(Value::as_array)
    {
        for a in att_arr {
            if let Some(name) = a.as_str().or_else(|| {
                a.get("displayName")
                    .or_else(|| a.get("display_name"))
                    .or_else(|| a.get("name"))
                    .and_then(Value::as_str)
            }) {
                let clean = name.trim();
                if !clean.is_empty() {
                    attachments.push(clean.to_string());
                }
            }
        }
    }

    let position = item
        .get("position")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let created_at = item
        .get("createdDateTime")
        .or_else(|| item.get("created_datetime"))
        .and_then(Value::as_str)
        .and_then(parse_iso_timestamp_ms)
        .or_else(|| item.get("created_at").and_then(Value::as_i64));
    let updated_at = item
        .get("lastModifiedDateTime")
        .or_else(|| item.get("last_modified_date_time"))
        .and_then(Value::as_str)
        .and_then(parse_iso_timestamp_ms)
        .or_else(|| item.get("updated_at").and_then(Value::as_i64));
    let completed_at = item
        .get("completedDateTime")
        .and_then(|d| d.get("dateTime").and_then(Value::as_str).or_else(|| d.as_str()))
        .or_else(|| item.get("completed_datetime").and_then(Value::as_str))
        .and_then(parse_iso_timestamp_ms)
        .or_else(|| item.get("completed_at").and_then(Value::as_i64));

    Some(ParsedTask {
        list_name,
        title: title.to_string(),
        note,
        completed,
        important,
        in_my_day,
        my_day_date,
        due_date,
        reminder_at,
        recurrence,
        recurrence_interval: item
            .get("recurrence_interval")
            .and_then(Value::as_u64)
            .map(|n| (n as u32).max(1))
            .unwrap_or(1),
        recurrence_weekdays: Vec::new(),
        assignee: item
            .get("assignee")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        steps,
        attached_path: item
            .get("attached_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        attachments,
        position,
        created_at,
        updated_at,
        completed_at,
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
            let grp_id_to_name: HashMap<String, String> = parsed
                .groups
                .iter()
                .map(|g| (g.id.clone(), g.name.clone()))
                .collect();
            let explicit_groups: Vec<ExplicitGroupSpec> = parsed
                .groups
                .iter()
                .map(|g| ExplicitGroupSpec {
                    name: g.name.clone(),
                    position: g.position.clone(),
                    collapsed: g.collapsed,
                })
                .collect();
            let explicit_lists: Vec<ExplicitListSpec> = parsed
                .lists
                .iter()
                .map(|l| ExplicitListSpec {
                    name: l.name.clone(),
                    position: l.position.clone(),
                    theme_id: l.theme_id.clone(),
                    group_name: grp_id_to_name.get(&l.group_id).cloned().unwrap_or_default(),
                })
                .collect();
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
                    my_day_date: t.my_day_date,
                    due_date: t.due_date,
                    reminder_at: t.reminder_at,
                    recurrence: t.recurrence,
                    recurrence_interval: t.recurrence_interval.max(1),
                    recurrence_weekdays: t.recurrence_weekdays,
                    assignee: t.assignee,
                    steps: t
                        .steps
                        .into_iter()
                        .map(|s| ParsedStep {
                            title: s.title,
                            completed: s.completed,
                            position: String::new(),
                        })
                        .collect(),
                    attached_path: t.attached_path,
                    attachments: t
                        .attachments
                        .into_iter()
                        .map(|a| if !a.path.is_empty() { a.path } else { a.name })
                        .collect(),
                    position: t.position,
                    created_at: if t.created_at > 0 { Some(t.created_at) } else { None },
                    updated_at: if t.updated_at > 0 { Some(t.updated_at) } else { None },
                    completed_at: t.completed_at,
                    source_app: if t.source_app.is_empty() {
                        "Tools3000 Backup".to_string()
                    } else {
                        t.source_app
                    },
                })
                .collect();
            return commit_parsed_batch_with_groups(
                store,
                "Tools3000 JSON Backup",
                &explicit_groups,
                &explicit_lists,
                true,
                tasks,
                Vec::new(),
            );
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
        let mut explicit_lists = Vec::new();
        let mut tasks = Vec::new();
        for list_obj in lists_arr {
            let lname = list_obj
                .get("displayName")
                .or_else(|| list_obj.get("name"))
                .or_else(|| list_obj.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let lpos = list_obj
                .get("position")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let ltheme = list_obj
                .get("theme_id")
                .or_else(|| list_obj.get("theme"))
                .or_else(|| list_obj.get("themeColor"))
                .and_then(Value::as_str)
                .map(map_ms_theme_to_theme_id)
                .unwrap_or_default();
            if !lname.is_empty() && !is_default_inbox_list_name(lname) {
                explicit_lists.push(ExplicitListSpec {
                    name: lname.to_string(),
                    position: lpos,
                    theme_id: ltheme,
                    group_name: String::new(),
                });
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
        return commit_parsed_batch(
            store,
            "Microsoft To Do JSON",
            &explicit_lists,
            true,
            tasks,
            Vec::new(),
        );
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
    commit_parsed_batch(store, "Microsoft To Do JSON", &[], false, tasks, Vec::new())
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
                        position: String::new(),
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
            source_app: "Microsoft To Do / Outlook CSV".to_string(),
            ..Default::default()
        });
    }

    commit_parsed_batch(store, "Microsoft To Do CSV", &[], false, tasks, Vec::new())
}

// ─────────────────────────────────────────────────────────────────────────────
// 通路 4：Markdown 清单无损导入（100% 闭环 export_to_markdown）
// ─────────────────────────────────────────────────────────────────────────────

pub fn import_from_markdown_str(store: &mut TodoStore, raw_md: &str) -> Result<ImportSummary, String> {
    let clean = raw_md.trim_start_matches('\u{feff}');
    let mut current_list = String::new();
    let mut explicit_lists: Vec<ExplicitListSpec> = Vec::new();
    let mut tasks: Vec<ParsedTask> = Vec::new();

    for line in clean.lines() {
        let trimmed_end = line.trim_end();
        let indent = trimmed_end.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let trimmed = trimmed_end.trim();

        if let Some(heading) = trimmed.strip_prefix("## ") {
            let name = heading.trim().to_string();
            if !name.is_empty() && !is_default_inbox_list_name(&name) {
                explicit_lists.push(ExplicitListSpec {
                    name: name.clone(),
                    position: String::new(),
                    theme_id: String::new(),
                    group_name: String::new(),
                });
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
                        position: String::new(),
                    });
                    continue;
                }
            } else if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
                if let Some(last) = tasks.last_mut() {
                    last.steps.push(ParsedStep {
                        title: rest.trim().to_string(),
                        completed: false,
                        position: String::new(),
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
                    completed,
                    important,
                    due_date,
                    source_app: "Markdown Checklist".to_string(),
                    ..Default::default()
                });
            }
        }
    }

    if tasks.is_empty() {
        return Err("markdown_no_tasks_found".to_string());
    }
    commit_parsed_batch(
        store,
        "Markdown Checklist",
        &explicit_lists,
        !explicit_lists.is_empty(),
        tasks,
        Vec::new(),
    )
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
        //    使用进程内单调递增原子序号防止同进程多线程在同一毫秒并发导入时发生快照目录碰撞
        let snap_seq = NEXT_SQLITE_SNAPSHOT_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_dir = std::env::temp_dir().join(format!(
            "tools3000_mstodo_import_{}_{}_{}",
            std::process::id(),
            crate::model::now_unix_ms(),
            snap_seq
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

        let group_table = pick_table(
            &["task_folder_groups", "folder_groups", "list_groups"],
            &["name", "display_name", "title"],
            &[],
        );
        let mut excluded: Vec<&str> = Vec::new();
        if let Some((ref t, _)) = group_table {
            excluded.push(t.as_str());
        }

        let list_table = pick_table(
            &["task_folders", "task_lists", "lists", "folders", "tasklists"],
            &["name", "display_name", "title", "subject"],
            &excluded,
        );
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
        if let Some((ref t, _)) = task_table {
            excluded.push(t.as_str());
        }

        let linked_table = pick_table(
            &["linked_entities", "attachments", "task_attachments"],
            &["display_name", "name", "file_name", "title"],
            &excluded,
        );

        let mut warnings = Vec::new();
        let Some((task_table_name, _)) = task_table else {
            return Err("microsoft_todo_tasks_table_not_found".to_string());
        };

        // 3.5 解析清单分组表（task_folder_groups），按 position DESC 还原原始组顺序与折叠状态
        let mut group_id_to_name: HashMap<String, String> = HashMap::new();
        let mut raw_groups: Vec<(usize, String, String, bool)> = Vec::new();
        if let Some((ref gt_name, _)) = group_table {
            let sql = format!("SELECT * FROM {}", quote_sqlite_ident(gt_name));
            if let Ok((cols, rows)) = conn.query_rows(&sql) {
                let col_id = find_col_idx(&cols, &["local_id", "id", "server_id", "group_id"]);
                let col_alt_id = find_col_idx(&cols, &["server_id", "id", "local_id"]);
                let col_name = find_col_idx(&cols, &["name", "display_name", "title"]);
                let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);
                let col_pos = find_col_idx(&cols, &["position", "order_date_time", "order_index"]);
                let col_expanded = find_col_idx(&cols, &["is_expanded", "expanded"]);
                let col_collapsed = find_col_idx(&cols, &["is_collapsed", "collapsed"]);

                for (orig_idx, row) in rows.into_iter().enumerate() {
                    if let Some(di) = col_del {
                        if parse_bool_loose(row.get(di).map(String::as_str).unwrap_or("")) {
                            continue;
                        }
                    }
                    let gname = col_name
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim();
                    if gname.is_empty() {
                        continue;
                    }
                    let pos = col_pos
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let collapsed = if let Some(ci) = col_collapsed {
                        parse_bool_loose(row.get(ci).map(String::as_str).unwrap_or(""))
                    } else if let Some(ei) = col_expanded {
                        let raw_e = row.get(ei).map(String::as_str).unwrap_or("").trim();
                        !raw_e.is_empty() && !parse_bool_loose(raw_e)
                    } else {
                        false
                    };
                    raw_groups.push((orig_idx, gname.to_string(), pos, collapsed));
                    if let Some(id_val) = col_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                        group_id_to_name.insert(id_val.clone(), gname.to_string());
                    }
                    if let Some(alt_val) = col_alt_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                        group_id_to_name.insert(alt_val.clone(), gname.to_string());
                    }
                }
            }
        }
        raw_groups.sort_by(|a, b| {
            a.2.is_empty()
                .cmp(&b.2.is_empty())
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        let explicit_groups: Vec<ExplicitGroupSpec> = raw_groups
            .into_iter()
            .map(|(_, name, position, collapsed)| ExplicitGroupSpec {
                name,
                position,
                collapsed,
            })
            .collect();

        // 4. 解析清单表（按 Microsoft To Do position DESC 还原 100% 原始目录顺序，未设 position 排最后）
        let mut folder_id_to_name: HashMap<String, String> = HashMap::new();
        let mut folder_id_to_sort_asc: HashMap<String, bool> = HashMap::new();
        let mut raw_folders: Vec<(usize, String, String, String, String)> = Vec::new();
        if let Some((ref lt_name, _)) = list_table {
            let sql = format!("SELECT * FROM {}", quote_sqlite_ident(lt_name));
            if let Ok((cols, rows)) = conn.query_rows(&sql) {
                let col_id = find_col_idx(&cols, &["local_id", "id", "server_id", "list_id", "folder_id"]);
                let col_alt_id = find_col_idx(&cols, &["server_id", "id", "local_id"]);
                let col_name = find_col_idx(&cols, &["name", "display_name", "title", "subject"]);
                let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);
                let col_wellknown = find_col_idx(&cols, &["wellknown_list_name", "wellknown_name", "is_default"]);
                let col_pos = find_col_idx(&cols, &["position", "order_date_time", "order_index"]);
                let col_sort_dir = find_col_idx(&cols, &["sorting_direction", "sort_direction"]);
                let col_theme = find_col_idx(&cols, &["theme_color", "theme_background", "theme", "color"]);
                let col_group = find_col_idx(
                    &cols,
                    &[
                        "parent_folder_group_local_id",
                        "folder_group_local_id",
                        "parent_folder_group_id",
                        "folder_group_id",
                        "group_local_id",
                        "group_id",
                    ],
                );

                for (orig_idx, row) in rows.into_iter().enumerate() {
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
                    let pos = col_pos
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let theme_id = col_theme
                        .and_then(|i| row.get(i))
                        .map(|s| map_ms_theme_to_theme_id(s))
                        .unwrap_or_default();
                    let group_name = col_group
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .map(str::trim)
                        .and_then(|gid| group_id_to_name.get(gid))
                        .cloned()
                        .unwrap_or_default();
                    let sort_asc = col_sort_dir
                        .and_then(|i| row.get(i))
                        .map(String::as_str)
                        .map(|s| {
                            let low = s.trim().to_ascii_lowercase();
                            low == "ascending" || low == "asc"
                        })
                        .unwrap_or(false);
                    let mapped_name = if wk == "defaultlist" || wk == "1" || wk == "true" {
                        String::new()
                    } else {
                        raw_folders.push((orig_idx, raw_name.to_string(), pos, theme_id, group_name));
                        raw_name.to_string()
                    };
                    if let Some(id_val) = col_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                        folder_id_to_name.insert(id_val.clone(), mapped_name.clone());
                        folder_id_to_sort_asc.insert(id_val.clone(), sort_asc);
                    }
                    if let Some(alt_val) = col_alt_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                        folder_id_to_name.insert(alt_val.clone(), mapped_name);
                        folder_id_to_sort_asc.insert(alt_val.clone(), sort_asc);
                    }
                }
            }
        }
        raw_folders.sort_by(|a, b| {
            a.2.is_empty()
                .cmp(&b.2.is_empty())
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        let explicit_lists: Vec<ExplicitListSpec> = raw_folders
            .into_iter()
            .map(|(_, name, position, theme_id, group_name)| ExplicitListSpec {
                name,
                position,
                theme_id,
                group_name,
            })
            .collect();

        // 5. 解析子步骤表（按外键分组并按 steps.position ASC 排序，空 position 排后）
        let mut raw_steps_by_task: HashMap<String, Vec<(usize, ParsedStep)>> = HashMap::new();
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
                let col_pos = find_col_idx(&cols, &["position", "order_index", "created_datetime"]);

                if let (Some(pi), Some(ti)) = (col_parent, col_title) {
                    for (orig_idx, row) in rows.into_iter().enumerate() {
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
                        let pos = col_pos
                            .and_then(|i| row.get(i))
                            .map(String::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        raw_steps_by_task
                            .entry(parent_id.to_string())
                            .or_default()
                            .push((
                                orig_idx,
                                ParsedStep {
                                    title: st_title.to_string(),
                                    completed: done,
                                    position: pos,
                                },
                            ));
                    }
                }
            }
        }
        let mut steps_by_task: HashMap<String, Vec<ParsedStep>> =
            HashMap::with_capacity(raw_steps_by_task.len());
        for (task_key, mut items) in raw_steps_by_task {
            items.sort_by(|a, b| {
                a.1.position
                    .is_empty()
                    .cmp(&b.1.position.is_empty())
                    .then_with(|| a.1.position.cmp(&b.1.position))
                    .then_with(|| a.0.cmp(&b.0))
            });
            steps_by_task.insert(task_key, items.into_iter().map(|(_, s)| s).collect());
        }

        // 5.5 解析任务附件表 (linked_entities)
        let mut attachments_by_task: HashMap<String, Vec<String>> = HashMap::new();
        if let Some((ref le_name, _)) = linked_table {
            let sql = format!("SELECT * FROM {}", quote_sqlite_ident(le_name));
            if let Ok((cols, rows)) = conn.query_rows(&sql) {
                let col_parent = find_col_idx(
                    &cols,
                    &["task_local_id", "task_id", "parent_id", "task_server_id"],
                );
                let col_name = find_col_idx(&cols, &["display_name", "name", "file_name", "title"]);
                let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);
                if let (Some(pi), Some(ni)) = (col_parent, col_name) {
                    for row in rows {
                        if let Some(di) = col_del {
                            if parse_bool_loose(row.get(di).map(String::as_str).unwrap_or("")) {
                                continue;
                            }
                        }
                        let parent_id = row.get(pi).map(String::as_str).unwrap_or("").trim();
                        let display_name = row.get(ni).map(String::as_str).unwrap_or("").trim();
                        if parent_id.is_empty() || display_name.is_empty() {
                            continue;
                        }
                        let entry = attachments_by_task.entry(parent_id.to_string()).or_default();
                        if !entry.iter().any(|x| x.eq_ignore_ascii_case(display_name)) {
                            entry.push(display_name.to_string());
                        }
                    }
                }
            }
        }

        // 6. 解析任务主表（补齐 original_body_content、committed_date、真实时间戳、position 与附件）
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
        let col_note_primary = find_col_idx(&cols, &["body_content", "note", "notes", "body"]);
        let col_note_original = find_col_idx(&cols, &["original_body_content", "body_preview"]);
        let col_done = find_col_idx(&cols, &["completed", "is_completed", "status"]);
        let col_imp = find_col_idx(&cols, &["importance", "is_important", "starred", "priority"]);
        let col_due = find_col_idx(&cols, &["due_date", "due_datetime", "due_date_time", "due"]);
        let col_my_day = find_col_idx(
            &cols,
            &["committed_date", "committed_day", "is_in_my_day", "my_day_date"],
        );
        let col_recur = find_col_idx(&cols, &["recurrence_type", "recurrence"]);
        let col_del = find_col_idx(&cols, &["deleted", "is_deleted"]);
        let col_pos = find_col_idx(&cols, &["position", "order_date_time"]);
        let col_created = find_col_idx(
            &cols,
            &["created_datetime", "created_date_time", "created_at", "creation_time"],
        );
        let col_completed_at = find_col_idx(
            &cols,
            &["completed_datetime", "completed_date_time", "completed_at"],
        );
        let col_reminder = find_col_idx(
            &cols,
            &["reminder_datetime", "reminder_date_time", "reminder_at"],
        );
        let col_updated = find_col_idx(
            &cols,
            &["last_modified_date_time", "last_modified_datetime", "updated_at"],
        );

        let Some(ti) = col_title else {
            return Err("microsoft_todo_title_column_missing".to_string());
        };

        let today = today_iso_date();
        let mut indexed_tasks: Vec<(usize, String, bool, ParsedTask)> = Vec::new();
        for (orig_idx, row) in rows.into_iter().enumerate() {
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
            let sort_asc = folder_id_to_sort_asc
                .get(folder_key)
                .copied()
                .unwrap_or(false);

            let completed = col_done
                .and_then(|i| row.get(i))
                .map(|v| parse_bool_loose(v))
                .unwrap_or(false);
            let important = col_imp
                .and_then(|i| row.get(i))
                .map(|v| parse_ms_importance(v))
                .unwrap_or(false);

            // 优先取 body_content，若为空回退至 original_body_content，再做 HTML 与 \r\n 清洗
            let raw_note_primary = col_note_primary
                .and_then(|i| row.get(i))
                .map(String::as_str)
                .unwrap_or("");
            let raw_note = if !raw_note_primary.trim().is_empty() {
                raw_note_primary
            } else {
                col_note_original
                    .and_then(|i| row.get(i))
                    .map(String::as_str)
                    .unwrap_or("")
            };
            let note = strip_simple_html(raw_note);

            let due_date = col_due
                .and_then(|i| row.get(i))
                .map(|v| normalize_loose_date(v))
                .unwrap_or_default();

            let (in_my_day, my_day_date) = col_my_day
                .and_then(|i| row.get(i))
                .map(|v| {
                    let norm_d = normalize_loose_date(v);
                    if !norm_d.is_empty() {
                        (norm_d == today, norm_d)
                    } else if parse_bool_loose(v) {
                        (true, today.clone())
                    } else {
                        (false, String::new())
                    }
                })
                .unwrap_or((false, String::new()));

            let recurrence = col_recur
                .and_then(|i| row.get(i))
                .map(|v| parse_recurrence_str(v))
                .unwrap_or(RecurrenceRule::None);
            let position = col_pos
                .and_then(|i| row.get(i))
                .map(String::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let created_at = col_created
                .and_then(|i| row.get(i))
                .and_then(|v| parse_iso_timestamp_ms(v));
            let completed_at = col_completed_at
                .and_then(|i| row.get(i))
                .and_then(|v| parse_iso_timestamp_ms(v));
            let reminder_at = col_reminder
                .and_then(|i| row.get(i))
                .map(|v| normalize_reminder_at(v))
                .unwrap_or_default();
            let updated_at = col_updated
                .and_then(|i| row.get(i))
                .and_then(|v| parse_iso_timestamp_ms(v));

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

            let mut attachments = Vec::new();
            if let Some(tid) = col_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                if let Some(atts) = attachments_by_task.remove(tid) {
                    attachments.extend(atts);
                }
            }
            if attachments.is_empty() {
                if let Some(tid) = col_alt_id.and_then(|i| row.get(i)).filter(|s| !s.is_empty()) {
                    if let Some(atts) = attachments_by_task.remove(tid) {
                        attachments.extend(atts);
                    }
                }
            }

            indexed_tasks.push((
                orig_idx,
                folder_key.to_string(),
                sort_asc,
                ParsedTask {
                    list_name,
                    title: title.to_string(),
                    note,
                    completed,
                    important,
                    in_my_day,
                    my_day_date,
                    due_date,
                    reminder_at,
                    recurrence,
                    recurrence_interval: 1,
                    recurrence_weekdays: Vec::new(),
                    assignee: String::new(),
                    steps,
                    attached_path: String::new(),
                    attachments,
                    position,
                    created_at,
                    updated_at,
                    completed_at,
                    source_app: "Microsoft To Do Local".to_string(),
                },
            ));
        }

        // 按所属清单分组及各自的 sorting_direction（默认 DESC，显式 ASCENDING 时 ASC）排序
        let list_rank: HashMap<String, usize> = explicit_lists
            .iter()
            .enumerate()
            .map(|(i, spec)| (normalize_list_key(&spec.name), i))
            .collect();
        indexed_tasks.sort_by(|a, b| {
            let ra = list_rank
                .get(&normalize_list_key(&a.3.list_name))
                .copied()
                .unwrap_or(usize::MAX);
            let rb = list_rank
                .get(&normalize_list_key(&b.3.list_name))
                .copied()
                .unwrap_or(usize::MAX);
            ra.cmp(&rb)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.3.position.is_empty().cmp(&b.3.position.is_empty()))
                .then_with(|| {
                    if a.2 {
                        a.3.position.cmp(&b.3.position)
                    } else {
                        b.3.position.cmp(&a.3.position)
                    }
                })
                .then_with(|| a.0.cmp(&b.0))
        });
        let parsed_tasks: Vec<ParsedTask> = indexed_tasks.into_iter().map(|(_, _, _, t)| t).collect();

        if parsed_tasks.is_empty() {
            warnings.push(format!(
                "sqlite_table_empty:{task_table_name}"
            ));
        }

        commit_parsed_batch_with_groups(
            store,
            "Microsoft To Do (本机数据库)",
            &explicit_groups,
            &explicit_lists,
            true,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LIST_ALL, LIST_PLANNED};
    use crate::store::QuickAddParams;

    fn temp_import_dir(tag: &str) -> PathBuf {
        let seq = NEXT_SQLITE_SNAPSHOT_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_ie_{tag}_{}_{}_{}",
            std::process::id(),
            now_unix_ms(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir temp test dir");
        dir
    }

    #[cfg(windows)]
    fn build_realistic_ms_todo_db(path: &Path, today: &str) -> Result<(), String> {
        let sqlite = win_sqlite_bridge::DynSqlite::load()?;
        let conn = sqlite.open_readwrite_create(path)?;
        let sql = format!(
            r#"
            CREATE TABLE task_folders (
                local_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                wellknown_list_name TEXT,
                position TEXT,
                sorting_order TEXT DEFAULT 'STORED_POSITION',
                sorting_direction TEXT DEFAULT 'DESCENDING',
                deleted INTEGER DEFAULT 0
            );
            CREATE TABLE tasks (
                local_id TEXT PRIMARY KEY,
                task_folder_local_id TEXT,
                subject TEXT NOT NULL,
                body_content TEXT,
                original_body_content TEXT,
                completed INTEGER DEFAULT 0,
                importance INTEGER DEFAULT 0,
                due_date TEXT,
                committed_date TEXT,
                recurrence_type TEXT,
                position TEXT,
                created_datetime TEXT,
                completed_datetime TEXT,
                reminder_datetime TEXT,
                last_modified_date_time TEXT,
                deleted INTEGER DEFAULT 0
            );
            CREATE TABLE steps (
                local_id TEXT PRIMARY KEY,
                task_local_id TEXT NOT NULL,
                subject TEXT NOT NULL,
                completed INTEGER DEFAULT 0,
                position TEXT,
                deleted INTEGER DEFAULT 0
            );
            CREATE TABLE linked_entities (
                local_id TEXT PRIMARY KEY,
                task_local_id TEXT NOT NULL,
                display_name TEXT NOT NULL,
                entity_type TEXT,
                deleted INTEGER DEFAULT 0
            );

            INSERT INTO task_folders VALUES ('f_def', 'Tasks', 'defaultList', '2022-03-01T00:00:00Z', 'STORED_POSITION', 'DESCENDING', 0);
            INSERT INTO task_folders VALUES ('f_untitled', '无标题列表', '', '', 'STORED_POSITION', 'DESCENDING', 0);
            INSERT INTO task_folders VALUES ('f_jm', '江门', '', '2022-03-07T05:50:08Z', 'STORED_POSITION', 'DESCENDING', 0);
            INSERT INTO task_folders VALUES ('f_chen', '陈总', '', '2022-03-09T11:18:50Z', 'STORED_POSITION', 'DESCENDING', 0);
            INSERT INTO task_folders VALUES ('f_ch', '辅助平台', '', '2022-03-08T09:30:00Z', 'STORED_POSITION', 'DESCENDING', 0);

            -- 故意以乱序插入任务：t_low position 最小，t_high position 最大，t_star 重要星标(importance=1)
            INSERT INTO tasks VALUES (
                't_low', 'f_chen', '排在底部的常规任务', '', '底部备注' || char(13) || char(10) || '数量 < 10 且 > 5',
                0, 0, '2026-12-01', '2024-01-15T00:00:00Z', '',
                '2022-04-01T08:00:00Z', '2022-04-01T08:00:00Z', '', '2026-12-01T09:00:00Z', '2022-04-02T08:00:00Z', 0
            );
            INSERT INTO tasks VALUES (
                't_high', 'f_chen', '排在顶部的常规任务', '', '<p>核心说明<br/>第二行</p>',
                0, 0, '2026-12-30', '{today}T00:00:00Z', '',
                '2022-04-05T08:00:00Z', '2022-04-05T08:00:00Z', '', '', '2022-04-05T09:00:00Z', 0
            );
            INSERT INTO tasks VALUES (
                't_star', 'f_chen', '星标置顶任务', '', '星标备注',
                0, 1, '', '', '',
                '2022-04-02T08:00:00Z', '2022-04-02T08:00:00Z', '', '', '2022-04-02T09:00:00Z', 0
            );
            INSERT INTO tasks VALUES (
                't_done_old', 'f_chen', '较早完成任务', '', '',
                1, 0, '', '', '',
                '2022-04-09T08:00:00Z', '2022-04-01T01:00:00Z', '2023-05-01T10:00:00Z', '', '2023-05-01T10:00:00Z', 0
            );
            INSERT INTO tasks VALUES (
                't_done_new', 'f_chen', '较晚完成任务', '', '',
                1, 0, '', '', '',
                '2022-04-01T08:00:00Z', '2022-04-01T02:00:00Z', '2025-08-12T18:30:00Z', '', '2025-08-12T18:30:00Z', 0
            );

            -- 子步骤乱序插入，必须按 position ASC 还原（空 position 排最后）
            INSERT INTO steps VALUES ('st3', 't_high', '第三步', 0, '2022-04-05T08:03:00Z', 0);
            INSERT INTO steps VALUES ('st_empty', 't_high', '无排序尾步', 0, '', 0);
            INSERT INTO steps VALUES ('st1', 't_high', '第一步', 1, '2022-04-05T08:01:00Z', 0);
            INSERT INTO steps VALUES ('st2', 't_high', '第二步', 0, '2022-04-05T08:02:00Z', 0);

            -- 关联附件（包含 1 条已删除行应被忽略）
            INSERT INTO linked_entities VALUES ('att1', 't_high', '禁用SAP_ID.png', 'File', 0);
            INSERT INTO linked_entities VALUES ('att2', 't_high', '关联分录.docx', 'File', 0);
            INSERT INTO linked_entities VALUES ('att_del', 't_high', '已删旧图.jpg', 'File', 1);
            "#
        );
        conn.exec_batch(&sql)
    }

    #[cfg(windows)]
    #[test]
    fn ms_todo_sqlite_restores_exact_folder_task_step_order_and_all_fields() {
        let dir = temp_import_dir("exact_order_and_fields");
        let db_file = dir.join("todosqlite.db");
        let today = today_iso_date();
        build_realistic_ms_todo_db(&db_file, &today).expect("build realistic ms todo db");

        let mut store = TodoStore::open(dir.join("store")).expect("open store");
        let summary = import_from_microsoft_todo_sqlite(&mut store, &db_file).expect("import db");
        assert_eq!(summary.lists_imported, 4);
        assert_eq!(summary.tasks_imported, 5);
        assert_eq!(summary.steps_imported, 4);
        assert_eq!(summary.attachments_imported, 2);
        assert_eq!(summary.skipped_duplicates, 0);

        // 1. 清单严格按 position DESC 排列，无 position 的排最后
        let list_names: Vec<&str> = store
            .database()
            .lists
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(list_names, vec!["陈总", "辅助平台", "江门", "无标题列表"]);

        // 2. 清单内任务严格按：未完成重要置顶 -> position DESC，已完成按 completed_at DESC
        let chen_id = store.database().lists[0].id.clone();
        let tasks = store.query_tasks(&chen_id, "");
        let titles: Vec<&str> = tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "星标置顶任务",
                "排在顶部的常规任务",
                "排在底部的常规任务",
                "较晚完成任务",
                "较早完成任务",
            ]
        );

        // 3. 验证 original_body_content、HTML + \r\n 清洗、committed_date、真实时间戳、步骤顺序、附件
        let t_high = tasks.iter().find(|t| t.title == "排在顶部的常规任务").unwrap();
        assert_eq!(t_high.note, "核心说明\n第二行");
        assert!(t_high.in_my_day);
        assert_eq!(t_high.my_day_date, today);
        assert_eq!(t_high.position, "2022-04-05T08:00:00Z");
        assert_eq!(
            t_high.steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
            vec!["第一步", "第二步", "第三步", "无排序尾步"]
        );
        assert_eq!(
            t_high.attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            vec!["禁用SAP_ID.png", "关联分录.docx"]
        );

        let t_low = tasks.iter().find(|t| t.title == "排在底部的常规任务").unwrap();
        assert_eq!(t_low.note, "底部备注\n数量 < 10 且 > 5");
        assert!(!t_low.important);
        assert!(!t_low.in_my_day);
        assert_eq!(t_low.my_day_date, "2024-01-15");
        assert_eq!(t_low.reminder_at, "2026-12-01T09:00:00Z");
        assert_eq!(
            t_low.created_at,
            parse_iso_timestamp_ms("2022-04-01T08:00:00Z").unwrap()
        );

        let t_star = tasks.iter().find(|t| t.title == "星标置顶任务").unwrap();
        assert!(t_star.important);

        let t_done_new = tasks.iter().find(|t| t.title == "较晚完成任务").unwrap();
        assert_eq!(
            t_done_new.completed_at,
            parse_iso_timestamp_ms("2025-08-12T18:30:00Z")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn reimport_repairs_legacy_out_of_order_lists_tasks_notes_steps_and_attachments_without_duplicates()
    {
        let dir = temp_import_dir("reimport_repair");
        let db_file = dir.join("todosqlite.db");
        let today = today_iso_date();
        build_realistic_ms_todo_db(&db_file, &today).expect("build realistic ms todo db");

        // 模拟用户旧版本乱序导入后的历史数据：目录颠倒、无 position、无备注、无附件、步骤倒序，外加用户自建清单
        let mut store = TodoStore::open(dir.join("store")).expect("open store");
        let _custom_local = store.create_list("我的本地自建清单", "rose", "folder").unwrap();
        let _old_jm = store.create_list("江门", "blue", "list").unwrap();
        let old_chen = store.create_list("陈总", "blue", "list").unwrap();
        let mut legacy_db = store.database().clone();
        for l in &mut legacy_db.lists {
            l.position.clear();
        }
        legacy_db.tasks.push(TodoTask {
            id: next_unique_id("task"),
            list_id: old_chen.id.clone(),
            title: "排在顶部的常规任务".into(),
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
                TodoStep { id: "s_a".into(), title: "无排序尾步".into(), completed: false, ..Default::default() },
                TodoStep { id: "s_b".into(), title: "第三步".into(), completed: false, ..Default::default() },
                TodoStep { id: "s_c".into(), title: "第二步".into(), completed: false, ..Default::default() },
                TodoStep { id: "s_d".into(), title: "第一步".into(), completed: true, ..Default::default() },
            ],
            tags: Vec::new(),
            attached_path: String::new(),
            source_app: "Microsoft To Do Local".into(),
            created_at: 1000,
            updated_at: 1000,
            completed_at: None,
            position: String::new(),
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments: Vec::new(),
            work_state: crate::model::WorkState::Todo,
            ledger: Vec::new(),
            last_report_summary: String::new(),
            last_report_actor: String::new(),
            last_report_at: 0,
        });
        legacy_db.tasks.push(TodoTask {
            id: next_unique_id("task"),
            list_id: old_chen.id.clone(),
            title: "排在底部的常规任务".into(),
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
            source_app: "Microsoft To Do Local".into(),
            created_at: 2000,
            updated_at: 2000,
            completed_at: None,
            position: String::new(),
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments: Vec::new(),
            work_state: crate::model::WorkState::Todo,
            ledger: Vec::new(),
            last_report_summary: String::new(),
            last_report_actor: String::new(),
            last_report_at: 0,
        });
        store.replace_all_and_compact(legacy_db).unwrap();

        // 执行重导修复：原有 2 条任务应原地补齐（0 重复新增），其余 3 条任务新增
        let repaired = import_from_microsoft_todo_sqlite(&mut store, &db_file).expect("repair import");
        assert_eq!(repaired.tasks_imported, 3);
        assert_eq!(repaired.skipped_duplicates, 2);
        assert_eq!(repaired.tasks_updated, 2);
        assert_eq!(repaired.attachments_imported, 2);

        // 目录顺序已原地修正：导入清单按 position DESC 排在前，本地自建清单保序留在后
        let names: Vec<&str> = store.database().lists.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["陈总", "辅助平台", "江门", "无标题列表", "我的本地自建清单"]
        );

        // 原旧任务备注、附件、position、倒序步骤均已被原地修正且无重复任务
        let chen_tasks = store.query_tasks(&old_chen.id, "");
        assert_eq!(chen_tasks.len(), 5);
        assert_eq!(chen_tasks[1].title, "排在顶部的常规任务");
        assert_eq!(chen_tasks[1].note, "核心说明\n第二行");
        assert_eq!(
            chen_tasks[1].attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            vec!["禁用SAP_ID.png", "关联分录.docx"]
        );
        assert_eq!(
            chen_tasks[1].steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
            vec!["第一步", "第二步", "第三步", "无排序尾步"]
        );
        assert_eq!(chen_tasks[2].title, "排在底部的常规任务");
        assert_eq!(chen_tasks[2].note, "底部备注\n数量 < 10 且 > 5");
        assert_eq!(chen_tasks[2].reminder_at, "2026-12-01T09:00:00Z");

        // 第 3 次重导应完全幂等（0 新增、0 更新）
        let third = import_from_microsoft_todo_sqlite(&mut store, &db_file).expect("third import");
        assert_eq!(third.tasks_imported, 0);
        assert_eq!(third.skipped_duplicates, 5);
        assert_eq!(third.tasks_updated, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_tasks_planned_vs_list_ordering_and_total_order_safety() {
        let dir = temp_import_dir("sort_total_order");
        let mut store = TodoStore::open(&dir).expect("open store");
        let list = store.create_list("混合排序测试", "blue", "list").unwrap();
        let _ = store
            .add_task(QuickAddParams {
                title: "A_早截止_低pos".into(),
                list_id: list.id.clone(),
                due_date: "2026-12-01".into(),
                ..Default::default()
            })
            .unwrap();
        let _ = store
            .add_task(QuickAddParams {
                title: "B_晚截止_高pos".into(),
                list_id: list.id.clone(),
                due_date: "2026-12-20".into(),
                ..Default::default()
            })
            .unwrap();
        let _ = store
            .add_task(QuickAddParams {
                title: "C_无pos_高created".into(),
                list_id: list.id.clone(),
                due_date: "2026-12-10".into(),
                ..Default::default()
            })
            .unwrap();

        let mut db = store.database().clone();
        db.tasks[0].position = "2022-01-01T00:00:00Z".into();
        db.tasks[0].created_at = 100;
        db.tasks[1].position = "2025-01-01T00:00:00Z".into();
        db.tasks[1].created_at = 50;
        db.tasks[2].position.clear();
        db.tasks[2].created_at = 999_999;
        store.replace_all_and_compact(db).unwrap();

        // 自定义清单按 position DESC（空 position 排后），不受 due_date 打乱
        let by_list = store.query_tasks(&list.id, "");
        assert_eq!(
            by_list.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            vec!["B_晚截止_高pos", "A_早截止_低pos", "C_无pos_高created"]
        );

        // 已计划视图按 due_date ASC
        let planned = store.query_tasks(LIST_PLANNED, "");
        assert_eq!(
            planned.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            vec!["A_早截止_低pos", "C_无pos_高created", "B_晚截止_高pos"]
        );

        // 搜索视图也能无 panic 稳定返回
        let all = store.query_tasks(LIST_ALL, "pos");
        assert_eq!(all.len(), 3);

        let _ = fs::remove_dir_all(&dir);
    }
}

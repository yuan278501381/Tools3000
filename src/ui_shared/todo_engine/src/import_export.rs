// ─────────────────────────────────────────────────────────────────────────────
// import_export.rs — Microsoft To Do JSON/CSV 无损导入 & Markdown/JSON 备份导出
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{extract_hashtags, now_unix_ms, RecurrenceRule, TodoDatabase, TodoStep, TodoTask, LIST_TASKS};
use crate::store::{QuickAddParams, TodoStore};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub lists_imported: usize,
    pub tasks_imported: usize,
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

/// 智能导入 JSON：同时兼容 Tools3000 原生备份格式 与 Microsoft To Do / Graph API 导出格式
pub fn import_from_json_str(store: &mut TodoStore, raw_json: &str) -> Result<ImportSummary, String> {
    let val: Value = serde_json::from_str(raw_json).map_err(|e| format!("invalid json: {e}"))?;
    let mut summary = ImportSummary::default();

    // 1. 尝试识别 Tools3000 原生 TodoDatabase 备份格式
    if val.get("schema_version").is_some() && val.get("tasks").and_then(Value::as_array).is_some() {
        if let Ok(parsed) = serde_json::from_value::<TodoDatabase>(val.clone()) {
            for l in parsed.lists {
                if !store.database().lists.iter().any(|x| x.name == l.name) {
                    let _ = store.create_list(&l.name, &l.color, &l.icon);
                    summary.lists_imported += 1;
                }
            }
            for t in parsed.tasks {
                let added = store.add_task(QuickAddParams {
                    title: t.title,
                    list_id: t.list_id,
                    note: t.note,
                    important: t.important,
                    in_my_day: t.in_my_day,
                    due_date: t.due_date,
                    attached_path: t.attached_path,
                    source_app: t.source_app,
                })?;
                if t.completed {
                    let _ = store.toggle_completed(&added.id);
                }
                for step in t.steps {
                    if let Ok(Some(updated)) = store.add_step(&added.id, &step.title) {
                        if step.completed {
                            if let Some(last) = updated.steps.last() {
                                let _ = store.toggle_step(&added.id, &last.id);
                            }
                        }
                    }
                }
                summary.tasks_imported += 1;
            }
            return Ok(summary);
        }
    }

    // 2. Microsoft To Do / Graph API 导出格式:
    //    { "value": [ { "title": "...", "importance": "high", "status": "completed",
    //      "body": { "content": "..." }, "dueDateTime": { "dateTime": "2026-12-20T00:00:00" },
    //      "checklistItems": [ { "displayName": "...", "isChecked": true } ] } ] }
    let items_arr = val
        .get("value")
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| "unsupported_todo_json_structure".to_string())?;

    let now = now_unix_ms();
    for item in items_arr {
        let title = item
            .get("title")
            .or_else(|| item.get("subject"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if title.is_empty() {
            continue;
        }
        let important = item
            .get("importance")
            .and_then(Value::as_str)
            .map(|s| s.eq_ignore_ascii_case("high"))
            .unwrap_or(false);
        let completed = item
            .get("status")
            .and_then(Value::as_str)
            .map(|s| s.eq_ignore_ascii_case("completed"))
            .unwrap_or(false);
        let note = item
            .get("body")
            .and_then(|b| b.get("content"))
            .and_then(Value::as_str)
            .or_else(|| item.get("note").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let due_raw = item
            .get("dueDateTime")
            .and_then(|d| d.get("dateTime"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let due_date = if due_raw.len() >= 10 {
            due_raw[..10].to_string()
        } else {
            String::new()
        };

        let mut steps = Vec::new();
        if let Some(checks) = item.get("checklistItems").and_then(Value::as_array) {
            for (idx, c) in checks.iter().enumerate() {
                let st = c.get("displayName").and_then(Value::as_str).unwrap_or("").trim();
                if !st.is_empty() {
                    steps.push(TodoStep {
                        id: format!("imp_step_{now:x}_{idx}"),
                        title: st.to_string(),
                        completed: c.get("isChecked").and_then(Value::as_bool).unwrap_or(false),
                    });
                }
            }
        }

        let created = store.add_task(QuickAddParams {
            title: title.to_string(),
            list_id: LIST_TASKS.to_string(),
            note,
            important,
            in_my_day: false,
            due_date,
            attached_path: String::new(),
            source_app: "Microsoft To Do Import".to_string(),
        })?;
        for step in steps {
            if let Ok(Some(updated)) = store.add_step(&created.id, &step.title) {
                if step.completed {
                    if let Some(last) = updated.steps.last() {
                        let _ = store.toggle_step(&created.id, &last.id);
                    }
                }
            }
        }
        if completed {
            let _ = store.toggle_completed(&created.id);
        }
        let _ = (extract_hashtags(title), RecurrenceRule::None);
        summary.tasks_imported += 1;
    }

    Ok(summary)
}

// ─────────────────────────────────────────────────────────────────────────────
// todo_engine — Tools3000 纯 Rust 待办事务核心引擎（零 C 依赖、WAL 自愈）
// ─────────────────────────────────────────────────────────────────────────────

pub mod import_export;
pub mod model;
pub mod store;

pub use import_export::{export_to_json, export_to_markdown, import_from_json_str, ImportSummary};
pub use model::{
    extract_hashtags, offset_iso_date, today_iso_date, RecurrenceRule, SmartCounts, TodoDatabase,
    TodoList, TodoStep, TodoTask, LIST_ALL, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY,
    LIST_PLANNED, LIST_TASKS,
};
pub use store::{QuickAddParams, TodoStore};

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::fs;

    fn temp_test_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_test_{tag}_{}_{}",
            std::process::id(),
            model::now_unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn wal_persistence_crash_recovery_and_recurrence_rollover_work() {
        let dir = temp_test_dir("wal_recur");
        {
            let mut store = TodoStore::open(&dir).expect("open store");
            let list = store.create_list("Work", "violet", "briefcase").expect("create list");
            let t = store
                .add_task(QuickAddParams {
                    title: "Ship v1.7.0 #release #native".into(),
                    list_id: list.id.clone(),
                    important: true,
                    in_my_day: true,
                    due_date: "2026-12-13".into(),
                    ..Default::default()
                })
                .expect("add task");
            assert_eq!(t.tags, vec!["release", "native"]);
            store
                .update_task_details(&t.id, None, Some("Verify zero WebView2"), None, Some(RecurrenceRule::Daily))
                .expect("update details");
            store.add_step(&t.id, "Run CAT-TIA").expect("add step");

            // 完成重复任务后必须自动生成下一天新任务，且子步骤自动复位为未完成
            store.toggle_completed(&t.id).expect("complete recurring");
            let all = store.query_tasks(LIST_ALL, "");
            assert_eq!(all.len(), 2);
            let next = all.iter().find(|x| !x.completed).expect("next recurring task");
            assert_eq!(next.due_date, "2026-12-14");
            assert_eq!(next.steps.len(), 1);
            assert!(!next.steps[0].completed);
        }

        // 重新打开目录（模拟崩溃后从 WAL 自动重放与压实）
        {
            let store = TodoStore::open(&dir).expect("reopen store");
            assert_eq!(store.database().lists.len(), 1);
            assert_eq!(store.database().tasks.len(), 2);
            let counts = store.smart_counts();
            assert_eq!(counts.completed, 1);
            assert_eq!(counts.important, 1);
            assert_eq!(counts.planned, 1);
            let hits = store.query_tasks(LIST_ALL, "release");
            assert_eq!(hits.len(), 2);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn weekdays_and_monthly_recurrence_dates_are_accurate() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        assert_eq!(
            RecurrenceRule::Weekdays.next_due_date(fri),
            NaiveDate::from_ymd_opt(2026, 12, 14) // Monday
        );
        let jan31 = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        assert_eq!(
            RecurrenceRule::Monthly.next_due_date(jan31),
            NaiveDate::from_ymd_opt(2026, 2, 28) // Clamped cleanly
        );
    }

    #[test]
    fn microsoft_todo_json_import_and_markdown_export_roundtrip() {
        let dir = temp_test_dir("ms_import");
        let mut store = TodoStore::open(&dir).expect("open store");
        let ms_json = r#"{
            "value": [
                {
                    "title": "Migrate from Microsoft To Do",
                    "importance": "high",
                    "status": "notStarted",
                    "body": { "content": "Keep all subtasks intact" },
                    "dueDateTime": { "dateTime": "2026-12-20T00:00:00" },
                    "checklistItems": [
                        { "displayName": "Export JSON", "isChecked": true },
                        { "displayName": "Pin Tools3000_Todo to taskbar", "isChecked": false }
                    ]
                }
            ]
        }"#;
        let summary = import_from_json_str(&mut store, ms_json).expect("import ms todo");
        assert_eq!(summary.tasks_imported, 1);
        let tasks = store.query_tasks(LIST_ALL, "");
        assert_eq!(tasks.len(), 1);
        assert!(tasks[0].important);
        assert_eq!(tasks[0].due_date, "2026-12-20");
        assert_eq!(tasks[0].steps.len(), 2);
        assert!(tasks[0].steps[0].completed);
        assert!(!tasks[0].steps[1].completed);

        let md = export_to_markdown(store.database());
        assert!(md.contains("Migrate from Microsoft To Do"));
        assert!(md.contains("[IMPORTANT]"));
        assert!(md.contains("- [x] Export JSON"));

        let _ = fs::remove_dir_all(&dir);
    }
}

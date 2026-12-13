// ─────────────────────────────────────────────────────────────────────────────
// todo_engine — Tools3000 纯 Rust 待办事务核心引擎（零 C 依赖、WAL 自愈）
// ─────────────────────────────────────────────────────────────────────────────

pub mod import_export;
pub mod model;
pub mod store;

pub use import_export::{
    detect_microsoft_todo_local_dbs, export_to_json, export_to_markdown, import_from_csv_str,
    import_from_file, import_from_json_str, import_from_markdown_str,
    import_from_microsoft_todo_sqlite, DetectedMicrosoftTodoDb, ImportSummary,
};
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
    fn microsoft_todo_json_nested_lists_import_dedup_and_markdown_roundtrip() {
        let dir = temp_test_dir("ms_import_nested");
        let mut store = TodoStore::open(&dir).expect("open store");
        let ms_json = r#"{
            "lists": [
                {
                    "displayName": "Work",
                    "tasks": [
                        {
                            "title": "Migrate from Microsoft To Do",
                            "importance": "high",
                            "status": "notStarted",
                            "body": { "content": "<p>Keep all subtasks intact</p>" },
                            "dueDateTime": { "dateTime": "2026-12-20T00:00:00" },
                            "recurrence": { "pattern": { "type": "weekly", "daysOfWeek": ["monday", "tuesday", "wednesday", "thursday", "friday"] } },
                            "checklistItems": [
                                { "displayName": "Export JSON", "isChecked": true },
                                { "displayName": "Pin Tools3000 to taskbar", "isChecked": false }
                            ]
                        }
                    ]
                }
            ]
        }"#;
        let summary = import_from_json_str(&mut store, ms_json).expect("import ms todo");
        assert_eq!(summary.lists_imported, 1);
        assert_eq!(summary.tasks_imported, 1);
        assert_eq!(summary.steps_imported, 2);
        assert_eq!(summary.skipped_duplicates, 0);

        // 幂等重复导入必须跳过重复项
        let repeat = import_from_json_str(&mut store, ms_json).expect("repeat import");
        assert_eq!(repeat.tasks_imported, 0);
        assert_eq!(repeat.skipped_duplicates, 1);

        let tasks = store.query_tasks(LIST_ALL, "");
        assert_eq!(tasks.len(), 1);
        assert!(tasks[0].important);
        assert_eq!(tasks[0].note, "Keep all subtasks intact");
        assert_eq!(tasks[0].due_date, "2026-12-20");
        assert_eq!(tasks[0].recurrence, RecurrenceRule::Weekdays);
        assert_eq!(tasks[0].steps.len(), 2);
        assert!(tasks[0].steps[0].completed);
        assert!(!tasks[0].steps[1].completed);

        // Markdown 导出 -> 新库导入无损往返
        let md = export_to_markdown(store.database());
        assert!(md.contains("## Work"));
        assert!(md.contains("Migrate from Microsoft To Do"));
        assert!(md.contains("[IMPORTANT]"));
        assert!(md.contains("- [x] Export JSON"));

        let dir2 = temp_test_dir("md_roundtrip");
        let mut store2 = TodoStore::open(&dir2).expect("open store2");
        let md_summary = import_from_markdown_str(&mut store2, &md).expect("import md");
        assert_eq!(md_summary.lists_imported, 1);
        assert_eq!(md_summary.tasks_imported, 1);
        assert_eq!(md_summary.steps_imported, 2);
        let rt_tasks = store2.query_tasks(LIST_ALL, "");
        assert_eq!(rt_tasks[0].due_date, "2026-12-20");
        assert!(rt_tasks[0].important);
        assert_eq!(rt_tasks[0].steps.len(), 2);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
    }

    #[test]
    fn microsoft_todo_outlook_csv_import_handles_bom_quotes_and_zh_headers() {
        let dir = temp_test_dir("csv_import");
        let mut store = TodoStore::open(&dir).expect("open store");
        let csv = "\u{feff}清单,主题,重要性,状态,截止日期,备注,步骤\r\n\
项目推进,\"核对版本清单, 含多屏验证\",高,未完成,2026/12/31,\"第一行\n第二行\",\"[x] 检查托盘;[ ] 检查秒搜\"\r\n\
任务,整理归档文档,普通,已完成,2026-12-10,已归档,\r\n";

        let summary = import_from_csv_str(&mut store, csv).expect("import csv");
        assert_eq!(summary.lists_imported, 1);
        assert_eq!(summary.tasks_imported, 2);
        assert_eq!(summary.steps_imported, 2);

        let all = store.query_tasks(LIST_ALL, "");
        assert_eq!(all.len(), 2);
        let t1 = all.iter().find(|t| t.title.contains("核对版本清单")).expect("t1");
        assert!(t1.important);
        assert!(!t1.completed);
        assert_eq!(t1.due_date, "2026-12-31");
        assert_eq!(t1.note, "第一行\n第二行");
        assert_eq!(t1.steps.len(), 2);
        assert!(t1.steps[0].completed);
        assert!(!t1.steps[1].completed);

        let t2 = all.iter().find(|t| t.title == "整理归档文档").expect("t2");
        assert!(t2.completed);
        assert_eq!(t2.list_id, LIST_TASKS);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn microsoft_todo_local_sqlite_winsqlite3_import_and_dedup_work() {
        let dir = temp_test_dir("sqlite_import");
        fs::create_dir_all(&dir).expect("mkdir");
        let fake_ms_db = dir.join("todosqlite.db");
        import_export::create_mock_microsoft_todo_sqlite(&fake_ms_db).expect("create mock db");

        let mut store = TodoStore::open(dir.join("store")).expect("open store");
        let summary = import_from_file(&mut store, &fake_ms_db).expect("import sqlite via file");
        assert_eq!(summary.lists_imported, 1); // Q4 Sprint (defaultList -> Tasks, deleted ignored)
        assert_eq!(summary.tasks_imported, 2); // t1 + t2 (t3 deleted ignored)
        assert_eq!(summary.steps_imported, 2);
        assert_eq!(summary.skipped_duplicates, 0);

        let tasks = store.query_tasks(LIST_ALL, "");
        let t1 = tasks.iter().find(|t| t.title == "Ship GPUI v1.7").expect("t1");
        assert!(t1.important);
        assert_eq!(t1.due_date, "2026-12-25");
        assert_eq!(t1.note, "Zero WebView2\n100% Native");
        assert_eq!(t1.recurrence, RecurrenceRule::Weekly);
        assert_eq!(t1.steps.len(), 2);
        assert!(t1.steps[0].completed);
        assert!(!t1.steps[1].completed);

        let t2 = tasks.iter().find(|t| t.title == "Buy coffee beans").expect("t2");
        assert!(t2.completed);
        assert_eq!(t2.list_id, LIST_TASKS);

        // 再次导入同一数据库文件必须 100% 幂等去重
        let second = import_from_microsoft_todo_sqlite(&mut store, &fake_ms_db).expect("reimport");
        assert_eq!(second.tasks_imported, 0);
        assert_eq!(second.skipped_duplicates, 2);

        let _ = fs::remove_dir_all(&dir);
    }
}

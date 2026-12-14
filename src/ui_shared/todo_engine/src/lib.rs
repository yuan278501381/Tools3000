// ─────────────────────────────────────────────────────────────────────────────
// todo_engine — Tools3000 纯 Rust 待办事务核心引擎（零 C 依赖、WAL 自愈）
// ─────────────────────────────────────────────────────────────────────────────

pub mod import_export;
pub mod model;
pub mod store;

pub use import_export::{
    detect_microsoft_todo_local_dbs, export_list_to_plain_text, export_list_to_printable_html,
    export_to_json, export_to_markdown, import_from_csv_str, import_from_file,
    import_from_json_str, import_from_markdown_str, import_from_microsoft_todo_sqlite,
    DetectedMicrosoftTodoDb, ImportSummary,
};
pub use model::{
    build_month_calendar, days_in_month, describe_due_date, extract_hashtags,
    format_recurrence_summary_zh, format_reminder_display, format_reminder_local_input,
    now_unix_ms, offset_iso_date, parse_reminder_local_dt, parse_reminder_unix_ms,
    shift_reminder_for_next_due, snooze_reminder_from, suggested_later_today_reminder,
    suggested_next_monday_reminder, today_iso_date, CalendarDayCell, DueUrgency, ListViewPref,
    RecurrenceRule, SmartCounts, TodoAttachment, TodoDatabase, TodoList, TodoSortBy, TodoStep,
    TodoTask, LIST_ALL, LIST_ASSIGNED, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED,
    LIST_TASKS,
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
            let list = store
                .create_list("Work", "violet", "briefcase")
                .expect("create list");
            let t = store
                .add_task(QuickAddParams {
                    title: "Ship v1.7.0 #release #native".into(),
                    list_id: list.id.clone(),
                    important: true,
                    in_my_day: true,
                    due_date: "2026-12-13".into(),
                    reminder_at: "2026-12-13 09:30".into(),
                    ..Default::default()
                })
                .expect("add task");
            assert_eq!(t.tags, vec!["release", "native"]);
            store
                .update_task_details(
                    &t.id,
                    None,
                    Some("Verify zero WebView2"),
                    None,
                    Some(RecurrenceRule::Daily),
                )
                .expect("update details");
            store.add_step(&t.id, "Run CAT-TIA").expect("add step");

            // 完成重复任务后必须自动生成下一天新任务，且子步骤复位、提醒按同 HH:MM 顺延
            store.toggle_completed(&t.id).expect("complete recurring");
            let all = store.query_tasks(LIST_ALL, "");
            assert_eq!(all.len(), 2);
            let next = all
                .iter()
                .find(|x| !x.completed)
                .expect("next recurring task");
            assert_eq!(next.due_date, "2026-12-14");
            assert_eq!(next.reminder_at, "2026-12-14 09:30");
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
    fn weekdays_monthly_yearly_and_custom_recurrence_dates_are_accurate() {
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
        let leap = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(
            RecurrenceRule::Yearly.next_due_date(leap),
            NaiveDate::from_ymd_opt(2025, 2, 28)
        );
        // 每 2 周的周一/周四：2026-12-14 是周一 -> 本周下一个是周四 2026-12-17；周四完成 -> 跳 2 周后的周一 2026-12-28
        let mon = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let next_thu = RecurrenceRule::Weekly
            .next_due_date_with_options(mon, 2, &[1, 4])
            .unwrap();
        assert_eq!(next_thu, NaiveDate::from_ymd_opt(2026, 12, 17).unwrap());
        let next_biweek_mon = RecurrenceRule::Weekly
            .next_due_date_with_options(next_thu, 2, &[1, 4])
            .unwrap();
        assert_eq!(
            next_biweek_mon,
            NaiveDate::from_ymd_opt(2026, 12, 28).unwrap()
        );
    }

    #[test]
    fn list_rename_theme_sort_assignee_attachments_reminders_and_exports_work() {
        let dir = temp_test_dir("v10_features");
        let sample_file = dir.join("spec.txt");
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(&sample_file, b"hello attachment").expect("write file");

        {
            let mut store = TodoStore::open(&dir).expect("open store");
            let list = store.create_list("Old Name", "blue", "list").expect("create list");
            store
                .rename_list(&list.id, "项目 A")
                .expect("rename list");
            store
                .set_view_theme(&list.id, "art:aurora")
                .expect("set list theme");
            store
                .set_view_sort(&list.id, TodoSortBy::Alphabetical, true)
                .expect("set list sort");
            store
                .set_view_theme(LIST_MY_DAY, "solid:cobalt")
                .expect("set smart view theme");

            let t_b = store
                .add_task(QuickAddParams {
                    title: "Beta 任务".into(),
                    list_id: list.id.clone(),
                    due_date: "2026-12-20".into(),
                    ..Default::default()
                })
                .expect("add b");
            let t_a = store
                .add_task(QuickAddParams {
                    title: "Alpha 任务".into(),
                    list_id: list.id.clone(),
                    due_date: "2026-12-10".into(),
                    ..Default::default()
                })
                .expect("add a");

            store
                .set_task_assignee(&t_a.id, "张三")
                .expect("set assignee");
            store
                .set_task_reminder(&t_a.id, "2020-01-01 09:00")
                .expect("set past reminder");
            store
                .add_local_file_attachment(&t_a.id, &sample_file, false)
                .expect("add attachment");

            // 字母升序生效
            let ordered = store.query_tasks(&list.id, "");
            assert_eq!(ordered.len(), 2);
            assert_eq!(ordered[0].title, "Alpha 任务");
            assert_eq!(ordered[1].title, "Beta 任务");

            // 委派跟进智能视图 + 历史跟进人联想
            let assigned = store.query_tasks(LIST_ASSIGNED, "");
            assert_eq!(assigned.len(), 1);
            assert_eq!(assigned[0].assignee, "张三");
            assert_eq!(store.smart_counts().assigned, 1);
            assert_eq!(store.known_assignees(), vec![("张三".to_string(), 1)]);

            // 到点提醒查询与确认消重
            let due_now = store.query_due_reminders(now_unix_ms());
            assert_eq!(due_now.len(), 1);
            assert_eq!(due_now[0].id, t_a.id);
            store
                .mark_reminder_dismissed(&t_a.id, "2020-01-01 09:00")
                .expect("dismiss");
            assert!(store.query_due_reminders(now_unix_ms()).is_empty());

            // 附件删除不会误删本地引用原文件
            let att_id = store.get_task(&t_a.id).unwrap().attachments[0].id.clone();
            store
                .remove_attachment(&t_a.id, &att_id)
                .expect("remove ref att");
            assert!(sample_file.is_file());

            // 导出纯文本与可打印 HTML
            let plain = export_list_to_plain_text("项目 A", &ordered);
            assert!(plain.contains("Alpha 任务"));
            assert!(plain.contains("跟进人: 张三"));
            let html = export_list_to_printable_html("项目 A", &ordered, "#2563EB");
            assert!(html.contains("@media print"));
            assert!(html.contains("项目 A"));

            // 删除列表并保留任务 -> 迁移回收集箱
            store
                .delete_list_with_options(&list.id, false)
                .expect("delete list keep tasks");
            assert!(store.database().lists.is_empty());
            assert_eq!(store.get_task(&t_b.id).unwrap().list_id, LIST_TASKS);
        }

        // 重开验证 WAL 持久化（含 smart view_prefs）
        {
            let store = TodoStore::open(&dir).expect("reopen");
            assert_eq!(store.get_view_theme(LIST_MY_DAY), "solid:cobalt");
            assert_eq!(store.smart_counts().assigned, 1);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_string_attachments_deserialize_seamlessly_and_calendar_builds_42_cells() {
        let legacy_json = r#"{
            "schema_version": 1,
            "lists": [],
            "tasks": [{
                "id": "t1",
                "title": "Legacy",
                "attachments": ["contract.pdf", "C:\\temp\\demo.png"]
            }]
        }"#;
        let db: TodoDatabase = serde_json::from_str(legacy_json).expect("legacy parse");
        assert_eq!(db.tasks[0].attachments.len(), 2);
        assert_eq!(db.tasks[0].attachments[0].name, "contract.pdf");
        assert!(db.tasks[0].attachments[0].path.is_empty());
        assert_eq!(db.tasks[0].attachments[1].name, "demo.png");
        assert_eq!(db.tasks[0].attachments[1].path, "C:\\temp\\demo.png");
        assert!(db.tasks[0].attachments[1].is_image());

        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let cells = build_month_calendar(2026, 12, today);
        assert_eq!(cells.len(), 42);
        assert_eq!(cells.iter().filter(|c| c.is_today).count(), 1);
        let (_, urg) = describe_due_date("2026-12-12", today);
        assert_eq!(urg, DueUrgency::Overdue);
    }

    #[test]
    fn microsoft_todo_json_nested_lists_import_dedup_and_markdown_roundtrip() {
        let dir = temp_test_dir("ms_import_nested");
        let mut store = TodoStore::open(&dir).expect("open store");
        let ms_json = r#"{
            "lists": [
                {
                    "displayName": "Work",
                    "theme": "purple",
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
        assert_eq!(store.database().lists[0].theme_id, "solid:plum");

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

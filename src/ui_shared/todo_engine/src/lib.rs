// ─────────────────────────────────────────────────────────────────────────────
// todo_engine — Tools3000 纯 Rust 待办事务核心引擎（零 C 依赖、WAL 自愈）
// ─────────────────────────────────────────────────────────────────────────────

pub mod import_export;
mod kanban_store;
pub mod ledger;
pub mod model;
pub mod nlp;
pub mod store;

pub use import_export::{
    detect_microsoft_todo_local_dbs, export_list_to_plain_text, export_list_to_printable_html,
    export_to_json, export_to_markdown, import_from_csv_str, import_from_file,
    import_from_json_str, import_from_markdown_str, import_from_microsoft_todo_sqlite,
    DetectedMicrosoftTodoDb, ImportSummary,
};
pub use ledger::{
    attention_priority, recompute_task_rollup, step_ledger_entries, task_needs_attention,
    unresolved_alert_entries, unresolved_error_count, unresolved_pending_count, LedgerReportParams,
};
pub use model::{
    build_month_calendar, compare_sidebar_top_key_desc, compute_between_position_key,
    compute_position_key_before, days_in_month, default_kanban_statuses,
    default_kanban_statuses_with_done_collapsed, describe_due_date, describe_due_date_for_task,
    extract_hashtags, first_kanban_status_id_of_kind, first_open_kanban_status_id,
    format_recurrence_summary_zh, format_reminder_display, format_reminder_local_input,
    normalize_line_breaks, now_unix_ms, offset_iso_date, parse_reminder_local_dt,
    parse_reminder_unix_ms, resolve_effective_status_id, shift_reminder_for_next_due,
    snooze_reminder_from, suggested_later_today_reminder, suggested_next_monday_reminder,
    today_iso_date, CalendarDayCell, DueUrgency, KanbanStatus, KanbanStatusKind, LedgerKind,
    ListViewPref, RecurrenceRule, SmartCounts, StepStatus, TaskLedgerEntry, TodoAttachment,
    TodoDatabase, TodoList, TodoListGroup, TodoSortBy, TodoStep, TodoTask, WorkState,
    KANBAN_STATUS_BACKLOG_ID, KANBAN_STATUS_DONE_ID, KANBAN_STATUS_DOING_ID,
    KANBAN_STATUS_TODO_ID, KANBAN_VIEW_MODE_KANBAN, KANBAN_VIEW_MODE_LIST, LIST_ALL,
    LIST_ASSIGNED, LIST_ATTENTION, LIST_COMPLETED, LIST_GLOBAL_BOARD, LIST_IMPORTANT,
    LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
};
pub use nlp::{
    parse_natural_todo_at, parse_natural_todo_now, NlpChipKind, NlpParseResult, NlpPreviewChip,
};
pub use store::{QuickAddParams, TodoStore};

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_test_dir(tag: &str) -> std::path::PathBuf {
        let seq = NEXT_TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_test_{tag}_{}_{}_{}",
            std::process::id(),
            model::now_unix_ms(),
            seq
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
    fn list_groups_drag_membership_ungroup_and_duplicate_list_persist_cleanly() {
        let dir = temp_test_dir("groups_dup");
        let list_id;
        let grp_id;
        {
            let mut store = TodoStore::open(&dir).expect("open store");
            let g = store.create_group("").expect("default unnamed group");
            assert_eq!(g.name, "未命名的组");
            store.rename_group(&g.id, "客户项目").expect("rename group");
            let l = store.create_list("华东大客户", "blue", "list").expect("create list");
            store.set_view_theme(&l.id, "art:aurora").expect("set theme");
            store
                .add_task(QuickAddParams {
                    title: "方案评审".into(),
                    list_id: l.id.clone(),
                    important: true,
                    ..Default::default()
                })
                .expect("add task");
            assert!(store.assign_list_to_group(&l.id, &g.id).expect("assign"));
            assert_eq!(store.database().lists[0].group_id, g.id);

            let dup = store
                .duplicate_list(&l.id)
                .expect("duplicate")
                .expect("dup list");
            assert_eq!(dup.name, "华东大客户 (副本)");
            assert_eq!(dup.group_id, g.id);
            assert_eq!(dup.theme_id, "art:aurora");
            assert_eq!(store.query_tasks(&dup.id, "").len(), 1);

            assert_eq!(store.toggle_group_collapsed(&g.id).expect("collapse"), Some(true));
            list_id = l.id;
            grp_id = g.id;
        }

        // 重开验证 WAL 恢复 + 解散组绝不删清单与任务
        {
            let mut store = TodoStore::open(&dir).expect("reopen");
            assert_eq!(store.database().groups.len(), 1);
            assert_eq!(store.database().groups[0].name, "客户项目");
            assert!(store.database().groups[0].collapsed);
            assert_eq!(store.database().lists.len(), 2);

            assert!(store.delete_group(&grp_id).expect("ungroup"));
            assert!(store.database().groups.is_empty());
            assert_eq!(store.database().lists.len(), 2);
            assert!(store
                .database()
                .lists
                .iter()
                .find(|l| l.id == list_id)
                .unwrap()
                .group_id
                .is_empty());
            assert_eq!(store.database().tasks.len(), 2);
        }

        let _ = fs::remove_dir_all(&dir);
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

    #[cfg(windows)]
    #[test]
    fn concurrent_same_millisecond_sqlite_imports_never_collide_on_snapshot_dir() {
        // 防回退回归：多线程同毫秒并发调用 import_from_microsoft_todo_sqlite 必须各自独立快照目录，绝不互相覆盖
        let base = temp_test_dir("sqlite_concurrent");
        fs::create_dir_all(&base).expect("mkdir");
        let shared_db = base.join("todosqlite.db");
        import_export::create_mock_microsoft_todo_sqlite(&shared_db).expect("create mock db");

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let mut handles = Vec::new();
        for idx in 0..4 {
            let b = barrier.clone();
            let db = shared_db.clone();
            let store_dir = base.join(format!("store_{idx}"));
            handles.push(std::thread::spawn(move || {
                let mut store = TodoStore::open(&store_dir).expect("open store");
                b.wait();
                let first = import_from_microsoft_todo_sqlite(&mut store, &db).expect("first import");
                assert_eq!(first.tasks_imported, 2);
                assert_eq!(first.skipped_duplicates, 0);
                let second = import_from_microsoft_todo_sqlite(&mut store, &db).expect("reimport");
                assert_eq!(second.tasks_imported, 0);
                assert_eq!(second.skipped_duplicates, 2);
            }));
        }
        for h in handles {
            h.join().expect("worker thread panicked");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn lone_cr_and_unicode_line_separators_normalize_to_lf_on_open_and_edit() {
        let dir = temp_test_dir("lone_cr_norm");
        fs::create_dir_all(&dir).expect("mkdir");
        let legacy_cr_snapshot = r#"{
            "schema_version": 2,
            "lists": [],
            "groups": [],
            "tasks": [{
                "id": "task_cr_1",
                "list_id": "tasks",
                "title": "执行以下SQL:\rUPDATE ODMC\rSET IsUDF = 'Y'\u2028WHERE DmcId = 12",
                "note": "line1\r\nline2\rline3"
            }]
        }"#;
        fs::write(dir.join("todo.db.json"), legacy_cr_snapshot).expect("write legacy cr");

        let mut store = TodoStore::open(&dir).expect("open normalizes cr");
        let task = store.get_task("task_cr_1").expect("task present");
        assert_eq!(
            task.title,
            "执行以下SQL:\nUPDATE ODMC\nSET IsUDF = 'Y'\nWHERE DmcId = 12"
        );
        assert_eq!(task.note, "line1\nline2\nline3");

        // 新建与更新时孤立 \r 同样必须归一化为 \n
        let created = store
            .add_task(QuickAddParams {
                title: "A\rB\r\nC".into(),
                ..Default::default()
            })
            .expect("add task");
        assert_eq!(created.title, "A\nB\nC");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn completed_task_past_due_date_is_archived_never_overdue() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();

        // 未完成任务保留逾期红色语义
        let (lbl_active, urg_active) = describe_due_date_for_task("2025-10-02", today, false);
        assert_eq!(urg_active, DueUrgency::Overdue);
        assert!(lbl_active.contains("逾期"));

        // 已完成跨年任务：静默归档为 YYYY-MM-DD，绝不提示逾期
        let (lbl_done_prev_year, urg_done_prev_year) =
            describe_due_date_for_task("2025-10-02", today, true);
        assert_eq!(urg_done_prev_year, DueUrgency::Archived);
        assert_eq!(lbl_done_prev_year, "2025-10-02");
        assert!(!lbl_done_prev_year.contains("逾期"));

        // 已完成当年任务：静默归档为 M月D日，绝不提示逾期
        let (lbl_done_this_year, urg_done_this_year) =
            describe_due_date_for_task("2026-05-31", today, true);
        assert_eq!(urg_done_this_year, DueUrgency::Archived);
        assert_eq!(lbl_done_this_year, "5月31日");
        assert!(!lbl_done_this_year.contains("逾期"));
    }

    #[test]
    fn backup_snapshot_export_restore_and_disk_reload_roundtrip_work() {
        let dir_src = temp_test_dir("backup_snap_src");
        let dir_dst = temp_test_dir("backup_snap_dst");

        let exported_json = {
            let mut store = TodoStore::open(&dir_src).expect("open src");
            let grp = store.create_group("项目分组").expect("group");
            let lst = store.create_list("Q4 交付", "blue", "list").expect("list");
            store.assign_list_to_group(&lst.id, &grp.id).expect("assign");
            store
                .add_task(QuickAddParams {
                    title: "验证 t3kpack v2 待办快照".into(),
                    list_id: lst.id.clone(),
                    important: true,
                    note: "包含未压实 WAL".into(),
                    ..Default::default()
                })
                .expect("add task");
            store.export_snapshot_json().expect("export json")
        };

        {
            let mut dst = TodoStore::open(&dir_dst).expect("open dst");
            let restored = dst
                .restore_from_snapshot_json(&exported_json)
                .expect("restore json");
            assert_eq!(restored, 1);
            assert_eq!(dst.database().groups.len(), 1);
            assert_eq!(dst.database().lists.len(), 1);
            assert_eq!(dst.database().tasks.len(), 1);
            assert_eq!(dst.database().tasks[0].title, "验证 t3kpack v2 待办快照");

            // 模拟外部进程原子替换了 todo.db.json 并清空 WAL，验证 reload_from_disk 无缝刷新内存态
            let mut external_db = dst.database().clone();
            external_db.tasks[0].title = "外部备份恢复后的最新标题".to_string();
            let raw = serde_json::to_string_pretty(&external_db).unwrap();
            fs::write(dir_dst.join("todo.db.json"), raw).unwrap();
            fs::write(dir_dst.join("todo.wal.jsonl"), b"").unwrap();

            dst.reload_from_disk().expect("reload from disk");
            assert_eq!(dst.database().tasks[0].title, "外部备份恢复后的最新标题");
        }

        let _ = fs::remove_dir_all(&dir_src);
        let _ = fs::remove_dir_all(&dir_dst);
    }

    #[test]
    fn ledger_step_report_rollup_attention_view_and_resolve_persist_across_reopen() {
        let dir = temp_test_dir("ledger_rollup");
        let task_id;
        let entry_err_id;
        {
            let mut store = TodoStore::open(&dir).expect("open store");
            let task = store
                .add_task(QuickAddParams {
                    title: "发版 v1.8 流水线".into(),
                    steps: vec!["跑全量测试".into(), "生成安装包".into()],
                    ..Default::default()
                })
                .expect("add task");
            task_id = task.id.clone();
            let s1 = task.steps[0].id.clone();
            let (after_err, err_entry) = store
                .add_ledger_entry(
                    &task_id,
                    LedgerReportParams {
                        step_id: Some(s1.clone()),
                        kind: LedgerKind::Error,
                        actor: "claude-code".into(),
                        summary: "签名证书服务超时".into(),
                        detail: "timestamp server 504".into(),
                        artifacts: vec!["logs/sign.log".into()],
                        ..Default::default()
                    },
                )
                .expect("report error")
                .expect("task present");
            entry_err_id = err_entry.id.clone();
            assert_eq!(after_err.work_state, WorkState::Blocked);
            assert_eq!(after_err.steps[0].status, StepStatus::Blocked);
            assert_eq!(store.smart_counts().attention, 1);
            assert_eq!(store.query_tasks(LIST_ATTENTION, "").len(), 1);
        }

        {
            let mut store = TodoStore::open(&dir).expect("reopen store");
            assert_eq!(store.smart_counts().attention, 1);
            let t = store.get_task(&task_id).expect("task persisted");
            assert_eq!(t.work_state, WorkState::Blocked);
            assert_eq!(t.ledger.len(), 1);
            assert_eq!(t.ledger[0].artifacts, vec!["logs/sign.log"]);

            let resolved = store
                .resolve_ledger_entry(&task_id, &entry_err_id, "user", Some("改用备用时间戳服务器"))
                .expect("resolve")
                .expect("task");
            assert_eq!(resolved.work_state, WorkState::InProgress);
            assert_eq!(resolved.ledger.len(), 2);
            assert!(resolved.ledger[0].resolved);
            assert_eq!(resolved.ledger[1].kind, LedgerKind::Decision);
            assert_eq!(store.smart_counts().attention, 0);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_view_mode_and_project_global_statuses_persist_independently() {
        let dir = temp_test_dir("kanban_persist");
        let (list_id, task_id, custom_status_id, custom_global_id) = {
            let mut store = TodoStore::open(&dir).expect("open");
            assert_eq!(store.get_view_mode(LIST_GLOBAL_BOARD), "list");
            let list = store.create_list("项目 A", "blue", "list").expect("list");
            assert_eq!(list.kanban_statuses.len(), 4);
            assert_eq!(list.kanban_statuses[0].id, KANBAN_STATUS_BACKLOG_ID);
            assert_eq!(list.kanban_statuses[1].id, KANBAN_STATUS_TODO_ID);
            assert!(list
                .kanban_statuses
                .iter()
                .any(|s| s.id == KANBAN_STATUS_DONE_ID));
            store.set_view_mode(&list.id, "kanban").expect("set mode");
            store
                .set_view_mode(LIST_GLOBAL_BOARD, "kanban")
                .expect("set global mode");
            assert_eq!(store.get_view_mode(&list.id), "kanban");
            assert_eq!(store.get_view_mode(LIST_GLOBAL_BOARD), "kanban");
            assert_eq!(store.get_view_mode("my_day"), "list");

            let t = store
                .add_task(QuickAddParams {
                    title: "任务 A".into(),
                    list_id: list.id.clone(),
                    ..Default::default()
                })
                .expect("add task");
            let st = store
                .add_kanban_status(&list.id, "待评审", Some(KanbanStatusKind::Doing), "amber")
                .expect("add project status");
            let gst = store
                .add_kanban_status(
                    LIST_GLOBAL_BOARD,
                    "已验收",
                    Some(KanbanStatusKind::Doing),
                    "violet",
                )
                .expect("add global status");

            // 项目看板拖拽只修改项目状态，不污染全局状态
            let moved = store
                .set_task_board_status(&t.id, &list.id, &st.id)
                .expect("move project")
                .unwrap();
            assert_eq!(moved.project_status_id, st.id);
            assert_eq!(moved.global_status_id, KANBAN_STATUS_TODO_ID);
            assert!(!moved.completed);

            // 全局看板拖拽到全局完成列 → 联动 completed 并同步项目完成列
            let gdone = store
                .add_kanban_status(
                    LIST_GLOBAL_BOARD,
                    "已验收完成",
                    Some(KanbanStatusKind::Done),
                    "green",
                )
                .expect("add global done");
            let g_moved = store
                .set_task_board_status(&t.id, LIST_GLOBAL_BOARD, &gdone.id)
                .expect("move global done")
                .unwrap();
            assert!(g_moved.completed);
            assert_eq!(g_moved.global_status_id, gdone.id);
            assert_eq!(g_moved.project_status_id, KANBAN_STATUS_DONE_ID);

            // 改回全局自定义进行中列 → 取消完成并同步项目待处理列
            let back = store
                .set_task_board_status(&t.id, LIST_GLOBAL_BOARD, &gst.id)
                .expect("move global doing")
                .unwrap();
            assert!(!back.completed);
            assert_eq!(back.global_status_id, gst.id);
            assert_eq!(back.project_status_id, KANBAN_STATUS_TODO_ID);

            (list.id, t.id, st.id, gst.id)
        };

        {
            let store = TodoStore::open(&dir).expect("reopen");
            assert_eq!(store.get_view_mode(&list_id), "kanban");
            assert_eq!(store.get_view_mode(LIST_GLOBAL_BOARD), "kanban");
            let p_statuses = store.board_statuses(&list_id);
            assert!(p_statuses
                .iter()
                .any(|s| s.id == custom_status_id && s.name == "待评审"));
            let g_statuses = store.board_statuses(LIST_GLOBAL_BOARD);
            assert!(g_statuses
                .iter()
                .any(|s| s.id == custom_global_id && s.name == "已验收"));
            let task = store.get_task(&task_id).expect("task");
            assert_eq!(task.project_status_id, KANBAN_STATUS_TODO_ID);
            assert_eq!(task.global_status_id, custom_global_id);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_done_column_links_with_completed_toggle_both_ways() {
        let dir = temp_test_dir("kanban_done_link");
        let mut store = TodoStore::open(&dir).expect("open");
        let list = store.create_list("项目", "blue", "list").expect("list");
        let t = store
            .add_task(QuickAddParams {
                title: "联动任务".into(),
                list_id: list.id.clone(),
                ..Default::default()
            })
            .expect("add task");

        // 项目看板拖入完成列 → completed=true 且全局同步到完成列
        let moved = store
            .set_task_board_status(&t.id, &list.id, KANBAN_STATUS_DONE_ID)
            .unwrap()
            .unwrap();
        assert!(moved.completed);
        assert!(moved.completed_at.is_some());
        assert_eq!(moved.project_status_id, KANBAN_STATUS_DONE_ID);
        assert_eq!(moved.global_status_id, KANBAN_STATUS_DONE_ID);

        // 拖回进行中列 → 取消完成，全局状态从完成列退出到待处理列
        let moved = store
            .set_task_board_status(&t.id, &list.id, KANBAN_STATUS_DOING_ID)
            .unwrap()
            .unwrap();
        assert!(!moved.completed);
        assert_eq!(moved.project_status_id, KANBAN_STATUS_DOING_ID);
        assert_eq!(moved.global_status_id, KANBAN_STATUS_TODO_ID);

        // 勾选完成 → 项目/全局状态列自动落入完成列
        let done = store.toggle_completed(&t.id).unwrap().unwrap();
        assert!(done.completed);
        assert_eq!(done.project_status_id, KANBAN_STATUS_DONE_ID);
        assert_eq!(done.global_status_id, KANBAN_STATUS_DONE_ID);

        // 取消勾选完成 → 项目/全局状态列自动退出完成列
        let reopened = store.toggle_completed(&t.id).unwrap().unwrap();
        assert!(!reopened.completed);
        assert_eq!(reopened.project_status_id, KANBAN_STATUS_TODO_ID);
        assert_eq!(reopened.global_status_id, KANBAN_STATUS_TODO_ID);

        drop(store);
        let store2 = TodoStore::open(&dir).expect("reopen");
        let persisted = store2.get_task(&t.id).expect("task");
        assert!(!persisted.completed);
        assert_eq!(persisted.project_status_id, KANBAN_STATUS_TODO_ID);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_status_crud_reorders_reassigns_and_guards_last_column() {
        let dir = temp_test_dir("kanban_crud");
        let mut store = TodoStore::open(&dir).expect("open");
        let list = store.create_list("项目", "blue", "list").expect("list");
        let task = store
            .add_task(QuickAddParams {
                title: "被列操作影响的任务".into(),
                list_id: list.id.clone(),
                ..Default::default()
            })
            .expect("add task");

        let added = store
            .add_kanban_status(&list.id, "评审", Some(KanbanStatusKind::Doing), "amber")
            .unwrap();
        let renamed = store
            .rename_kanban_status(&list.id, &added.id, "复审")
            .unwrap()
            .unwrap();
        assert_eq!(renamed.name, "复审");
        store
            .set_task_board_status(&task.id, &list.id, &added.id)
            .unwrap();

        // 左移一位：默认 [backlog, todo, doing, done] + added 末尾 → 移到索引 3（done 前）
        let reordered = store.move_kanban_status(&list.id, &added.id, -1).unwrap();
        let ids: Vec<&str> = reordered.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                KANBAN_STATUS_BACKLOG_ID,
                KANBAN_STATUS_TODO_ID,
                KANBAN_STATUS_DOING_ID,
                added.id.as_str(),
                KANBAN_STATUS_DONE_ID
            ]
        );

        assert_eq!(
            store
                .toggle_kanban_status_collapsed(&list.id, &added.id)
                .unwrap(),
            Some(true)
        );

        // 删除列后任务迁移至剩余同语义类型列（doing）
        assert!(store.delete_kanban_status(&list.id, &added.id).unwrap());
        let after_delete = store.get_task(&task.id).unwrap();
        assert_eq!(after_delete.project_status_id, KANBAN_STATUS_DOING_ID);

        // 列语义类型切换与 completed 双向联动（全局看板）
        let gcol = store
            .add_kanban_status(
                LIST_GLOBAL_BOARD,
                "验收",
                Some(KanbanStatusKind::Todo),
                "violet",
            )
            .unwrap();
        store
            .set_task_board_status(&task.id, LIST_GLOBAL_BOARD, &gcol.id)
            .unwrap();
        let changed = store
            .set_kanban_status_kind(LIST_GLOBAL_BOARD, &gcol.id, KanbanStatusKind::Done)
            .unwrap()
            .unwrap();
        assert_eq!(changed.kind, KanbanStatusKind::Done);
        assert!(store.get_task(&task.id).unwrap().completed);
        store
            .set_kanban_status_kind(LIST_GLOBAL_BOARD, &gcol.id, KanbanStatusKind::Doing)
            .unwrap();
        assert!(!store.get_task(&task.id).unwrap().completed);

        // 至少保留一列
        loop {
            let cur = store.board_statuses(&list.id);
            if cur.len() <= 1 {
                break;
            }
            store.delete_kanban_status(&list.id, &cur[0].id).unwrap();
        }
        let last = store.board_statuses(&list.id);
        assert_eq!(last.len(), 1);
        assert!(store
            .delete_kanban_status(&list.id, &last[0].id)
            .is_err());

        drop(store);
        let reopened = TodoStore::open(&dir).expect("reopen");
        assert_eq!(reopened.board_statuses(&list.id).len(), 1);
        assert!(reopened
            .board_statuses(LIST_GLOBAL_BOARD)
            .iter()
            .any(|s| s.id == gcol.id && s.kind == KanbanStatusKind::Doing));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_move_task_to_list_resets_project_status_and_keeps_global_status() {
        let dir = temp_test_dir("kanban_move_list");
        let mut store = TodoStore::open(&dir).expect("open");
        let a = store.create_list("项目 A", "blue", "list").unwrap();
        let b = store.create_list("项目 B", "green", "list").unwrap();
        let st_a = store
            .add_kanban_status(&a.id, "A 专属", Some(KanbanStatusKind::Doing), "amber")
            .unwrap();
        let gst = store
            .add_kanban_status(
                LIST_GLOBAL_BOARD,
                "全局专属",
                Some(KanbanStatusKind::Doing),
                "violet",
            )
            .unwrap();
        let t = store
            .add_task(QuickAddParams {
                title: "跨项目迁移".into(),
                list_id: a.id.clone(),
                ..Default::default()
            })
            .unwrap();
        store
            .set_task_board_status(&t.id, &a.id, &st_a.id)
            .unwrap();
        store
            .set_task_board_status(&t.id, LIST_GLOBAL_BOARD, &gst.id)
            .unwrap();

        let moved = store.move_task_to_list(&t.id, &b.id).unwrap().unwrap();
        assert_eq!(moved.list_id, b.id);
        assert_eq!(moved.project_status_id, KANBAN_STATUS_TODO_ID);
        assert_eq!(moved.global_status_id, gst.id);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_recurring_rollover_resets_statuses_to_open_columns() {
        let dir = temp_test_dir("kanban_recur");
        let mut store = TodoStore::open(&dir).expect("open");
        let list = store.create_list("项目", "blue", "list").unwrap();
        let t = store
            .add_task(QuickAddParams {
                title: "每日站会".into(),
                list_id: list.id.clone(),
                ..Default::default()
            })
            .unwrap();
        store
            .update_task_details(&t.id, None, None, None, Some(RecurrenceRule::Daily))
            .unwrap();
        store
            .set_task_board_status(&t.id, &list.id, KANBAN_STATUS_DOING_ID)
            .unwrap();
        store
            .set_task_board_status(&t.id, LIST_GLOBAL_BOARD, KANBAN_STATUS_DOING_ID)
            .unwrap();
        let done = store.toggle_completed(&t.id).unwrap().unwrap();
        assert_eq!(done.project_status_id, KANBAN_STATUS_DONE_ID);
        let all = store.query_tasks(&list.id, "");
        let next = all.iter().find(|x| !x.completed).expect("next recurring");
        assert_eq!(next.project_status_id, KANBAN_STATUS_TODO_ID);
        assert_eq!(next.global_status_id, KANBAN_STATUS_TODO_ID);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_todo_snapshot_without_kanban_fields_loads_default_columns() {
        let dir = temp_test_dir("kanban_legacy");
        fs::create_dir_all(&dir).unwrap();
        let legacy = serde_json::json!({
            "schema_version": 2,
            "groups": [],
            "lists": [{
                "id": "list_legacy",
                "name": "旧清单",
                "color": "blue",
                "icon": "list",
                "created_at": 1,
                "position": "",
                "theme_id": "",
                "sort_by": "default",
                "sort_asc": false,
                "group_id": ""
            }],
            "tasks": [{
                "id": "task_legacy",
                "list_id": "list_legacy",
                "title": "旧任务",
                "note": "",
                "completed": false,
                "important": false,
                "in_my_day": false,
                "my_day_date": "",
                "due_date": "",
                "reminder_at": "",
                "reminder_dismissed_at": "",
                "recurrence": "none",
                "recurrence_interval": 1,
                "recurrence_weekdays": [],
                "assignee": "",
                "steps": [],
                "tags": [],
                "attached_path": "",
                "source_app": "",
                "created_at": 1,
                "updated_at": 1,
                "completed_at": null,
                "position": "",
                "attachments": []
            }],
            "view_prefs": {}
        });
        fs::write(
            dir.join("todo.db.json"),
            serde_json::to_string_pretty(&legacy).unwrap(),
        )
        .unwrap();
        let store = TodoStore::open(&dir).unwrap();
        let statuses = store.board_statuses("list_legacy");
        assert_eq!(statuses.len(), 4);
        assert_eq!(statuses[0].id, KANBAN_STATUS_BACKLOG_ID);
        assert_eq!(store.global_kanban_statuses().len(), 4);
        assert_eq!(store.get_view_mode("list_legacy"), "list");
        let eff = resolve_effective_status_id(
            store.get_task("task_legacy").unwrap(),
            &statuses,
            false,
        );
        assert_eq!(eff, KANBAN_STATUS_TODO_ID);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_status_color_update_and_delete_done_column_syncs_completion() {
        let dir = temp_test_dir("kanban_color_del_done");
        let mut store = TodoStore::open(&dir).expect("open");
        let list = store.create_list("看板色彩测试", "blue", "list").expect("list");
        let updated = store
            .set_kanban_status_color(&list.id, KANBAN_STATUS_DOING_ID, "rose")
            .expect("set color")
            .expect("exists");
        assert_eq!(updated.color, "rose");

        let t = store
            .add_task(QuickAddParams {
                title: "完成列迁移测试".into(),
                list_id: list.id.clone(),
                ..Default::default()
            })
            .expect("add");
        store
            .set_task_board_status(&t.id, &list.id, KANBAN_STATUS_DONE_ID)
            .expect("mark done");
        assert!(store.get_task(&t.id).unwrap().completed);

        // 删除唯一的完成列 -> 迁移到非完成首列并自动取消完成，避免状态撕裂
        assert!(store
            .delete_kanban_status(&list.id, KANBAN_STATUS_DONE_ID)
            .expect("delete done"));
        let after = store.get_task(&t.id).unwrap();
        assert!(!after.completed);
        assert_eq!(after.project_status_id, KANBAN_STATUS_TODO_ID);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_reorder_task_before_persists_in_column_and_across_columns() {
        let dir = temp_test_dir("kanban_reorder_before");
        let (list_id, t1_id, t2_id, t3_id) = {
            let mut store = TodoStore::open(&dir).expect("open");
            let list = store.create_list("排序项目", "blue", "list").expect("list");
            let t1 = store
                .add_task(QuickAddParams {
                    title: "卡片 1".into(),
                    list_id: list.id.clone(),
                    ..Default::default()
                })
                .expect("t1");
            let t2 = store
                .add_task(QuickAddParams {
                    title: "卡片 2".into(),
                    list_id: list.id.clone(),
                    ..Default::default()
                })
                .expect("t2");
            let t3 = store
                .add_task(QuickAddParams {
                    title: "卡片 3".into(),
                    list_id: list.id.clone(),
                    ..Default::default()
                })
                .expect("t3");

            // 把卡片 1 拖到卡片 3 之前（顶位）
            store
                .reorder_task_before(&t1.id, &t3.id, &list.id, KANBAN_STATUS_TODO_ID)
                .expect("reorder");
            let p1 = store.get_task(&t1.id).unwrap().position.clone();
            let p3 = store.get_task(&t3.id).unwrap().position.clone();
            assert!(p1 > p3, "expected t1 position ({p1}) > t3 position ({p3})");
            (list.id, t1.id, t2.id, t3.id)
        };

        let reopened = TodoStore::open(&dir).expect("reopen");
        let p1 = reopened.get_task(&t1_id).unwrap().position.clone();
        let p2 = reopened.get_task(&t2_id).unwrap().position.clone();
        let p3 = reopened.get_task(&t3_id).unwrap().position.clone();
        assert!(p1 > p3);
        assert_eq!(
            reopened.get_task(&t2_id).unwrap().list_id,
            list_id
        );
        assert!(!p2.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kanban_done_column_defaults_collapsed_and_configurable() {
        let dir = temp_test_dir("kanban_done_collapsed");
        let mut store = TodoStore::open(&dir).expect("open");
        assert!(store.kanban_done_collapsed_default());

        // 全局看板与新建项目看板默认将「已完成」列收起为窄条
        let global_st = store.global_kanban_statuses();
        assert!(
            global_st
                .iter()
                .find(|s| s.id == KANBAN_STATUS_DONE_ID)
                .unwrap()
                .collapsed
        );
        let list = store
            .create_list("窄条测试项目", "blue", "list")
            .expect("create_list");
        assert!(
            list.kanban_statuses
                .iter()
                .find(|s| s.id == KANBAN_STATUS_DONE_ID)
                .unwrap()
                .collapsed
        );

        // 点击默认窄条可单独展开，并跨重启持久化
        let toggled = store
            .toggle_kanban_status_collapsed(&list.id, KANBAN_STATUS_DONE_ID)
            .expect("toggle");
        assert_eq!(toggled, Some(false));
        let reopened = TodoStore::open(&dir).expect("reopen");
        assert!(
            !reopened
                .kanban_statuses_for_list(&list.id)
                .iter()
                .find(|s| s.id == KANBAN_STATUS_DONE_ID)
                .unwrap()
                .collapsed
        );

        // 关闭「已完成默认收起」配置：同步展开全部看板且后续新建看板也默认展开
        store
            .set_kanban_done_collapsed_default(false)
            .expect("disable default collapse");
        assert!(!store.kanban_done_collapsed_default());
        assert!(
            !store
                .global_kanban_statuses()
                .iter()
                .find(|s| s.id == KANBAN_STATUS_DONE_ID)
                .unwrap()
                .collapsed
        );
        let list2 = store
            .create_list("默认展开项目", "green", "list")
            .expect("create_list2");
        assert!(
            !list2
                .kanban_statuses
                .iter()
                .find(|s| s.id == KANBAN_STATUS_DONE_ID)
                .unwrap()
                .collapsed
        );

        // 重新开启配置并跨重启校验
        store
            .set_kanban_done_collapsed_default(true)
            .expect("enable default collapse");
        let reloaded = TodoStore::open(&dir).expect("reload");
        assert!(reloaded.kanban_done_collapsed_default());
        assert!(
            reloaded
                .kanban_statuses_for_list(&list2.id)
                .iter()
                .find(|s| s.id == KANBAN_STATUS_DONE_ID)
                .unwrap()
                .collapsed
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

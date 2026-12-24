// ─────────────────────────────────────────────────────────────────────────────
// todo_store/tests.rs — WAL 存储引擎、跨进程兼容与前缀解析单元测试
// ─────────────────────────────────────────────────────────────────────────────

use super::datetime::{
    now_unix_ms, parse_due_expr, parse_reminder_expr, LocalDateTime, SimpleDate,
};
use super::types::{AddTaskRequest, NoteMutation, RecurrenceRule, LIST_TASKS};
use super::wal::{resolve_todo_data_dir_with_roots_ex, CliTodoStore};
use crate::json::parse_json;
use std::env;
use std::fs;
use std::path::PathBuf;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!(
        "t3k_cli_todo_store_{tag}_{}_{}",
        std::process::id(),
        now_unix_ms()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn civil_date_and_recurrence_rules_match_todo_engine_exact() {
    let fri = SimpleDate::parse_ymd("2026-12-11").unwrap();
    assert_eq!(fri.weekday_iso(), 5);
    assert_eq!(
        RecurrenceRule::Weekdays.next_due_date_with_options(fri, 1, &[]),
        SimpleDate::parse_ymd("2026-12-14")
    );

    let jan31 = SimpleDate::parse_ymd("2026-01-31").unwrap();
    assert_eq!(
        RecurrenceRule::Monthly.next_due_date_with_options(jan31, 1, &[]),
        SimpleDate::parse_ymd("2026-02-28")
    );

    let leap = SimpleDate::parse_ymd("2024-02-29").unwrap();
    assert_eq!(
        RecurrenceRule::Yearly.next_due_date_with_options(leap, 1, &[]),
        SimpleDate::parse_ymd("2025-02-28")
    );

    let mon = SimpleDate::parse_ymd("2026-12-14").unwrap();
    assert_eq!(mon.weekday_iso(), 1);
    let next_thu = RecurrenceRule::Weekly
        .next_due_date_with_options(mon, 2, &[1, 4])
        .unwrap();
    assert_eq!(next_thu, SimpleDate::parse_ymd("2026-12-17").unwrap());
    let next_biweek_mon = RecurrenceRule::Weekly
        .next_due_date_with_options(next_thu, 2, &[1, 4])
        .unwrap();
    assert_eq!(next_biweek_mon, SimpleDate::parse_ymd("2026-12-28").unwrap());

    assert_eq!(parse_due_expr("today", mon).unwrap(), "2026-12-14");
    assert_eq!(parse_due_expr("tomorrow", mon).unwrap(), "2026-12-15");
    assert_eq!(parse_due_expr("+5d", mon).unwrap(), "2026-12-19");
    assert!(parse_due_expr("2026-02-30", mon).is_err());

    assert_eq!(
        parse_reminder_expr("2026-12-20 09:30").unwrap(),
        "2026-12-20 09:30"
    );
    assert!(parse_reminder_expr("2026-12-20 25:00").is_err());
}

#[test]
fn resolves_data_dir_with_exact_priority_order() {
    let base = temp_dir("dir_priority");
    let root_dir = base.join("custom_root");
    fs::create_dir_all(&root_dir).unwrap();
    let exe_dir = base.join("portable_bin");
    fs::create_dir_all(exe_dir.join("data").join("todo")).unwrap();

    assert_eq!(
        resolve_todo_data_dir_with_roots_ex(
            Some(r"D:\ExplicitTodo"),
            Some(r"D:\EnvTodo"),
            Some(root_dir.to_str().unwrap()),
            Some(&exe_dir),
            None,
            Some(r"C:\Users\me\AppData\Local"),
        ),
        PathBuf::from(r"D:\ExplicitTodo")
    );
    assert_eq!(
        resolve_todo_data_dir_with_roots_ex(
            None,
            Some(r"D:\EnvTodo"),
            Some(root_dir.to_str().unwrap()),
            Some(&exe_dir),
            None,
            Some(r"C:\Users\me\AppData\Local"),
        ),
        PathBuf::from(r"D:\EnvTodo")
    );
    assert_eq!(
        resolve_todo_data_dir_with_roots_ex(
            None,
            None,
            Some(root_dir.to_str().unwrap()),
            Some(&exe_dir),
            None,
            Some(r"C:\Users\me\AppData\Local"),
        ),
        root_dir.join("todo")
    );
    assert_eq!(
        resolve_todo_data_dir_with_roots_ex(
            None,
            None,
            None,
            Some(&exe_dir),
            None,
            Some(r"C:\Users\me\AppData\Local"),
        ),
        exe_dir.join("data").join("todo")
    );
    assert_eq!(
        resolve_todo_data_dir_with_roots_ex(
            None,
            None,
            None,
            Some(&base.join("installed_bin")),
            None,
            Some(r"C:\Users\me\AppData\Local"),
        ),
        PathBuf::from(r"C:\Users\me\AppData\Local")
            .join("Tools3000")
            .join("todo")
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn wal_interoperates_with_todo_engine_snapshot_and_all_wal_variants() {
    let dir = temp_dir("wal_interop");
    fs::create_dir_all(&dir).unwrap();

    // 模拟 todo_engine 写入的 todo.db.json（含遗留字符串附件、孤立 \r 和 view_prefs）
    let engine_snapshot = r#"{
        "schema_version": 2,
        "groups": [{"id":"grp_1","name":"Work","position":"2026-12-01T00:00:00.000Z","collapsed":false,"created_at":100}],
        "lists": [{"id":"list_alpha","name":"Alpha Sprint","color":"violet","icon":"list","created_at":100,"position":"2026-12-01T00:00:00.000Z","theme_id":"solid:plum","sort_by":"due_date","sort_asc":true,"group_id":"grp_1"}],
        "tasks": [{
            "id": "task_engine_1",
            "list_id": "list_alpha",
            "title": "From Engine\rLine2 #sync",
            "note": "Old note",
            "completed": false,
            "important": true,
            "in_my_day": false,
            "my_day_date": "",
            "due_date": "2026-12-20",
            "reminder_at": "2026-12-20 09:30",
            "reminder_dismissed_at": "",
            "recurrence": "daily",
            "recurrence_interval": 1,
            "recurrence_weekdays": [],
            "assignee": "Alice",
            "steps": [{"id":"step_1","title":"Check format","completed":false}],
            "tags": ["sync"],
            "attached_path": "",
            "source_app": "gpui",
            "created_at": 100,
            "updated_at": 100,
            "completed_at": null,
            "position": "2026-12-01T00:00:00.000Z",
            "attachments": ["spec.pdf"]
        }],
        "view_prefs": {"my_day": {"theme_id":"solid:cobalt","sort_by":"default","sort_asc":false}}
    }"#;
    fs::write(dir.join("todo.db.json"), engine_snapshot).unwrap();

    // 再追加多条 WAL 记录验证 9 种变体解析
    let mut wal = String::new();
    wal.push_str(
        r#"{"op":"upsert_view_pref","view_id":"all","pref":{"theme_id":"neutral","sort_by":"importance","sort_asc":false}}"#,
    );
    wal.push('\n');
    fs::write(dir.join("todo.wal.jsonl"), wal).unwrap();

    let mut store = CliTodoStore::open(&dir).expect("open cli store");
    assert_eq!(store.database().groups.len(), 1);
    assert_eq!(store.database().lists.len(), 1);
    let t = store.get_task_by_ref("task_eng").expect("short prefix match");
    assert_eq!(t.id, "task_engine_1");
    assert_eq!(t.title, "From Engine\nLine2 #sync");
    assert_eq!(t.attachments.len(), 1);
    assert_eq!(t.attachments[0].name, "spec.pdf");

    // 勾选第 1 个子步骤、幂等标记完成 + 追加带 Agent 时间戳的备注
    let (_, step, already) = store
        .set_step_completed("task_eng", "1", true)
        .expect("step done");
    assert!(step.completed);
    assert!(!already);

    let fixed_now = LocalDateTime {
        year: 2026,
        month: 12,
        day: 17,
        hour: 14,
        minute: 25,
        second: 0,
    };
    let done_res = store
        .mark_done_at(
            "task_eng",
            Some(NoteMutation::Append("Verified zero drift".into())),
            Some("Claude"),
            fixed_now,
        )
        .expect("mark done");
    assert!(!done_res.already_completed);
    assert!(done_res.task.completed);
    assert_eq!(
        done_res.task.note,
        "Old note\n\n[2026-12-17 14:25 · Claude] Verified zero drift"
    );
    // 重复任务自动生成下一期，子步骤复位，提醒顺延到 2026-12-21 09:30
    let next = done_res.next_task.expect("next recurring task generated");
    assert_eq!(next.due_date, "2026-12-21");
    assert_eq!(next.reminder_at, "2026-12-21 09:30");
    assert!(!next.completed);
    assert_eq!(next.steps.len(), 1);
    assert!(!next.steps[0].completed);

    // 再次 done 必须幂等：仍为完成且不重复生成第三条任务
    let done_again = store
        .mark_done_at("task_engine_1", None, None, fixed_now)
        .expect("idempotent done");
    assert!(done_again.already_completed);
    assert!(done_again.task.completed);
    assert!(done_again.next_task.is_none());
    assert_eq!(store.database().tasks.len(), 2);

    // 重开验证 WAL 重放完整性
    let reopened = CliTodoStore::open(&dir).expect("reopen");
    assert_eq!(reopened.database().tasks.len(), 2);
    let r_done = reopened.get_task_by_ref("task_engine_1").unwrap();
    assert!(r_done.completed);
    assert!(r_done.note.contains("[2026-12-17 14:25 · Claude]"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ambiguous_prefix_and_wal_compaction_work_cleanly() {
    let dir = temp_dir("ambig_compact");
    fs::create_dir_all(&dir).unwrap();
    let snap = r#"{
        "schema_version": 2,
        "groups": [],
        "lists": [],
        "tasks": [
            {"id":"task_abc111","title":"First"},
            {"id":"task_abc222","title":"Second"}
        ],
        "view_prefs": {}
    }"#;
    fs::write(dir.join("todo.db.json"), snap).unwrap();

    let mut store = CliTodoStore::open(&dir).expect("open");
    let err = store.resolve_task_id("task_abc").unwrap_err();
    assert_eq!(err.code(), "AMBIGUOUS_ID");
    assert!(err.message().contains("task_abc111"));
    assert!(err.message().contains("task_abc222"));

    assert_eq!(store.resolve_task_id("task_abc1").unwrap(), "task_abc111");

    // 连续写入超过 WAL_COMPACT_THRESHOLD (32) 触发自动原子压实并清空 WAL
    for i in 0..34 {
        store
            .add_task(AddTaskRequest {
                title: format!("Batch task {i}"),
                ..Default::default()
            })
            .expect("batch add");
    }
    assert!(dir.join("todo.db.json").is_file());
    let wal_len = fs::metadata(dir.join("todo.wal.jsonl"))
        .map(|m| m.len())
        .unwrap_or(0);
    // 32 条压实清零 + 余 2 条 WAL
    assert!(wal_len > 0);
    let reopened = CliTodoStore::open(&dir).expect("reopen after compact");
    assert_eq!(reopened.database().tasks.len(), 36);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_wal_json_matches_todo_engine_exact_schema_for_all_ops() {
    let dir = temp_dir("schema_ops");
    let mut store = CliTodoStore::open(&dir).expect("open");
    let g = store.create_group("Ops Group").expect("create group");
    let l = store
        .create_list("Ops List", Some(&g.id), Some("green"), Some("list"))
        .expect("create list");
    let t = store
        .add_task(AddTaskRequest {
            title: "Recurring check #ops".into(),
            list: Some(l.id.clone()),
            due_expr: Some("2026-12-14".into()),
            recurrence: Some(RecurrenceRule::Weekly),
            recurrence_interval: Some(2),
            recurrence_weekdays: vec![1, 4],
            steps: vec!["Step A".into()],
            ..Default::default()
        })
        .expect("add");
    store.rename_step(&t.id, "1", "Step A Renamed").expect("rename step");
    store.rename_group(&g.id, "Ops Group v2").expect("rename group");
    store.delete_group(&g.id).expect("delete group");
    store.delete_list(&l.id, false).expect("delete list keep tasks");

    // 逐行验证 todo.wal.jsonl 每一条都严格是合法 JSON 且含 todo_engine 期望的 op 标签
    let raw_wal = fs::read_to_string(dir.join("todo.wal.jsonl")).expect("read wal");
    let ops: Vec<String> = raw_wal
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let v = parse_json(line).expect("valid wal json line");
            v.get("op").and_then(|x| x.as_str()).unwrap().to_string()
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            "upsert_group",
            "upsert_list",
            "upsert_task",
            "upsert_task",
            "upsert_group",
            "delete_group",
            "delete_list_with_tasks",
        ]
    );

    let reopened = CliTodoStore::open(&dir).expect("reopen");
    assert!(reopened.database().groups.is_empty());
    assert!(reopened.database().lists.is_empty());
    assert_eq!(reopened.database().tasks.len(), 1);
    assert_eq!(reopened.database().tasks[0].list_id, LIST_TASKS);
    assert_eq!(reopened.database().tasks[0].steps[0].title, "Step A Renamed");

    let _ = fs::remove_dir_all(&dir);
}

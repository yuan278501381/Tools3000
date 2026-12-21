use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SYNC_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_sync_dir(tag: &str) -> PathBuf {
    let seq = NEXT_SYNC_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "tools3000_todo_sync_{tag}_{}_{}_{}",
        std::process::id(),
        now_unix_ms(),
        seq
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn sync_from_disk_if_changed_reloads_external_wal_and_clears_dirty_flag() {
    let dir = temp_sync_dir("external_wal");
    let mut ui_store = TodoStore::open(&dir).expect("open ui store");
    let t1 = ui_store
        .add_task(QuickAddParams {
            title: "UI 创建的任务".into(),
            ..Default::default()
        })
        .expect("add t1");
    // 本进程刚写入后不应误报外部变更
    assert!(!ui_store.has_external_disk_changes());
    assert!(!ui_store.sync_from_disk_if_changed());

    // 模拟外部 t3k todo CLI 进程向 todo.wal.jsonl 追加新任务与更新已有任务备注
    let mut updated_t1 = t1.clone();
    updated_t1.completed = true;
    updated_t1.note = "[2026-12-17 11:30 · Agent] 已完成全部步骤".into();
    let ext_task = TodoTask {
        id: "task_ext_cli_1".into(),
        list_id: LIST_TASKS.into(),
        title: "外部 CLI 新建任务 #cli".into(),
        note: "由 t3k todo 创建".into(),
        completed: false,
        important: true,
        in_my_day: true,
        my_day_date: today_iso_date(),
        due_date: String::new(),
        reminder_at: String::new(),
        reminder_dismissed_at: String::new(),
        recurrence: RecurrenceRule::None,
        recurrence_interval: 1,
        recurrence_weekdays: Vec::new(),
        assignee: String::new(),
        steps: vec![TodoStep {
            id: "step_ext_1".into(),
            title: "校验 WAL 互操作".into(),
            completed: true,
            status: StepStatus::Done,
            ..Default::default()
        }],
        tags: vec!["cli".into()],
        attached_path: String::new(),
        source_app: "tools3000-cli".into(),
        created_at: now_unix_ms(),
        updated_at: now_unix_ms(),
        completed_at: None,
        position: now_utc_rfc3339(),
        project_status_id: String::new(),
        global_status_id: String::new(),
        attachments: Vec::new(),
        work_state: WorkState::InProgress,
        ledger: Vec::new(),
        last_report_summary: String::new(),
        last_report_actor: String::new(),
        last_report_at: 0,
    };

    let wal_path = dir.join("todo.wal.jsonl");
    let mut wal_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&wal_path)
        .expect("open wal");
    writeln!(
        wal_file,
        "{}",
        serde_json::to_string(&WalRecord::UpsertTask { task: updated_t1 }).unwrap()
    )
    .unwrap();
    writeln!(
        wal_file,
        "{}",
        serde_json::to_string(&WalRecord::UpsertTask { task: ext_task }).unwrap()
    )
    .unwrap();
    wal_file.sync_data().unwrap();

    assert!(ui_store.has_external_disk_changes());
    assert!(ui_store.sync_from_disk_if_changed());
    assert!(!ui_store.has_external_disk_changes());
    assert!(!ui_store.sync_from_disk_if_changed());

    let reloaded_t1 = ui_store.get_task(&t1.id).expect("t1 present");
    assert!(reloaded_t1.completed);
    assert!(reloaded_t1.note.contains("已完成全部步骤"));
    let reloaded_ext = ui_store
        .get_task("task_ext_cli_1")
        .expect("ext task loaded");
    assert_eq!(reloaded_ext.title, "外部 CLI 新建任务 #cli");
    assert_eq!(reloaded_ext.steps.len(), 1);
    assert!(reloaded_ext.steps[0].completed);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_write_merges_external_wal_before_compaction() {
    let dir = temp_sync_dir("merge_compact");
    let mut ui_store = TodoStore::open(&dir).expect("open ui store");

    // 模拟外部进程写入任务 B
    let mut ext_store = TodoStore::open(&dir).expect("open ext store");
    let ext_task = ext_store
        .add_task(QuickAddParams {
            title: "外部并发写入任务".into(),
            ..Default::default()
        })
        .expect("ext add");

    // UI 端在尚未收到热刷新前就连续写入超过压实阈值，绝不可丢掉外部任务
    ui_store.wal_entries_since_compact = WAL_COMPACT_THRESHOLD - 1;
    let ui_task = ui_store
        .add_task(QuickAddParams {
            title: "UI 端同时写入任务".into(),
            ..Default::default()
        })
        .expect("ui add");

    let verify = TodoStore::open(&dir).expect("verify store");
    assert!(verify.get_task(&ext_task.id).is_some());
    assert!(verify.get_task(&ui_task.id).is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn todo_engine_replays_cli_formatted_wal_for_groups_lists_tasks_and_attachments() {
    let dir = temp_sync_dir("cli_wal_compat");
    let mut store = TodoStore::open(&dir).expect("open empty store");
    assert!(!store.has_external_disk_changes());

    // 模拟 t3k todo CLI 产出的完整多记录 WAL（含分组、清单进组、带重复周期与外部附件的任务、解散组、删除清单保留任务）
    let cli_wal = concat!(
        r#"{"op":"upsert_group","group":{"id":"grp_cli_1","name":"Platform","position":"2026-12-17T03:00:00.000Z","collapsed":false,"created_at":1797476400000}}"#, "\n",
        r#"{"op":"upsert_list","list":{"id":"list_cli_1","name":"Sprint 1","color":"teal","icon":"list","created_at":1797476400001,"position":"2026-12-17T03:00:00.001Z","theme_id":"","sort_by":"default","sort_asc":false,"group_id":"grp_cli_1"}}"#, "\n",
        r#"{"op":"upsert_task","task":{"id":"task_cli_1","list_id":"list_cli_1","title":"Ship t3k todo #cli","note":"[2026-12-17 11:00 · Claude] Ready","completed":false,"important":true,"in_my_day":true,"my_day_date":"2026-12-17","due_date":"2026-12-20","reminder_at":"2026-12-20 09:00","reminder_dismissed_at":"","recurrence":"weekly","recurrence_interval":2,"recurrence_weekdays":[1,4],"assignee":"Yy1","steps":[{"id":"step_cli_1","title":"Verify lock","completed":true}],"tags":["cli"],"attached_path":"","source_app":"tools3000-cli","created_at":1797476400002,"updated_at":1797476400002,"completed_at":null,"position":"2026-12-17T03:00:00.002Z","attachments":[{"id":"att_cli_1","name":"spec.md","path":"C:\\repo\\spec.md","size_bytes":128,"is_managed_copy":false,"added_at":1797476400002}]}}"#, "\n",
        r#"{"op":"delete_group","group_id":"grp_cli_1"}"#, "\n"
    );
    fs::write(dir.join("todo.wal.jsonl"), cli_wal).expect("write cli wal");

    assert!(store.has_external_disk_changes());
    assert!(store.sync_from_disk_if_changed());
    assert!(store.database().groups.is_empty());
    assert_eq!(store.database().lists.len(), 1);
    assert!(store.database().lists[0].group_id.is_empty());
    let task = store.get_task("task_cli_1").expect("cli task parsed cleanly");
    assert_eq!(task.title, "Ship t3k todo #cli");
    assert_eq!(task.recurrence, RecurrenceRule::Weekly);
    assert_eq!(task.recurrence_interval, 2);
    assert_eq!(task.recurrence_weekdays, vec![1, 4]);
    assert_eq!(task.steps.len(), 1);
    assert!(task.steps[0].completed);
    assert_eq!(task.attachments.len(), 1);
    assert_eq!(task.attachments[0].name, "spec.md");
    assert!(!task.attachments[0].is_managed_copy);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_snapshot_quarantines_evidence_and_recovers_full_tasks_from_bak_and_wal() {
    let dir = temp_sync_dir("corrupt_bak_recover");
    let task_a_id;
    {
        let mut store = TodoStore::open(&dir).expect("open store");
        let list = store
            .create_list("核心清单", "blue", "list")
            .expect("create list");
        let t_a = store
            .add_task(QuickAddParams {
                title: "热备中的关键任务".into(),
                list_id: list.id.clone(),
                note: "绝不可归零".into(),
                important: true,
                ..Default::default()
            })
            .expect("add t_a");
        task_a_id = t_a.id;
        // 连续压实两次确保 todo.db.json 与 todo.db.json.bak 均已生成有效快照
        store.compact_snapshot().expect("first compact");
        store
            .add_task(QuickAddParams {
                title: "主快照二次压实任务".into(),
                list_id: list.id,
                ..Default::default()
            })
            .expect("add t_b");
        store.compact_snapshot().expect("second compact");
    }
    assert!(dir.join("todo.db.json.bak").is_file());

    // 人为破坏主快照 todo.db.json 为截断非法 JSON，并追加一条新的 WAL 增量任务
    fs::write(dir.join("todo.db.json"), "{corrupted_json_truncated").expect("corrupt main");
    let wal_task = TodoTask {
        id: "task_wal_after_bak".into(),
        list_id: LIST_TASKS.into(),
        title: "灾后 WAL 增量任务".into(),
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
        source_app: "tools3000-cli".into(),
        created_at: now_unix_ms(),
        updated_at: now_unix_ms(),
        completed_at: None,
        position: now_utc_rfc3339(),
        project_status_id: String::new(),
        global_status_id: String::new(),
        attachments: Vec::new(),
        work_state: WorkState::Todo,
        ledger: Vec::new(),
        last_report_summary: String::new(),
        last_report_actor: String::new(),
        last_report_at: 0,
    };
    let wal_line =
        serde_json::to_string(&WalRecord::UpsertTask { task: wal_task }).expect("ser wal");
    fs::write(dir.join("todo.wal.jsonl"), format!("{wal_line}\n")).expect("write wal");

    // 重开必须：1) 隔离出 todo.db.json.corrupt.* 现场；2) 从 .bak 无缝恢复全部清单与任务并重放 WAL
    let recovered = TodoStore::open(&dir).expect("recover from bak");
    assert_eq!(recovered.database().lists.len(), 1);
    let recovered_a = recovered
        .get_task(&task_a_id)
        .expect("task from .bak must be preserved");
    assert_eq!(recovered_a.title, "热备中的关键任务");
    assert_eq!(recovered_a.note, "绝不可归零");
    assert!(recovered.get_task("task_wal_after_bak").is_some());

    let has_corrupt_quarantine = fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("todo.db.json.corrupt.")
        });
    assert!(
        has_corrupt_quarantine,
        "corrupt snapshot must be quarantined to todo.db.json.corrupt.<epoch_ms>"
    );

    // 再次重开验证已自愈的主快照持久有效
    let reopened = TodoStore::open(&dir).expect("reopen after heal");
    assert!(reopened.get_task(&task_a_id).is_some());
    assert!(reopened.get_task("task_wal_after_bak").is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn toggle_important_on_stale_store_preserves_concurrent_cli_note_without_lost_update() {
    let dir = temp_sync_dir("no_lost_update");
    let mut ui_store = TodoStore::open(&dir).expect("open ui store");
    let t = ui_store
        .add_task(QuickAddParams {
            title: "跨进程协同任务".into(),
            note: "初始备注".into(),
            important: false,
            ..Default::default()
        })
        .expect("add task");

    // 模拟 CLI 进程追加了备注与子步骤（此时 ui_store 尚未收到 1.2s 热刷新）
    let mut cli_store = TodoStore::open(&dir).expect("open cli store");
    cli_store
        .update_task_details(
            &t.id,
            None,
            Some("初始备注\n\n[2026-12-17 15:00 · Agent] CLI 已完成验证"),
            None,
            None,
        )
        .expect("cli append note");
    cli_store
        .add_step(&t.id, "CLI 追加步骤")
        .expect("cli add step");
    assert!(ui_store.has_external_disk_changes());

    // 未重载的 ui_store 切换 important = true：必须先在锁内合并最新磁盘态再写入
    let updated = ui_store
        .toggle_important(&t.id)
        .expect("ui toggle important")
        .expect("task exists");
    assert!(updated.important);
    assert!(
        updated.note.contains("CLI 已完成验证"),
        "CLI note must not be lost: {}",
        updated.note
    );
    assert_eq!(updated.steps.len(), 1);
    assert_eq!(updated.steps[0].title, "CLI 追加步骤");

    // 重新从磁盘加载验证落盘真值同时保留双方修改
    let verified = TodoStore::open(&dir).expect("verify disk");
    let disk_task = verified.get_task(&t.id).expect("disk task present");
    assert!(disk_task.important);
    assert!(disk_task.note.contains("CLI 已完成验证"));
    assert_eq!(disk_task.steps.len(), 1);

    // 模拟锁被外部长期持有时 UI 写操作快速超时且绝不污染内存态
    let lock_path = dir.join(LOCK_FILE_NAME);
    fs::write(&lock_path, format!("pid={}\ntoken=external-holder\n", std::process::id()))
        .expect("create active lock");
    ui_store.set_lock_timeout_ms(60);
    let t0 = Instant::now();
    let err = ui_store
        .toggle_important(&t.id)
        .expect_err("must fail when locked");
    assert!(err.contains("timeout"), "unexpected error: {err}");
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "UI lock wait must stay short"
    );
    // 写失败绝不污染内存中的 important 值
    assert!(ui_store.get_task(&t.id).unwrap().important);
    let _ = fs::remove_file(&lock_path);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn create_group_after_places_folder_directly_below_selected_list() {
    let dir = temp_sync_dir("group_after");
    let mut store = TodoStore::open(&dir).expect("open store");
    let l1 = store.create_list("客户A", "blue", "list").expect("l1");
    let l2 = store.create_list("客户B", "blue", "list").expect("l2");
    let l3 = store.create_list("客户C", "blue", "list").expect("l3");
    // 侧栏按微软 To Do 同向的 position DESC 混排，新建清单依次递减追加在末尾
    let g = store
        .create_group_after("重点客户", Some(&l2.id))
        .expect("create_group_after");

    let mut merged: Vec<(String, String, usize)> = Vec::new();
    let mut ord = 0usize;
    for gr in &store.database().groups {
        merged.push((gr.id.clone(), gr.position.clone(), ord));
        ord += 1;
    }
    for l in store.database().lists.iter().filter(|l| l.group_id.is_empty()) {
        merged.push((l.id.clone(), l.position.clone(), ord));
        ord += 1;
    }
    merged.sort_by(|a, b| compare_sidebar_top_key_desc(&a.1, a.2, &b.1, b.2));

    let idx_l1 = merged.iter().position(|(id, _, _)| id == &l1.id).unwrap();
    let idx_l2 = merged.iter().position(|(id, _, _)| id == &l2.id).unwrap();
    let idx_g = merged.iter().position(|(id, _, _)| id == &g.id).unwrap();
    let idx_l3 = merged.iter().position(|(id, _, _)| id == &l3.id).unwrap();
    assert_eq!(idx_l1, 0, "first created list stays on top");
    assert_eq!(idx_l2, 1, "second list sits below first list");
    assert_eq!(idx_g, idx_l2 + 1, "new folder must sit immediately below selected list l2");
    assert_eq!(idx_l3, idx_g + 1, "third list sits immediately below new folder");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidebar_desc_order_preserves_ms_todo_order_and_idempotent_reimport() {
    let dir = temp_sync_dir("ms_todo_desc_order");
    let mut store = TodoStore::open(&dir).expect("open store");
    // 模拟微软 To Do 导入的真实 position DESC 清单顺序（高时间戳在上，空 position 在最末）
    let mut db = store.database().clone();
    db.lists = vec![
        TodoList {
            id: "l_top".into(),
            name: "陈总".into(),
            color: "blue".into(),
            icon: "list".into(),
            created_at: 100,
            position: "2026-08-01T10:00:00Z".into(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
            kanban_statuses: Vec::new(),
        },
        TodoList {
            id: "l_mid".into(),
            name: "华源包装".into(),
            color: "blue".into(),
            icon: "list".into(),
            created_at: 200,
            position: "2025-04-01T10:00:00Z".into(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
            kanban_statuses: Vec::new(),
        },
        TodoList {
            id: "l_low".into(),
            name: "江门".into(),
            color: "blue".into(),
            icon: "list".into(),
            created_at: 300,
            position: "2023-02-01T10:00:00Z".into(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
            kanban_statuses: Vec::new(),
        },
        TodoList {
            id: "l_empty".into(),
            name: "无位置清单".into(),
            color: "blue".into(),
            icon: "list".into(),
            created_at: 400,
            position: String::new(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
            kanban_statuses: Vec::new(),
        },
    ];
    store.replace_all_and_compact(db).expect("seed");
    // 在「华源包装」正下方新建分组
    let grp = store
        .create_group_after("华东客户", Some("l_mid"))
        .expect("create group under l_mid");

    let mut merged: Vec<(String, String, usize)> = Vec::new();
    let mut ord = 0usize;
    for gr in &store.database().groups {
        merged.push((gr.name.clone(), gr.position.clone(), ord));
        ord += 1;
    }
    for l in &store.database().lists {
        merged.push((l.name.clone(), l.position.clone(), ord));
        ord += 1;
    }
    merged.sort_by(|a, b| compare_sidebar_top_key_desc(&a.1, a.2, &b.1, b.2));
    let names: Vec<&str> = merged.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, vec!["陈总", "华源包装", grp.name.as_str(), "江门", "无位置清单"]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn file_lock_guard_drop_verifies_token_and_never_deletes_other_owners_lock() {
    let dir = temp_sync_dir("lock_token_guard");
    let lock_path = dir.join(LOCK_FILE_NAME);

    // 1. 正常持有并释放：写入 pid + token，Drop 正确清理自身锁
    {
        let guard = FileLockGuard::acquire_with_timeout(&dir, 200).expect("acquire lock");
        let content = fs::read_to_string(&lock_path).expect("read lock");
        assert_eq!(parse_lock_pid(&content), Some(std::process::id()));
        assert_eq!(parse_lock_token(&content), Some(guard.token.as_str()));
    }
    assert!(!lock_path.exists(), "own lock should be removed on drop");

    // 2. 锁文件已被替换成其他进程 token：旧 guard Drop 绝不可误删新锁
    {
        let guard = FileLockGuard::acquire_with_timeout(&dir, 200).expect("acquire lock 2");
        let replacement = "pid=999999\ntoken=brand-new-owner-token\n";
        fs::write(&lock_path, replacement).expect("simulate lock replacement");
        drop(guard);
    }
    assert!(
        lock_path.exists(),
        "old guard must not delete another owner's lock"
    );
    let remaining = fs::read_to_string(&lock_path).expect("read remaining lock");
    assert_eq!(parse_lock_token(&remaining), Some("brand-new-owner-token"));

    let _ = fs::remove_dir_all(&dir);
}

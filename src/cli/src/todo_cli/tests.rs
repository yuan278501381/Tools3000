// ─────────────────────────────────────────────────────────────────────────────
// todo_cli/tests.rs — `t3k todo` 端到端 CLI 工作流与帮助文本单元测试
// ─────────────────────────────────────────────────────────────────────────────

use super::exec::execute_todo_command;
use crate::constants::EXIT_OK;
use std::fs;
use crate::json::{parse_json, JsonValue};
use crate::todo_store::now_unix_ms;
use std::path::PathBuf;

fn vec_s(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn temp_cli_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "t3k_todo_cli_test_{tag}_{}_{}",
        std::process::id(),
        now_unix_ms()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn end_to_end_agent_workflow_lists_steps_notes_done_reopen_update_delete() {
    let dir = temp_cli_dir("e2e");
    let dir_s = dir.to_str().unwrap();

    // 1. 创建自定义清单（兼容旧别名 list-create）
    let out = execute_todo_command(
        &vec_s(&[
            "list-create",
            "Release Sprint",
            "--color",
            "violet",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let list_json = parse_json(&out.stdout).expect("valid json");
    assert_eq!(list_json.get("success").and_then(|v| v.as_bool()), Some(true));
    let list_id = list_json
        .get("list")
        .and_then(|l| l.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    // 2. 创建带多步骤、标签、截止日、提醒与周期的任务（按清单名忽略大小写匹配）
    let out = execute_todo_command(
        &vec_s(&[
            "add",
            "Verify t3k todo CLI #agent #release",
            "--list",
            "release sprint",
            "--note",
            "Initial checklist",
            "--due",
            "2026-12-20",
            "--remind",
            "2026-12-20 10:00",
            "--important",
            "--my-day",
            "--step",
            "Run unit tests",
            "--step",
            "Check WAL interop",
            "--assignee",
            "Yy1",
            "--repeat",
            "daily",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let add_json = parse_json(&out.stdout).expect("valid add json");
    let task = add_json.get("task").unwrap();
    let task_id = task.get("id").and_then(|v| v.as_str()).unwrap().to_string();
    assert_eq!(
        task.get("list_id").and_then(|v| v.as_str()),
        Some(list_id.as_str())
    );
    assert_eq!(task.get("steps_total").and_then(|v| v.as_i64()), Some(2));
    let tags: Vec<&str> = task
        .get("tags")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert_eq!(tags, vec!["agent", "release"]);

    let short_prefix = &task_id[..task_id.len().min(10)];

    // 3. lists / list / tasks 查询校验
    let out = execute_todo_command(&vec_s(&["lists", "--data-dir", dir_s, "--json"]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    let lists_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        lists_json
            .get("smart_views")
            .and_then(|s| s.get("my_day"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    assert_eq!(
        lists_json
            .get("smart_views")
            .and_then(|s| s.get("important"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );

    let out = execute_todo_command(
        &vec_s(&[
            "tasks",
            "--view",
            "Release Sprint",
            "--tag",
            "#agent",
            "--query",
            "todo",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let q_json = parse_json(&out.stdout).unwrap();
    assert_eq!(q_json.get("count").and_then(|v| v.as_i64()), Some(1));

    // 4. 子步骤按 1-based 序号勾选 + 重命名 + 新增 + 移除
    let out = execute_todo_command(
        &vec_s(&["step", "done", short_prefix, "1", "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let step_done_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        step_done_json
            .get("task")
            .and_then(|t| t.get("steps_done"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );

    let out = execute_todo_command(
        &vec_s(&[
            "step",
            "rename",
            short_prefix,
            "2",
            "Verify bidirectional WAL interop",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let rename_step_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        rename_step_json
            .get("step")
            .and_then(|s| s.get("title"))
            .and_then(|v| v.as_str()),
        Some("Verify bidirectional WAL interop")
    );

    // 幂等再次 step done 不会反向取消勾选
    let out = execute_todo_command(
        &vec_s(&["step", "done", short_prefix, "1", "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let step_done_again = parse_json(&out.stdout).unwrap();
    assert_eq!(
        step_done_again
            .get("already_completed")
            .and_then(|v| v.as_bool()),
        Some(true)
    );

    // step add & step rm
    let out = execute_todo_command(
        &vec_s(&[
            "step",
            "add",
            short_prefix,
            "Temp step",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let out = execute_todo_command(
        &vec_s(&["step", "rm", short_prefix, "3", "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let rm_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        rm_json
            .get("task")
            .and_then(|t| t.get("steps_total"))
            .and_then(|v| v.as_i64()),
        Some(2)
    );

    // 5. note --stdin 默认追加保留历史并附时间戳与 Agent
    let out = execute_todo_command(
        &vec_s(&[
            "note",
            short_prefix,
            "--stdin",
            "--agent",
            "Antigravity",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        Some("## Execution Report\n- All cargo tests passed"),
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let note_json = parse_json(&out.stdout).unwrap();
    let note_text = note_json
        .get("task")
        .and_then(|t| t.get("note"))
        .and_then(|v| v.as_str())
        .unwrap();
    assert!(note_text.starts_with("Initial checklist\n\n["));
    assert!(note_text.contains(" · Antigravity]\n## Execution Report"));

    // 6. done + --append-note + --agent（并滚动生成下一期重复任务）
    let out = execute_todo_command(
        &vec_s(&[
            "done",
            short_prefix,
            "--append-note",
            "Completed cleanly",
            "--agent",
            "Codex",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let done_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        done_json.get("already_completed").and_then(|v| v.as_bool()),
        Some(false)
    );
    let next_id = done_json
        .get("next_task")
        .and_then(|n| n.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    assert_eq!(
        done_json
            .get("next_task")
            .and_then(|n| n.get("due_date"))
            .and_then(|v| v.as_str()),
        Some("2026-12-21")
    );

    // 7. 幂等再次 done
    let out = execute_todo_command(
        &vec_s(&["done", &task_id, "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let done_idemp = parse_json(&out.stdout).unwrap();
    assert_eq!(
        done_idemp.get("already_completed").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(done_idemp.get("next_task"), Some(&JsonValue::Null));

    // 8. reopen + update + show + delete
    let out = execute_todo_command(
        &vec_s(&[
            "reopen",
            &task_id,
            "--append-note",
            "Reopened for follow-up",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);

    let out = execute_todo_command(
        &vec_s(&[
            "update",
            &next_id,
            "--important",
            "false",
            "--due",
            "clear",
            "--assignee",
            "clear",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let upd_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        upd_json
            .get("task")
            .and_then(|t| t.get("due_date"))
            .and_then(|v| v.as_str()),
        Some("")
    );

    let out = execute_todo_command(&vec_s(&["show", &task_id, "--data-dir", dir_s]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    assert!(out.stdout.contains("[OK]"));
    assert!(out.stdout.contains("1. [x] Run unit tests"));
    assert!(out.stdout.contains("2. [ ] Verify bidirectional WAL interop"));

    let out = execute_todo_command(
        &vec_s(&["delete", &next_id, "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn groups_lists_recurrence_attachments_tags_stats_and_export_work_end_to_end() {
    let dir = temp_cli_dir("full_capabilities");
    fs::create_dir_all(&dir).unwrap();
    let dir_s = dir.to_str().unwrap();

    // 准备外部附件原文件（验证 --attach 仅引用绝不复制）
    let doc_a = dir.join("architecture.md");
    let doc_b = dir.join("bench.csv");
    fs::write(&doc_a, b"# Spec").unwrap();
    fs::write(&doc_b, b"metric,ms\ncold,2\n").unwrap();

    // 1. 分组创建 -> 重命名 -> 列表查询
    let out = execute_todo_command(
        &vec_s(&["group", "create", "Engineering", "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let grp_id = parse_json(&out.stdout)
        .unwrap()
        .get("group")
        .and_then(|g| g.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    let out = execute_todo_command(
        &vec_s(&[
            "group",
            "rename",
            "engineering",
            "Core Platform",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("group")
            .and_then(|g| g.get("name"))
            .and_then(|v| v.as_str()),
        Some("Core Platform")
    );

    // 2. 清单直接创建进分组 -> 重命名 -> 新建独立清单移入再移出
    let out = execute_todo_command(
        &vec_s(&[
            "list",
            "create",
            "Q4 Roadmap",
            "--group",
            "Core Platform",
            "--color",
            "teal",
            "--icon",
            "rocket",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let list1 = parse_json(&out.stdout).unwrap();
    let list1_id = list1
        .get("list")
        .and_then(|l| l.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    assert_eq!(
        list1
            .get("list")
            .and_then(|l| l.get("group_id"))
            .and_then(|v| v.as_str()),
        Some(grp_id.as_str())
    );

    let out = execute_todo_command(
        &vec_s(&[
            "list",
            "rename",
            "Q4 Roadmap",
            "Q4 Delivery",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);

    let out = execute_todo_command(
        &vec_s(&["list", "create", "Temp Scratch", "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let scratch_id = parse_json(&out.stdout)
        .unwrap()
        .get("list")
        .and_then(|l| l.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    // 移入分组并验证 groups 统计
    let out = execute_todo_command(
        &vec_s(&[
            "list",
            "move",
            &scratch_id,
            "--group",
            "Core Platform",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let out = execute_todo_command(&vec_s(&["groups", "--data-dir", dir_s, "--json"]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    let grps_json = parse_json(&out.stdout).unwrap();
    assert_eq!(
        grps_json
            .get("groups")
            .and_then(|a| a.as_array())
            .unwrap()[0]
            .get("list_count")
            .and_then(|v| v.as_i64()),
        Some(2)
    );

    // 移出分组 (--group none)
    let out = execute_todo_command(
        &vec_s(&[
            "list",
            "move",
            &scratch_id,
            "--group",
            "none",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("list")
            .and_then(|l| l.get("group_id"))
            .and_then(|v| v.as_str()),
        Some("")
    );

    // 3. 创建带复杂重复规则 (--repeat weekly --repeat-interval 2 --repeat-days 1,4) 与外部附件引用的任务
    let out = execute_todo_command(
        &vec_s(&[
            "add",
            "Biweekly Sync #ops",
            "--list",
            "Q4 Delivery",
            "--due",
            "2026-12-14",
            "--repeat",
            "weekly",
            "--repeat-interval",
            "2",
            "--repeat-days",
            "1,4",
            "--attach",
            doc_a.to_str().unwrap(),
            "--important",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let add_j = parse_json(&out.stdout).unwrap();
    let tid = add_j
        .get("task")
        .and_then(|t| t.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    assert_eq!(
        add_j
            .get("task")
            .and_then(|t| t.get("recurrence_interval"))
            .and_then(|v| v.as_i64()),
        Some(2)
    );
    // 绝不创建托管副本目录
    assert!(!dir.join("attachments").exists());

    // 4. update 追加第二个附件 + --tag-add + --tag-rm
    let out = execute_todo_command(
        &vec_s(&[
            "update",
            &tid,
            "--attach",
            doc_b.to_str().unwrap(),
            "--tag-add",
            "p0",
            "--tag-add",
            "#backend",
            "--tag-rm",
            "ops",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let upd_j = parse_json(&out.stdout).unwrap();
    let atts = upd_j
        .get("task")
        .and_then(|t| t.get("attachments"))
        .and_then(|v| v.as_array())
        .unwrap();
    assert_eq!(atts.len(), 2);
    assert_eq!(
        atts[0].get("is_managed_copy").and_then(|v| v.as_bool()),
        Some(false)
    );
    let tags: Vec<&str> = upd_j
        .get("task")
        .and_then(|t| t.get("tags"))
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert_eq!(tags, vec!["p0", "backend"]);

    // 5. 完成双周周一任务 -> 自动滚到本周四 2026-12-17；再完成 -> 滚到 2 周后周一 2026-12-28
    let out = execute_todo_command(&vec_s(&["done", &tid, "--data-dir", dir_s, "--json"]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    let d1 = parse_json(&out.stdout).unwrap();
    let thu_id = d1
        .get("next_task")
        .and_then(|n| n.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    assert_eq!(
        d1.get("next_task")
            .and_then(|n| n.get("due_date"))
            .and_then(|v| v.as_str()),
        Some("2026-12-17")
    );

    let out = execute_todo_command(
        &vec_s(&["done", &thu_id, "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let d2 = parse_json(&out.stdout).unwrap();
    assert_eq!(
        d2.get("next_task")
            .and_then(|n| n.get("due_date"))
            .and_then(|v| v.as_str()),
        Some("2026-12-28")
    );

    // 6. stats 验证计数完整准确
    let out = execute_todo_command(&vec_s(&["stats", "--data-dir", dir_s, "--json"]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    let stats_j = parse_json(&out.stdout).unwrap();
    assert_eq!(stats_j.get("groups_count").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(stats_j.get("lists_count").and_then(|v| v.as_i64()), Some(2));
    assert_eq!(stats_j.get("tasks_open").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(
        stats_j.get("tasks_completed").and_then(|v| v.as_i64()),
        Some(2)
    );

    // 7. export Markdown (stdout) 与 JSON (--output 文件)
    let out = execute_todo_command(
        &vec_s(&["export", "--format", "markdown", "--data-dir", dir_s]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert!(out.stdout.contains("## Q4 Delivery [group: Core Platform]"));
    assert!(out.stdout.contains("Biweekly Sync #ops"));
    assert!(out.stdout.contains("[FILE] architecture.md"));

    let export_json_file = dir.join("exports").join("snapshot.json");
    let out = execute_todo_command(
        &vec_s(&[
            "export",
            "--format",
            "json",
            "--output",
            export_json_file.to_str().unwrap(),
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let exported_raw = fs::read_to_string(&export_json_file).expect("read exported json");
    let exported_db = parse_json(&exported_raw).expect("valid exported snapshot");
    assert_eq!(
        exported_db
            .get("tasks")
            .and_then(|v| v.as_array())
            .map(|a| a.len()),
        Some(3)
    );

    // 8. 删除分组绝不删清单与任务；删除清单保留任务归入 Tasks vs --delete-tasks 删净
    let out = execute_todo_command(
        &vec_s(&["group", "delete", "Core Platform", "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("ungrouped_lists")
            .and_then(|v| v.as_i64()),
        Some(1)
    );

    // 在 Temp Scratch 加一个任务并用 --delete-tasks 连同任务一起删
    let out = execute_todo_command(
        &vec_s(&[
            "add",
            "Ephemeral item",
            "--list",
            &scratch_id,
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let out = execute_todo_command(
        &vec_s(&[
            "list",
            "delete",
            &scratch_id,
            "--delete-tasks",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("affected_tasks")
            .and_then(|v| v.as_i64()),
        Some(1)
    );

    // 删除 Q4 Delivery（不传 --delete-tasks），原有 3 条任务安全迁移至 Tasks
    let out = execute_todo_command(
        &vec_s(&["list", "delete", &list1_id, "--data-dir", dir_s, "--json"]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("affected_tasks")
            .and_then(|v| v.as_i64()),
        Some(3)
    );
    let out = execute_todo_command(
        &vec_s(&[
            "tasks",
            "--view",
            "tasks",
            "--status",
            "all",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("count")
            .and_then(|v| v.as_i64()),
        Some(3)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn help_output_contains_no_emoji_and_documents_full_cli_surface() {
    let out = execute_todo_command(&vec_s(&["--help"]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    assert!(out.stdout.contains("RECOMMENDED AI AGENT WORKFLOW:"));
    assert!(out.stdout.contains("group create"));
    assert!(out.stdout.contains("list move"));
    assert!(out.stdout.contains("step rename"));
    assert!(out.stdout.contains("report <task-id>"));
    assert!(out.stdout.contains("--work-state"));
    assert!(out.stdout.contains("export"));
    assert!(out.stdout.contains("stats"));
    assert!(
        out.stdout.chars().all(|c| (c as u32) < 0x1F000),
        "help output must not contain Unicode Emoji"
    );
}

#[test]
fn todo_report_step_error_resolve_work_state_and_json_contract() {
    let dir = temp_cli_dir("report_ledger");
    let dir_s = dir.to_str().unwrap();

    // 1. 创建含 2 个子步骤的任务
    let out = execute_todo_command(
        &vec_s(&[
            "add",
            "Ship v1.8 ledger",
            "--step",
            "Run cargo tests",
            "--step",
            "Verify packaged smoke",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let add_j = parse_json(&out.stdout).unwrap();
    let tid = add_j
        .get("task")
        .and_then(|t| t.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    // 2. AI 汇报步骤 1 异常阻塞并附产出物日志
    let out = execute_todo_command(
        &vec_s(&[
            "report",
            &tid,
            "--step",
            "1",
            "--kind",
            "error",
            "--agent",
            "claude-code",
            "--summary",
            "Unit test failed on missing API key",
            "--detail",
            "HTTP 401 when calling staging endpoint",
            "--artifact",
            "logs/test_run.log",
            "--notify",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let rep1 = parse_json(&out.stdout).unwrap();
    assert_eq!(rep1.get("work_state").and_then(|v| v.as_str()), Some("blocked"));
    assert_eq!(rep1.get("notify_requested").and_then(|v| v.as_bool()), Some(true));
    let err_entry_id = rep1
        .get("entry")
        .and_then(|e| e.get("id"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    assert_eq!(
        rep1.get("task")
            .and_then(|t| t.get("unresolved_errors"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    assert_eq!(
        rep1.get("task")
            .and_then(|t| t.get("steps"))
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|s| s.get("status"))
            .and_then(|v| v.as_str()),
        Some("blocked")
    );

    // 3. attention 视图 + --work-state blocked 精准筛选命中
    let out = execute_todo_command(
        &vec_s(&[
            "tasks",
            "--view",
            "attention",
            "--work-state",
            "blocked",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    let q_j = parse_json(&out.stdout).unwrap();
    assert_eq!(q_j.get("count").and_then(|v| v.as_i64()), Some(1));

    // 4. stats 显示 attention=1
    let out = execute_todo_command(&vec_s(&["stats", "--data-dir", dir_s, "--json"]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("smart_views")
            .and_then(|s| s.get("attention"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );

    // 5. 人类拍板解决该异常并一步勾完步骤 1（支持 entry 短前缀）
    let prefix = &err_entry_id[..err_entry_id.len().min(10)];
    let out = execute_todo_command(
        &vec_s(&[
            "report",
            &tid,
            "--resolve",
            prefix,
            "--kind",
            "decision",
            "--agent",
            "human",
            "--summary",
            "Switch to mock endpoint in CI",
            "--step-done",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK, "stderr={}", out.stderr);
    let rep2 = parse_json(&out.stdout).unwrap();
    assert_eq!(
        rep2.get("resolved_entry_id").and_then(|v| v.as_str()),
        Some(err_entry_id.as_str())
    );
    assert_eq!(
        rep2.get("work_state").and_then(|v| v.as_str()),
        Some("in_progress")
    );
    assert_eq!(
        rep2.get("task")
            .and_then(|t| t.get("unresolved_errors"))
            .and_then(|v| v.as_i64()),
        Some(0)
    );
    assert_eq!(
        rep2.get("task")
            .and_then(|t| t.get("steps"))
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|s| s.get("completed"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        rep2.get("task")
            .and_then(|t| t.get("steps"))
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|s| s.get("status_summary"))
            .and_then(|v| v.as_str()),
        Some("Switch to mock endpoint in CI")
    );

    // 6. AI 汇报步骤 2 待验收
    let out = execute_todo_command(
        &vec_s(&[
            "report",
            &tid,
            "--step",
            "2",
            "--kind",
            "review",
            "--agent",
            "claude-code",
            "--summary",
            "Smoke suite passed, ready for sign-off",
            "--data-dir",
            dir_s,
            "--json",
        ]),
        None,
    );
    assert_eq!(out.exit_code, EXIT_OK);
    assert_eq!(
        parse_json(&out.stdout)
            .unwrap()
            .get("work_state")
            .and_then(|v| v.as_str()),
        Some("ready_for_review")
    );

    // 7. show 人类可读输出展示 work_state、Ledger 时间线与 artifacts 且 0 Emoji
    let out = execute_todo_command(&vec_s(&["show", &tid, "--data-dir", dir_s]), None);
    assert_eq!(out.exit_code, EXIT_OK);
    assert!(out.stdout.contains("work_state=ready_for_review"));
    assert!(out.stdout.contains("Ledger (3):"));
    assert!(out.stdout.contains("logs/test_run.log"));
    assert!(out.stdout.contains("[RESOLVED]"));
    assert!(out.stdout.chars().all(|c| (c as u32) < 0x1F000));

    let _ = fs::remove_dir_all(&dir);
}

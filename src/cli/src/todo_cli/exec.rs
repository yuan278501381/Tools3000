// ─────────────────────────────────────────────────────────────────────────────
// todo_cli/exec.rs — `t3k todo` 命令执行分发器
// ─────────────────────────────────────────────────────────────────────────────

use super::parse::parse_todo_args;
use super::render::{
    emit_store_error, emit_usage_error, format_task_detail_human, format_task_row_human,
    format_todo_help, group_summary_to_json, list_summary_to_json, ok_json, ok_text,
};
use super::{
    ExportFormat, GroupAction, ListManageAction, NoteInputMode, StepAction, TodoExecOutput,
    TodoSubcommand,
};
use crate::constants::EXIT_OK;
use crate::json::JsonValue;
use crate::todo_store::{
    resolve_todo_data_dir, truncate_single_line, AddTaskRequest, CliTodoStore, LedgerReportRequest,
    NoteMutation, TaskQueryFilter, TodoStoreError, UpdateTaskPatch,
};
use std::fs;
use std::io::{self, Read};
use std::path::Path;

pub fn execute_todo_command(args: &[String], stdin_override: Option<&str>) -> TodoExecOutput {
    let want_json_on_parse_err = args.iter().any(|a| a == "--json");
    let parsed = match parse_todo_args(args) {
        Ok(p) => p,
        Err(msg) => return emit_usage_error(&msg, want_json_on_parse_err),
    };

    if matches!(parsed.subcommand, TodoSubcommand::Help) {
        return TodoExecOutput {
            exit_code: EXIT_OK,
            stdout: format_todo_help(),
            stderr: String::new(),
        };
    }

    let data_dir = resolve_todo_data_dir(parsed.data_dir.as_deref());
    let mut store = match CliTodoStore::open(&data_dir) {
        Ok(s) => s,
        Err(err) => return emit_store_error(&err, parsed.json),
    };

    match parsed.subcommand {
        TodoSubcommand::Help => unreachable!(),
        TodoSubcommand::Groups => {
            let groups = store.groups_summary();
            if parsed.json {
                let arr: Vec<JsonValue> = groups
                    .iter()
                    .map(|g| group_summary_to_json(&store, g))
                    .collect();
                let mut root = JsonValue::object();
                root.insert("success", JsonValue::Bool(true));
                root.insert("count", JsonValue::Int(groups.len() as i64));
                root.insert("groups", JsonValue::Array(arr));
                ok_json(&root)
            } else if groups.is_empty() {
                ok_text("[INFO] No list groups yet.\n".to_string())
            } else {
                let mut out = format!("[OK] Groups ({}):\n", groups.len());
                for g in &groups {
                    out.push_str(&format!(
                        "  {:<24} {:<18} collapsed={} lists={} open={}/{} tasks\n",
                        g.group.id,
                        g.group.name,
                        g.group.collapsed,
                        g.lists.len(),
                        g.open_task_count,
                        g.total_task_count
                    ));
                    for l in &g.lists {
                        out.push_str(&format!(
                            "    - {:<22} {:<18} open={}/{}\n",
                            l.list.id, l.list.name, l.open_count, l.total_count
                        ));
                    }
                }
                ok_text(out)
            }
        }
        TodoSubcommand::Group(action) => match action {
            GroupAction::Create { name } => match store.create_group(&name) {
                Ok(group) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("group", group.to_json());
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Created group '{}' (id={})\n",
                            group.name, group.id
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
            GroupAction::Rename {
                group_ref,
                new_name,
            } => match store.rename_group(&group_ref, &new_name) {
                Ok(group) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("group", group.to_json());
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Renamed group {} to '{}'\n",
                            group.id, group.name
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
            GroupAction::Delete { group_ref } => match store.delete_group(&group_ref) {
                Ok((group, ungrouped)) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("deleted_id", JsonValue::String(group.id));
                        root.insert("name", JsonValue::String(group.name));
                        root.insert("ungrouped_lists", JsonValue::Int(ungrouped as i64));
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Deleted group '{}' ({}); {} list(s) moved to top level\n",
                            group.name, group.id, ungrouped
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
        },
        TodoSubcommand::Lists => {
            let counts = store.smart_counts();
            let groups = store.groups_summary();
            let lists = store.lists_summary();
            if parsed.json {
                let mut smart = JsonValue::object();
                smart.insert("my_day", JsonValue::Int(counts.my_day as i64));
                smart.insert("important", JsonValue::Int(counts.important as i64));
                smart.insert("planned", JsonValue::Int(counts.planned as i64));
                smart.insert("assigned", JsonValue::Int(counts.assigned as i64));
                smart.insert("all", JsonValue::Int(counts.all_active as i64));
                smart.insert("tasks", JsonValue::Int(counts.tasks_inbox as i64));
                smart.insert("completed", JsonValue::Int(counts.completed as i64));
                smart.insert("attention", JsonValue::Int(counts.attention as i64));

                let group_arr: Vec<JsonValue> = groups
                    .iter()
                    .map(|g| group_summary_to_json(&store, g))
                    .collect();
                let list_arr: Vec<JsonValue> = lists
                    .iter()
                    .map(|item| list_summary_to_json(&store, item))
                    .collect();

                let mut root = JsonValue::object();
                root.insert("success", JsonValue::Bool(true));
                root.insert(
                    "data_dir",
                    JsonValue::String(store.data_dir().display().to_string()),
                );
                root.insert("smart_views", smart);
                root.insert("groups", JsonValue::Array(group_arr));
                root.insert("lists", JsonValue::Array(list_arr));
                ok_json(&root)
            } else {
                let mut out = String::new();
                out.push_str(&format!(
                    "[OK] Smart Views (dir={})\n",
                    store.data_dir().display()
                ));
                out.push_str(&format!(
                    "  my_day={:<4} important={:<4} planned={:<4} assigned={:<4} attention={:<4} all={:<4} tasks={:<4} completed={}\n",
                    counts.my_day,
                    counts.important,
                    counts.planned,
                    counts.assigned,
                    counts.attention,
                    counts.all_active,
                    counts.tasks_inbox,
                    counts.completed
                ));
                if !groups.is_empty() {
                    out.push_str(&format!("[INFO] Groups ({}):\n", groups.len()));
                    for g in &groups {
                        out.push_str(&format!(
                            "  {:<24} {:<18} lists={}\n",
                            g.group.id,
                            g.group.name,
                            g.lists.len()
                        ));
                    }
                }
                if lists.is_empty() {
                    out.push_str("[INFO] No custom lists yet.\n");
                } else {
                    out.push_str(&format!("[INFO] Custom Lists ({}):\n", lists.len()));
                    for item in &lists {
                        let grp_tag = if item.list.group_id.is_empty() {
                            String::new()
                        } else {
                            format!(" group={}", store.group_display_name(&item.list.group_id))
                        };
                        out.push_str(&format!(
                            "  {:<24} {:<18} color={:<6} open={}/{} total{}\n",
                            item.list.id,
                            item.list.name,
                            item.list.color,
                            item.open_count,
                            item.total_count,
                            grp_tag
                        ));
                    }
                }
                ok_text(out)
            }
        }
        TodoSubcommand::ListManage(action) => match action {
            ListManageAction::Create {
                name,
                group,
                color,
                icon,
            } => match store.create_list(
                &name,
                group.as_deref(),
                color.as_deref(),
                icon.as_deref(),
            ) {
                Ok(list) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("list", list.to_json());
                        ok_json(&root)
                    } else {
                        let grp = if list.group_id.is_empty() {
                            String::new()
                        } else {
                            format!(", group={}", store.group_display_name(&list.group_id))
                        };
                        ok_text(format!(
                            "[OK] Created list '{}' (id={}, color={}, icon={}{})\n",
                            list.name, list.id, list.color, list.icon, grp
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
            ListManageAction::Rename { list_ref, new_name } => {
                match store.rename_list(&list_ref, &new_name) {
                    Ok(list) => {
                        if parsed.json {
                            let mut root = JsonValue::object();
                            root.insert("success", JsonValue::Bool(true));
                            root.insert("list", list.to_json());
                            ok_json(&root)
                        } else {
                            ok_text(format!(
                                "[OK] Renamed list {} to '{}'\n",
                                list.id, list.name
                            ))
                        }
                    }
                    Err(err) => emit_store_error(&err, parsed.json),
                }
            }
            ListManageAction::Move { list_ref, group } => {
                match store.move_list_to_group(&list_ref, group.as_deref()) {
                    Ok(list) => {
                        if parsed.json {
                            let mut root = JsonValue::object();
                            root.insert("success", JsonValue::Bool(true));
                            root.insert("list", list.to_json());
                            ok_json(&root)
                        } else if list.group_id.is_empty() {
                            ok_text(format!(
                                "[OK] Moved list '{}' ({}) out of group to top level\n",
                                list.name, list.id
                            ))
                        } else {
                            ok_text(format!(
                                "[OK] Moved list '{}' ({}) into group '{}' ({})\n",
                                list.name,
                                list.id,
                                store.group_display_name(&list.group_id),
                                list.group_id
                            ))
                        }
                    }
                    Err(err) => emit_store_error(&err, parsed.json),
                }
            }
            ListManageAction::Delete {
                list_ref,
                delete_tasks,
            } => match store.delete_list(&list_ref, delete_tasks) {
                Ok((list, affected_tasks)) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("deleted_id", JsonValue::String(list.id));
                        root.insert("name", JsonValue::String(list.name));
                        root.insert("delete_tasks", JsonValue::Bool(delete_tasks));
                        root.insert("affected_tasks", JsonValue::Int(affected_tasks as i64));
                        ok_json(&root)
                    } else if delete_tasks {
                        ok_text(format!(
                            "[OK] Deleted list '{}' ({}) along with {} task(s)\n",
                            list.name, list.id, affected_tasks
                        ))
                    } else {
                        ok_text(format!(
                            "[OK] Deleted list '{}' ({}); {} task(s) moved to Tasks\n",
                            list.name, list.id, affected_tasks
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
        },
        TodoSubcommand::ListTasks {
            view,
            status,
            work_state,
            tag,
            query,
            limit,
        } => {
            let filter = TaskQueryFilter {
                view,
                status,
                work_state,
                tag,
                query,
                limit,
            };
            match store.query_tasks(&filter) {
                Ok(res) => {
                    if parsed.json {
                        let items: Vec<JsonValue> = res
                            .tasks
                            .iter()
                            .map(|t| store.task_summary_to_json(t))
                            .collect();
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("view_id", JsonValue::String(res.view_id));
                        root.insert("view_name", JsonValue::String(res.view_name));
                        root.insert("count", JsonValue::Int(res.tasks.len() as i64));
                        root.insert("total", JsonValue::Int(res.total_matched as i64));
                        root.insert("truncated", JsonValue::Bool(res.truncated));
                        root.insert("tasks", JsonValue::Array(items));
                        ok_json(&root)
                    } else {
                        let mut out = String::new();
                        out.push_str(&format!(
                            "[OK] View '{}' ({} shown / {} total{})\n",
                            res.view_name,
                            res.tasks.len(),
                            res.total_matched,
                            if res.truncated { ", truncated" } else { "" }
                        ));
                        for t in &res.tasks {
                            out.push_str(&format_task_row_human(&store, t));
                        }
                        ok_text(out)
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            }
        }
        TodoSubcommand::Show { id } => match store.get_task_by_ref(&id) {
            Ok(task) => {
                if parsed.json {
                    let mut root = JsonValue::object();
                    root.insert("success", JsonValue::Bool(true));
                    root.insert("task", store.task_detail_to_json(&task));
                    ok_json(&root)
                } else {
                    ok_text(format_task_detail_human(&store, &task))
                }
            }
            Err(err) => emit_store_error(&err, parsed.json),
        },
        TodoSubcommand::Add {
            title,
            list,
            note,
            due,
            remind,
            important,
            my_day,
            steps,
            assignee,
            recurrence,
            recurrence_interval,
            recurrence_weekdays,
            attach_paths,
            extra_tags,
        } => {
            let req = AddTaskRequest {
                title,
                list,
                note,
                due_expr: due,
                remind_expr: remind,
                important,
                my_day,
                steps,
                assignee,
                recurrence,
                recurrence_interval,
                recurrence_weekdays,
                attach_paths,
                extra_tags,
            };
            match store.add_task(req) {
                Ok(task) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("task", store.task_detail_to_json(&task));
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Added task {} \"{}\" (list={}, steps={}, attachments={})\n",
                            task.id,
                            truncate_single_line(&task.title, 72),
                            store.list_display_name(&task.list_id),
                            task.steps.len(),
                            task.attachments.len()
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            }
        }
        TodoSubcommand::Done {
            id,
            note,
            append_note,
            agent,
        } => {
            let note_mut = if let Some(n) = note {
                Some(NoteMutation::Set(n))
            } else {
                append_note.map(NoteMutation::Append)
            };
            match store.mark_done(&id, note_mut, agent.as_deref()) {
                Ok(res) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("already_completed", JsonValue::Bool(res.already_completed));
                        root.insert("task", store.task_detail_to_json(&res.task));
                        root.insert(
                            "next_task",
                            match &res.next_task {
                                Some(nt) => store.task_detail_to_json(nt),
                                None => JsonValue::Null,
                            },
                        );
                        ok_json(&root)
                    } else {
                        let mut out = String::new();
                        if res.already_completed {
                            out.push_str(&format!(
                                "[INFO] Task {} was already completed: \"{}\"\n",
                                res.task.id,
                                truncate_single_line(&res.task.title, 72)
                            ));
                        } else {
                            out.push_str(&format!(
                                "[OK] Completed task {} \"{}\"\n",
                                res.task.id,
                                truncate_single_line(&res.task.title, 72)
                            ));
                        }
                        if let Some(nt) = &res.next_task {
                            out.push_str(&format!(
                                "[INFO] Created next recurring occurrence {} (due={})\n",
                                nt.id, nt.due_date
                            ));
                        }
                        ok_text(out)
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            }
        }
        TodoSubcommand::Reopen {
            id,
            append_note,
            agent,
        } => match store.reopen_task(&id, append_note.as_deref(), agent.as_deref()) {
            Ok(res) => {
                if parsed.json {
                    let mut root = JsonValue::object();
                    root.insert("success", JsonValue::Bool(true));
                    root.insert("already_open", JsonValue::Bool(res.already_open));
                    root.insert("task", store.task_detail_to_json(&res.task));
                    ok_json(&root)
                } else if res.already_open {
                    ok_text(format!(
                        "[INFO] Task {} was already open: \"{}\"\n",
                        res.task.id,
                        truncate_single_line(&res.task.title, 72)
                    ))
                } else {
                    ok_text(format!(
                        "[OK] Reopened task {} \"{}\"\n",
                        res.task.id,
                        truncate_single_line(&res.task.title, 72)
                    ))
                }
            }
            Err(err) => emit_store_error(&err, parsed.json),
        },
        TodoSubcommand::Note { id, mode, agent } => {
            let (mutation, mode_label) = match mode {
                NoteInputMode::Set(text) => (NoteMutation::Set(text), "set"),
                NoteInputMode::Append(text) => (NoteMutation::Append(text), "append"),
                NoteInputMode::Stdin { append } => {
                    let content = match stdin_override {
                        Some(s) => s.to_string(),
                        None => {
                            let mut buf = String::new();
                            if let Err(e) = io::stdin().read_to_string(&mut buf) {
                                return emit_store_error(
                                    &TodoStoreError::Storage(format!("read stdin failed: {e}")),
                                    parsed.json,
                                );
                            }
                            buf
                        }
                    };
                    if append {
                        (NoteMutation::Append(content), "append")
                    } else {
                        (NoteMutation::Set(content), "set")
                    }
                }
            };
            match store.mutate_note(&id, mutation, agent.as_deref()) {
                Ok(task) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("mode", JsonValue::String(mode_label.to_string()));
                        root.insert("task", store.task_detail_to_json(&task));
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Updated note ({}) on task {} (len={} chars)\n",
                            mode_label,
                            task.id,
                            task.note.chars().count()
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            }
        }
        TodoSubcommand::Update {
            id,
            title,
            due,
            remind,
            important,
            my_day,
            list,
            assignee,
            recurrence,
            recurrence_interval,
            recurrence_weekdays,
            attach_paths,
            tags_add,
            tags_rm,
        } => {
            let patch = UpdateTaskPatch {
                title,
                due,
                remind,
                important,
                my_day,
                list,
                assignee,
                recurrence,
                recurrence_interval,
                recurrence_weekdays,
                attach_paths,
                tags_add,
                tags_rm,
            };
            match store.update_task(&id, patch) {
                Ok(task) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("task", store.task_detail_to_json(&task));
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Updated task {} \"{}\"\n",
                            task.id,
                            truncate_single_line(&task.title, 72)
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            }
        }
        TodoSubcommand::Step(action) => match action {
            StepAction::Add { task_id, title } => match store.add_step(&task_id, &title) {
                Ok((task, step)) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("step", step.to_json());
                        root.insert("task", store.task_detail_to_json(&task));
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Added step #{}: {} \"{}\" (task {})\n",
                            task.steps.len(),
                            step.id,
                            step.title,
                            task.id
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
            StepAction::Done { task_id, step_ref } => {
                match store.set_step_completed(&task_id, &step_ref, true) {
                    Ok((task, step, already)) => {
                        if parsed.json {
                            let mut root = JsonValue::object();
                            root.insert("success", JsonValue::Bool(true));
                            root.insert("already_completed", JsonValue::Bool(already));
                            root.insert("step", step.to_json());
                            root.insert("task", store.task_detail_to_json(&task));
                            ok_json(&root)
                        } else {
                            ok_text(format!(
                                "[OK] Step [x] \"{}\" ({}/{}) on task {}\n",
                                step.title,
                                task.steps_done_count(),
                                task.steps.len(),
                                task.id
                            ))
                        }
                    }
                    Err(err) => emit_store_error(&err, parsed.json),
                }
            }
            StepAction::Reopen { task_id, step_ref } => {
                match store.set_step_completed(&task_id, &step_ref, false) {
                    Ok((task, step, already)) => {
                        if parsed.json {
                            let mut root = JsonValue::object();
                            root.insert("success", JsonValue::Bool(true));
                            root.insert("already_open", JsonValue::Bool(already));
                            root.insert("step", step.to_json());
                            root.insert("task", store.task_detail_to_json(&task));
                            ok_json(&root)
                        } else {
                            ok_text(format!(
                                "[OK] Step [ ] \"{}\" ({}/{}) on task {}\n",
                                step.title,
                                task.steps_done_count(),
                                task.steps.len(),
                                task.id
                            ))
                        }
                    }
                    Err(err) => emit_store_error(&err, parsed.json),
                }
            }
            StepAction::Rename {
                task_id,
                step_ref,
                new_title,
            } => match store.rename_step(&task_id, &step_ref, &new_title) {
                Ok((task, step)) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert("step", step.to_json());
                        root.insert("task", store.task_detail_to_json(&task));
                        ok_json(&root)
                    } else {
                        ok_text(format!(
                            "[OK] Renamed step {} to \"{}\" on task {}\n",
                            step.id, step.title, task.id
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            },
            StepAction::Remove { task_id, step_ref } => {
                match store.remove_step(&task_id, &step_ref) {
                    Ok((task, removed)) => {
                        if parsed.json {
                            let mut root = JsonValue::object();
                            root.insert("success", JsonValue::Bool(true));
                            root.insert("removed_step", removed.to_json());
                            root.insert("task", store.task_detail_to_json(&task));
                            ok_json(&root)
                        } else {
                            ok_text(format!(
                                "[OK] Removed step \"{}\" from task {} ({} steps left)\n",
                                removed.title,
                                task.id,
                                task.steps.len()
                            ))
                        }
                    }
                    Err(err) => emit_store_error(&err, parsed.json),
                }
            }
        },
        TodoSubcommand::Report {
            id,
            step,
            kind,
            actor,
            summary,
            detail,
            artifacts,
            step_done,
            resolve,
            notify,
        } => {
            let req = LedgerReportRequest {
                step_ref: step,
                kind,
                actor,
                summary,
                detail,
                artifacts,
                mark_step_done: step_done,
                resolve_entry_ref: resolve,
            };
            match store.report_task_ledger(&id, req) {
                Ok(res) => {
                    if parsed.json {
                        let mut root = JsonValue::object();
                        root.insert("success", JsonValue::Bool(true));
                        root.insert(
                            "work_state",
                            JsonValue::String(res.task.work_state.as_str().to_string()),
                        );
                        root.insert("entry", res.entry.to_json());
                        root.insert(
                            "resolved_entry_id",
                            match res.resolved_entry_id {
                                Some(rid) => JsonValue::String(rid),
                                None => JsonValue::Null,
                            },
                        );
                        root.insert("notify_requested", JsonValue::Bool(notify));
                        root.insert("task", store.task_detail_to_json(&res.task));
                        ok_json(&root)
                    } else {
                        let step_part = if res.entry.step_title_snapshot.is_empty() {
                            String::new()
                        } else {
                            format!(" step=\"{}\"", res.entry.step_title_snapshot)
                        };
                        let res_part = match &res.resolved_entry_id {
                            Some(rid) => format!(" resolved={}", rid),
                            None => String::new(),
                        };
                        ok_text(format!(
                            "[OK] Reported [{}] {} on task {} (work_state={}{}{}): {}\n",
                            res.entry.kind.as_str().to_ascii_uppercase(),
                            res.entry.id,
                            res.task.id,
                            res.task.work_state.as_str(),
                            step_part,
                            res_part,
                            truncate_single_line(&res.entry.summary, 80)
                        ))
                    }
                }
                Err(err) => emit_store_error(&err, parsed.json),
            }
        }
        TodoSubcommand::Delete { id } => match store.delete_task(&id) {
            Ok(removed) => {
                if parsed.json {
                    let mut root = JsonValue::object();
                    root.insert("success", JsonValue::Bool(true));
                    root.insert("deleted_id", JsonValue::String(removed.id));
                    root.insert("title", JsonValue::String(removed.title));
                    ok_json(&root)
                } else {
                    ok_text(format!(
                        "[OK] Deleted task {} \"{}\"\n",
                        removed.id,
                        truncate_single_line(&removed.title, 72)
                    ))
                }
            }
            Err(err) => emit_store_error(&err, parsed.json),
        },
        TodoSubcommand::Stats => {
            let st = store.stats();
            if parsed.json {
                let mut smart = JsonValue::object();
                smart.insert("my_day", JsonValue::Int(st.smart_counts.my_day as i64));
                smart.insert("important", JsonValue::Int(st.smart_counts.important as i64));
                smart.insert("planned", JsonValue::Int(st.smart_counts.planned as i64));
                smart.insert("assigned", JsonValue::Int(st.smart_counts.assigned as i64));
                smart.insert("all", JsonValue::Int(st.smart_counts.all_active as i64));
                smart.insert("tasks", JsonValue::Int(st.smart_counts.tasks_inbox as i64));
                smart.insert("completed", JsonValue::Int(st.smart_counts.completed as i64));
                smart.insert("attention", JsonValue::Int(st.smart_counts.attention as i64));

                let mut root = JsonValue::object();
                root.insert("success", JsonValue::Bool(true));
                root.insert(
                    "data_dir",
                    JsonValue::String(store.data_dir().display().to_string()),
                );
                root.insert("smart_views", smart);
                root.insert("groups_count", JsonValue::Int(st.groups_count as i64));
                root.insert("lists_count", JsonValue::Int(st.lists_count as i64));
                root.insert("tasks_total", JsonValue::Int(st.tasks_total as i64));
                root.insert("tasks_open", JsonValue::Int(st.tasks_open as i64));
                root.insert("tasks_completed", JsonValue::Int(st.tasks_completed as i64));
                root.insert("steps_total", JsonValue::Int(st.steps_total as i64));
                root.insert("steps_done", JsonValue::Int(st.steps_done as i64));
                ok_json(&root)
            } else {
                let mut out = String::new();
                out.push_str(&format!(
                    "[OK] To Do Statistics (dir={})\n",
                    store.data_dir().display()
                ));
                out.push_str(&format!(
                    "  Overview:    groups={}  lists={}  tasks={} (open={}, completed={})  steps={}/{}\n",
                    st.groups_count,
                    st.lists_count,
                    st.tasks_total,
                    st.tasks_open,
                    st.tasks_completed,
                    st.steps_done,
                    st.steps_total
                ));
                out.push_str(&format!(
                    "  Smart Views: my_day={}  important={}  planned={}  assigned={}  attention={}  all={}  tasks={}  completed={}\n",
                    st.smart_counts.my_day,
                    st.smart_counts.important,
                    st.smart_counts.planned,
                    st.smart_counts.assigned,
                    st.smart_counts.attention,
                    st.smart_counts.all_active,
                    st.smart_counts.tasks_inbox,
                    st.smart_counts.completed
                ));
                ok_text(out)
            }
        }
        TodoSubcommand::Export {
            format,
            view,
            output,
        } => {
            let exported = match format {
                ExportFormat::Markdown => store.export_markdown(view.as_deref()),
                ExportFormat::Json => store.export_json(view.as_deref()),
            };
            let (content, task_count) = match exported {
                Ok(pair) => pair,
                Err(err) => return emit_store_error(&err, parsed.json),
            };
            if let Some(out_path) = output {
                let p = Path::new(&out_path);
                if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                    if let Err(e) = fs::create_dir_all(parent) {
                        return emit_store_error(
                            &TodoStoreError::Storage(format!(
                                "create export parent dir failed: {e}"
                            )),
                            parsed.json,
                        );
                    }
                }
                if let Err(e) = fs::write(p, content.as_bytes()) {
                    return emit_store_error(
                        &TodoStoreError::Storage(format!("write export file failed: {e}")),
                        parsed.json,
                    );
                }
                if parsed.json {
                    let mut root = JsonValue::object();
                    root.insert("success", JsonValue::Bool(true));
                    root.insert("format", JsonValue::String(format.as_str().to_string()));
                    root.insert("output", JsonValue::String(out_path));
                    root.insert("bytes", JsonValue::Int(content.len() as i64));
                    root.insert("task_count", JsonValue::Int(task_count as i64));
                    ok_json(&root)
                } else {
                    ok_text(format!(
                        "[OK] Exported {} task(s) as {} to {} ({} bytes)\n",
                        task_count,
                        format.as_str(),
                        out_path,
                        content.len()
                    ))
                }
            } else {
                ok_text(content)
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// todo_cli/render.rs — 帮助文本、人类可读渲染与统一 JSON/错误输出封装
// ─────────────────────────────────────────────────────────────────────────────

use super::TodoExecOutput;
use crate::constants::{CLI_NAME, CLI_VERSION, EXIT_OK, EXIT_TODO_ERROR, EXIT_USAGE};
use crate::json::JsonValue;
use crate::todo_store::{
    truncate_single_line, CliTodoStore, GroupSummary, ListSummary, RecurrenceRule, TodoStoreError,
    TodoTask,
};

pub fn format_todo_help() -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "{} {} todo - Tools3000 Full-Featured Local To Do CLI\n\n",
        CLI_NAME, CLI_VERSION
    ));
    s.push_str("USAGE:\n");
    s.push_str(&format!(
        "  {} todo [--data-dir <DIR>] [--json] <SUBCOMMAND> [OPTIONS]\n\n",
        CLI_NAME
    ));
    s.push_str("GROUPS:\n");
    s.push_str("  groups                                       List all list groups with member lists\n");
    s.push_str("  group create <name>                          Create a list group (alias: group add)\n");
    s.push_str("  group rename <group> <new-name>              Rename a group (by id, prefix, or name)\n");
    s.push_str("  group delete <group>                         Delete a group (ungroups lists safely; alias: group rm)\n\n");
    s.push_str("LISTS:\n");
    s.push_str("  lists                                        List smart view counts, groups, and custom lists\n");
    s.push_str("  list create <name> [--group <g>] [--color <c>] [--icon <i>]   Create a list (alias: list-create)\n");
    s.push_str("  list rename <list> <new-name>                Rename a custom list\n");
    s.push_str("  list move <list> --group <group|none>        Move list into a group or back to top level\n");
    s.push_str("  list delete <list> [--delete-tasks]          Delete a list (default keeps tasks in Tasks; alias: list rm)\n\n");
    s.push_str("TASKS:\n");
    s.push_str("  tasks [OPTIONS]                              Query tasks (aliases: list, ls)\n");
    s.push_str("                                               (--view, --status open|done|all, --work-state, --tag, --query, --limit)\n");
    s.push_str("  show <id>                                    Show full task details, note, steps, and attachments\n");
    s.push_str("  add <title> [OPTIONS]                        Create a task (--list, --note, --due, --remind,\n");
    s.push_str("                                               --important, --my-day, --step <text>..., --assignee,\n");
    s.push_str("                                               --repeat, --repeat-interval, --repeat-days, --attach)\n");
    s.push_str("  done <id> [OPTIONS]                          Idempotently mark done (--note | --append-note, --agent)\n");
    s.push_str("  reopen <id> [OPTIONS]                        Reopen a completed task (--append-note, --agent)\n");
    s.push_str("  note <id> (--set | --append | --stdin)       Set or timestamp-append detailed notes (--agent)\n");
    s.push_str("  update <id> [OPTIONS]                        Update fields (--title, --due, --remind, --important,\n");
    s.push_str("                                               --my-day, --list, --assignee, --repeat, --repeat-interval,\n");
    s.push_str("                                               --repeat-days, --attach, --tag-add, --tag-rm)\n");
    s.push_str("  delete <id>                                  Delete a task (alias: rm)\n\n");
    s.push_str("STEPS:\n");
    s.push_str("  step add <task-id> <step-title>              Add a subtask step\n");
    s.push_str("  step done <task-id> <step-id-or-index>       Idempotently check a step (1-based index or id prefix)\n");
    s.push_str("  step reopen <task-id> <step-id-or-index>     Uncheck a step\n");
    s.push_str("  step rename <task-id> <step-id-or-idx> <t>   Rename a step\n");
    s.push_str("  step rm <task-id> <step-id-or-index>         Remove a step\n\n");
    s.push_str("LEDGER & AGENT REPORTS:\n");
    s.push_str("  report <task-id> [OPTIONS]                   Append task/step progress, error, pending, decision, or review entry\n");
    s.push_str("                                               (--step <N|id>, --kind progress|error|pending|decision|review|note,\n");
    s.push_str("                                                --agent <name>, --summary <text>, --detail <text>,\n");
    s.push_str("                                                --artifact <path>..., --step-done, --resolve <entry-id>, --notify)\n\n");
    s.push_str("STATS & EXPORT:\n");
    s.push_str("  stats                                        Show smart view, group, list, and task statistics\n");
    s.push_str("  export [--format markdown|json] [--view <v>] [--output <file>]\n");
    s.push_str("                                               Export all or a specific view to Markdown or JSON\n\n");
    s.push_str("COMMON OPTIONS:\n");
    s.push_str("  --json                                       Emit compact machine-readable JSON\n");
    s.push_str("  --data-dir <DIR>                             Override To Do storage directory (or TOOLS3000_TODO_DIR)\n\n");
    s.push_str("CONVENTIONS:\n");
    s.push_str("  - <id> supports unique short prefixes (e.g. task_194ab -> task_194ab3c_1).\n");
    s.push_str("  - --due accepts YYYY-MM-DD, today, tomorrow, +Nd (or 'clear' in update).\n");
    s.push_str("  - --repeat accepts none|daily|weekdays|weekly|monthly|yearly; --repeat-days takes 1,3,5.\n");
    s.push_str("  - Works out of the box locally; never starts Tools3000_SearchService.\n\n");
    s.push_str("RECOMMENDED AI AGENT WORKFLOW:\n");
    s.push_str(&format!(
        "  1. {} todo tasks --view my_day --status open --json\n",
        CLI_NAME
    ));
    s.push_str(&format!("  2. {} todo show <task-prefix> --json\n", CLI_NAME));
    s.push_str(&format!(
        "  3. {} todo step done <task-prefix> 1 --json\n",
        CLI_NAME
    ));
    s.push_str(&format!(
        "  4. {} todo report <task-prefix> --step 1 --kind error --agent Claude --summary \"Blocked by missing key\" --json\n",
        CLI_NAME
    ));
    s.push_str(&format!(
        "  5. {} todo tasks --view attention --work-state blocked --json\n",
        CLI_NAME
    ));
    s.push_str(&format!(
        "  6. {} todo done <task-prefix> --append-note \"Shipped fix in PR #42\" --agent Claude --json\n",
        CLI_NAME
    ));
    s
}

pub(super) fn list_summary_to_json(store: &CliTodoStore, item: &ListSummary) -> JsonValue {
    let mut o = JsonValue::object();
    o.insert("id", JsonValue::String(item.list.id.clone()));
    o.insert("name", JsonValue::String(item.list.name.clone()));
    o.insert("color", JsonValue::String(item.list.color.clone()));
    o.insert("icon", JsonValue::String(item.list.icon.clone()));
    o.insert("group_id", JsonValue::String(item.list.group_id.clone()));
    o.insert(
        "group_name",
        JsonValue::String(store.group_display_name(&item.list.group_id)),
    );
    o.insert("open_count", JsonValue::Int(item.open_count as i64));
    o.insert(
        "completed_count",
        JsonValue::Int(item.completed_count as i64),
    );
    o.insert("total_count", JsonValue::Int(item.total_count as i64));
    o
}

pub(super) fn group_summary_to_json(store: &CliTodoStore, gs: &GroupSummary) -> JsonValue {
    let mut o = JsonValue::object();
    o.insert("id", JsonValue::String(gs.group.id.clone()));
    o.insert("name", JsonValue::String(gs.group.name.clone()));
    o.insert("collapsed", JsonValue::Bool(gs.group.collapsed));
    o.insert("created_at", JsonValue::Int(gs.group.created_at));
    o.insert("list_count", JsonValue::Int(gs.lists.len() as i64));
    o.insert("open_task_count", JsonValue::Int(gs.open_task_count as i64));
    o.insert(
        "total_task_count",
        JsonValue::Int(gs.total_task_count as i64),
    );
    o.insert(
        "lists",
        JsonValue::Array(
            gs.lists
                .iter()
                .map(|ls| list_summary_to_json(store, ls))
                .collect(),
        ),
    );
    o
}

pub(super) fn format_task_row_human(store: &CliTodoStore, task: &TodoTask) -> String {
    let check = if task.completed { "[x]" } else { "[ ]" };
    let star = if task.important { "[*]" } else { "   " };
    let mut meta: Vec<String> = Vec::new();
    meta.push(format!("list={}", store.list_display_name(&task.list_id)));
    if let Some(ws_tag) = task.work_state.tag_label() {
        meta.push(format!("[{ws_tag}]"));
    }
    let open_errs = task.unresolved_error_count();
    if open_errs > 0 {
        meta.push(format!("errors={}", open_errs));
    }
    let open_pend = task.unresolved_pending_count();
    if open_pend > 0 {
        meta.push(format!("pending={}", open_pend));
    }
    if task.in_my_day {
        meta.push("my_day".into());
    }
    if !task.due_date.trim().is_empty() {
        meta.push(format!("due={}", task.due_date));
    }
    if !task.steps.is_empty() {
        meta.push(format!(
            "steps={}/{}",
            task.steps_done_count(),
            task.steps.len()
        ));
    }
    if !task.attachments.is_empty() {
        meta.push(format!("files={}", task.attachments.len()));
    }
    if !task.assignee.trim().is_empty() {
        meta.push(format!("assignee={}", task.assignee));
    }
    if !task.tags.is_empty() {
        let joined: Vec<String> = task.tags.iter().map(|tg| format!("#{tg}")).collect();
        meta.push(joined.join(" "));
    }
    format!(
        "  {} {} {:<24} {}  ({})\n",
        check,
        star,
        task.id,
        truncate_single_line(&task.title, 64),
        meta.join(", ")
    )
}

pub(super) fn format_task_detail_human(store: &CliTodoStore, task: &TodoTask) -> String {
    let mut out = String::new();
    let check = if task.completed { "[x]" } else { "[ ]" };
    let star = if task.important { " [*]" } else { "" };
    out.push_str(&format!("[OK] {} {}{}\n", check, task.id, star));
    out.push_str(&format!(
        "  Title:      {}\n",
        task.title.replace('\n', "\n              ")
    ));
    out.push_str(&format!(
        "  List:       {} ({})\n",
        store.list_display_name(&task.list_id),
        task.list_id
    ));
    out.push_str(&format!(
        "  Status:     {} (work_state={})\n",
        if task.completed { "completed" } else { "open" },
        task.work_state.as_str()
    ));
    out.push_str(&format!(
        "  Flags:      important={} my_day={}\n",
        task.important, task.in_my_day
    ));
    if !task.due_date.is_empty() {
        out.push_str(&format!("  Due:        {}\n", task.due_date));
    }
    if !task.reminder_at.is_empty() {
        out.push_str(&format!("  Reminder:   {}\n", task.reminder_at));
    }
    if task.recurrence != RecurrenceRule::None {
        let days_suffix = if !task.recurrence_weekdays.is_empty() {
            let ds: Vec<String> = task
                .recurrence_weekdays
                .iter()
                .map(|d| d.to_string())
                .collect();
            format!(" days=[{}]", ds.join(","))
        } else {
            String::new()
        };
        out.push_str(&format!(
            "  Recurrence: {} (interval={}{})\n",
            task.recurrence.as_str(),
            task.recurrence_interval.max(1),
            days_suffix
        ));
    }
    if !task.assignee.is_empty() {
        out.push_str(&format!("  Assignee:   {}\n", task.assignee));
    }
    if !task.tags.is_empty() {
        let joined: Vec<String> = task.tags.iter().map(|t| format!("#{t}")).collect();
        out.push_str(&format!("  Tags:       {}\n", joined.join(" ")));
    }
    if !task.steps.is_empty() {
        out.push_str(&format!(
            "  Steps ({}/{}):\n",
            task.steps_done_count(),
            task.steps.len()
        ));
        for (idx, step) in task.steps.iter().enumerate() {
            let sc = if step.completed { "[x]" } else { "[ ]" };
            let st_tag = if step.status.as_str() == "todo" || step.status.as_str() == "done" {
                String::new()
            } else {
                format!(" [{}]", step.status.as_str().to_ascii_uppercase())
            };
            let summary_tag = if step.status_summary.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", truncate_single_line(&step.status_summary, 48))
            };
            out.push_str(&format!(
                "    {}. {} {}{}{} ({})\n",
                idx + 1,
                sc,
                step.title,
                st_tag,
                summary_tag,
                step.id
            ));
        }
    }
    if !task.attachments.is_empty() {
        out.push_str(&format!("  Attachments ({}):\n", task.attachments.len()));
        for att in &task.attachments {
            out.push_str(&format!("    - {} ({})\n", att.name, att.path));
        }
    }
    if !task.note.trim().is_empty() {
        out.push_str("  Note:\n");
        for line in task.note.lines() {
            out.push_str(&format!("    {}\n", line));
        }
    }
    if !task.ledger.is_empty() {
        out.push_str(&format!("  Ledger ({}):\n", task.ledger.len()));
        for entry in &task.ledger {
            let resolved_tag = if entry.resolved { " [RESOLVED]" } else { "" };
            let step_tag = if entry.step_title_snapshot.trim().is_empty() {
                String::new()
            } else {
                format!(" [step: {}]", entry.step_title_snapshot)
            };
            let actor = if entry.actor.trim().is_empty() {
                "unknown"
            } else {
                entry.actor.as_str()
            };
            out.push_str(&format!(
                "    - {} [{}]{}{} @{}: {}\n",
                entry.id,
                entry.kind.as_str().to_ascii_uppercase(),
                resolved_tag,
                step_tag,
                actor,
                entry.summary
            ));
            if !entry.detail.trim().is_empty() {
                out.push_str(&format!("        detail: {}\n", entry.detail));
            }
            if !entry.artifacts.is_empty() {
                out.push_str(&format!("        artifacts: {}\n", entry.artifacts.join(", ")));
            }
        }
    }
    out
}

pub(super) fn ok_json(val: &JsonValue) -> TodoExecOutput {
    let mut s = val.to_json_string();
    s.push('\n');
    TodoExecOutput {
        exit_code: EXIT_OK,
        stdout: s,
        stderr: String::new(),
    }
}

pub(super) fn ok_text(text: String) -> TodoExecOutput {
    TodoExecOutput {
        exit_code: EXIT_OK,
        stdout: text,
        stderr: String::new(),
    }
}

pub(super) fn emit_usage_error(msg: &str, json: bool) -> TodoExecOutput {
    if json {
        let mut obj = JsonValue::object();
        obj.insert("success", JsonValue::Bool(false));
        obj.insert("errorCode", JsonValue::String("INVALID_USAGE".into()));
        obj.insert("error", JsonValue::String(msg.to_string()));
        let mut s = obj.to_json_string();
        s.push('\n');
        TodoExecOutput {
            exit_code: EXIT_USAGE,
            stdout: s,
            stderr: String::new(),
        }
    } else {
        TodoExecOutput {
            exit_code: EXIT_USAGE,
            stdout: String::new(),
            stderr: format!("[ERROR] {}\n", msg),
        }
    }
}

pub(super) fn emit_store_error(err: &TodoStoreError, json: bool) -> TodoExecOutput {
    let exit_code = match err {
        TodoStoreError::InvalidInput(_) => EXIT_USAGE,
        TodoStoreError::NotFound(_)
        | TodoStoreError::Ambiguous { .. }
        | TodoStoreError::Storage(_) => EXIT_TODO_ERROR,
    };
    if json {
        let mut obj = JsonValue::object();
        obj.insert("success", JsonValue::Bool(false));
        obj.insert("errorCode", JsonValue::String(err.code().to_string()));
        obj.insert("error", JsonValue::String(err.message()));
        if let TodoStoreError::Ambiguous { candidates, .. } = err {
            let arr: Vec<JsonValue> = candidates
                .iter()
                .map(|(id, label)| {
                    let mut c = JsonValue::object();
                    c.insert("id", JsonValue::String(id.clone()));
                    c.insert("label", JsonValue::String(label.clone()));
                    c
                })
                .collect();
            obj.insert("candidates", JsonValue::Array(arr));
        }
        let mut s = obj.to_json_string();
        s.push('\n');
        TodoExecOutput {
            exit_code,
            stdout: s,
            stderr: String::new(),
        }
    } else {
        TodoExecOutput {
            exit_code,
            stdout: String::new(),
            stderr: format!("[ERROR] {}: {}\n", err.code(), err.message()),
        }
    }
}

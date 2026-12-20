// ─────────────────────────────────────────────────────────────────────────────
// todo_cli/mod.rs — `t3k todo` 全能力世界级 Agent-First 待办 CLI 入口与命令模型
//
// 规范:
//   - 100% 严禁 Unicode Emoji，一律采用 [OK] / [INFO] / [WARN] / [ERROR] / [x] / [ ] / [*];
//   - 桌面端能做的 CLI 100% 全覆盖：分组 (group/groups)、清单 (list/lists)、任务 (tasks/add/update/done/reopen/note/show/delete)、
//     子步骤 (step add/done/reopen/rename/rm)、统计 (stats) 与导出 (export)；
//   - 不受 search.externalApiEnabled 开关限制，绝不触碰搜索服务（严守 DEMAND_START）；
//   - 全子命令支持 --json 紧凑合法 JSON 与 --data-dir 覆写，ID 全面支持唯一短前缀匹配。
// ─────────────────────────────────────────────────────────────────────────────

mod exec;
mod parse;
mod render;

#[cfg(test)]
mod tests;

use crate::todo_store::{LedgerKind, RecurrenceRule, TaskStatusFilter, WorkState};
use exec::execute_todo_command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteInputMode {
    Set(String),
    Append(String),
    Stdin { append: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupAction {
    Create { name: String },
    Rename { group_ref: String, new_name: String },
    Delete { group_ref: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListManageAction {
    Create {
        name: String,
        group: Option<String>,
        color: Option<String>,
        icon: Option<String>,
    },
    Rename {
        list_ref: String,
        new_name: String,
    },
    Move {
        list_ref: String,
        group: Option<String>,
    },
    Delete {
        list_ref: String,
        delete_tasks: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepAction {
    Add {
        task_id: String,
        title: String,
    },
    Done {
        task_id: String,
        step_ref: String,
    },
    Reopen {
        task_id: String,
        step_ref: String,
    },
    Rename {
        task_id: String,
        step_ref: String,
        new_title: String,
    },
    Remove {
        task_id: String,
        step_ref: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Json,
}

impl ExportFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Json => "json",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoSubcommand {
    Help,
    Groups,
    Group(GroupAction),
    Lists,
    ListManage(ListManageAction),
    ListTasks {
        view: String,
        status: TaskStatusFilter,
        work_state: Option<WorkState>,
        tag: Option<String>,
        query: Option<String>,
        limit: usize,
    },
    Show {
        id: String,
    },
    Add {
        title: String,
        list: Option<String>,
        note: Option<String>,
        due: Option<String>,
        remind: Option<String>,
        important: bool,
        my_day: bool,
        steps: Vec<String>,
        assignee: Option<String>,
        recurrence: Option<RecurrenceRule>,
        recurrence_interval: Option<u32>,
        recurrence_weekdays: Vec<u8>,
        attach_paths: Vec<String>,
        extra_tags: Vec<String>,
    },
    Done {
        id: String,
        note: Option<String>,
        append_note: Option<String>,
        agent: Option<String>,
    },
    Reopen {
        id: String,
        append_note: Option<String>,
        agent: Option<String>,
    },
    Note {
        id: String,
        mode: NoteInputMode,
        agent: Option<String>,
    },
    Update {
        id: String,
        title: Option<String>,
        due: Option<Option<String>>,
        remind: Option<Option<String>>,
        important: Option<bool>,
        my_day: Option<bool>,
        list: Option<String>,
        assignee: Option<Option<String>>,
        recurrence: Option<RecurrenceRule>,
        recurrence_interval: Option<u32>,
        recurrence_weekdays: Option<Vec<u8>>,
        attach_paths: Vec<String>,
        tags_add: Vec<String>,
        tags_rm: Vec<String>,
    },
    Step(StepAction),
    Report {
        id: String,
        step: Option<String>,
        kind: LedgerKind,
        actor: Option<String>,
        summary: String,
        detail: Option<String>,
        artifacts: Vec<String>,
        step_done: bool,
        resolve: Option<String>,
        notify: bool,
    },
    Delete {
        id: String,
    },
    Stats,
    Export {
        format: ExportFormat,
        view: Option<String>,
        output: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTodoCommand {
    pub data_dir: Option<String>,
    pub json: bool,
    pub subcommand: TodoSubcommand,
}

#[derive(Debug, Clone)]
pub struct TodoExecOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn run_todo_cli(args: &[String]) -> i32 {
    let out = execute_todo_command(args, None);
    if !out.stdout.is_empty() {
        print!("{}", out.stdout);
    }
    if !out.stderr.is_empty() {
        eprint!("{}", out.stderr);
    }
    out.exit_code
}

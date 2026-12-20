// ─────────────────────────────────────────────────────────────────────────────
// todo_cli/parse.rs — `t3k todo` 参数规范化与全子命令语法解析器
// ─────────────────────────────────────────────────────────────────────────────

use super::{
    ExportFormat, GroupAction, ListManageAction, NoteInputMode, ParsedTodoCommand, StepAction,
    TodoSubcommand,
};
use crate::constants::{CLI_NAME, TODO_DEFAULT_LIST_LIMIT};
use crate::todo_store::{
    parse_repeat_days, LedgerKind, RecurrenceRule, TaskStatusFilter, WorkState, LIST_ALL,
    LIST_COMPLETED,
};

/// 展开 `--flag=value` 形式为 `["--flag", "value"]`（仅针对已知长选项，避免误拆位置参数）
fn normalize_flag_equals(raw_args: &[String]) -> Vec<String> {
    const VALUE_FLAGS: &[&str] = &[
        "--data-dir",
        "--group",
        "--color",
        "--icon",
        "--view",
        "--list",
        "--status",
        "--tag",
        "--query",
        "--limit",
        "--note",
        "--append-note",
        "--due",
        "--remind",
        "--step",
        "--assignee",
        "--agent",
        "--set",
        "--append",
        "--title",
        "--important",
        "--my-day",
        "--repeat",
        "--recur",
        "--repeat-interval",
        "--repeat-days",
        "--attach",
        "--tag-add",
        "--tag-rm",
        "--format",
        "--output",
        "--work-state",
        "--kind",
        "--actor",
        "--summary",
        "--detail",
        "--artifact",
        "--resolve",
    ];
    let mut out = Vec::with_capacity(raw_args.len());
    for arg in raw_args {
        if let Some((flag, val)) = arg.split_once('=') {
            if VALUE_FLAGS.contains(&flag) {
                out.push(flag.to_string());
                out.push(val.to_string());
                continue;
            }
        }
        out.push(arg.clone());
    }
    out
}

fn parse_bool_flag(raw: &str, flag_name: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(format!(
            "invalid boolean '{}' for {} (expected true or false)",
            other, flag_name
        )),
    }
}

fn is_clear_keyword(raw: &str) -> bool {
    let t = raw.trim();
    t.eq_ignore_ascii_case("clear") || t.eq_ignore_ascii_case("none")
}

fn parse_list_create_args(
    rest: &[String],
    mut data_dir: Option<String>,
    mut json: bool,
) -> Result<ParsedTodoCommand, String> {
    let mut name_parts: Vec<String> = Vec::new();
    let mut group: Option<String> = None;
    let mut color: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--group" | "-g" => {
                i += 1;
                group = Some(rest.get(i).ok_or("missing value for --group")?.clone());
            }
            "--color" => {
                i += 1;
                color = Some(rest.get(i).ok_or("missing value for --color")?.clone());
            }
            "--icon" => {
                i += 1;
                icon = Some(rest.get(i).ok_or("missing value for --icon")?.clone());
            }
            "--json" => json = true,
            "--data-dir" => {
                i += 1;
                data_dir = Some(
                    rest.get(i)
                        .ok_or("missing value for --data-dir")?
                        .clone(),
                );
            }
            "-h" | "--help" => {
                return Ok(ParsedTodoCommand {
                    data_dir,
                    json,
                    subcommand: TodoSubcommand::Help,
                })
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option for todo list create: {}", flag));
            }
            pos => name_parts.push(pos.to_string()),
        }
        i += 1;
    }
    let name = name_parts.join(" ").trim().to_string();
    if name.is_empty() {
        return Err(
            "usage: todo list create <name> [--group <group-id-or-name>] [--color <color>] [--icon <name>]"
                .into(),
        );
    }
    Ok(ParsedTodoCommand {
        data_dir,
        json,
        subcommand: TodoSubcommand::ListManage(ListManageAction::Create {
            name,
            group,
            color,
            icon,
        }),
    })
}

fn parse_task_list_query_args(
    rest: &[String],
    mut data_dir: Option<String>,
    mut json: bool,
) -> Result<ParsedTodoCommand, String> {
    let mut view = LIST_ALL.to_string();
    let mut status_explicit: Option<TaskStatusFilter> = None;
    let mut work_state: Option<WorkState> = None;
    let mut tag: Option<String> = None;
    let mut query: Option<String> = None;
    let mut limit = TODO_DEFAULT_LIST_LIMIT;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--view" | "--list" | "-v" => {
                i += 1;
                view = rest.get(i).ok_or("missing value for --view")?.clone();
            }
            "--status" => {
                i += 1;
                let val = rest.get(i).ok_or("missing value for --status")?;
                status_explicit = Some(match val.trim().to_ascii_lowercase().as_str() {
                    "open" | "active" => TaskStatusFilter::Open,
                    "done" | "completed" => TaskStatusFilter::Done,
                    "all" => TaskStatusFilter::All,
                    other => {
                        return Err(format!(
                            "invalid --status '{}' (expected open|done|all)",
                            other
                        ))
                    }
                });
            }
            "--work-state" => {
                i += 1;
                let val = rest.get(i).ok_or("missing value for --work-state")?;
                work_state = Some(WorkState::parse_strict(val).map_err(|e| e.message())?);
            }
            "--tag" => {
                i += 1;
                tag = Some(rest.get(i).ok_or("missing value for --tag")?.clone());
            }
            "--query" | "-q" => {
                i += 1;
                query = Some(rest.get(i).ok_or("missing value for --query")?.clone());
            }
            "--limit" | "-n" => {
                i += 1;
                let val = rest.get(i).ok_or("missing value for --limit")?;
                limit = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --limit integer: {}", val))?;
            }
            "--json" => json = true,
            "--data-dir" => {
                i += 1;
                data_dir = Some(
                    rest.get(i)
                        .ok_or("missing value for --data-dir")?
                        .clone(),
                );
            }
            "-h" | "--help" => {
                return Ok(ParsedTodoCommand {
                    data_dir,
                    json,
                    subcommand: TodoSubcommand::Help,
                })
            }
            other => return Err(format!("unknown option for todo list/tasks: {}", other)),
        }
        i += 1;
    }
    let status = status_explicit.unwrap_or_else(|| {
        if view.trim().eq_ignore_ascii_case(LIST_COMPLETED) {
            TaskStatusFilter::Done
        } else {
            TaskStatusFilter::Open
        }
    });
    Ok(ParsedTodoCommand {
        data_dir,
        json,
        subcommand: TodoSubcommand::ListTasks {
            view,
            status,
            work_state,
            tag,
            query,
            limit,
        },
    })
}

pub fn parse_todo_args(raw_args: &[String]) -> Result<ParsedTodoCommand, String> {
    let args = normalize_flag_equals(raw_args);
    let mut data_dir: Option<String> = None;
    let mut json = false;
    let mut idx = 0usize;

    // 支持将 --data-dir 与 --json 放在子命令之前
    while idx < args.len() {
        match args[idx].as_str() {
            "--data-dir" => {
                idx += 1;
                let val = args.get(idx).ok_or("missing value for --data-dir")?;
                data_dir = Some(val.clone());
                idx += 1;
            }
            "--json" => {
                json = true;
                idx += 1;
            }
            "-h" | "--help" | "help" => {
                return Ok(ParsedTodoCommand {
                    data_dir,
                    json,
                    subcommand: TodoSubcommand::Help,
                });
            }
            _ => break,
        }
    }

    if idx >= args.len() {
        return Ok(ParsedTodoCommand {
            data_dir,
            json,
            subcommand: TodoSubcommand::Help,
        });
    }

    let sub = args[idx].as_str();
    let rest = &args[idx + 1..];

    match sub {
        "groups" => {
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    other => return Err(format!("unknown option for todo groups: {}", other)),
                }
                i += 1;
            }
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Groups,
            })
        }
        "group" => {
            if rest.is_empty() || matches!(rest[0].as_str(), "-h" | "--help" | "help") {
                return Ok(ParsedTodoCommand {
                    data_dir,
                    json,
                    subcommand: TodoSubcommand::Help,
                });
            }
            let action = rest[0].as_str();
            let mut positionals: Vec<String> = Vec::new();
            let mut i = 1;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo group {}: {}", action, flag));
                    }
                    pos => positionals.push(pos.to_string()),
                }
                i += 1;
            }
            let parsed_action = match action {
                "create" | "add" => {
                    let name = positionals.join(" ").trim().to_string();
                    if name.is_empty() {
                        return Err("usage: todo group create <name> [--json]".into());
                    }
                    GroupAction::Create { name }
                }
                "rename" => {
                    if positionals.len() < 2 {
                        return Err(
                            "usage: todo group rename <group-id-or-name> <new-name> [--json]"
                                .into(),
                        );
                    }
                    GroupAction::Rename {
                        group_ref: positionals[0].clone(),
                        new_name: positionals[1..].join(" ").trim().to_string(),
                    }
                }
                "delete" | "rm" | "remove" => {
                    if positionals.len() != 1 {
                        return Err(
                            "usage: todo group delete <group-id-or-name> [--json]".into(),
                        );
                    }
                    GroupAction::Delete {
                        group_ref: positionals[0].clone(),
                    }
                }
                other => {
                    return Err(format!(
                        "unknown group action '{}' (expected create|add|rename|delete|rm)",
                        other
                    ))
                }
            };
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Group(parsed_action),
            })
        }
        "lists" => {
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    other => return Err(format!("unknown option for todo lists: {}", other)),
                }
                i += 1;
            }
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Lists,
            })
        }
        "list-create" => parse_list_create_args(rest, data_dir, json),
        "tasks" | "ls" => parse_task_list_query_args(rest, data_dir, json),
        "list" => {
            // 智能分流：`list create|add|rename|move|delete|rm|remove` 走清单管理，其余继续走任务查询
            if let Some(first) = rest.first().map(String::as_str) {
                match first {
                    "create" | "add" => return parse_list_create_args(&rest[1..], data_dir, json),
                    "rename" => {
                        let mut positionals: Vec<String> = Vec::new();
                        let mut i = 1;
                        while i < rest.len() {
                            match rest[i].as_str() {
                                "--json" => json = true,
                                "--data-dir" => {
                                    i += 1;
                                    data_dir = Some(
                                        rest.get(i)
                                            .ok_or("missing value for --data-dir")?
                                            .clone(),
                                    );
                                }
                                "-h" | "--help" => {
                                    return Ok(ParsedTodoCommand {
                                        data_dir,
                                        json,
                                        subcommand: TodoSubcommand::Help,
                                    })
                                }
                                flag if flag.starts_with('-') => {
                                    return Err(format!(
                                        "unknown option for todo list rename: {}",
                                        flag
                                    ));
                                }
                                pos => positionals.push(pos.to_string()),
                            }
                            i += 1;
                        }
                        if positionals.len() < 2 {
                            return Err(
                                "usage: todo list rename <list-id-or-name> <new-name> [--json]"
                                    .into(),
                            );
                        }
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::ListManage(ListManageAction::Rename {
                                list_ref: positionals[0].clone(),
                                new_name: positionals[1..].join(" ").trim().to_string(),
                            }),
                        });
                    }
                    "move" => {
                        let mut list_ref: Option<String> = None;
                        let mut group_spec: Option<Option<String>> = None;
                        let mut i = 1;
                        while i < rest.len() {
                            match rest[i].as_str() {
                                "--group" | "-g" => {
                                    i += 1;
                                    let val = rest.get(i).ok_or("missing value for --group")?;
                                    group_spec = Some(if is_clear_keyword(val) {
                                        None
                                    } else {
                                        Some(val.clone())
                                    });
                                }
                                "--json" => json = true,
                                "--data-dir" => {
                                    i += 1;
                                    data_dir = Some(
                                        rest.get(i)
                                            .ok_or("missing value for --data-dir")?
                                            .clone(),
                                    );
                                }
                                "-h" | "--help" => {
                                    return Ok(ParsedTodoCommand {
                                        data_dir,
                                        json,
                                        subcommand: TodoSubcommand::Help,
                                    })
                                }
                                flag if flag.starts_with('-') => {
                                    return Err(format!(
                                        "unknown option for todo list move: {}",
                                        flag
                                    ));
                                }
                                pos => {
                                    if list_ref.is_some() {
                                        return Err(format!(
                                            "unexpected extra argument for todo list move: {}",
                                            pos
                                        ));
                                    }
                                    list_ref = Some(pos.to_string());
                                }
                            }
                            i += 1;
                        }
                        let list_ref = list_ref.ok_or(
                            "usage: todo list move <list-id-or-name> --group <group-id-or-name|none> [--json]",
                        )?;
                        let group = group_spec.ok_or(
                            "missing required --group <group-id-or-name|none> for todo list move",
                        )?;
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::ListManage(ListManageAction::Move {
                                list_ref,
                                group,
                            }),
                        });
                    }
                    "delete" | "rm" | "remove" => {
                        let mut list_ref: Option<String> = None;
                        let mut delete_tasks = false;
                        let mut i = 1;
                        while i < rest.len() {
                            match rest[i].as_str() {
                                "--delete-tasks" => delete_tasks = true,
                                "--json" => json = true,
                                "--data-dir" => {
                                    i += 1;
                                    data_dir = Some(
                                        rest.get(i)
                                            .ok_or("missing value for --data-dir")?
                                            .clone(),
                                    );
                                }
                                "-h" | "--help" => {
                                    return Ok(ParsedTodoCommand {
                                        data_dir,
                                        json,
                                        subcommand: TodoSubcommand::Help,
                                    })
                                }
                                flag if flag.starts_with('-') => {
                                    return Err(format!(
                                        "unknown option for todo list delete: {}",
                                        flag
                                    ));
                                }
                                pos => {
                                    if list_ref.is_some() {
                                        return Err(format!(
                                            "unexpected extra argument for todo list delete: {}",
                                            pos
                                        ));
                                    }
                                    list_ref = Some(pos.to_string());
                                }
                            }
                            i += 1;
                        }
                        let list_ref = list_ref.ok_or(
                            "usage: todo list delete <list-id-or-name> [--delete-tasks] [--json]",
                        )?;
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::ListManage(ListManageAction::Delete {
                                list_ref,
                                delete_tasks,
                            }),
                        });
                    }
                    _ => {}
                }
            }
            parse_task_list_query_args(rest, data_dir, json)
        }
        "show" => {
            let mut id: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo show: {}", flag));
                    }
                    pos => {
                        if id.is_some() {
                            return Err(format!("unexpected extra argument for todo show: {}", pos));
                        }
                        id = Some(pos.to_string());
                    }
                }
                i += 1;
            }
            let id = id.ok_or("usage: todo show <id> [--json]")?;
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Show { id },
            })
        }
        "add" => {
            let mut title_parts: Vec<String> = Vec::new();
            let mut list: Option<String> = None;
            let mut note: Option<String> = None;
            let mut due: Option<String> = None;
            let mut remind: Option<String> = None;
            let mut important = false;
            let mut my_day = false;
            let mut steps: Vec<String> = Vec::new();
            let mut assignee: Option<String> = None;
            let mut recurrence: Option<RecurrenceRule> = None;
            let mut recurrence_interval: Option<u32> = None;
            let mut recurrence_weekdays: Vec<u8> = Vec::new();
            let mut attach_paths: Vec<String> = Vec::new();
            let mut extra_tags: Vec<String> = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--list" | "-l" => {
                        i += 1;
                        list = Some(rest.get(i).ok_or("missing value for --list")?.clone());
                    }
                    "--note" => {
                        i += 1;
                        note = Some(rest.get(i).ok_or("missing value for --note")?.clone());
                    }
                    "--due" => {
                        i += 1;
                        due = Some(rest.get(i).ok_or("missing value for --due")?.clone());
                    }
                    "--remind" => {
                        i += 1;
                        remind = Some(rest.get(i).ok_or("missing value for --remind")?.clone());
                    }
                    "--important" => important = true,
                    "--my-day" => my_day = true,
                    "--step" => {
                        i += 1;
                        steps.push(rest.get(i).ok_or("missing value for --step")?.clone());
                    }
                    "--assignee" => {
                        i += 1;
                        assignee = Some(rest.get(i).ok_or("missing value for --assignee")?.clone());
                    }
                    "--repeat" | "--recur" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --repeat")?;
                        let rule = RecurrenceRule::parse_strict(val).map_err(|e| e.message())?;
                        recurrence = Some(rule);
                    }
                    "--repeat-interval" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --repeat-interval")?;
                        let n = val.parse::<u32>().map_err(|_| {
                            format!("invalid --repeat-interval integer: {}", val)
                        })?;
                        recurrence_interval = Some(n);
                    }
                    "--repeat-days" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --repeat-days")?;
                        recurrence_weekdays =
                            parse_repeat_days(val).map_err(|e| e.message())?;
                    }
                    "--attach" => {
                        i += 1;
                        attach_paths
                            .push(rest.get(i).ok_or("missing value for --attach")?.clone());
                    }
                    "--tag-add" => {
                        i += 1;
                        extra_tags
                            .push(rest.get(i).ok_or("missing value for --tag-add")?.clone());
                    }
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo add: {}", flag));
                    }
                    pos => title_parts.push(pos.to_string()),
                }
                i += 1;
            }
            let title = title_parts.join(" ").trim().to_string();
            if title.is_empty() {
                return Err(
                    "usage: todo add <title> [--list <name-or-id>] [--step <text> ...] [--json]"
                        .into(),
                );
            }
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Add {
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
                },
            })
        }
        "done" => {
            let mut id: Option<String> = None;
            let mut note: Option<String> = None;
            let mut append_note: Option<String> = None;
            let mut agent: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--note" => {
                        i += 1;
                        note = Some(rest.get(i).ok_or("missing value for --note")?.clone());
                    }
                    "--append-note" => {
                        i += 1;
                        append_note = Some(
                            rest.get(i)
                                .ok_or("missing value for --append-note")?
                                .clone(),
                        );
                    }
                    "--agent" => {
                        i += 1;
                        agent = Some(rest.get(i).ok_or("missing value for --agent")?.clone());
                    }
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo done: {}", flag));
                    }
                    pos => {
                        if id.is_some() {
                            return Err(format!("unexpected extra argument for todo done: {}", pos));
                        }
                        id = Some(pos.to_string());
                    }
                }
                i += 1;
            }
            if note.is_some() && append_note.is_some() {
                return Err("cannot specify both --note and --append-note on todo done".into());
            }
            let id = id.ok_or("usage: todo done <id> [--note <text> | --append-note <text>] [--agent <name>] [--json]")?;
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Done {
                    id,
                    note,
                    append_note,
                    agent,
                },
            })
        }
        "reopen" => {
            let mut id: Option<String> = None;
            let mut append_note: Option<String> = None;
            let mut agent: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--append-note" => {
                        i += 1;
                        append_note = Some(
                            rest.get(i)
                                .ok_or("missing value for --append-note")?
                                .clone(),
                        );
                    }
                    "--agent" => {
                        i += 1;
                        agent = Some(rest.get(i).ok_or("missing value for --agent")?.clone());
                    }
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo reopen: {}", flag));
                    }
                    pos => {
                        if id.is_some() {
                            return Err(format!("unexpected extra argument for todo reopen: {}", pos));
                        }
                        id = Some(pos.to_string());
                    }
                }
                i += 1;
            }
            let id = id.ok_or(
                "usage: todo reopen <id> [--append-note <text>] [--agent <name>] [--json]",
            )?;
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Reopen {
                    id,
                    append_note,
                    agent,
                },
            })
        }
        "note" => {
            let mut id: Option<String> = None;
            let mut set_text: Option<String> = None;
            let mut append_text: Option<String> = None;
            let mut set_flag_only = false;
            let mut append_flag_only = false;
            let mut use_stdin = false;
            let mut agent: Option<String> = None;

            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--stdin" => use_stdin = true,
                    "--set" => {
                        let next_is_value = rest.get(i + 1).is_some_and(|v| !v.starts_with('-'));
                        if next_is_value {
                            i += 1;
                            set_text = Some(rest[i].clone());
                        } else {
                            set_flag_only = true;
                        }
                    }
                    "--append" => {
                        let next_is_value = rest.get(i + 1).is_some_and(|v| !v.starts_with('-'));
                        if next_is_value {
                            i += 1;
                            append_text = Some(rest[i].clone());
                        } else {
                            append_flag_only = true;
                        }
                    }
                    "--agent" => {
                        i += 1;
                        agent = Some(rest.get(i).ok_or("missing value for --agent")?.clone());
                    }
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo note: {}", flag));
                    }
                    pos => {
                        if id.is_some() {
                            return Err(format!("unexpected extra argument for todo note: {}", pos));
                        }
                        id = Some(pos.to_string());
                    }
                }
                i += 1;
            }

            let id = id.ok_or("usage: todo note <id> (--set <text> | --append <text> | --stdin [--append]) [--agent <name>] [--json]")?;
            let mode = if use_stdin {
                if set_text.is_some() || append_text.is_some() {
                    return Err("cannot mix --stdin with inline --set/--append text".into());
                }
                if set_flag_only && append_flag_only {
                    return Err("cannot specify both --set and --append with --stdin".into());
                }
                NoteInputMode::Stdin {
                    append: !set_flag_only,
                }
            } else {
                match (set_text, append_text) {
                    (Some(_), Some(_)) => {
                        return Err("cannot specify both --set and --append on todo note".into());
                    }
                    (Some(t), None) => NoteInputMode::Set(t),
                    (None, Some(t)) => NoteInputMode::Append(t),
                    (None, None) => {
                        if set_flag_only {
                            return Err("missing value for --set (or pass --stdin)".into());
                        }
                        if append_flag_only {
                            return Err("missing value for --append (or pass --stdin)".into());
                        }
                        return Err(
                            "todo note requires --set <text>, --append <text>, or --stdin".into(),
                        );
                    }
                }
            };

            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Note { id, mode, agent },
            })
        }
        "update" => {
            let mut id: Option<String> = None;
            let mut title: Option<String> = None;
            let mut due: Option<Option<String>> = None;
            let mut remind: Option<Option<String>> = None;
            let mut important: Option<bool> = None;
            let mut my_day: Option<bool> = None;
            let mut list: Option<String> = None;
            let mut assignee: Option<Option<String>> = None;
            let mut recurrence: Option<RecurrenceRule> = None;
            let mut recurrence_interval: Option<u32> = None;
            let mut recurrence_weekdays: Option<Vec<u8>> = None;
            let mut attach_paths: Vec<String> = Vec::new();
            let mut tags_add: Vec<String> = Vec::new();
            let mut tags_rm: Vec<String> = Vec::new();

            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--title" => {
                        i += 1;
                        title = Some(rest.get(i).ok_or("missing value for --title")?.clone());
                    }
                    "--due" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --due")?;
                        due = Some(if is_clear_keyword(val) {
                            None
                        } else {
                            Some(val.clone())
                        });
                    }
                    "--remind" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --remind")?;
                        remind = Some(if is_clear_keyword(val) {
                            None
                        } else {
                            Some(val.clone())
                        });
                    }
                    "--important" => {
                        i += 1;
                        let val = rest
                            .get(i)
                            .ok_or("missing value for --important (expected true|false)")?;
                        important = Some(parse_bool_flag(val, "--important")?);
                    }
                    "--my-day" => {
                        i += 1;
                        let val = rest
                            .get(i)
                            .ok_or("missing value for --my-day (expected true|false)")?;
                        my_day = Some(parse_bool_flag(val, "--my-day")?);
                    }
                    "--list" => {
                        i += 1;
                        list = Some(rest.get(i).ok_or("missing value for --list")?.clone());
                    }
                    "--assignee" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --assignee")?;
                        assignee = Some(if is_clear_keyword(val) {
                            None
                        } else {
                            Some(val.clone())
                        });
                    }
                    "--repeat" | "--recur" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --repeat")?;
                        recurrence =
                            Some(RecurrenceRule::parse_strict(val).map_err(|e| e.message())?);
                    }
                    "--repeat-interval" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --repeat-interval")?;
                        let n = val.parse::<u32>().map_err(|_| {
                            format!("invalid --repeat-interval integer: {}", val)
                        })?;
                        recurrence_interval = Some(n);
                    }
                    "--repeat-days" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --repeat-days")?;
                        if is_clear_keyword(val) {
                            recurrence_weekdays = Some(Vec::new());
                        } else {
                            recurrence_weekdays =
                                Some(parse_repeat_days(val).map_err(|e| e.message())?);
                        }
                    }
                    "--attach" => {
                        i += 1;
                        attach_paths
                            .push(rest.get(i).ok_or("missing value for --attach")?.clone());
                    }
                    "--tag-add" => {
                        i += 1;
                        tags_add.push(rest.get(i).ok_or("missing value for --tag-add")?.clone());
                    }
                    "--tag-rm" => {
                        i += 1;
                        tags_rm.push(rest.get(i).ok_or("missing value for --tag-rm")?.clone());
                    }
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo update: {}", flag));
                    }
                    pos => {
                        if id.is_some() {
                            return Err(format!(
                                "unexpected extra argument for todo update: {}",
                                pos
                            ));
                        }
                        id = Some(pos.to_string());
                    }
                }
                i += 1;
            }
            let id = id.ok_or(
                "usage: todo update <id> [--title ...] [--due ...] [--repeat ...] [--attach ...] [--tag-add ...] [--json]",
            )?;
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Update {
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
                },
            })
        }
        "step" => {
            if rest.is_empty() || matches!(rest[0].as_str(), "-h" | "--help" | "help") {
                return Ok(ParsedTodoCommand {
                    data_dir,
                    json,
                    subcommand: TodoSubcommand::Help,
                });
            }
            let action_name = rest[0].as_str();
            let mut positionals: Vec<String> = Vec::new();
            let mut i = 1;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!(
                            "unknown option for todo step {}: {}",
                            action_name, flag
                        ));
                    }
                    pos => positionals.push(pos.to_string()),
                }
                i += 1;
            }

            let action = match action_name {
                "add" => {
                    if positionals.len() < 2 {
                        return Err("usage: todo step add <task-id> <step-title> [--json]".into());
                    }
                    StepAction::Add {
                        task_id: positionals[0].clone(),
                        title: positionals[1..].join(" ").trim().to_string(),
                    }
                }
                "done" => {
                    if positionals.len() != 2 {
                        return Err(
                            "usage: todo step done <task-id> <step-id-or-1based-index> [--json]"
                                .into(),
                        );
                    }
                    StepAction::Done {
                        task_id: positionals[0].clone(),
                        step_ref: positionals[1].clone(),
                    }
                }
                "reopen" => {
                    if positionals.len() != 2 {
                        return Err(
                            "usage: todo step reopen <task-id> <step-id-or-1based-index> [--json]"
                                .into(),
                        );
                    }
                    StepAction::Reopen {
                        task_id: positionals[0].clone(),
                        step_ref: positionals[1].clone(),
                    }
                }
                "rename" => {
                    if positionals.len() < 3 {
                        return Err(
                            "usage: todo step rename <task-id> <step-id-or-index> <new-title> [--json]"
                                .into(),
                        );
                    }
                    StepAction::Rename {
                        task_id: positionals[0].clone(),
                        step_ref: positionals[1].clone(),
                        new_title: positionals[2..].join(" ").trim().to_string(),
                    }
                }
                "rm" | "remove" | "delete" => {
                    if positionals.len() != 2 {
                        return Err(
                            "usage: todo step rm <task-id> <step-id-or-1based-index> [--json]"
                                .into(),
                        );
                    }
                    StepAction::Remove {
                        task_id: positionals[0].clone(),
                        step_ref: positionals[1].clone(),
                    }
                }
                other => {
                    return Err(format!(
                        "unknown step action '{}' (expected add|done|reopen|rename|rm)",
                        other
                    ))
                }
            };

            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Step(action),
            })
        }
        "report" => {
            let mut id: Option<String> = None;
            let mut step: Option<String> = None;
            let mut kind_explicit: Option<LedgerKind> = None;
            let mut actor: Option<String> = None;
            let mut summary: Option<String> = None;
            let mut detail: Option<String> = None;
            let mut artifacts: Vec<String> = Vec::new();
            let mut step_done = false;
            let mut resolve: Option<String> = None;
            let mut notify = false;
            let mut trailing_summary: Vec<String> = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--step" => {
                        i += 1;
                        step = Some(rest.get(i).ok_or("missing value for --step")?.clone());
                    }
                    "--kind" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --kind")?;
                        kind_explicit =
                            Some(LedgerKind::parse_strict(val).map_err(|e| e.message())?);
                    }
                    "--agent" | "--actor" => {
                        i += 1;
                        actor = Some(rest.get(i).ok_or("missing value for --agent")?.clone());
                    }
                    "--summary" => {
                        i += 1;
                        summary = Some(rest.get(i).ok_or("missing value for --summary")?.clone());
                    }
                    "--detail" => {
                        i += 1;
                        detail = Some(rest.get(i).ok_or("missing value for --detail")?.clone());
                    }
                    "--artifact" => {
                        i += 1;
                        artifacts
                            .push(rest.get(i).ok_or("missing value for --artifact")?.clone());
                    }
                    "--step-done" => step_done = true,
                    "--resolve" => {
                        i += 1;
                        resolve = Some(rest.get(i).ok_or("missing value for --resolve")?.clone());
                    }
                    "--notify" => notify = true,
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo report: {}", flag));
                    }
                    pos => {
                        if id.is_none() {
                            id = Some(pos.to_string());
                        } else {
                            trailing_summary.push(pos.to_string());
                        }
                    }
                }
                i += 1;
            }
            let id = id.ok_or(
                "usage: todo report <task-id> [--step <N|step-id>] [--kind progress|error|pending|decision|review|note] [--agent <name>] --summary <text> [--detail <text>] [--artifact <path>]... [--step-done] [--resolve <entry-id>] [--notify] [--json]",
            )?;
            let final_summary = summary.unwrap_or_else(|| trailing_summary.join(" "));
            let kind = kind_explicit.unwrap_or_else(|| {
                if resolve.is_some() {
                    LedgerKind::Decision
                } else {
                    LedgerKind::Progress
                }
            });
            if final_summary.trim().is_empty() && resolve.is_none() {
                return Err(
                    "todo report requires --summary <text> (or --resolve <entry-id>)".into(),
                );
            }
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Report {
                    id,
                    step,
                    kind,
                    actor,
                    summary: final_summary,
                    detail,
                    artifacts,
                    step_done,
                    resolve,
                    notify,
                },
            })
        }
        "delete" | "rm" => {
            let mut id: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for todo delete: {}", flag));
                    }
                    pos => {
                        if id.is_some() {
                            return Err(format!(
                                "unexpected extra argument for todo delete: {}",
                                pos
                            ));
                        }
                        id = Some(pos.to_string());
                    }
                }
                i += 1;
            }
            let id = id.ok_or("usage: todo delete <id> [--json]")?;
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Delete { id },
            })
        }
        "stats" => {
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    other => return Err(format!("unknown option for todo stats: {}", other)),
                }
                i += 1;
            }
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Stats,
            })
        }
        "export" => {
            let mut format = ExportFormat::Markdown;
            let mut view: Option<String> = None;
            let mut output: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--format" | "-f" => {
                        i += 1;
                        let val = rest.get(i).ok_or("missing value for --format")?;
                        format = match val.trim().to_ascii_lowercase().as_str() {
                            "markdown" | "md" => ExportFormat::Markdown,
                            "json" => ExportFormat::Json,
                            other => {
                                return Err(format!(
                                    "invalid --format '{}' (expected markdown|json)",
                                    other
                                ))
                            }
                        };
                    }
                    "--view" | "--list" | "-v" => {
                        i += 1;
                        view = Some(rest.get(i).ok_or("missing value for --view")?.clone());
                    }
                    "--output" | "-o" => {
                        i += 1;
                        output = Some(rest.get(i).ok_or("missing value for --output")?.clone());
                    }
                    "--json" => json = true,
                    "--data-dir" => {
                        i += 1;
                        data_dir = Some(
                            rest.get(i)
                                .ok_or("missing value for --data-dir")?
                                .clone(),
                        );
                    }
                    "-h" | "--help" => {
                        return Ok(ParsedTodoCommand {
                            data_dir,
                            json,
                            subcommand: TodoSubcommand::Help,
                        })
                    }
                    other => return Err(format!("unknown option for todo export: {}", other)),
                }
                i += 1;
            }
            Ok(ParsedTodoCommand {
                data_dir,
                json,
                subcommand: TodoSubcommand::Export {
                    format,
                    view,
                    output,
                },
            })
        }
        other => Err(format!(
            "unknown todo subcommand '{}' (run '{} todo --help')",
            other, CLI_NAME
        )),
    }
}

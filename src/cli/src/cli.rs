// ─────────────────────────────────────────────────────────────────────────────
// cli.rs — Tools3000 极客命令行界面解析器与结构化输出渲染器
//
// 规范:
//   - 100% 严禁 Unicode Emoji，状态一律使用 [OK] / [INFO] / [WARN] / [ERROR]；
//   - 支持 --json 严格机器可读输出与默认整洁等宽对齐人类输出；
//   - 子命令: search | content | status | mcp | todo | --version | --help。
// ─────────────────────────────────────────────────────────────────────────────

use crate::config::load_cli_config;
use crate::constants::{
    CLI_NAME, CLI_VERSION, DEFAULT_CONTENT_LIMIT, DEFAULT_FILE_LIMIT, DEFAULT_MAX_SNIPPET_CHARS,
    EXIT_API_DISABLED, EXIT_OK, EXIT_SERVICE_ERROR, EXIT_USAGE,
};
use crate::control_policy::{execute_domain_tool, make_protocol_error_json};
use crate::control_transport::HostControlTransport;
use crate::json::{parse_json, JsonValue};
use crate::mcp::run_mcp_stdio;
use crate::pipe_client::WinPipeBackend;
use crate::service_api::{
    execute_content_search, execute_file_search, execute_index_status, ApiError, ClientSource,
    ContentSearchParams, FileSearchParams,
};
use crate::todo_cli::run_todo_cli;
use t3k_protocol::{ProtocolError, ProtocolErrorCode};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Help,
    Version,
    Mcp,
    Status {
        start_if_stopped: bool,
        json: bool,
    },
    Search {
        query: String,
        scope: Option<String>,
        extensions: Vec<String>,
        limit: usize,
        both: bool,
        case_sensitive: bool,
        match_path: bool,
        pinyin: Option<bool>,
        json: bool,
    },
    Content {
        query: String,
        scope: Option<String>,
        extensions: Vec<String>,
        limit: usize,
        max_snippet_chars: usize,
        case_sensitive: bool,
        json: bool,
    },
    Todo {
        args: Vec<String>,
    },
    Control {
        tool_name: String,
        args: JsonValue,
        launch: bool,
        json: bool,
    },
}

pub fn parse_args(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Help);
    }

    let sub = args[0].as_str();
    match sub {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" | "version" => Ok(Command::Version),
        "todo" => Ok(Command::Todo {
            args: args[1..].to_vec(),
        }),
        "mcp" => {
            if args.len() > 1 && matches!(args[1].as_str(), "-h" | "--help") {
                return Ok(Command::Help);
            }
            Ok(Command::Mcp)
        }
        "status" => {
            let mut start_if_stopped = false;
            let mut json = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--start" | "--wake" => start_if_stopped = true,
                    "--no-start" => start_if_stopped = false,
                    "--json" => json = true,
                    "-h" | "--help" => return Ok(Command::Help),
                    other => return Err(format!("unknown option for status: {}", other)),
                }
                i += 1;
            }
            Ok(Command::Status {
                start_if_stopped,
                json,
            })
        }
        "search" => {
            let mut query_parts: Vec<String> = Vec::new();
            let mut scope: Option<String> = None;
            let mut extensions: Vec<String> = Vec::new();
            let mut limit = DEFAULT_FILE_LIMIT;
            let mut both = false;
            let mut case_sensitive = false;
            let mut match_path = false;
            let mut pinyin: Option<bool> = None;
            let mut json = false;

            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--scope" | "-s" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --scope")?;
                        scope = Some(val.clone());
                    }
                    "--ext" | "-e" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --ext")?;
                        extensions.push(val.clone());
                    }
                    "--limit" | "-n" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --limit")?;
                        limit = val
                            .parse::<usize>()
                            .map_err(|_| format!("invalid --limit integer: {}", val))?;
                    }
                    "--both" => both = true,
                    "--case-sensitive" | "-c" => case_sensitive = true,
                    "--match-path" | "-p" => match_path = true,
                    "--pinyin" => pinyin = Some(true),
                    "--no-pinyin" => pinyin = Some(false),
                    "--json" => json = true,
                    "-h" | "--help" => return Ok(Command::Help),
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for search: {}", flag));
                    }
                    positional => query_parts.push(positional.to_string()),
                }
                i += 1;
            }

            Ok(Command::Search {
                query: query_parts.join(" "),
                scope,
                extensions,
                limit,
                both,
                case_sensitive,
                match_path,
                pinyin,
                json,
            })
        }
        "content" => {
            let mut query_parts: Vec<String> = Vec::new();
            let mut scope: Option<String> = None;
            let mut extensions: Vec<String> = Vec::new();
            let mut limit = DEFAULT_CONTENT_LIMIT;
            let mut max_snippet_chars = DEFAULT_MAX_SNIPPET_CHARS;
            let mut case_sensitive = false;
            let mut json = false;

            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--scope" | "-s" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --scope")?;
                        scope = Some(val.clone());
                    }
                    "--ext" | "-e" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --ext")?;
                        extensions.push(val.clone());
                    }
                    "--limit" | "-n" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --limit")?;
                        limit = val
                            .parse::<usize>()
                            .map_err(|_| format!("invalid --limit integer: {}", val))?;
                    }
                    "--max-snippet-chars" => {
                        i += 1;
                        let val = args.get(i).ok_or("missing value for --max-snippet-chars")?;
                        max_snippet_chars = val
                            .parse::<usize>()
                            .map_err(|_| format!("invalid --max-snippet-chars integer: {}", val))?;
                    }
                    "--case-sensitive" | "-c" => case_sensitive = true,
                    "--json" => json = true,
                    "-h" | "--help" => return Ok(Command::Help),
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for content: {}", flag));
                    }
                    positional => query_parts.push(positional.to_string()),
                }
                i += 1;
            }

            Ok(Command::Content {
                query: query_parts.join(" "),
                scope,
                extensions,
                limit,
                max_snippet_chars,
                case_sensitive,
                json,
            })
        }
        "schema" => parse_schema_cmd(&args[1..]),
        "system" => parse_system_cmd(&args[1..]),
        "config" => parse_config_cmd(&args[1..]),
        "clipboard" => parse_clipboard_cmd(&args[1..]),
        "ocr" => parse_ocr_cmd(&args[1..]),
        "capture" => parse_capture_cmd(&args[1..]),
        "window" => parse_window_cmd(&args[1..]),
        "workflow" => parse_workflow_cmd(&args[1..]),
        other => Err(format!("unknown subcommand '{}' (run '{} --help')", other, CLI_NAME)),
    }
}

fn parse_schema_cmd(rest: &[String]) -> Result<Command, String> {
    let mut domain: Option<String> = None;
    let mut json = true;
    for arg in rest {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--json" => json = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option for schema: {flag}")),
            pos => {
                if domain.is_none() {
                    domain = Some(pos.to_string());
                } else {
                    return Err(format!("unexpected argument '{pos}' for schema"));
                }
            }
        }
    }
    let dom = domain.ok_or("schema requires <domain> (e.g. search, config, workflow)")?;
    let mut obj = JsonValue::object();
    obj.insert("domain", JsonValue::String(dom));
    Ok(Command::Control {
        tool_name: "describe_schema".to_string(),
        args: obj,
        launch: false,
        json,
    })
}

fn parse_system_cmd(rest: &[String]) -> Result<Command, String> {
    let mut launch = false;
    let mut json = false;
    for arg in rest {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--launch" => launch = true,
            "--json" => json = true,
            other => return Err(format!("unknown option for system: {other}")),
        }
    }
    Ok(Command::Control {
        tool_name: "system_info".to_string(),
        args: JsonValue::object(),
        launch,
        json,
    })
}

fn parse_config_cmd(rest: &[String]) -> Result<Command, String> {
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err("config requires subcommand: get | set | rollback".to_string());
    };
    match sub {
        "-h" | "--help" => Ok(Command::Help),
        "get" => {
            let mut pointer: Option<String> = None;
            let mut launch = false;
            let mut json = false;
            for arg in &rest[1..] {
                match arg.as_str() {
                    "--launch" => launch = true,
                    "--json" => json = true,
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for config get: {flag}"));
                    }
                    pos => {
                        if pointer.is_none() {
                            pointer = Some(pos.to_string());
                        }
                    }
                }
            }
            let ptr = pointer.ok_or("config get requires <pointer>")?;
            let mut obj = JsonValue::object();
            obj.insert("pointer", JsonValue::String(ptr));
            Ok(Command::Control {
                tool_name: "config_read".to_string(),
                args: obj,
                launch,
                json,
            })
        }
        "set" => {
            let mut positionals: Vec<String> = Vec::new();
            let mut dry_run = false;
            let mut launch = false;
            let mut json = false;
            for arg in &rest[1..] {
                match arg.as_str() {
                    "--dry-run" => dry_run = true,
                    "--launch" => launch = true,
                    "--json" => json = true,
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for config set: {flag}"));
                    }
                    pos => positionals.push(pos.to_string()),
                }
            }
            if positionals.len() < 2 {
                return Err("config set requires <pointer> <json-value>".to_string());
            }
            let ptr = positionals[0].clone();
            let raw_val = positionals[1..].join(" ");
            let parsed_val = parse_json(&raw_val)
                .unwrap_or(JsonValue::String(raw_val));
            let mut obj = JsonValue::object();
            obj.insert("pointer", JsonValue::String(ptr));
            obj.insert("value", parsed_val);
            obj.insert("dry_run", JsonValue::Bool(dry_run));
            Ok(Command::Control {
                tool_name: "config_write".to_string(),
                args: obj,
                launch,
                json,
            })
        }
        "rollback" => {
            let mut seq: Option<i64> = None;
            let mut dry_run = false;
            let mut launch = false;
            let mut json = false;
            let mut i = 1;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--seq" => {
                        i += 1;
                        let v = rest.get(i).ok_or("missing integer for --seq")?;
                        seq = Some(v.parse::<i64>().map_err(|_| format!("invalid --seq: {v}"))?);
                    }
                    "--dry-run" => dry_run = true,
                    "--launch" => launch = true,
                    "--json" => json = true,
                    other => return Err(format!("unknown option for config rollback: {other}")),
                }
                i += 1;
            }
            let mut obj = JsonValue::object();
            obj.insert("dry_run", JsonValue::Bool(dry_run));
            if let Some(s) = seq {
                obj.insert("seq", JsonValue::Int(s));
            }
            Ok(Command::Control {
                tool_name: "config_rollback".to_string(),
                args: obj,
                launch,
                json,
            })
        }
        other => Err(format!("unknown config subcommand '{other}' (expected get|set|rollback)")),
    }
}

fn parse_clipboard_cmd(rest: &[String]) -> Result<Command, String> {
    let mut limit: i64 = 10;
    let mut launch = false;
    let mut json = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--limit" | "-n" => {
                i += 1;
                let v = rest.get(i).ok_or("missing integer for --limit")?;
                limit = v.parse::<i64>().map_err(|_| format!("invalid --limit: {v}"))?;
            }
            "--launch" => launch = true,
            "--json" => json = true,
            other => return Err(format!("unknown option for clipboard: {other}")),
        }
        i += 1;
    }
    let mut obj = JsonValue::object();
    obj.insert("limit", JsonValue::Int(limit));
    Ok(Command::Control {
        tool_name: "clipboard_read".to_string(),
        args: obj,
        launch,
        json,
    })
}

fn parse_ocr_cmd(rest: &[String]) -> Result<Command, String> {
    let Some(action) = rest.first().map(String::as_str) else {
        return Err("ocr requires action: latest | recognize".to_string());
    };
    if matches!(action, "-h" | "--help") {
        return Ok(Command::Help);
    }
    let mut path: Option<String> = None;
    let mut launch = false;
    let mut json = false;
    let mut i = 1;
    while i < rest.len() {
        match rest[i].as_str() {
            "--path" => {
                i += 1;
                path = Some(rest.get(i).ok_or("missing value for --path")?.clone());
            }
            "--launch" => launch = true,
            "--json" => json = true,
            other => return Err(format!("unknown option for ocr: {other}")),
        }
        i += 1;
    }
    let mapped = match action {
        "latest" => "latest",
        "recognize" | "recognize_file" => "recognize_file",
        other => return Err(format!("unknown ocr action '{other}'")),
    };
    let mut obj = JsonValue::object();
    obj.insert("action", JsonValue::String(mapped.to_string()));
    if let Some(p) = path {
        obj.insert("path", JsonValue::String(p));
    }
    Ok(Command::Control {
        tool_name: "ocr_inspect".to_string(),
        args: obj,
        launch,
        json,
    })
}

fn parse_capture_cmd(rest: &[String]) -> Result<Command, String> {
    let Some(action) = rest.first().map(String::as_str) else {
        return Err("capture requires action: status | screenshot | pin | record".to_string());
    };
    if matches!(action, "-h" | "--help") {
        return Ok(Command::Help);
    }
    let mapped = match action {
        "status" => "status",
        "screenshot" => "screenshot",
        "pin" | "pin_clipboard" => "pin_clipboard",
        "record" | "toggle_recording" => "toggle_recording",
        other => return Err(format!("unknown capture action '{other}'")),
    };
    let mut dry_run = false;
    let mut launch = false;
    let mut json = false;
    for arg in &rest[1..] {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--launch" => launch = true,
            "--json" => json = true,
            other => return Err(format!("unknown option for capture: {other}")),
        }
    }
    let mut obj = JsonValue::object();
    obj.insert("action", JsonValue::String(mapped.to_string()));
    obj.insert("dry_run", JsonValue::Bool(dry_run));
    Ok(Command::Control {
        tool_name: "capture_control".to_string(),
        args: obj,
        launch,
        json,
    })
}

fn parse_window_cmd(rest: &[String]) -> Result<Command, String> {
    let Some(action) = rest.first().map(String::as_str) else {
        return Err("window requires action: windows | monitors | workspaces | layout | rescue".to_string());
    };
    if matches!(action, "-h" | "--help") {
        return Ok(Command::Help);
    }
    let mapped = match action {
        "windows" | "list_windows" => "list_windows",
        "monitors" | "list_monitors" => "list_monitors",
        "workspaces" | "list_workspaces" => "list_workspaces",
        "layout" | "apply_layout" => "apply_layout",
        "rescue" | "rescue_offscreen" => "rescue_offscreen",
        other => return Err(format!("unknown window action '{other}'")),
    };
    let mut layout_id: Option<String> = None;
    let mut dry_run = false;
    let mut launch = false;
    let mut json = false;
    let mut i = 1;
    while i < rest.len() {
        match rest[i].as_str() {
            "--id" => {
                i += 1;
                layout_id = Some(rest.get(i).ok_or("missing value for --id")?.clone());
            }
            "--dry-run" => dry_run = true,
            "--launch" => launch = true,
            "--json" => json = true,
            other => return Err(format!("unknown option for window: {other}")),
        }
        i += 1;
    }
    let mut obj = JsonValue::object();
    obj.insert("action", JsonValue::String(mapped.to_string()));
    obj.insert("dry_run", JsonValue::Bool(dry_run));
    if let Some(lid) = layout_id {
        obj.insert("layout_id", JsonValue::String(lid));
    }
    Ok(Command::Control {
        tool_name: "window_manage".to_string(),
        args: obj,
        launch,
        json,
    })
}

fn parse_workflow_cmd(rest: &[String]) -> Result<Command, String> {
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err("workflow requires subcommand: propose | status".to_string());
    };
    match sub {
        "-h" | "--help" => Ok(Command::Help),
        "status" => {
            let mut draft_id: Option<String> = None;
            let mut launch = false;
            let mut json = false;
            for arg in &rest[1..] {
                match arg.as_str() {
                    "--launch" => launch = true,
                    "--json" => json = true,
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for workflow status: {flag}"));
                    }
                    pos => {
                        if draft_id.is_none() {
                            draft_id = Some(pos.to_string());
                        }
                    }
                }
            }
            let did = draft_id.ok_or("workflow status requires <draft_id>")?;
            let mut obj = JsonValue::object();
            obj.insert("draft_id", JsonValue::String(did));
            Ok(Command::Control {
                tool_name: "workflow_approval_status".to_string(),
                args: obj,
                launch,
                json,
            })
        }
        "propose" => {
            let mut summary: Option<String> = None;
            let mut actions: Vec<JsonValue> = Vec::new();
            let mut dry_run = false;
            let mut launch = false;
            let mut json = false;
            let mut i = 1;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--action" => {
                        i += 1;
                        let spec = rest.get(i).ok_or("missing kind:target:preview for --action")?;
                        let mut parts = spec.splitn(3, ':');
                        let kind = parts.next().unwrap_or("lua");
                        let target = parts.next().unwrap_or("default");
                        let preview = parts.next().unwrap_or(spec);
                        let mut a = JsonValue::object();
                        a.insert("kind", JsonValue::String(kind.to_string()));
                        a.insert("target", JsonValue::String(target.to_string()));
                        a.insert("command_preview", JsonValue::String(preview.to_string()));
                        actions.push(a);
                    }
                    "--dry-run" => dry_run = true,
                    "--launch" => launch = true,
                    "--json" => json = true,
                    flag if flag.starts_with('-') => {
                        return Err(format!("unknown option for workflow propose: {flag}"));
                    }
                    pos => {
                        if summary.is_none() {
                            summary = Some(pos.to_string());
                        }
                    }
                }
                i += 1;
            }
            let sum = summary.ok_or("workflow propose requires <summary>")?;
            let mut obj = JsonValue::object();
            obj.insert("summary", JsonValue::String(sum));
            obj.insert("actions", JsonValue::Array(actions));
            obj.insert("dry_run", JsonValue::Bool(dry_run));
            Ok(Command::Control {
                tool_name: "workflow_propose".to_string(),
                args: obj,
                launch,
                json,
            })
        }
        other => Err(format!("unknown workflow subcommand '{other}' (expected propose|status)")),
    }
}

pub fn print_help() {
    println!("{} {} - Tools3000 NTFS File & Content Search CLI / MCP Server", CLI_NAME, CLI_VERSION);
    println!();
    println!("USAGE:");
    println!("  {} search <query> [OPTIONS]", CLI_NAME);
    println!("  {} content <query> [OPTIONS]", CLI_NAME);
    println!("  {} status [--start | --no-start] [--json]", CLI_NAME);
    println!("  {} mcp", CLI_NAME);
    println!("  {} todo <subcommand> [OPTIONS]   (run '{} todo --help')", CLI_NAME, CLI_NAME);
    println!("  {} schema <domain>               Print JSON Schema for an MCP domain", CLI_NAME);
    println!("  {} system [--launch] [--json]    Query host runtime capabilities & theme", CLI_NAME);
    println!("  {} config <get|set|rollback> ... Read/write non-protected settings (--dry-run)", CLI_NAME);
    println!("  {} clipboard | ocr | capture | window | workflow ... [--launch] [--json]", CLI_NAME);
    println!();
    println!("OPTIONS (search / content):");
    println!("  -s, --scope <DIR>            Restrict search under directory prefix");
    println!("  -e, --ext <EXTS>             Filter by extensions (e.g. pdf,docx,rs)");
    println!("  -n, --limit <N>              Max results (search: 1..200, content: 1..100)");
    println!("      --max-snippet-chars <N>  Max UTF-8 chars per content snippet (40..1200)");
    println!("      --both                   Include content matches in `search`");
    println!("  -c, --case-sensitive         Case-sensitive matching");
    println!("  -p, --match-path             Match against full file path");
    println!("      --pinyin / --no-pinyin   Override Chinese pinyin matching");
    println!("      --json                   Emit compact machine-readable JSON");
    println!();
    println!("SECURITY:");
    println!("  Search & MCP are disabled by default. Enable 'External CLI & MCP Search API' in Tools3000 Settings > Search.");
    println!("  Sensitive credential directories (.ssh, .env, browser secrets, private keys) are always blocked.");
    println!("  `todo` operates directly on your local To Do store (works out of the box, never wakes SearchService).");
}

pub fn run_cli(args: &[String]) -> i32 {
    let cmd = match parse_args(args) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("[ERROR] {}", msg);
            return EXIT_USAGE;
        }
    };

    match cmd {
        Command::Help => {
            print_help();
            EXIT_OK
        }
        Command::Version => {
            println!("{} {}", CLI_NAME, CLI_VERSION);
            EXIT_OK
        }
        Command::Todo { args } => run_todo_cli(&args),
        Command::Mcp => {
            let cfg = load_cli_config();
            let backend = WinPipeBackend::from_config(&cfg);
            if let Err(err) = run_mcp_stdio(&backend) {
                eprintln!("[ERROR] MCP stdio server exited with I/O error: {}", err);
                return EXIT_SERVICE_ERROR;
            }
            EXIT_OK
        }
        Command::Status {
            start_if_stopped,
            json,
        } => {
            let cfg = load_cli_config();
            let backend = WinPipeBackend::from_config(&cfg);
            match execute_index_status(&cfg, &backend, ClientSource::Cli, start_if_stopped) {
                Ok(res) => {
                    if json {
                        println!("{}", res.to_json_string());
                    } else {
                        render_status_human(&res);
                    }
                    EXIT_OK
                }
                Err(err) => emit_api_error(&err, json),
            }
        }
        Command::Search {
            query,
            scope,
            extensions,
            limit,
            both,
            case_sensitive,
            match_path,
            pinyin,
            json,
        } => {
            let cfg = load_cli_config();
            let backend = WinPipeBackend::from_config(&cfg);
            let params = FileSearchParams {
                query,
                scope,
                extensions,
                limit,
                include_content_matches: both,
                case_sensitive,
                match_path,
                pinyin,
            };
            match execute_file_search(&cfg, &backend, ClientSource::Cli, &params) {
                Ok(res) => {
                    if json {
                        println!("{}", res.to_json_string());
                    } else {
                        render_results_human(&res, false);
                    }
                    EXIT_OK
                }
                Err(err) => emit_api_error(&err, json),
            }
        }
        Command::Content {
            query,
            scope,
            extensions,
            limit,
            max_snippet_chars,
            case_sensitive,
            json,
        } => {
            let cfg = load_cli_config();
            let backend = WinPipeBackend::from_config(&cfg);
            let params = ContentSearchParams {
                query,
                scope,
                extensions,
                limit,
                max_snippet_chars,
                case_sensitive,
            };
            match execute_content_search(&cfg, &backend, ClientSource::Cli, &params) {
                Ok(res) => {
                    if json {
                        println!("{}", res.to_json_string());
                    } else {
                        render_results_human(&res, true);
                    }
                    EXIT_OK
                }
                Err(err) => emit_api_error(&err, json),
            }
        }
        Command::Control {
            tool_name,
            args,
            launch,
            json,
        } => {
            let cfg = load_cli_config();
            let search_backend = WinPipeBackend::from_config(&cfg);
            let control_transport = HostControlTransport::from_config(&cfg);
            match execute_domain_tool(
                &cfg,
                &search_backend,
                &control_transport,
                Some(&control_transport),
                ClientSource::Cli,
                &tool_name,
                &args,
                launch,
            ) {
                Ok(res) => {
                    if json {
                        println!("{}", res.to_json_string());
                    } else {
                        println!("{}", res.to_json_pretty());
                    }
                    EXIT_OK
                }
                Err(err) => emit_protocol_error(&err, json),
            }
        }
    }
}

fn emit_protocol_error(err: &ProtocolError, json: bool) -> i32 {
    if json {
        println!("{}", make_protocol_error_json(err).to_json_string());
    } else {
        eprintln!("[ERROR] {}: {}", err.code, err.message);
    }
    match err.code {
        ProtocolErrorCode::InvalidParams
        | ProtocolErrorCode::DryRunUnsupported
        | ProtocolErrorCode::UnknownTool => EXIT_USAGE,
        ProtocolErrorCode::ExternalApiDisabled
        | ProtocolErrorCode::L1Disabled
        | ProtocolErrorCode::GuiOnlyProtected
        | ProtocolErrorCode::PolicyLocked
        | ProtocolErrorCode::SensitiveRedacted => EXIT_API_DISABLED,
        _ => EXIT_SERVICE_ERROR,
    }
}

fn emit_api_error(err: &ApiError, json: bool) -> i32 {
    if json {
        let mut obj = JsonValue::object();
        obj.insert("success", JsonValue::Bool(false));
        obj.insert("errorCode", JsonValue::String(err.code().to_string()));
        obj.insert("error", JsonValue::String(err.message().to_string()));
        println!("{}", obj.to_json_string());
    } else {
        eprintln!("[ERROR] {}: {}", err.code(), err.message());
    }
    match err {
        ApiError::ExternalApiDisabled(_) => EXIT_API_DISABLED,
        ApiError::InvalidInput(_) => EXIT_USAGE,
        ApiError::ServiceUnavailable(_) => EXIT_SERVICE_ERROR,
    }
}

fn render_status_human(res: &JsonValue) {
    let running = res.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
    if !running {
        println!("[INFO] Tools3000_SearchService: STOPPED (DEMAND_START)");
        if let Some(msg) = res.get("message").and_then(|v| v.as_str()) {
            println!("[INFO] {}", msg);
        }
        return;
    }
    let total = res.get("totalRecords").and_then(|v| v.as_i64()).unwrap_or(0);
    let vols = res.get("indexedVolumes").and_then(|v| v.as_i64()).unwrap_or(0);
    let total_vols = res.get("totalVolumes").and_then(|v| v.as_i64()).unwrap_or(0);
    let phase = res.get("phase").and_then(|v| v.as_str()).unwrap_or("idle");
    let pct = res.get("progressPercent").and_then(|v| v.as_i64()).unwrap_or(100);
    let excluded_drives: Vec<&str> = res
        .get("excludedDrives")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default();
    let excl_suffix = if excluded_drives.is_empty() {
        String::new()
    } else {
        format!(" | excluded={}", excluded_drives.join(","))
    };
    println!(
        "[OK] Tools3000_SearchService: RUNNING | phase={} ({}%) | volumes={}/{} | records={}{}",
        phase, pct, vols, total_vols, total, excl_suffix
    );
    if let Some(volumes) = res.get("volumes").and_then(|v| v.as_array()) {
        for vol in volumes {
            let drive = vol.get("drive").and_then(|v| v.as_str()).unwrap_or("?");
            let v_excl = vol.get("excluded").and_then(|v| v.as_bool()).unwrap_or(false);
            let v_done = vol.get("done").and_then(|v| v.as_bool()).unwrap_or(false);
            let v_phase = vol.get("phase").and_then(|v| v.as_str()).unwrap_or("idle");
            let v_records = vol.get("records").and_then(|v| v.as_i64()).unwrap_or(0);
            let v_rate = vol.get("recordsPerSec").and_then(|v| v.as_i64()).unwrap_or(0);
            let v_eta = vol.get("etaSeconds").and_then(|v| v.as_i64()).unwrap_or(0);
            if v_excl {
                println!("  [EXCL] {}: excluded from indexing", drive);
            } else if !v_done {
                let eta_str = if v_eta > 0 { format!("{}s", v_eta) } else { "-".to_string() };
                println!(
                    "  [SCAN] {}: phase={} records={} rate={}/s eta={}",
                    drive, v_phase, v_records, v_rate, eta_str
                );
            }
        }
    }
}

fn render_results_human(res: &JsonValue, show_snippets: bool) {
    let count = res.get("count").and_then(|v| v.as_i64()).unwrap_or(0);
    let redacted = res.get("redactedCount").and_then(|v| v.as_i64()).unwrap_or(0);
    let elapsed = res.get("elapsedMs").and_then(|v| v.as_i64()).unwrap_or(0);
    let total = res.get("totalIndexedFiles").and_then(|v| v.as_i64()).unwrap_or(0);
    println!(
        "[OK] {} matches ({} ms, indexed={} files{})",
        count,
        elapsed,
        total,
        if redacted > 0 {
            format!(", redacted={} sensitive", redacted)
        } else {
            String::new()
        }
    );
    if res.get("partialIndex").and_then(|v| v.as_bool()).unwrap_or(false) {
        let scanning: Vec<&str> = res
            .get("indexingDrives")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str()).collect())
            .unwrap_or_default();
        if !scanning.is_empty() {
            println!("[INFO] Partial index active; still scanning drives: {}", scanning.join(", "));
        }
    }

    if let Some(items) = res.get("results").and_then(|v| v.as_array()) {
        for item in items {
            let path = item.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let is_dir = item.get("isDirectory").and_then(|v| v.as_bool()).unwrap_or(false);
            let size = item.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
            let tag = if is_dir { "DIR " } else { "FILE" };
            println!("  [{}] {:>10}  {}", tag, format_size_compact(size, is_dir), path);

            if (show_snippets || item.get("snippets").is_some())
                && let Some(snips) = item.get("snippets").and_then(|v| v.as_array())
            {
                for snip in snips {
                    let line_no = snip.get("lineNumber").and_then(|v| v.as_i64()).unwrap_or(0);
                    let line_text = snip.get("lineContent").and_then(|v| v.as_str()).unwrap_or("");
                    println!("         L{}: {}", line_no, line_text);
                }
            }
        }
    }
}

fn format_size_compact(bytes: i64, is_dir: bool) -> String {
    if is_dir || bytes < 0 {
        return "-".to_string();
    }
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{} B", bytes)
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_search_content_status_and_mcp_subcommands() {
        assert_eq!(parse_args(&vec_s(&["mcp"])).unwrap(), Command::Mcp);
        assert_eq!(
            parse_args(&vec_s(&["status", "--json"])).unwrap(),
            Command::Status {
                start_if_stopped: false,
                json: true,
            }
        );
        assert_eq!(
            parse_args(&vec_s(&[
                "search", "hello", "world", "--scope", r"C:\repo", "--ext", "rs,md", "-n", "15", "--json"
            ]))
            .unwrap(),
            Command::Search {
                query: "hello world".to_string(),
                scope: Some(r"C:\repo".to_string()),
                extensions: vec!["rs,md".to_string()],
                limit: 15,
                both: false,
                case_sensitive: false,
                match_path: false,
                pinyin: None,
                json: true,
            }
        );
        assert_eq!(
            parse_args(&vec_s(&[
                "content", "TranslationService", "--max-snippet-chars", "180", "--case-sensitive"
            ]))
            .unwrap(),
            Command::Content {
                query: "TranslationService".to_string(),
                scope: None,
                extensions: vec![],
                limit: DEFAULT_CONTENT_LIMIT,
                max_snippet_chars: 180,
                case_sensitive: true,
                json: false,
            }
        );
        assert_eq!(
            parse_args(&vec_s(&["todo", "list", "--view", "my_day", "--json"])).unwrap(),
            Command::Todo {
                args: vec_s(&["list", "--view", "my_day", "--json"]),
            }
        );
    }

    #[test]
    fn parses_ai_native_control_subcommands() {
        let Command::Control { tool_name, args, .. } =
            parse_args(&vec_s(&["schema", "workflow"])).unwrap()
        else {
            panic!("expected Control");
        };
        assert_eq!(tool_name, "describe_schema");
        assert_eq!(args.get("domain").and_then(|v| v.as_str()), Some("workflow"));

        let Command::Control { tool_name, args, launch, json } = parse_args(&vec_s(&[
            "config", "set", "/general/theme", "dark", "--dry-run", "--launch", "--json",
        ]))
        .unwrap()
        else {
            panic!("expected Control");
        };
        assert_eq!(tool_name, "config_write");
        assert!(launch);
        assert!(json);
        assert_eq!(args.get("pointer").and_then(|v| v.as_str()), Some("/general/theme"));
        assert_eq!(args.get("dry_run").and_then(|v| v.as_bool()), Some(true));

        let Command::Control { tool_name, args, .. } = parse_args(&vec_s(&[
            "workflow", "propose", "cleanup", "--action", "lua:temp:clean()", "--json",
        ]))
        .unwrap()
        else {
            panic!("expected Control");
        };
        assert_eq!(tool_name, "workflow_propose");
        assert_eq!(args.get("summary").and_then(|v| v.as_str()), Some("cleanup"));
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// host_router.rs — Tools3000.exe <-> Tools3000_GpuiHost.exe 双向命名管道路由中枢
//
// 复用 tools3000_ipc_client：
//   - 统一处理 settings / search / todo / superpanel / * 全局外观变更命令；
//   - 零阻塞将后台管道命令投递至 GPUI 主线程安全打开/激活/更新窗口。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};
use tools3000_ipc_client::{
    parse_host_pipe_args, register_target_handler, start_duplex_pipe_session, HostEnvelope,
    PipeSessionHandle,
};

use crate::window_shell::GpuiHostDiagnostics;

#[derive(Debug, Clone)]
pub enum HostUiCommand {
    ShowSettings { page: Option<String>, sub_tab: Option<String> },
    ShowSearch { initial_query: Option<String> },
    ShowTodo { view: Option<String> },
    SetAppearance {
        dark: Option<bool>,
        accent: Option<String>,
        #[allow(dead_code)]
        lang: Option<String>,
    },
    Shutdown,
}

static CMD_TX: OnceLock<Mutex<Option<Sender<HostUiCommand>>>> = OnceLock::new();
static SESSION_SLOT: OnceLock<Mutex<Option<PipeSessionHandle>>> = OnceLock::new();

pub fn init_command_channel() -> Receiver<HostUiCommand> {
    let (tx, rx) = mpsc::channel();
    let slot = CMD_TX.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(tx);
    }
    rx
}

pub fn push_host_command(cmd: HostUiCommand) {
    if let Some(slot) = CMD_TX.get() {
        if let Ok(g) = slot.lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.send(cmd);
            }
        }
    }
}

fn handle_envelope(env: HostEnvelope) {
    let target = env.target.as_str();
    let method = env.method.as_str();
    match (target, method) {
        ("settings", "show") | ("settings", "navigate") => {
            let page = env
                .payload
                .get("page")
                .or_else(|| env.payload.get("navId"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let sub_tab = env
                .payload
                .get("subTab")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            push_host_command(HostUiCommand::ShowSettings { page, sub_tab });
        }
        ("search", "show") | ("search", "toggle") => {
            let q = env
                .payload
                .get("query")
                .or_else(|| env.payload.get("initialQuery"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            push_host_command(HostUiCommand::ShowSearch { initial_query: q });
        }
        ("todo", "show") | ("todo", "open") => {
            let view = env
                .payload
                .get("view")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            push_host_command(HostUiCommand::ShowTodo { view });
        }
        (_, "setAppearance") | ("*", "themeChanged") => {
            let dark = env.payload.get("dark").and_then(Value::as_bool);
            let accent = env
                .payload
                .get("accentColor")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let lang = env
                .payload
                .get("languageTag")
                .or_else(|| env.payload.get("language"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            push_host_command(HostUiCommand::SetAppearance { dark, accent, lang });
        }
        _ => {}
    }
}

/// 若通过 `--c2h/--h2c` 由主进程拉起，则启动全双工命名管道会话并返回 `true`
pub fn try_connect_parent_pipe(diag: &GpuiHostDiagnostics) -> bool {
    let args: Vec<String> = std::env::args().collect();
    let Some(pipe_args) = parse_host_pipe_args(&args) else {
        return false;
    };

    for target in ["settings", "search", "todo", "tray", "superpanel", "*"] {
        register_target_handler(target, Arc::new(handle_envelope));
    }

    let hello = json!({
        "engine": diag.engine,
        "gpuiVersion": diag.gpui_version,
        "gpuiKitVersion": diag.gpui_kit_version,
        "pid": diag.pid,
        "workingSetMb": diag.working_set_mb,
        "gpu": diag.gpu,
    });

    let on_shutdown = Arc::new(|| {
        push_host_command(HostUiCommand::Shutdown);
    });

    match start_duplex_pipe_session(pipe_args, hello, on_shutdown) {
        Ok(handle) => {
            let slot = SESSION_SLOT.get_or_init(|| Mutex::new(None));
            if let Ok(mut g) = slot.lock() {
                *g = Some(handle);
            }
            true
        }
        Err(_) => false,
    }
}

pub fn is_ipc_connected() -> bool {
    SESSION_SLOT
        .get()
        .and_then(|s| s.lock().ok().map(|g| g.as_ref().map(|h| h.is_running()).unwrap_or(false)))
        .unwrap_or(false)
}

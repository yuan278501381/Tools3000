// ─────────────────────────────────────────────────────────────────────────────
// host_router.rs — Tools3000.exe <-> Tools3000_GpuiHost.exe 双向命名管道路由中枢
//
// 复用 tools3000_ipc_client：
//   - 统一处理 settings / search / todo / tray / superpanel / * 全局外观变更命令；
//   - 零阻塞将后台管道命令投递至 GPUI 主线程安全打开/激活/隐藏/更新窗口。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};
use tools3000_ipc_client::{
    parse_host_pipe_args, register_target_handler, start_duplex_pipe_session, HostEnvelope,
    PipeSessionHandle, TargetHandlerFn,
};

use crate::window_shell::GpuiHostDiagnostics;

#[derive(Debug, Clone)]
pub struct TrayAnchorSpec {
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    pub scale: f64,
    pub invoker_dock_hwnd: i64,
}

#[derive(Debug, Clone)]
pub enum HostUiCommand {
    ShowSettings { page: Option<String>, sub_tab: Option<String> },
    ShowSearch {
        initial_query: Option<String>,
        /// `None`: 保持现有目录作用域；`Some(Some(path))`: 锁定为指定目录胶囊；`Some(None)`: 显式清空目录作用域
        folder_scope: Option<Option<String>>,
        is_toggle: bool,
    },
    ShowTodo {
        view: Option<String>,
        task_id: Option<String>,
    },
    ShowTodoQuickAdd {
        view: Option<String>,
    },
    ShowTodoReminder {
        payload: Value,
    },
    ReloadTodo,
    QuickAddTodo {
        payload: Value,
    },
    ToggleTray { anchor: TrayAnchorSpec },
    HideTray,
    ShowSuperPanel {
        anchor_x: i32,
        anchor_y: i32,
        payload: Value,
    },
    HideSuperPanel,
    ShowQuickLook {
        path: String,
        preview_only: bool,
    },
    HideQuickLook,
    StepQuickLookSibling {
        delta: i32,
    },
    ShowTranslator {
        initial_text: Option<String>,
        auto_translate: bool,
    },
    ToggleTranslator {
        initial_text: Option<String>,
        auto_translate: bool,
    },
    HideTranslator,
    SetAppearance {
        dark: Option<bool>,
        accent: Option<String>,
        surface_material: Option<String>,
        ui_scale: Option<String>,
        lang: Option<String>,
        resolved_lang: Option<String>,
        active_custom_pack_id: Option<String>,
        is_rtl: Option<bool>,
    },
    /// 仅刷新全局语种字体与全部已打开窗口（自定义语言包异步加载完成后触发）
    RefreshLocale,
    /// 转发后端推送的实时状态事件（如 plugins:changed / pin:groupsChanged / update.state / hotkey:nativeKeyCaptured）
    HostEvent {
        event: String,
        payload: Value,
    },
    /// 统一 P2 宿主接收来自 P1 的剪贴板下行控制命令（`--role main` 合体通道）
    Clipboard(crate::views::clipboard::role_host::ClipboardHostCommand),
    /// 响应 P1 下发的图形/透明/高对比度/DWM 能力变更通知
    CapabilitiesChanged(Value),
    /// 响应 P1 下发的 L3 高危动作流人类 GUI 审批请求 (`workflow:pendingApproval`)
    ShowWorkflowApproval {
        payload: Value,
    },
    /// 同步用户选择的 GPUI 内存治理策略与硬件存储介质（SSD/HDD + 搜索常驻开关）
    SetMemoryPolicy {
        policy: String,
        keep_search_resident: bool,
        is_hdd: bool,
    },
    /// 显式执行立即内存修剪（销毁已隐藏浮窗 + 释放图片纹理缓存 + 修剪物理工作集）
    TrimMemory,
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
    if let Some(slot) = CMD_TX.get()
        && let Ok(g) = slot.lock()
            && let Some(tx) = g.as_ref() {
                let _ = tx.send(cmd);
            }
}

fn json_i32(v: &Value, key: &str, default: i32) -> i32 {
    v.get(key).and_then(Value::as_i64).map(|n| n as i32).unwrap_or(default)
}

fn handle_envelope(env: HostEnvelope) {
    let target = env.target.as_str();
    let method = env.method.as_str();
    if target == "clipboard" {
        if let Some(clip_cmd) = crate::views::clipboard::role_host::decode_clipboard_envelope(&env) {
            push_host_command(HostUiCommand::Clipboard(clip_cmd));
        }
        return;
    }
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
        ("settings", "setHiddenForCapture") => {
            let hidden = env
                .payload
                .get("hidden")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !hidden {
                push_host_command(HostUiCommand::ShowSettings {
                    page: None,
                    sub_tab: None,
                });
            }
        }
        ("search", "show") | ("search", "toggle") => {
            let q = env
                .payload
                .get("query")
                .or_else(|| env.payload.get("initialQuery"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let explicit_scope = env
                .payload
                .get("folderScope")
                .or_else(|| env.payload.get("folderPath"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let sync_scope = env
                .payload
                .get("syncFolderScope")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || env.payload.get("folderScope").is_some()
                || env.payload.get("folderPath").is_some();
            let folder_scope = if let Some(path) = explicit_scope {
                Some(Some(path))
            } else if sync_scope {
                Some(None)
            } else {
                None
            };
            push_host_command(HostUiCommand::ShowSearch {
                initial_query: q,
                folder_scope,
                is_toggle: method == "toggle",
            });
        }
        ("todo", "show") | ("todo", "open") => {
            let view = env
                .payload
                .get("view")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let task_id = env
                .payload
                .get("taskId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let focus_quick_add = env
                .payload
                .get("focusQuickAdd")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if focus_quick_add && task_id.is_none() {
                push_host_command(HostUiCommand::ShowTodoQuickAdd { view });
            } else {
                push_host_command(HostUiCommand::ShowTodo { view, task_id });
            }
        }
        ("todo", "reminderDue") => {
            push_host_command(HostUiCommand::ShowTodoReminder {
                payload: env.payload.clone(),
            });
        }
        ("todo", "reload") => {
            push_host_command(HostUiCommand::ReloadTodo);
        }
        ("todo", "quickAdd") => {
            let has_inline_title = env
                .payload
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            if has_inline_title {
                push_host_command(HostUiCommand::QuickAddTodo {
                    payload: env.payload.clone(),
                });
            } else {
                let view = env
                    .payload
                    .get("view")
                    .or_else(|| env.payload.get("listId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                push_host_command(HostUiCommand::ShowTodoQuickAdd { view });
            }
        }
        ("tray", "toggle") | ("tray", "show") => {
            let anchor = TrayAnchorSpec {
                anchor_x: json_i32(&env.payload, "anchorX", 0),
                anchor_y: json_i32(&env.payload, "anchorY", 0),
                work_left: json_i32(&env.payload, "workLeft", 0),
                work_top: json_i32(&env.payload, "workTop", 0),
                work_right: json_i32(&env.payload, "workRight", 0),
                work_bottom: json_i32(&env.payload, "workBottom", 0),
                scale: env
                    .payload
                    .get("scale")
                    .and_then(Value::as_f64)
                    .filter(|s| s.is_finite() && *s > 0.0)
                    .unwrap_or(0.0),
                invoker_dock_hwnd: env
                    .payload
                    .get("invokerDockHwnd")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            };
            push_host_command(HostUiCommand::ToggleTray { anchor });
        }
        ("tray", "hide") | ("tray", "destroy") => {
            push_host_command(HostUiCommand::HideTray);
        }
        ("superpanel", "show") => {
            let ax = json_i32(&env.payload, "anchorX", json_i32(&env.payload, "x", 0));
            let ay = json_i32(&env.payload, "anchorY", json_i32(&env.payload, "y", 0));
            push_host_command(HostUiCommand::ShowSuperPanel {
                anchor_x: ax,
                anchor_y: ay,
                payload: env.payload.clone(),
            });
        }
        ("superpanel", "hide") | ("superpanel", "destroy") => {
            push_host_command(HostUiCommand::HideSuperPanel);
        }
        (_, "setAppearance")
        | ("*", "themeChanged")
        | ("*", "appearance:changed")
        | ("*", "theme:snapshotChanged")
        | ("*", "theme.snapshotChanged")
        | ("broadcast", "theme:snapshotChanged")
        | ("broadcast", "theme.snapshotChanged") => {
            let snap = env.payload.get("snapshot").unwrap_or(&env.payload);
            let dark = snap
                .get("effectiveDark")
                .and_then(Value::as_bool)
                .or_else(|| parse_effective_dark(snap));
            let accent = snap
                .get("accentId")
                .or_else(|| snap.get("accentColor"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let surface_material = snap
                .get("surfaceMaterial")
                .or_else(|| snap.get("material"))
                .or_else(|| snap.get("effectiveMaterial"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let ui_scale = snap
                .get("uiScale")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let lang = snap
                .get("languageTag")
                .or_else(|| snap.get("language"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let resolved_lang = snap
                .get("resolvedLanguage")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let active_custom_pack_id = snap
                .get("activeCustomPackId")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let is_rtl = snap.get("isRtl").and_then(Value::as_bool);
            push_host_command(HostUiCommand::SetAppearance {
                dark,
                accent,
                surface_material,
                ui_scale,
                lang,
                resolved_lang,
                active_custom_pack_id,
                is_rtl,
            });
            if let Some(caps) = snap.get("capabilities").filter(|v| v.is_object()) {
                push_host_command(HostUiCommand::CapabilitiesChanged(caps.clone()));
            }
            if env.method == "appearance:changed"
                || env.method == "theme:snapshotChanged"
                || env.method == "theme.snapshotChanged"
            {
                push_host_command(HostUiCommand::HostEvent {
                    event: env.method.clone(),
                    payload: env.payload,
                });
            }
        }
        (_, "capabilities:changed") | (_, "capabilities.changed") => {
            push_host_command(HostUiCommand::CapabilitiesChanged(env.payload.clone()));
            push_host_command(HostUiCommand::HostEvent {
                event: env.method.clone(),
                payload: env.payload,
            });
        }
        (_, "workflow:pendingApproval")
        | (_, "workflow.pendingApproval")
        | ("workflow", "pendingApproval") => {
            push_host_command(HostUiCommand::ShowWorkflowApproval {
                payload: env.payload.clone(),
            });
            push_host_command(HostUiCommand::HostEvent {
                event: "workflow:pendingApproval".to_string(),
                payload: env.payload,
            });
        }
        ("quicklook", "show") => {
            if let Some(p) = env.payload.get("path").and_then(Value::as_str)
                && !p.trim().is_empty() {
                    push_host_command(HostUiCommand::ShowQuickLook {
                        path: p.to_string(),
                        preview_only: false,
                    });
                }
        }
        ("quicklook", "preview") => {
            if let Some(p) = env.payload.get("path").and_then(Value::as_str)
                && !p.trim().is_empty() {
                    push_host_command(HostUiCommand::ShowQuickLook {
                        path: p.to_string(),
                        preview_only: true,
                    });
                }
        }
        ("quicklook", "hide") => {
            push_host_command(HostUiCommand::HideQuickLook);
        }
        ("quicklook", "stepSibling") => {
            let delta = json_i32(&env.payload, "delta", 1);
            push_host_command(HostUiCommand::StepQuickLookSibling {
                delta: if delta < 0 { -1 } else { 1 },
            });
        }
        ("translator", "show") | ("translator", "toggle") => {
            let initial_text = env
                .payload
                .get("text")
                .or_else(|| env.payload.get("initialText"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let auto_translate = env
                .payload
                .get("autoTranslate")
                .and_then(Value::as_bool)
                .unwrap_or(initial_text.is_some());
            if method == "toggle" {
                push_host_command(HostUiCommand::ToggleTranslator {
                    initial_text,
                    auto_translate,
                });
            } else {
                push_host_command(HostUiCommand::ShowTranslator {
                    initial_text,
                    auto_translate,
                });
            }
        }
        ("translator", "hide") | ("translator", "destroy") => {
            push_host_command(HostUiCommand::HideTranslator);
        }
        (_, "setMemoryPolicy") => {
            let ov = crate::memory_governor::current_host_resource_profile();
            let default_policy = if ov.received {
                ov.default_policy.as_str()
            } else {
                crate::memory_governor::GpuiMemoryPolicy::default_for_tier(
                    crate::memory_governor::detect_host_memory_tier(),
                )
                .as_str()
            };
            let policy = env
                .payload
                .get("policy")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(default_policy)
                .to_string();
            let keep_search_resident = env
                .payload
                .get("keepSearchResident")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_hdd = env
                .payload
                .get("isHdd")
                .and_then(Value::as_bool)
                .unwrap_or(ov.is_hdd);
            push_host_command(HostUiCommand::SetMemoryPolicy {
                policy,
                keep_search_resident,
                is_hdd,
            });
        }
        (_, "trimMemory")
        | (_, "perf:trimMemoryRequested")
        | (_, "perf.trimMemoryRequested") => {
            push_host_command(HostUiCommand::TrimMemory);
        }
        (_, "system:resourceProfile") | (_, "system.resourceProfile") => {
            let _ = crate::memory_governor::apply_host_resource_profile_json(&env.payload);
            push_host_command(HostUiCommand::HostEvent {
                event: "system:resourceProfile".to_string(),
                payload: env.payload,
            });
        }
        (_, ev_name) if env.kind == "event" => {
            let event = if !ev_name.contains(':')
                && !ev_name.contains('.')
                && !env.target.is_empty()
                && env.target != "*"
                && env.target != "broadcast"
            {
                format!("{}:{ev_name}", env.target)
            } else {
                ev_name.to_string()
            };
            push_host_command(HostUiCommand::HostEvent {
                event,
                payload: env.payload,
            });
        }
        _ => {}
    }
}

/// 托管管道连接结果（严格区分「未请求管道」「连接成功」「请求管道但失败」，防止静默降级为假设置窗 #466）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipeConnectOutcome {
    NotRequested,
    Connected,
    Failed(String),
}

/// GPUI 宿主启动路由裁决（纯状态机，供启动热路径与离线单测共享单一事实源 #466）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuiHostBootAction {
    /// 正常托管模式：已成功连接父进程双单向 IPC 管道
    HostedIpc,
    /// 托管模式握手失败：立即记录诊断日志并带非零退出码退出，触发 C++ 宿主毫秒级标准回退，严禁弹出假设置窗
    FailClosedExit(String),
    /// 用户直接双击目录内的 Tools3000_GpuiHost.exe：静默转发拉起同目录 Tools3000.exe 后自身退出
    ForwardToMainExe,
    /// 显式 `--standalone=<mode>` 预览或无同目录 Tools3000.exe 的开发调试直启
    Standalone(String),
}

/// 纯函数：依据管道连接结果、显式 `--standalone` 参数与同目录 `Tools3000.exe` 存在性裁决启动动作
pub fn resolve_gpui_host_boot_action(
    pipe_outcome: &PipeConnectOutcome,
    standalone_mode: Option<&str>,
    sibling_main_exe_exists: bool,
) -> GpuiHostBootAction {
    if let Some(mode) = standalone_mode.map(str::trim).filter(|s| !s.is_empty()) {
        return GpuiHostBootAction::Standalone(mode.to_string());
    }
    match pipe_outcome {
        PipeConnectOutcome::Connected => GpuiHostBootAction::HostedIpc,
        PipeConnectOutcome::Failed(err) => GpuiHostBootAction::FailClosedExit(err.clone()),
        PipeConnectOutcome::NotRequested => {
            if sibling_main_exe_exists {
                GpuiHostBootAction::ForwardToMainExe
            } else {
                GpuiHostBootAction::Standalone("settings".to_string())
            }
        }
    }
}

/// 探测同目录下是否存在主程序 `Tools3000.exe`
pub fn sibling_main_exe_path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let cand = exe.parent()?.join("Tools3000.exe");
    cand.is_file().then_some(cand)
}

/// 用户误直接双击 `Tools3000_GpuiHost.exe` 时，转发拉起同目录真正的 `Tools3000.exe`（含托盘与真实配置）
pub fn try_forward_launch_sibling_main_exe() -> bool {
    let Some(main_exe) = sibling_main_exe_path() else {
        return false;
    };
    let mut cmd = std::process::Command::new(&main_exe);
    if let Some(dir) = main_exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.spawn().is_ok()
}

/// 将托管管道连接失败原因写入权威数据目录下的 `logs/gpui_host_boot.log`（严格遵循 #456 便携路径 SSOT）
pub fn write_boot_failure_diagnostic(reason: &str) {
    let Some(data_dir) = tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir() else {
        return;
    };
    let log_dir = data_dir.join("logs");
    if std::fs::create_dir_all(&log_dir).is_err() {
        return;
    }
    let log_path = log_dir.join("gpui_host_boot.log");
    let pid = std::process::id();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!(
        "[ts={ts}] [pid={pid}] [ERROR] Hosted IPC pipe connection failed (fail-closed exit): {reason}\n"
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        use std::io::Write as _;
        let _ = f.write_all(line.as_bytes());
    }
}

/// 若通过 `--pipe` / `--c2h --h2c` 由主进程拉起，则启动全双工命名管道会话并返回精确连接结果
pub fn try_connect_parent_pipe_detailed(diag: &GpuiHostDiagnostics) -> PipeConnectOutcome {
    let args: Vec<String> = std::env::args().collect();
    let Some(pipe_args) = parse_host_pipe_args(&args) else {
        return PipeConnectOutcome::NotRequested;
    };

    // 复用同一份共享 Arc 注册全部路由目标，与信封总线按指针去重形成双保险，杜绝 8 倍广播风暴
    let handler: TargetHandlerFn = Arc::new(handle_envelope);
    for target in [
        "settings",
        "search",
        "todo",
        "tray",
        "superpanel",
        "quicklook",
        "translator",
        "translate",
        "clipboard",
        "workflow",
        "system",
        "perf",
        "window",
        "gesture",
        "hotcorner",
        "capture",
        "pin",
        "recording",
        "remote",
        "plugins",
        "textExpander",
        "picasa_viewer",
        "ui",
        "overlay",
        "*",
    ] {
        register_target_handler(target, Arc::clone(&handler));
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
            PipeConnectOutcome::Connected
        }
        Err(e) => PipeConnectOutcome::Failed(e),
    }
}

pub fn is_ipc_connected() -> bool {
    SESSION_SLOT
        .get()
        .and_then(|s| s.lock().ok().map(|g| g.as_ref().map(|h| h.is_running()).unwrap_or(false)))
        .unwrap_or(false)
}

/// 从外观事件或 `general.getSettings` 回包解析有效深浅色布尔值（兼容 `"dark"` 布尔与 `"theme"` 字符串双协议）
pub fn parse_effective_dark(payload: &Value) -> Option<bool> {
    if let Some(d) = payload.get("dark").and_then(Value::as_bool) {
        return Some(d);
    }
    match payload
        .get("theme")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("dark") => Some(true),
        Some("light") => Some(false),
        Some("system") | Some("auto") => Some(crate::theme_bridge::detect_system_dark_mode()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_CHAN_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn search_toggle_with_empty_initial_query_normalizes_to_none() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "search".into(),
            method: "toggle".into(),
            payload: json!({ "initialQuery": "" }),
            ..Default::default()
        });
        let cmd = rx.try_recv().expect("expected ShowSearch command");
        match cmd {
            HostUiCommand::ShowSearch {
                initial_query,
                folder_scope,
                is_toggle,
            } => {
                assert!(is_toggle, "toggle method must preserve is_toggle=true");
                assert_eq!(initial_query, None, "empty initialQuery must normalize to None");
                assert_eq!(folder_scope, None);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn search_folder_scope_sync_distinguishes_set_clear_and_preserve() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}
        // 1. 探测到活动文件夹 -> Some(Some(path))
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "search".into(),
            method: "toggle".into(),
            payload: json!({
                "initialQuery": "",
                "folderScope": "C:\\repo\\Tools3000",
                "syncFolderScope": true
            }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected set scope") {
            HostUiCommand::ShowSearch { folder_scope, .. } => {
                assert_eq!(folder_scope, Some(Some("C:\\repo\\Tools3000".to_string())));
            }
            other => panic!("unexpected: {other:?}"),
        }
        // 2. 切回普通软件 -> Some(None) 显式清零旧目录胶囊
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "search".into(),
            method: "toggle".into(),
            payload: json!({
                "initialQuery": "",
                "folderScope": "",
                "syncFolderScope": true
            }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected clear scope") {
            HostUiCommand::ShowSearch { folder_scope, .. } => {
                assert_eq!(folder_scope, Some(None));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn appearance_changed_resolves_dark_from_theme_string_without_dark_bool() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}
        // C++ broadcastAppearanceChangedEvent 仅传 theme 字符串时也必须精准解析出深浅色，避免托盘等子窗失步
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "event".into(),
            target: "*".into(),
            method: "appearance:changed".into(),
            payload: json!({
                "theme": "dark",
                "accentColor": "amber",
                "surfaceMaterial": "acrylic"
            }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected SetAppearance command") {
            HostUiCommand::SetAppearance {
                dark,
                accent,
                surface_material,
                ..
            } => {
                assert_eq!(dark, Some(true));
                assert_eq!(accent.as_deref(), Some("amber"));
                assert_eq!(surface_material.as_deref(), Some("acrylic"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
        // 消化顺带透传给 SettingsAppView 的 HostEvent
        let _ = rx.try_recv();

        assert_eq!(parse_effective_dark(&json!({ "theme": "light" })), Some(false));
        assert_eq!(parse_effective_dark(&json!({ "dark": true, "theme": "light" })), Some(true));
        assert_eq!(parse_effective_dark(&json!({})), None);
    }

    #[test]
    fn translator_pipe_routes_show_toggle_and_hide_commands() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}

        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "translator".into(),
            method: "show".into(),
            payload: json!({ "text": "  hello  ", "autoTranslate": true }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected ShowTranslator") {
            HostUiCommand::ShowTranslator {
                initial_text,
                auto_translate,
            } => {
                assert_eq!(initial_text.as_deref(), Some("hello"));
                assert!(auto_translate);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "translator".into(),
            method: "toggle".into(),
            payload: json!({}),
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv().expect("expected ToggleTranslator"),
            HostUiCommand::ToggleTranslator {
                initial_text: None,
                auto_translate: false,
            }
        ));

        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "translator".into(),
            method: "hide".into(),
            payload: json!({}),
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv().expect("expected HideTranslator"),
            HostUiCommand::HideTranslator
        ));
    }

    #[test]
    fn todo_focus_quick_add_and_quick_add_route_dispatch_correctly() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}

        // 1. C++ 现有热键协议 ("todo", "show", {"view":"my_day", "focusQuickAdd": true}) -> 弹出独立极速待办轻窗
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "todo".into(),
            method: "show".into(),
            payload: json!({ "view": "my_day", "focusQuickAdd": true }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected ShowTodoQuickAdd") {
            HostUiCommand::ShowTodoQuickAdd { view } => {
                assert_eq!(view.as_deref(), Some("my_day"));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // 2. 指定 taskId 时即使携带 focusQuickAdd 也不抢占定位，走完整待办主窗
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "todo".into(),
            method: "show".into(),
            payload: json!({ "view": "my_day", "taskId": "task_123", "focusQuickAdd": true }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected ShowTodo") {
            HostUiCommand::ShowTodo { view, task_id } => {
                assert_eq!(view.as_deref(), Some("my_day"));
                assert_eq!(task_id.as_deref(), Some("task_123"));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // 3. 独立路由 ("todo", "quickAdd", {}) 无 title -> 弹出独立极速待办轻窗
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "todo".into(),
            method: "quickAdd".into(),
            payload: json!({ "view": "tasks" }),
            ..Default::default()
        });
        match rx.try_recv().expect("expected ShowTodoQuickAdd from quickAdd") {
            HostUiCommand::ShowTodoQuickAdd { view } => {
                assert_eq!(view.as_deref(), Some("tasks"));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // 4. 动作流无头直写 ("todo", "quickAdd", {"title": "..."}) -> 保持向后兼容走 QuickAddTodo 静默写库
        handle_envelope(HostEnvelope {
            id: 0,
            kind: "cmd".into(),
            target: "todo".into(),
            method: "quickAdd".into(),
            payload: json!({ "title": "提交代码评审", "listId": "my_day" }),
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv().expect("expected QuickAddTodo"),
            HostUiCommand::QuickAddTodo { .. }
        ));
    }

    #[test]
    fn issue_466_boot_action_fails_closed_on_hosted_pipe_error_and_forwards_direct_click() {
        // 1. 托管拉起且握手成功 -> HostedIpc
        assert_eq!(
            resolve_gpui_host_boot_action(&PipeConnectOutcome::Connected, None, true),
            GpuiHostBootAction::HostedIpc
        );

        // 2. 托管拉起但管道握手失败 -> 严禁弹出假设置窗，必须 FailClosedExit
        assert_eq!(
            resolve_gpui_host_boot_action(
                &PipeConnectOutcome::Failed("access denied".into()),
                None,
                true
            ),
            GpuiHostBootAction::FailClosedExit("access denied".into())
        );

        // 3. 用户误双击目录里的 Tools3000_GpuiHost.exe（无 --pipe 且同目录存在 Tools3000.exe）-> 转发主程序
        assert_eq!(
            resolve_gpui_host_boot_action(&PipeConnectOutcome::NotRequested, None, true),
            GpuiHostBootAction::ForwardToMainExe
        );

        // 4. 开发期 cargo run（无 --pipe 且无同目录 Tools3000.exe）-> Standalone("settings")
        assert_eq!(
            resolve_gpui_host_boot_action(&PipeConnectOutcome::NotRequested, None, false),
            GpuiHostBootAction::Standalone("settings".into())
        );

        // 5. 显式 --standalone=<view> 始终优先进入指定预览模式
        assert_eq!(
            resolve_gpui_host_boot_action(&PipeConnectOutcome::NotRequested, Some("search"), true),
            GpuiHostBootAction::Standalone("search".into())
        );
    }

    #[test]
    fn unified_main_host_routes_clipboard_theme_snapshot_capabilities_and_workflow_approval() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}

        handle_envelope(HostEnvelope {
            id: 1,
            kind: "cmd".into(),
            target: "clipboard".into(),
            method: "show".into(),
            payload: json!({ "preserveFocus": true }),
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv().expect("clipboard command"),
            HostUiCommand::Clipboard(
                crate::views::clipboard::role_host::ClipboardHostCommand::Show(_)
            )
        ));

        handle_envelope(HostEnvelope {
            id: 2,
            kind: "event".into(),
            target: "*".into(),
            method: "theme:snapshotChanged".into(),
            payload: json!({
                "snapshot": {
                    "effectiveDark": true,
                    "accentId": "emerald",
                    "surfaceMaterial": "mica_alt",
                    "capabilities": { "highContrast": false, "supportsWin11Backdrop": true }
                }
            }),
            ..Default::default()
        });
        match rx.try_recv().expect("SetAppearance from snapshotChanged") {
            HostUiCommand::SetAppearance {
                dark,
                accent,
                surface_material,
                ..
            } => {
                assert_eq!(dark, Some(true));
                assert_eq!(accent.as_deref(), Some("emerald"));
                assert_eq!(surface_material.as_deref(), Some("mica_alt"));
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert!(matches!(
            rx.try_recv().expect("CapabilitiesChanged"),
            HostUiCommand::CapabilitiesChanged(_)
        ));
        let _ = rx.try_recv();

        handle_envelope(HostEnvelope {
            id: 3,
            kind: "event".into(),
            target: "workflow".into(),
            method: "pendingApproval".into(),
            payload: json!({ "draftId": "draft-99", "workflowName": "Clean" }),
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv().expect("ShowWorkflowApproval"),
            HostUiCommand::ShowWorkflowApproval { .. }
        ));
        let _ = rx.try_recv();

        handle_envelope(HostEnvelope {
            id: 4,
            kind: "event".into(),
            target: "system".into(),
            method: "system:resourceProfile".into(),
            payload: json!({
                "hardware": {
                    "memoryTier": "constrained",
                    "totalMemoryGB": 8.0,
                    "appDataOnHdd": true
                },
                "budgets": {
                    "gpuiMemoryPolicy": "auto_exit",
                    "hddPagefileGuardActive": true,
                    "overlayCompositorIdleReleaseMs": 15000,
                    "gpuiIdleExitHddSec": 600
                }
            }),
            ..Default::default()
        });
        match rx.try_recv().expect("HostEvent resourceProfile") {
            HostUiCommand::HostEvent { event, .. } => {
                assert_eq!(event, "system:resourceProfile");
            }
            other => panic!("unexpected: {other:?}"),
        }
        let ov = crate::memory_governor::current_host_resource_profile();
        assert!(ov.received);
        assert_eq!(ov.memory_tier, crate::memory_governor::MemoryTier::Constrained);
        assert!(ov.is_hdd);
        assert_eq!(ov.overlay_compositor_idle_release_ms, 15_000);

        handle_envelope(HostEnvelope {
            id: 5,
            kind: "event".into(),
            target: "perf".into(),
            method: "perf:trimMemoryRequested".into(),
            payload: json!({ "source": "settings" }),
            ..Default::default()
        });
        assert!(matches!(
            rx.try_recv().expect("TrimMemory"),
            HostUiCommand::TrimMemory
        ));
    }

    #[test]
    fn event_routing_preserves_target_prefix_when_method_lacks_colon_and_dot() {
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}

        for (target, method, expected) in [
            ("gesture", "screenRecordCaptured", "gesture:screenRecordCaptured"),
            ("window", "screenPicked", "window:screenPicked"),
            ("window", "screenPickCancelled", "window:screenPickCancelled"),
            ("settings", "settings:domainsInvalidated", "settings:domainsInvalidated"),
            ("capture", "capture.toolbarConfigChanged", "capture.toolbarConfigChanged"),
            ("*", "updateStateChanged", "updateStateChanged"),
        ] {
            handle_envelope(HostEnvelope {
                id: 0,
                kind: "event".into(),
                target: target.into(),
                method: method.into(),
                payload: json!({ "ok": true }),
                ..Default::default()
            });
            match rx.try_recv().expect("expected HostEvent") {
                HostUiCommand::HostEvent { event, .. } => {
                    assert_eq!(event, expected);
                }
                other => panic!("unexpected command for {target}/{method}: {other:?}"),
            }
        }
    }
}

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

/// 父进程经命名管道发往 GPUI 宿主的全部命令目标；`kanban` 缺失会使热键/托盘/超级面板
/// 通过 C++ `sendCommand("kanban", "show")` 发出的看板工作台呼出命令被静默丢弃。
const HOST_PIPE_TARGETS: &[&str] = &[
    "settings",
    "search",
    "todo",
    "kanban",
    "tray",
    "superpanel",
    "quicklook",
    "translator",
    "*",
];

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
    ShowKanban {
        board_id: Option<String>,
        task_id: Option<String>,
    },
    ShowTodoQuickAdd {
        view: Option<String>,
    },
    ShowTodoReminder {
        payload: Value,
    },
    ReloadTodo,
    /// 同进程内待办窗口与看板窗口之间的单向即时同步（避免自触发回环重读）
    SyncPeerTodoWindow {
        from_kanban: bool,
    },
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
    /// 仅刷新全局语种字体与全部 7 个已打开窗口（自定义语言包异步加载完成后触发）
    RefreshLocale,
    /// 转发后端推送的实时状态事件（如 plugins:changed / pin:groupsChanged / update.state / hotkey:nativeKeyCaptured）
    HostEvent {
        event: String,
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
    if let Some(slot) = CMD_TX.get() {
        if let Ok(g) = slot.lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.send(cmd);
            }
        }
    }
}

fn json_i32(v: &Value, key: &str, default: i32) -> i32 {
    v.get(key).and_then(Value::as_i64).map(|n| n as i32).unwrap_or(default)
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
        ("kanban", "show") | ("kanban", "open") => {
            let board_id = env
                .payload
                .get("boardId")
                .or_else(|| env.payload.get("board"))
                .or_else(|| env.payload.get("view"))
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
            push_host_command(HostUiCommand::ShowKanban { board_id, task_id });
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
        (_, "setAppearance") | ("*", "themeChanged") | ("*", "appearance:changed") => {
            let dark = parse_effective_dark(&env.payload);
            let accent = env
                .payload
                .get("accentColor")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let surface_material = env
                .payload
                .get("surfaceMaterial")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let ui_scale = env
                .payload
                .get("uiScale")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let lang = env
                .payload
                .get("languageTag")
                .or_else(|| env.payload.get("language"))
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let resolved_lang = env
                .payload
                .get("resolvedLanguage")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let active_custom_pack_id = env
                .payload
                .get("activeCustomPackId")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            let is_rtl = env.payload.get("isRtl").and_then(Value::as_bool);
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
            // 仍向 SettingsAppView 透传一份 appearance:changed 以便刷新自定义语言包列表等附加状态
            if env.method == "appearance:changed" {
                push_host_command(HostUiCommand::HostEvent {
                    event: env.method.clone(),
                    payload: env.payload,
                });
            }
        }
        ("quicklook", "show") => {
            if let Some(p) = env.payload.get("path").and_then(Value::as_str) {
                if !p.trim().is_empty() {
                    push_host_command(HostUiCommand::ShowQuickLook {
                        path: p.to_string(),
                        preview_only: false,
                    });
                }
            }
        }
        ("quicklook", "preview") => {
            if let Some(p) = env.payload.get("path").and_then(Value::as_str) {
                if !p.trim().is_empty() {
                    push_host_command(HostUiCommand::ShowQuickLook {
                        path: p.to_string(),
                        preview_only: true,
                    });
                }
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
            let default_policy = crate::memory_governor::GpuiMemoryPolicy::default_for_tier(
                crate::memory_governor::detect_host_memory_tier(),
            )
            .as_str();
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
                .unwrap_or(false);
            push_host_command(HostUiCommand::SetMemoryPolicy {
                policy,
                keep_search_resident,
                is_hdd,
            });
        }
        (_, "trimMemory") => {
            push_host_command(HostUiCommand::TrimMemory);
        }
        (_, ev_name) if env.kind == "event" => {
            push_host_command(HostUiCommand::HostEvent {
                event: ev_name.to_string(),
                payload: env.payload,
            });
        }
        _ => {}
    }
}

/// 若通过 `--pipe` / `--c2h --h2c` 由主进程拉起，则启动全双工命名管道会话并返回 `true`
pub fn try_connect_parent_pipe(diag: &GpuiHostDiagnostics) -> bool {
    let args: Vec<String> = std::env::args().collect();
    let Some(pipe_args) = parse_host_pipe_args(&args) else {
        return false;
    };

    // 复用同一份共享 Arc 注册全部路由目标，与信封总线按指针去重形成双保险，杜绝 8 倍广播风暴
    let handler: TargetHandlerFn = Arc::new(handle_envelope);
    for target in HOST_PIPE_TARGETS {
        register_target_handler(*target, Arc::clone(&handler));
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
        });
        assert!(matches!(
            rx.try_recv().expect("expected QuickAddTodo"),
            HostUiCommand::QuickAddTodo { .. }
        ));
    }

    #[test]
    fn kanban_pipe_target_is_registered_and_show_routes_to_host_command() {
        assert!(HOST_PIPE_TARGETS.contains(&"kanban"));
        let _guard = TEST_CHAN_LOCK.lock().unwrap();
        let rx = init_command_channel();
        while rx.try_recv().is_ok() {}

        register_target_handler("kanban", Arc::new(handle_envelope));
        assert!(tools3000_ipc_client::dispatch_inbound_envelope(
            HostEnvelope {
                id: 0,
                kind: "cmd".into(),
                target: "kanban".into(),
                method: "show".into(),
                payload: json!({ "boardId": "global_board", "taskId": "task_1" }),
            }
        ));
        match rx.try_recv().expect("expected ShowKanban") {
            HostUiCommand::ShowKanban { board_id, task_id } => {
                assert_eq!(board_id.as_deref(), Some("global_board"));
                assert_eq!(task_id.as_deref(), Some("task_1"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
}

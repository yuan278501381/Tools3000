// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/role_host.rs — `--role clipboard` Multi-Call 独立进程宿主入口
//
// 核心工程铁律：
//   1. 仅注册 `target = "clipboard"` 与 `"*"` 的精简 IPC 处理器；
//   2. 绝不发送 `--role main` 的 `general.getSettings` 引导请求（严守隐藏态 0 唤醒）；
//   3. 窗口标题严格锁定 `"Tools3000_ClipboardUi"`，无缝兼容既有 E2E 脚本与 C++ 窗口识别；
//   4. 保留 `QuitMode::Explicit`、思源黑体异步按需加载、3 级缓存/窗口销毁 (`purgeWindow`)
//      与遥测诊断快照上报 (`diagnostics`)；
//   5. 支持 `--standalone=clipboard` 独立直开预览与本地交互调试。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::{
    px, size, AnyWindowHandle, App, AppContext as _, Bounds, Entity, QuitMode, WindowBounds,
    WindowDecorations, WindowKind, WindowOptions,
};
use serde_json::{json, Value};
use t3k_clipboard_ui_core::protocol::{
    AppMetaDto, AppearancePayload, ClipboardItemDto, DiagnosticsSnapshot, GroupsSnapshotDto,
    NavKeyPayload, QuerySnapshotDto, QueueStateDto, SettingsPayload, ShowPayload, TrashSnapshotDto,
    UndoToastPayload, WindowStatePayload,
};
use tools3000_ipc_client::{
    call_rpc, emit_event, parse_host_pipe_args, register_target_handler, start_duplex_pipe_session,
    HostEnvelope, PipeSessionHandle, TargetHandlerFn,
};

use crate::assets_icons::Tools3000Assets;
use crate::host_router::{
    resolve_gpui_host_boot_action, sibling_main_exe_path, try_forward_launch_sibling_main_exe,
    write_boot_failure_diagnostic, GpuiHostBootAction, PipeConnectOutcome,
};
use crate::memory_governor::trim_own_working_set;
use crate::theme_bridge::{
    apply_gpui_theme, current_effective_accent_id, current_effective_dark_mode,
    current_surface_material, desired_gpui_background_appearance, detect_system_dark_mode,
    has_preferred_cjk_font_installed, normalize_accent_id, read_bundled_font_bytes,
    register_bundled_font_bytes, set_current_surface_material, sync_window_rem_size,
    SurfaceMaterial,
};
use crate::window_shell::{find_own_window_by_title, GpuiHostDiagnostics};

use super::ipc_handlers::PreparedClipboardShowPlan;
use super::win32_bridge;
use super::ClipboardAppView;

pub const CLIPBOARD_WINDOW_TITLE: &str = "Tools3000_ClipboardUi";

#[derive(Debug, Clone)]
pub struct ClipboardRoleLaunchConfig {
    pub standalone: bool,
    #[allow(dead_code)]
    pub app_dir: PathBuf,
    pub blobs_dir: PathBuf,
    pub initial_dark: bool,
    pub initial_accent: String,
    pub initial_material: Option<SurfaceMaterial>,
    pub initial_lang: Option<String>,
}

/// C++ 宿主下发至 `--role clipboard` 的全部精简命令集（仅消费 `clipboard` 与 `*` 目标）
#[derive(Debug, Clone)]
pub enum ClipboardHostCommand {
    Show(ShowPayload),
    Hide,
    SetAppearance(AppearancePayload),
    SetSettings(SettingsPayload),
    SetGroups(GroupsSnapshotDto),
    SetQueueState(QueueStateDto),
    SetWindowState(WindowStatePayload),
    SetItemsSnapshot {
        snapshot: QuerySnapshotDto,
        request_seq: u64,
    },
    SetTrashSnapshot {
        snapshot: TrashSnapshotDto,
        request_seq: u64,
    },
    SetItemDetail {
        id: u64,
        raw: Value,
    },
    PatchSidecarFlags(HashMap<u64, bool>),
    UpsertAppMeta(HashMap<String, AppMetaDto>),
    ApplyBounds {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        maximized: bool,
    },
    FocusSearch,
    SetNoActivate(bool),
    SetTopmost(bool),
    DispatchNavKey(NavKeyPayload),
    NotifyDragEnded,
    ShowToast(String),
    ShowUndoToast(UndoToastPayload),
    SetLoading(bool),
    SetBlobsDir(PathBuf),
    ConfigureCacheBudget(usize),
    TrimCachesTiered {
        clear_preview: bool,
        keep_hot_thumbs: Option<usize>,
    },
    PurgeWindow,
    RequestDiagnostics,
    Shutdown,
}

static CLIP_CMD_TX: OnceLock<Mutex<Option<mpsc::Sender<ClipboardHostCommand>>>> = OnceLock::new();
static CLIP_SESSION_SLOT: OnceLock<Mutex<Option<PipeSessionHandle>>> = OnceLock::new();
static CLIP_IPC_CONNECTED: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_SHOW_US: AtomicU64 = AtomicU64::new(0);
static CLIP_COLD_INIT_US: AtomicU64 = AtomicU64::new(0);
static CLIP_NOTO_LOADED: AtomicBool = AtomicBool::new(false);
static CLIP_NATIVE_DRAG_TRIGGERS: AtomicU64 = AtomicU64::new(0);

pub fn is_clipboard_ipc_connected() -> bool {
    CLIP_IPC_CONNECTED.load(Ordering::Acquire) || crate::host_router::is_ipc_connected()
}

pub fn record_native_drag_trigger() {
    CLIP_NATIVE_DRAG_TRIGGERS.fetch_add(1, Ordering::AcqRel);
}

pub fn emit_clipboard_action(method: &str, payload: Value) {
    if is_clipboard_ipc_connected() {
        let _ = emit_event("clipboard", method, payload);
    }
}

/// 起拖前短超时同步补齐超长文本/富文本哈希文件名（仅在列表快照未内联完整 `text`/`htmlFile` 时触发）
pub fn fetch_clipboard_drag_item_sync(item_id: u64, timeout_ms: u64) -> Option<ClipboardItemDto> {
    if item_id == 0 || !is_clipboard_ipc_connected() {
        return None;
    }
    let (tx, rx) = mpsc::sync_channel::<Value>(1);
    let rpc_id = call_rpc("clipboard", "getDragPayload", json!({ "id": item_id }), move |val| {
        let _ = tx.send(val);
    });
    if rpc_id == 0 {
        return None;
    }
    let resp = rx.recv_timeout(Duration::from_millis(timeout_ms.max(20))).ok()?;
    let item_val = resp.get("item").unwrap_or(&resp);
    let dto: ClipboardItemDto = serde_json::from_value(item_val.clone()).ok()?;
    (dto.id == item_id).then_some(dto)
}

fn init_clip_cmd_channel() -> mpsc::Receiver<ClipboardHostCommand> {
    let (tx, rx) = mpsc::channel();
    let slot = CLIP_CMD_TX.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(tx);
    }
    rx
}

fn push_clip_cmd(cmd: ClipboardHostCommand) {
    if let Some(slot) = CLIP_CMD_TX.get()
        && let Ok(g) = slot.lock()
            && let Some(tx) = g.as_ref() {
                let _ = tx.send(cmd);
            }
}

pub(crate) fn decode_clipboard_appearance_payload(p: &Value) -> AppearancePayload {
    let snap = p.get("snapshot").unwrap_or(p);
    let mut app: AppearancePayload = serde_json::from_value(snap.clone()).unwrap_or_default();
    if snap.get("dark").is_none()
        && let Some(d) = snap
            .get("effectiveDark")
            .and_then(Value::as_bool)
            .or_else(|| crate::host_router::parse_effective_dark(snap))
        {
            app.dark = d;
        }
    if app.accent_color.is_empty()
        && let Some(acc) = snap
            .get("accentId")
            .or_else(|| snap.get("accentColor"))
            .and_then(Value::as_str)
        {
            app.accent_color = acc.to_string();
        }
    if app.surface_material.is_empty()
        && let Some(mat) = snap
            .get("surfaceMaterial")
            .or_else(|| snap.get("material"))
            .and_then(Value::as_str)
        {
            app.surface_material = mat.to_string();
        }
    if app.language_tag.is_empty()
        && let Some(lang) = snap
            .get("resolvedLanguage")
            .or_else(|| snap.get("languageTag"))
            .or_else(|| snap.get("language"))
            .and_then(Value::as_str)
        {
            app.language_tag = lang.to_string();
        }
    app
}

#[allow(dead_code)]
pub(crate) fn dispatch_notify_drag_ended_from_bg() {
    if crate::host_router::is_ipc_connected() {
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::Clipboard(
            ClipboardHostCommand::NotifyDragEnded,
        ));
    } else {
        push_clip_cmd(ClipboardHostCommand::NotifyDragEnded);
    }
}

/// 纯函数：解析下行 `HostEnvelope` 为 `ClipboardHostCommand`（仅接收 `"clipboard"` 与 `"*"` 目标）
pub fn decode_clipboard_envelope(env: &HostEnvelope) -> Option<ClipboardHostCommand> {
    let target = env.target.as_str();
    if target != "clipboard" && target != "*" && target != "broadcast" {
        return None;
    }
    let method = env.method.as_str();
    let p = &env.payload;

    match (target, method) {
        ("clipboard", "show") => {
            let parsed: ShowPayload = serde_json::from_value(p.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::Show(parsed))
        }
        ("clipboard", "hide") => Some(ClipboardHostCommand::Hide),
        (_, "setAppearance")
        | ("*", "appearance:changed")
        | ("*", "themeChanged")
        | ("*", "theme:snapshotChanged")
        | ("*", "theme.snapshotChanged")
        | ("broadcast", "theme:snapshotChanged") => {
            Some(ClipboardHostCommand::SetAppearance(
                decode_clipboard_appearance_payload(p),
            ))
        }
        ("clipboard", "setSettings") => {
            let parsed: SettingsPayload = serde_json::from_value(p.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::SetSettings(parsed))
        }
        ("clipboard", "setGroups") => {
            let parsed: GroupsSnapshotDto = if p.is_array() {
                let groups = serde_json::from_value(p.clone()).unwrap_or_default();
                GroupsSnapshotDto {
                    groups,
                    active_group_id: None,
                }
            } else {
                serde_json::from_value(p.clone()).unwrap_or_default()
            };
            Some(ClipboardHostCommand::SetGroups(parsed))
        }
        ("clipboard", "setQueueState") => {
            let parsed: QueueStateDto = serde_json::from_value(p.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::SetQueueState(parsed))
        }
        ("clipboard", "setWindowState") => {
            let parsed: WindowStatePayload = serde_json::from_value(p.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::SetWindowState(parsed))
        }
        ("clipboard", "setItemsSnapshot") => {
            let request_seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            let snap_val = p.get("snapshot").unwrap_or(p);
            let snapshot: QuerySnapshotDto =
                serde_json::from_value(snap_val.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::SetItemsSnapshot {
                snapshot,
                request_seq,
            })
        }
        ("clipboard", "setTrashSnapshot") => {
            let request_seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            let snap_val = p.get("snapshot").unwrap_or(p);
            let snapshot: TrashSnapshotDto =
                serde_json::from_value(snap_val.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::SetTrashSnapshot {
                snapshot,
                request_seq,
            })
        }
        ("clipboard", "setItemDetail") => {
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            let raw = p.get("item").cloned().unwrap_or_else(|| p.clone());
            Some(ClipboardHostCommand::SetItemDetail { id, raw })
        }
        ("clipboard", "patchSidecarFlags") => {
            let src = p.get("flags").unwrap_or(p);
            let mut flags = HashMap::new();
            if let Some(obj) = src.as_object() {
                for (k, v) in obj {
                    if let (Ok(id), Some(flag)) = (k.parse::<u64>(), v.as_bool()) {
                        flags.insert(id, flag);
                    }
                }
            }
            Some(ClipboardHostCommand::PatchSidecarFlags(flags))
        }
        ("clipboard", "upsertAppMeta") => {
            let src = p.get("apps").unwrap_or(p);
            let map: HashMap<String, AppMetaDto> =
                serde_json::from_value(src.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::UpsertAppMeta(map))
        }
        ("clipboard", "applyBounds") => Some(ClipboardHostCommand::ApplyBounds {
            left: p.get("left").and_then(Value::as_i64).unwrap_or(0) as i32,
            top: p.get("top").and_then(Value::as_i64).unwrap_or(0) as i32,
            right: p.get("right").and_then(Value::as_i64).unwrap_or(760) as i32,
            bottom: p.get("bottom").and_then(Value::as_i64).unwrap_or(560) as i32,
            maximized: p.get("maximized").and_then(Value::as_bool).unwrap_or(false),
        }),
        ("clipboard", "focusSearch") => Some(ClipboardHostCommand::FocusSearch),
        ("clipboard", "setNoActivate") => Some(ClipboardHostCommand::SetNoActivate(
            p.get("noActivate").and_then(Value::as_bool).unwrap_or(true),
        )),
        ("clipboard", "setTopmost") => Some(ClipboardHostCommand::SetTopmost(
            p.get("topmost").and_then(Value::as_bool).unwrap_or(false),
        )),
        ("clipboard", "dispatchNavKey") => {
            let parsed: NavKeyPayload = serde_json::from_value(p.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::DispatchNavKey(parsed))
        }
        ("clipboard", "notifyDragEnded") => Some(ClipboardHostCommand::NotifyDragEnded),
        ("clipboard", "showToast") => {
            let text = p
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some(ClipboardHostCommand::ShowToast(text))
        }
        ("clipboard", "showUndoToast") => {
            let parsed: UndoToastPayload = serde_json::from_value(p.clone()).unwrap_or_default();
            Some(ClipboardHostCommand::ShowUndoToast(parsed))
        }
        ("clipboard", "setLoading") => Some(ClipboardHostCommand::SetLoading(
            p.get("loading").and_then(Value::as_bool).unwrap_or(false),
        )),
        ("clipboard", "setBlobsDir") => p
            .get("blobsDir")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| ClipboardHostCommand::SetBlobsDir(PathBuf::from(s))),
        ("clipboard", "configureCacheBudget") => Some(ClipboardHostCommand::ConfigureCacheBudget(
            p.get("maxThumbs")
                .and_then(Value::as_u64)
                .unwrap_or(180) as usize,
        )),
        ("clipboard", "trimCaches") => Some(ClipboardHostCommand::TrimCachesTiered {
            clear_preview: true,
            keep_hot_thumbs: Some(0),
        }),
        ("clipboard", "trimCachesTiered") => {
            let clear_preview = p
                .get("clearPreview")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let raw_keep = p
                .get("keepHotThumbs")
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            let keep_hot_thumbs = if raw_keep < 0 {
                None
            } else {
                Some(raw_keep as usize)
            };
            Some(ClipboardHostCommand::TrimCachesTiered {
                clear_preview,
                keep_hot_thumbs,
            })
        }
        ("clipboard", "purgeWindow") => Some(ClipboardHostCommand::PurgeWindow),
        ("clipboard", "getDiagnostics") => Some(ClipboardHostCommand::RequestDiagnostics),
        (_, "shutdown") => Some(ClipboardHostCommand::Shutdown),
        _ => None,
    }
}

fn handle_clipboard_envelope(env: HostEnvelope) {
    if let Some(cmd) = decode_clipboard_envelope(&env) {
        push_clip_cmd(cmd);
    }
}

fn try_connect_clipboard_pipe(diag: &GpuiHostDiagnostics) -> PipeConnectOutcome {
    let args: Vec<String> = std::env::args().collect();
    let Some(pipe_args) = parse_host_pipe_args(&args) else {
        return PipeConnectOutcome::NotRequested;
    };

    // 仅注册 "clipboard" 与 "*"，彻底与 --role main 的 8 目标隔离
    let handler: TargetHandlerFn = Arc::new(handle_clipboard_envelope);
    register_target_handler("clipboard", Arc::clone(&handler));
    register_target_handler("*", Arc::clone(&handler));

    let hello = json!({
        "engine": "gpui",
        "role": "clipboard",
        "gpuiVersion": diag.gpui_version,
        "gpuiKitVersion": diag.gpui_kit_version,
        "pid": diag.pid,
        "workingSetMb": diag.working_set_mb,
        "gpu": diag.gpu,
    });

    let on_shutdown = Arc::new(|| {
        CLIP_IPC_CONNECTED.store(false, Ordering::Release);
        push_clip_cmd(ClipboardHostCommand::Shutdown);
    });

    match start_duplex_pipe_session(pipe_args, hello, on_shutdown) {
        Ok(handle) => {
            CLIP_IPC_CONNECTED.store(true, Ordering::Release);
            let slot = CLIP_SESSION_SLOT.get_or_init(|| Mutex::new(None));
            if let Ok(mut g) = slot.lock() {
                *g = Some(handle);
            }
            PipeConnectOutcome::Connected
        }
        Err(e) => PipeConnectOutcome::Failed(e),
    }
}

/// 进程级持久化预载缓存：在 `Show` 创建窗口前到达的 Appearance / Settings / Groups / Queue / BlobsDir
/// 会先暂存于此并在窗口首帧创建时原子灌入，同时跨 `purgeWindow` 重建保留最新态！
#[derive(Default)]
pub(crate) struct ClipboardRoleState {
    pub(crate) window: Option<(AnyWindowHandle, Entity<ClipboardAppView>)>,
    pub(crate) opening: bool,
    pub(crate) show_plan_gen: Arc<AtomicU64>,
    pub(crate) blobs_dir: PathBuf,
    pub(crate) max_thumbs: usize,
    pub(crate) pending_appearance: Option<AppearancePayload>,
    pub(crate) pending_settings: Option<SettingsPayload>,
    pub(crate) pending_groups: Option<GroupsSnapshotDto>,
    pub(crate) pending_queue: Option<QueueStateDto>,
    pub(crate) pending_window_state: Option<WindowStatePayload>,
    pub(crate) pending_items: Option<(QuerySnapshotDto, u64)>,
    pub(crate) pending_trash: Option<(TrashSnapshotDto, u64)>,
    pub(crate) pending_sidecar_flags: HashMap<u64, bool>,
    pub(crate) pending_app_meta: HashMap<String, AppMetaDto>,
    pub(crate) pending_show: Option<ShowPayload>,
    pub(crate) cancelled_during_open: bool,
    pub(crate) deferred_after_open: Vec<ClipboardHostCommand>,
}

impl ClipboardRoleState {
    pub(crate) fn bump_show_plan_gen(&self) -> u64 {
        self.show_plan_gen.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(crate) fn record_show_while_opening(&mut self, show: ShowPayload) {
        self.pending_show = Some(show);
        self.cancelled_during_open = false;
    }

    pub(crate) fn cancel_pending_show_on_hide(&mut self) {
        let _ = self.bump_show_plan_gen();
        self.pending_show = None;
        self.cancelled_during_open = true;
        self.deferred_after_open.retain(|c| {
            !matches!(
                c,
                ClipboardHostCommand::Show(_)
                    | ClipboardHostCommand::Hide
                    | ClipboardHostCommand::FocusSearch
            )
        });
    }
}

fn resolve_target_display_id_for_show(show: Option<&ShowPayload>) -> Option<gpui_kit::DisplayId> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let pt = show
        .filter(|s| s.rect.width() >= 300 && s.rect.height() >= 240)
        .map(|s| POINT {
            x: (s.rect.left + s.rect.right) / 2,
            y: (s.rect.top + s.rect.bottom) / 2,
        })
        .unwrap_or_else(|| {
            let mut p = POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            p
        });
    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    if hmon.0.is_null() {
        None
    } else {
        Some(gpui_kit::DisplayId::new(hmon.0 as u64))
    }
}

fn build_clipboard_window_options(show: Option<&ShowPayload>) -> WindowOptions {
    let display_id = resolve_target_display_id_for_show(show);
    let (ox, oy, w, h) = show
        .filter(|s| s.rect.width() >= 300 && s.rect.height() >= 240)
        .map(|s| {
            let scale = (s.dpi.max(96) as f32) / 96.0;
            let lw = (s.rect.width() as f32 / scale).clamp(380.0, 2200.0);
            let lh = (s.rect.height() as f32 / scale).clamp(360.0, 1400.0);
            let lx = s.rect.left as f32 / scale;
            let ly = s.rect.top as f32 / scale;
            (lx, ly, lw, lh)
        })
        .unwrap_or((0.0, 0.0, 760.0, 560.0));
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: gpui_kit::point(px(ox), px(oy)),
            size: size(px(w), px(h)),
        })),
        display_id,
        titlebar: None,
        focus: show.map(|s| !s.preserve_focus).unwrap_or(true),
        show: false, // 始终先隐藏创建，待子类挂载、样式剥离、脱锁两阶段落位后原子揭幕，0 闪跳
        kind: WindowKind::Normal,
        is_movable: true,
        is_resizable: true,
        is_minimizable: false,
        window_decorations: Some(WindowDecorations::Client),
        window_background: desired_gpui_background_appearance(current_surface_material()),
        window_min_size: Some(size(px(380.0), px(360.0))),
        ..Default::default()
    }
}

fn make_standalone_demo_items() -> QuerySnapshotDto {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1_760_000_000_000);
    QuerySnapshotDto {
        total: 4,
        matched: 4,
        pinned_count: 1,
        hidden_pinned_count: 0,
        trash_count: 0,
        offset: 0,
        limit: 160,
        is_page: false,
        max_items: Some(5000),
        items: vec![
            ClipboardItemDto {
                id: 1,
                kind: "text".into(),
                preview: "Tools3000 GPUI 0.3 Native Clipboard (--role clipboard) preview item".into(),
                text: Some("Tools3000 GPUI 0.3 Native Clipboard (--role clipboard) preview item\nSupports 1,000,000-item viewport-paged virtual scrolling, ordered multi-select merge paste, paste queue, and drag-to-pin.".into()),
                char_count: 165,
                line_count: 2,
                source_app: "Code.exe".into(),
                byte_size: 165,
                created_at: now_ms - 45_000,
                updated_at: now_ms - 45_000,
                pinned: true,
                pin_order: 2000,
                copy_count: 3,
                ..Default::default()
            },
            ClipboardItemDto {
                id: 2,
                kind: "color".into(),
                preview: "#2563EB".into(),
                text: Some("#2563EB".into()),
                color_hex: "#2563EB".into(),
                source_app: "Figma.exe".into(),
                byte_size: 7,
                created_at: now_ms - 180_000,
                updated_at: now_ms - 180_000,
                ..Default::default()
            },
            ClipboardItemDto {
                id: 3,
                kind: "files".into(),
                preview: "C:\\Users\\demo\\Documents\\architecture.md".into(),
                text: Some("C:\\Users\\demo\\Documents\\architecture.md\nC:\\Users\\demo\\Pictures\\preview.png".into()),
                line_count: 2,
                source_app: "explorer.exe".into(),
                byte_size: 84,
                created_at: now_ms - 600_000,
                updated_at: now_ms - 600_000,
                ..Default::default()
            },
            ClipboardItemDto {
                id: 4,
                kind: "text".into(),
                preview: "https://github.com/yuan278501381/tools3000".into(),
                text: Some("https://github.com/yuan278501381/tools3000".into()),
                has_rich_text: true,
                note: "Official repository URL".into(),
                char_count: 42,
                line_count: 1,
                source_app: "msedge.exe".into(),
                byte_size: 42,
                created_at: now_ms - 1_200_000,
                updated_at: now_ms - 1_200_000,
                ..Default::default()
            },
        ],
    }
}

fn refresh_surface_appearance(
    v: &mut ClipboardAppView,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<ClipboardAppView>,
) {
    sync_window_rem_size(window);
    v.surface_material = current_surface_material();
    v.high_contrast = tools3000_win32_shell::runtime_capabilities().high_contrast;
    v.recompute_effective_ui_scale();
    apply_gpui_theme(v.dark, &v.accent_id, Some(window), cx);
    v.sync_window_material_chrome(window);
}

/// 在完全脱离 `&mut App (AppCell)` 与 `Window` 借用栈的异步顶层执行剪贴板 Win32 几何落位与显现：
/// 1. 校验 `show_plan_gen == expected_gen`（中途收到 Hide/Purge/新 Show 立即静默作废）；
/// 2. 零借用锁下执行 `apply_window_rect_two_stage`，让 `WM_SIZE` 同步原子更新 `gpui::Window::viewport_size` 与 D3D11 SwapChain；
/// 3. 冷启建窗等待首帧 GPU 提交（`on_next_frame` + 90ms 兜底）后再揭幕，热窗复弹立即揭幕并触发 `finalize_after_show`。
#[allow(clippy::too_many_arguments)]
async fn execute_clipboard_show_plan_outside_app_cell(
    handle: AnyWindowHandle,
    view: Entity<ClipboardAppView>,
    plan: PreparedClipboardShowPlan,
    show_plan_gen: Arc<AtomicU64>,
    expected_gen: u64,
    is_cold_open: bool,
    show_start: Instant,
    cx: &mut gpui_kit::AsyncApp,
) {
    if show_plan_gen.load(Ordering::Acquire) != expected_gen {
        return;
    }
    let hwnd = windows::Win32::Foundation::HWND(plan.hwnd_raw as *mut std::ffi::c_void);
    win32_bridge::set_no_activate_mode(hwnd, plan.preserve_focus);
    win32_bridge::restore_hwnd_if_iconic(hwnd, plan.preserve_focus);
    win32_bridge::apply_popup_chrome_with_material(
        hwnd,
        plan.dark,
        12,
        plan.maximized,
        plan.dwm_mode,
    );
    if !plan.maximized {
        win32_bridge::apply_window_rect_two_stage(
            hwnd,
            plan.left,
            plan.top,
            plan.right,
            plan.bottom,
            plan.topmost,
        );
    } else {
        win32_bridge::set_window_maximized(hwnd, true);
    }

    let reveal_and_finalize = move |cx: &mut gpui_kit::AsyncApp,
                                    handle: AnyWindowHandle,
                                    view: Entity<ClipboardAppView>,
                                    plan: PreparedClipboardShowPlan,
                                    show_plan_gen: Arc<AtomicU64>,
                                    expected_gen: u64,
                                    show_start: Instant| {
        if show_plan_gen.load(Ordering::Acquire) != expected_gen {
            return;
        }
        let hwnd = windows::Win32::Foundation::HWND(plan.hwnd_raw as *mut std::ffi::c_void);
        let fg_activated = win32_bridge::restore_and_show_clipboard_hwnd(
            hwnd,
            plan.preserve_focus,
            plan.topmost,
        );
        cx.update(|cx| {
            if show_plan_gen.load(Ordering::Acquire) != expected_gen {
                return;
            }
            let _ = handle.update(cx, |_, window, cx| {
                sync_window_rem_size(window);
                view.update(cx, |v, cx| {
                    v.finalize_after_show(
                        plan.show_epoch,
                        plan.preserve_focus,
                        plan.auto_focus_search,
                        fg_activated,
                        window,
                        cx,
                    );
                });
            });
        });
        CLIP_LAST_SHOW_US.store(show_start.elapsed().as_micros() as u64, Ordering::Release);
    };

    if is_cold_open {
        let revealed_once = Arc::new(AtomicBool::new(false));
        let revealed_cb = Arc::clone(&revealed_once);
        let gen_cb = Arc::clone(&show_plan_gen);
        let view_cb = view.clone();
        cx.update(|cx| {
            let _ = handle.update(cx, |_, window, _cx| {
                window.refresh();
                window.on_next_frame(move |_win, cx| {
                    if revealed_cb.swap(true, Ordering::AcqRel) {
                        return;
                    }
                    let gen_spawn = Arc::clone(&gen_cb);
                    let view_spawn = view_cb.clone();
                    cx.spawn(async move |cx| {
                        reveal_and_finalize(
                            cx,
                            handle,
                            view_spawn,
                            plan,
                            gen_spawn,
                            expected_gen,
                            show_start,
                        );
                    })
                    .detach();
                });
            });
        });
        cx.background_executor()
            .timer(Duration::from_millis(90))
            .await;
        if revealed_once.swap(true, Ordering::AcqRel) {
            return;
        }
    }

    reveal_and_finalize(cx, handle, view, plan, show_plan_gen, expected_gen, show_start);
}

pub(crate) fn ensure_clipboard_window_and_show(
    state: Rc<RefCell<ClipboardRoleState>>,
    show: ShowPayload,
    standalone: bool,
    cx: &mut App,
) {
    let show_start = Instant::now();

    let (existing, pending_app, show_plan_gen) = {
        let st = state.borrow();
        (
            st.window.clone(),
            st.pending_appearance.clone(),
            Arc::clone(&st.show_plan_gen),
        )
    };
    if let Some((handle, view)) = existing {
        let expected_gen = state.borrow().bump_show_plan_gen();
        let mut prepared_plan: Option<PreparedClipboardShowPlan> = None;
        let ok = handle
            .update(cx, |_, window, cx| {
                sync_window_rem_size(window);
                view.update(cx, |v, cx| {
                    if let Some(a) = pending_app.clone() {
                        v.apply_appearance(a, window, cx);
                    } else {
                        v.dark = current_effective_dark_mode(v.dark);
                        v.accent_id =
                            normalize_accent_id(&current_effective_accent_id(&v.accent_id))
                                .to_string();
                    }
                    refresh_surface_appearance(v, window, cx);
                    prepared_plan = Some(v.prepare_show_payload_state(show.clone(), window, cx));
                });
            })
            .is_ok();
        if ok && let Some(plan) = prepared_plan {
            // 严禁在当前 &mut App (AppCell) 借用栈内同步 SetWindowPos！转由异步顶层脱锁落位显现
            cx.spawn(async move |cx| {
                execute_clipboard_show_plan_outside_app_cell(
                    handle,
                    view,
                    plan,
                    show_plan_gen,
                    expected_gen,
                    false,
                    show_start,
                    cx,
                )
                .await;
            })
            .detach();
            return;
        }
        state.borrow_mut().window = None;
    }

    {
        let mut st = state.borrow_mut();
        st.record_show_while_opening(show.clone());
        if st.opening {
            return;
        }
        st.opening = true;
    }

    let opts = build_clipboard_window_options(Some(&show));
    let state_for_build = Rc::clone(&state);
    let show_for_open = show.clone();
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.set_window_title(CLIPBOARD_WINDOW_TITLE);
        let st = state_for_build.borrow();
        let init_dark = st
            .pending_appearance
            .as_ref()
            .map(|a| a.dark)
            .unwrap_or_else(detect_system_dark_mode);
        let init_accent = st
            .pending_appearance
            .as_ref()
            .map(|a| normalize_accent_id(&a.accent_color).to_string())
            .unwrap_or_else(|| "blue".to_string());
        let blobs_dir = st.blobs_dir.clone();
        let max_thumbs = st.max_thumbs;
        drop(st);

        apply_gpui_theme(init_dark, &init_accent, Some(window), cx);
        cx.new(|cx| ClipboardAppView::new(blobs_dir, max_thumbs, init_dark, init_accent, window, cx))
    });

    cx.spawn(async move |cx| {
        let res = task.await;
        let Ok((handle, view)) = res else {
            state.borrow_mut().opening = false;
            return;
        };

        let (
            app_opt,
            settings_opt,
            groups_opt,
            queue_opt,
            win_state_opt,
            items_opt,
            trash_opt,
            sidecar_flags,
            app_meta,
            pending_show_opt,
            cancelled_open,
            deferred,
            show_plan_gen,
            expected_gen,
        ) = {
            let mut st = state.borrow_mut();
            st.opening = false;
            st.window = Some((handle, view.clone()));
            let gen_next = st.bump_show_plan_gen();
            (
                st.pending_appearance.clone(),
                st.pending_settings.clone(),
                st.pending_groups.clone(),
                st.pending_queue.clone(),
                st.pending_window_state.clone(),
                st.pending_items.take(),
                st.pending_trash.take(),
                std::mem::take(&mut st.pending_sidecar_flags),
                std::mem::take(&mut st.pending_app_meta),
                st.pending_show.take(),
                std::mem::replace(&mut st.cancelled_during_open, false),
                std::mem::take(&mut st.deferred_after_open),
                Arc::clone(&st.show_plan_gen),
                gen_next,
            )
        };
        let should_hide_after_open = cancelled_open || pending_show_opt.is_none();
        let latest_show = pending_show_opt.unwrap_or(show_for_open);

        // 脱离 AppCell 绑定 Win32 HWND 子类与上报 `windowReady`
        if let Some(hwnd) = find_own_window_by_title(CLIPBOARD_WINDOW_TITLE) {
            let raw_hwnd = hwnd.0 as isize;
            win32_bridge::set_active_hwnd(raw_hwnd);
            win32_bridge::ensure_window_subclass(hwnd);
            win32_bridge::sanitize_frameless_window_styles(hwnd);
            win32_bridge::set_no_activate_mode(
                hwnd,
                should_hide_after_open || latest_show.preserve_focus,
            );
            emit_clipboard_action("windowReady", json!({ "hwnd": raw_hwnd as i64 }));
        }

        let mut prepared_plan: Option<PreparedClipboardShowPlan> = None;
        let mut deferred_bounds: Option<(i32, i32, i32, i32, bool, bool)> = None;
        cx.update(|cx| {
            let _ = handle.update(cx, |_, window, cx| {
                sync_window_rem_size(window);
                view.update(cx, |v, cx| {
                    v.attach_win32_sinks(window, cx);
                    if let Some(a) = app_opt {
                        v.apply_appearance(a, window, cx);
                    }
                    if let Some(s) = settings_opt {
                        v.apply_settings(s, window, cx);
                    }
                    if let Some(g) = groups_opt {
                        v.apply_groups(g, cx);
                    }
                    if let Some(q) = queue_opt {
                        v.apply_queue_state(q, cx);
                    }
                    if let Some(ws) = win_state_opt {
                        v.apply_window_state(ws, cx);
                    }
                    if !app_meta.is_empty() {
                        v.apply_app_meta(app_meta, cx);
                    }
                    if let Some((snap, seq)) = items_opt {
                        v.apply_items_snapshot(snap, seq, cx);
                    } else if standalone {
                        v.apply_items_snapshot(make_standalone_demo_items(), 1, cx);
                    }
                    if let Some((tsnap, seq)) = trash_opt {
                        v.apply_trash_snapshot(tsnap, seq, cx);
                    }
                    if !sidecar_flags.is_empty() {
                        v.apply_sidecar_flags_patch(sidecar_flags, cx);
                    }
                    refresh_surface_appearance(v, window, cx);
                    if should_hide_after_open {
                        // 开窗异步途中已收到 Hide/Purge：保持隐藏零闪烁，绝不先显后隐
                        v.apply_hide(cx);
                    } else {
                        prepared_plan = Some(v.prepare_show_payload_state(latest_show, window, cx));
                    }
                    for cmd in deferred {
                        match cmd {
                            ClipboardHostCommand::Show(p) => {
                                prepared_plan = Some(v.prepare_show_payload_state(p, window, cx));
                            }
                            ClipboardHostCommand::ApplyBounds {
                                left,
                                top,
                                right,
                                bottom,
                                maximized,
                            } => {
                                let topmost = v.apply_bounds_state_only(maximized, cx);
                                deferred_bounds =
                                    Some((left, top, right, bottom, maximized, topmost));
                            }
                            other => dispatch_command_to_view(v, other, window, cx),
                        }
                    }
                });
            });
        });

        // 彻底退出 cx.update (释放 AppCell 借用锁) 后执行 Win32 几何落位、首帧等待与揭幕！
        if let Some(mut plan) = prepared_plan {
            if let Some((l, t, r, b, maxd, _)) = deferred_bounds {
                plan.left = l;
                plan.top = t;
                plan.right = r;
                plan.bottom = b;
                plan.maximized = maxd;
            }
            execute_clipboard_show_plan_outside_app_cell(
                handle,
                view,
                plan,
                show_plan_gen,
                expected_gen,
                true,
                show_start,
                cx,
            )
            .await;
        } else if let Some((l, t, r, b, maxd, topmost)) = deferred_bounds {
            let hwnd = win32_bridge::active_hwnd();
            if maxd {
                win32_bridge::set_window_maximized(hwnd, true);
            } else {
                win32_bridge::set_window_maximized(hwnd, false);
                win32_bridge::apply_window_rect_two_stage(hwnd, l, t, r, b, topmost);
            }
        }
    })
    .detach();
}

/// 统一处理单条 `ClipboardHostCommand`（同时服务于统一宿 `--role main` 与降级入口 `--role clipboard`）。
/// 返回 `true` 表示收到 `Shutdown` 命令。
pub(crate) fn apply_clipboard_host_command(
    st_rc: Rc<RefCell<ClipboardRoleState>>,
    cmd: ClipboardHostCommand,
    standalone: bool,
    cx: &mut App,
) -> bool {
    match cmd {
        ClipboardHostCommand::Shutdown => {
            win32_bridge::cleanup_thread_local_sinks();
            true
        }
        ClipboardHostCommand::Show(show_payload) => {
            ensure_clipboard_window_and_show(st_rc, show_payload, standalone, cx);
            false
        }
        ClipboardHostCommand::PurgeWindow => {
            let handle_opt = {
                let mut st = st_rc.borrow_mut();
                st.cancel_pending_show_on_hide();
                st.window.take().map(|(h, _)| h)
            };
            let prev_hwnd = win32_bridge::active_hwnd();
            win32_bridge::cleanup_clipboard_backdrop_cache(prev_hwnd);
            win32_bridge::set_active_hwnd(0);
            win32_bridge::cleanup_thread_local_sinks();
            if let Some(h) = handle_opt {
                let _ = h.update(cx, |_, window, _| {
                    window.remove_window();
                });
                let is_hdd = crate::memory_governor::current_host_is_hdd();
                let _ = trim_own_working_set(false, is_hdd);
            }
            false
        }
        other => {
            let slot = {
                let mut st = st_rc.borrow_mut();
                if st.max_thumbs == 0 {
                    st.max_thumbs = 180;
                }
                match &other {
                    ClipboardHostCommand::SetAppearance(a) => {
                        st.pending_appearance = Some(a.clone());
                    }
                    ClipboardHostCommand::SetSettings(s) => {
                        st.pending_settings = Some(s.clone());
                    }
                    ClipboardHostCommand::SetGroups(g) => {
                        st.pending_groups = Some(g.clone());
                    }
                    ClipboardHostCommand::SetQueueState(q) => {
                        st.pending_queue = Some(q.clone());
                    }
                    ClipboardHostCommand::SetWindowState(ws) => {
                        st.pending_window_state = Some(ws.clone());
                    }
                    ClipboardHostCommand::SetItemsSnapshot {
                        snapshot,
                        request_seq,
                    } => {
                        st.pending_items = Some((snapshot.clone(), *request_seq));
                    }
                    ClipboardHostCommand::SetTrashSnapshot {
                        snapshot,
                        request_seq,
                    } => {
                        st.pending_trash = Some((snapshot.clone(), *request_seq));
                    }
                    ClipboardHostCommand::PatchSidecarFlags(flags) => {
                        for (id, flag) in flags {
                            st.pending_sidecar_flags.insert(*id, *flag);
                        }
                    }
                    ClipboardHostCommand::UpsertAppMeta(m) => {
                        for (k, v) in m {
                            st.pending_app_meta.insert(k.clone(), v.clone());
                        }
                    }
                    ClipboardHostCommand::SetBlobsDir(dir) => {
                        st.blobs_dir = dir.clone();
                    }
                    ClipboardHostCommand::ConfigureCacheBudget(n) => {
                        st.max_thumbs = (*n).clamp(32, 256);
                    }
                    _ => {}
                }
                if st.window.is_none() {
                    if matches!(other, ClipboardHostCommand::Hide) {
                        st.cancel_pending_show_on_hide();
                        return false;
                    }
                    if matches!(other, ClipboardHostCommand::RequestDiagnostics) {
                        emit_idle_diagnostics(&st);
                    } else if st.opening {
                        st.deferred_after_open.push(other);
                    }
                    return false;
                }
                if matches!(other, ClipboardHostCommand::Hide) {
                    // 立即作废任何尚未落地的脱锁异步 Show 计划，防止 Hide 后被旧异步任务重新拉起
                    let _ = st.bump_show_plan_gen();
                }
                st.window.clone()
            };
            if let Some((handle, view)) = slot {
                match other {
                    ClipboardHostCommand::ApplyBounds {
                        left,
                        top,
                        right,
                        bottom,
                        maximized,
                    } => {
                        let mut topmost = true;
                        let _ = handle.update(cx, |_, _window, cx| {
                            view.update(cx, |v, cx| {
                                topmost = v.apply_bounds_state_only(maximized, cx);
                            });
                        });
                        // 脱离 AppCell 借用栈再执行 SetWindowPos，确保 WM_SIZE 100% 更新 GPUI viewport_size
                        cx.spawn(async move |cx| {
                            let hwnd = win32_bridge::active_hwnd();
                            if maximized {
                                win32_bridge::set_window_maximized(hwnd, true);
                            } else {
                                win32_bridge::set_window_maximized(hwnd, false);
                                win32_bridge::apply_window_rect_two_stage(
                                    hwnd, left, top, right, bottom, topmost,
                                );
                            }
                            cx.update(|cx| {
                                let _ = handle.update(cx, |_, window, _| {
                                    window.refresh();
                                });
                            });
                        })
                        .detach();
                    }
                    other => {
                        let _ = handle.update(cx, |_, window, cx| {
                            view.update(cx, |v, cx| {
                                dispatch_command_to_view(v, other, window, cx);
                            });
                        });
                    }
                }
            }
            false
        }
    }
}

/// 统一宿广播外观变更或语种刷新时，将实时主题/强调色/字体同步到已建与待建的剪贴板窗口
pub(crate) fn sync_clipboard_appearance_from_host(
    st_rc: &Rc<RefCell<ClipboardRoleState>>,
    dark: bool,
    accent: &str,
    lang: Option<&str>,
    cx: &mut App,
) {
    let mat_id = current_surface_material().as_str().to_string();
    let slot = {
        let mut st = st_rc.borrow_mut();
        let entry = st
            .pending_appearance
            .get_or_insert_with(AppearancePayload::default);
        entry.dark = dark;
        entry.accent_color = accent.to_string();
        entry.surface_material = mat_id;
        if let Some(lg) = lang {
            entry.language_tag = lg.to_string();
        }
        let payload_copy = entry.clone();
        (st.window.clone(), payload_copy)
    };
    if let (Some((handle, view)), payload) = slot {
        let _ = handle.update(cx, |_, window, cx| {
            sync_window_rem_size(window);
            view.update(cx, |v, cx| {
                v.apply_appearance(payload, window, cx);
                refresh_surface_appearance(v, window, cx);
            });
        });
    }
}

pub(crate) fn dispatch_command_to_view(
    view: &mut ClipboardAppView,
    cmd: ClipboardHostCommand,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<ClipboardAppView>,
) {
    match cmd {
        ClipboardHostCommand::Show(payload) => {
            let _ = view.prepare_show_payload_state(payload, window, cx);
        }
        ClipboardHostCommand::Hide => view.apply_hide(cx),
        ClipboardHostCommand::SetAppearance(app) => view.apply_appearance(app, window, cx),
        ClipboardHostCommand::SetSettings(s) => view.apply_settings(s, window, cx),
        ClipboardHostCommand::SetGroups(g) => view.apply_groups(g, cx),
        ClipboardHostCommand::SetQueueState(q) => view.apply_queue_state(q, cx),
        ClipboardHostCommand::SetWindowState(ws) => view.apply_window_state(ws, cx),
        ClipboardHostCommand::SetItemsSnapshot {
            snapshot,
            request_seq,
        } => view.apply_items_snapshot(snapshot, request_seq, cx),
        ClipboardHostCommand::SetTrashSnapshot {
            snapshot,
            request_seq,
        } => view.apply_trash_snapshot(snapshot, request_seq, cx),
        ClipboardHostCommand::SetItemDetail { id, raw } => view.apply_item_detail(id, raw, cx),
        ClipboardHostCommand::PatchSidecarFlags(flags) => view.apply_sidecar_flags_patch(flags, cx),
        ClipboardHostCommand::UpsertAppMeta(map) => view.apply_app_meta(map, cx),
        ClipboardHostCommand::ApplyBounds { maximized, .. } => {
            let _ = view.apply_bounds_state_only(maximized, cx);
        }
        ClipboardHostCommand::FocusSearch => view.focus_search_input(window, cx),
        ClipboardHostCommand::SetNoActivate(na) => view.apply_no_activate(na, window, cx),
        ClipboardHostCommand::SetTopmost(tm) => view.apply_topmost(tm),
        ClipboardHostCommand::DispatchNavKey(nav) => view.handle_nav_key_payload(nav, window, cx),
        ClipboardHostCommand::NotifyDragEnded => view.on_drag_ended(cx),
        ClipboardHostCommand::ShowToast(text) => view.show_toast(text, cx),
        ClipboardHostCommand::ShowUndoToast(p) => view.apply_undo_toast(p, cx),
        ClipboardHostCommand::SetLoading(loading) => view.set_loading(loading, cx),
        ClipboardHostCommand::SetBlobsDir(dir) => view.set_blobs_dir(dir),
        ClipboardHostCommand::ConfigureCacheBudget(max_thumbs) => {
            view.configure_cache_budget(max_thumbs)
        }
        ClipboardHostCommand::TrimCachesTiered {
            clear_preview,
            keep_hot_thumbs,
        } => view.trim_caches_tiered(clear_preview, keep_hot_thumbs, cx),
        ClipboardHostCommand::RequestDiagnostics => {
            let snap = view.collect_diagnostics(
                CLIP_LAST_SHOW_US.load(Ordering::Acquire),
                CLIP_COLD_INIT_US.load(Ordering::Acquire),
                CLIP_NOTO_LOADED.load(Ordering::Acquire),
                CLIP_NATIVE_DRAG_TRIGGERS.load(Ordering::Acquire),
            );
            emit_clipboard_action("diagnostics", json!(snap));
        }
        ClipboardHostCommand::PurgeWindow | ClipboardHostCommand::Shutdown => {}
    }
}

fn emit_idle_diagnostics(state: &ClipboardRoleState) {
    let snap = DiagnosticsSnapshot {
        last_show_us: CLIP_LAST_SHOW_US.load(Ordering::Acquire),
        cold_init_us: CLIP_COLD_INIT_US.load(Ordering::Acquire),
        font_decode_us: 0,
        noto_sc_loaded: CLIP_NOTO_LOADED.load(Ordering::Acquire),
        thumb_cache_entries: 0,
        max_thumb_entries: state.max_thumbs,
        skipped_stale_thumbs: 0,
        icon_cache_entries: 0,
        native_drag_triggers: CLIP_NATIVE_DRAG_TRIGGERS.load(Ordering::Acquire),
        visible: false,
        hwnd: win32_bridge::active_hwnd_raw(),
    };
    emit_clipboard_action("diagnostics", json!(snap));
}

/// `--role clipboard` 与 `--standalone=clipboard` 独立进程主入口
pub fn run_clipboard_role_app(cfg: ClipboardRoleLaunchConfig, diag: GpuiHostDiagnostics) {
    let boot_started = Instant::now();
    let rx = init_clip_cmd_channel();

    let pipe_outcome = if cfg.standalone {
        PipeConnectOutcome::NotRequested
    } else {
        try_connect_clipboard_pipe(&diag)
    };
    let standalone_str = cfg.standalone.then_some("clipboard");
    let boot_action = resolve_gpui_host_boot_action(
        &pipe_outcome,
        standalone_str,
        sibling_main_exe_path().is_some(),
    );
    let ipc_ok = match boot_action {
        GpuiHostBootAction::HostedIpc => true,
        GpuiHostBootAction::FailClosedExit(reason) => {
            write_boot_failure_diagnostic(&reason);
            std::process::exit(2);
        }
        GpuiHostBootAction::ForwardToMainExe => {
            if try_forward_launch_sibling_main_exe() {
                return;
            }
            write_boot_failure_diagnostic("clipboard role direct launch forward failed");
            std::process::exit(3);
        }
        GpuiHostBootAction::Standalone(_) => false,
    };

    // 响应白名单 #5 全站 5 档表面材质：若 CLI 显式传入 --material 则采用之，否则沿用全局材质默认
    if let Some(mat) = cfg.initial_material {
        set_current_surface_material(mat);
    }
    if let Some(ref lang) = cfg.initial_lang {
        let _ = crate::i18n::set_locale_state(lang, None, None, None, None);
    }

    let initial_dark = cfg.initial_dark;
    let initial_accent = cfg.initial_accent.clone();
    let initial_material_str = cfg
        .initial_material
        .unwrap_or_else(current_surface_material)
        .as_str()
        .to_string();
    let initial_lang = cfg.initial_lang.clone().unwrap_or_else(|| "zh-CN".to_string());
    let initial_blobs_dir = cfg.blobs_dir.clone();
    let standalone = cfg.standalone;

    gpui_kit::application()
        .with_assets(Tools3000Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if ipc_ok {
                // 托管模式下窗口销毁 (`purgeWindow`) 绝不退出进程，保持极速热待命
                cx.set_quit_mode(QuitMode::Explicit);
            }
            apply_gpui_theme(initial_dark, &initial_accent, None, cx);

            // 异步按需加载内置思源黑体 500（绝不发 `general.getSettings` IPC 唤醒主进程）
            if !has_preferred_cjk_font_installed(cx) {
                cx.spawn(async move |cx| {
                    let loaded = cx
                        .background_executor()
                        .spawn(async { read_bundled_font_bytes() })
                        .await;
                    if let Some((_path, bytes)) = loaded {
                        cx.update(|cx| {
                            register_bundled_font_bytes(cx, bytes);
                            CLIP_NOTO_LOADED.store(true, Ordering::Release);
                        });
                    }
                })
                .detach();
            } else {
                CLIP_NOTO_LOADED.store(true, Ordering::Release);
            }

            CLIP_COLD_INIT_US.store(boot_started.elapsed().as_micros() as u64, Ordering::Release);

            let state = Rc::new(RefCell::new(ClipboardRoleState {
                blobs_dir: initial_blobs_dir,
                max_thumbs: 180,
                pending_appearance: Some(AppearancePayload {
                    dark: initial_dark,
                    accent_color: initial_accent.clone(),
                    surface_material: initial_material_str.clone(),
                    language_tag: initial_lang.clone(),
                    ..Default::default()
                }),
                ..Default::default()
            }));

            {
                let state_closed = Rc::clone(&state);
                cx.on_window_closed(move |_cx, closed_id| {
                    let mut st = state_closed.borrow_mut();
                    if st
                        .window
                        .as_ref()
                        .is_some_and(|(h, _)| h.window_id() == closed_id)
                    {
                        st.window = None;
                        win32_bridge::set_active_hwnd(0);
                        win32_bridge::cleanup_thread_local_sinks();
                    }
                })
                .detach();
            }

            if standalone {
                let (_, _, _, _, dpi_scale_f64) =
                    crate::window_shell::cursor_or_point_monitor_work_and_scale(0, 0);
                let dpi_scale = (dpi_scale_f64 as f32).max(1.0);
                let eff_dpi = (dpi_scale * 96.0).round().max(96.0) as u32;
                let phys_w = (760.0 * dpi_scale).round() as i32;
                let phys_h = (560.0 * dpi_scale).round() as i32;
                let (origin_x, origin_y) =
                    win32_bridge::compute_fallback_centered_origin(phys_w, phys_h);
                ensure_clipboard_window_and_show(
                    Rc::clone(&state),
                    ShowPayload {
                        rect: t3k_clipboard_ui_core::protocol::RectSpec {
                            left: origin_x,
                            top: origin_y,
                            right: origin_x + phys_w,
                            bottom: origin_y + phys_h,
                        },
                        dpi: eff_dpi,
                        preserve_focus: false,
                        auto_focus_search: false,
                        split_ratio: 0.54,
                        show_epoch: 1,
                        ..Default::default()
                    },
                    true,
                    cx,
                );
            }

            let rx_shared = Arc::new(Mutex::new(rx));
            let state_loop = Rc::clone(&state);
            cx.spawn(async move |cx| {
                loop {
                    let rx_bg = Arc::clone(&rx_shared);
                    let batch = cx
                        .background_executor()
                        .spawn(async move {
                            let Ok(guard) = rx_bg.lock() else {
                                return Vec::new();
                            };
                            let Ok(first) = guard.recv() else {
                                return Vec::new();
                            };
                            let mut items = vec![first];
                            while let Ok(next) = guard.try_recv() {
                                items.push(next);
                            }
                            items
                        })
                        .await;
                    if batch.is_empty() {
                        break;
                    }

                    for cmd in batch {
                        let st_rc = Rc::clone(&state_loop);
                        let should_quit = cx.update(|cx| {
                            if apply_clipboard_host_command(st_rc, cmd, standalone, cx) {
                                cx.quit();
                                return true;
                            }
                            false
                        });
                        if should_quit {
                            return;
                        }
                    }
                }
            })
            .detach();
        });
}

/// 解析命令行 `--role` / `--app-dir` / `--blobs-dir` 构造剪贴板角色配置（纯逻辑可离线测试）
pub fn resolve_clipboard_role_config_from_args(args: &[String]) -> Option<ClipboardRoleLaunchConfig> {
    let find_flag = |flag: &str| -> Option<String> {
        let eq = format!("{flag}=");
        for (i, a) in args.iter().enumerate() {
            if let Some(v) = a.strip_prefix(&eq) {
                return Some(v.to_string());
            }
            if a == flag {
                return args.get(i + 1).cloned();
            }
        }
        None
    };

    let role = find_flag("--role")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "main".to_string());
    let standalone_mode = find_flag("--standalone").map(|s| s.trim().to_ascii_lowercase());
    let is_clipboard_standalone = standalone_mode.as_deref() == Some("clipboard");
    if role != "clipboard" && !is_clipboard_standalone {
        return None;
    }

    let app_dir = find_flag("--app-dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)))
        .unwrap_or_else(|| PathBuf::from("."));
    let blobs_dir = find_flag("--blobs-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()
                .map(|d| d.join("clipboard").join("blobs"))
                .unwrap_or_else(|| app_dir.join("clipboard").join("blobs"))
        });

    let initial_dark = if args.iter().any(|a| a == "--dark") {
        true
    } else if args.iter().any(|a| a == "--light") {
        false
    } else {
        detect_system_dark_mode()
    };
    let initial_accent = find_flag("--accent")
        .map(|s| normalize_accent_id(&s).to_string())
        .unwrap_or_else(|| "blue".to_string());
    let initial_material = find_flag("--material").map(|s| SurfaceMaterial::from_id(&s));
    let initial_lang = find_flag("--lang");

    Some(ClipboardRoleLaunchConfig {
        standalone: is_clipboard_standalone,
        app_dir,
        blobs_dir,
        initial_dark,
        initial_accent,
        initial_material,
        initial_lang,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_arg_parser_routes_clipboard_and_standalone_cleanly() {
        let main_args = vec!["Tools3000_GpuiHost.exe".to_string()];
        assert!(resolve_clipboard_role_config_from_args(&main_args).is_none());

        let role_args = vec![
            "Tools3000_GpuiHost.exe".to_string(),
            "--role".to_string(),
            "clipboard".to_string(),
            "--app-dir".to_string(),
            "C:\\Tools3000".to_string(),
            "--blobs-dir".to_string(),
            "D:\\Data\\blobs".to_string(),
            "--dark".to_string(),
        ];
        let cfg = resolve_clipboard_role_config_from_args(&role_args).expect("clipboard role");
        assert!(!cfg.standalone);
        assert_eq!(cfg.app_dir, PathBuf::from("C:\\Tools3000"));
        assert_eq!(cfg.blobs_dir, PathBuf::from("D:\\Data\\blobs"));
        assert!(cfg.initial_dark);

        let sa_args = vec![
            "Tools3000_GpuiHost.exe".to_string(),
            "--standalone=clipboard".to_string(),
        ];
        let sa = resolve_clipboard_role_config_from_args(&sa_args).expect("standalone clipboard");
        assert!(sa.standalone);
    }

    #[test]
    fn decode_clipboard_envelope_ignores_unrelated_targets_and_parses_all_commands() {
        assert!(decode_clipboard_envelope(&HostEnvelope {
            kind: "cmd".into(),
            id: 0,
            target: "search".into(),
            method: "show".into(),
            payload: json!({}),
            ..Default::default()
        })
        .is_none());

        assert!(matches!(
            decode_clipboard_envelope(&HostEnvelope {
                kind: "cmd".into(),
                id: 0,
                target: "clipboard".into(),
                method: "show".into(),
                payload: json!({ "preserveFocus": true, "showEpoch": 5 }),
                ..Default::default()
            }),
            Some(ClipboardHostCommand::Show(p)) if p.preserve_focus && p.show_epoch == 5
        ));

        assert!(matches!(
            decode_clipboard_envelope(&HostEnvelope {
                kind: "cmd".into(),
                id: 0,
                target: "clipboard".into(),
                method: "trimCachesTiered".into(),
                payload: json!({ "clearPreview": true, "keepHotThumbs": 24 }),
                ..Default::default()
            }),
            Some(ClipboardHostCommand::TrimCachesTiered {
                clear_preview: true,
                keep_hot_thumbs: Some(24),
            })
        ));

        assert!(matches!(
            decode_clipboard_envelope(&HostEnvelope {
                kind: "event".into(),
                id: 0,
                target: "*".into(),
                method: "appearance:changed".into(),
                payload: json!({ "theme": "dark", "accentColor": "mint" }),
                ..Default::default()
            }),
            Some(ClipboardHostCommand::SetAppearance(a)) if a.dark && a.accent_color == "mint"
        ));
    }

    #[test]
    fn opening_window_hide_cancels_pending_show_without_flash() {
        let mut st = ClipboardRoleState {
            opening: true,
            ..Default::default()
        };
        st.record_show_while_opening(ShowPayload {
            show_epoch: 10,
            ..Default::default()
        });
        assert!(st.pending_show.is_some());
        assert!(!st.cancelled_during_open);

        // 开窗异步过程中收到 Hide -> 清除 pending_show 并标记取消，绝不在打开后先显再隐
        st.cancel_pending_show_on_hide();
        assert!(st.pending_show.is_none());
        assert!(st.cancelled_during_open);

        // 随后若又收到新的 Show -> 恢复显示最新 epoch
        st.record_show_while_opening(ShowPayload {
            show_epoch: 11,
            ..Default::default()
        });
        assert_eq!(st.pending_show.as_ref().map(|s| s.show_epoch), Some(11));
        assert!(!st.cancelled_during_open);
    }
}

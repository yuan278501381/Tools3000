//! P1 主核运行期真实接线中枢 (`runtime_wiring.rs` — `P1RuntimeCoordinator`)。

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

use serde_json::json;
use t3k_actions::BuiltinCommandBus;
use t3k_clipboard::{ClipboardManager, DebounceDecision, ScopedClipboardSession};
use t3k_config::{ConfigStore, PersistedConfigManager, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_gesture::{
    GestureRecognizer, HotZone, MonitorRectInfo, MouseEventType, RecognizerConfig,
    WindowScopeContext, module::GestureSharedState,
};
use t3k_hooks::constants::*;
use t3k_hooks::{
    HookHotkeyCallback, HotkeyDef, HotkeyManager, InputArbitrator, KeyboardHookEngine,
    KeyboardSlotKind, MouseHookEngine, MouseSlotKind, MouseStreamCore,
    NAMED_GLOBAL_HOTKEY_CATALOG, SharedInputCoherence, Win32HotkeyBackend, input_context_bits,
};
use t3k_ipc::{
    CliControlPipeNames, CliControlPipeServer, FrameLimit, HostEnvelope, InputStreamRingView,
    MessageBridge, OutboundPriority,
};
use t3k_isolation::RuntimeNamespace;
use t3k_keycast::*;
use t3k_logging::{flush_global_logger, t3k_error, t3k_info, t3k_warn};
use t3k_remapper::*;
use t3k_system::{AtomicInputStats, EventBus, RuntimeCapabilitiesHub};
use t3k_text_expander::*;
use t3k_tray::{TrayIconController, TrayLeftClickFeature, TrayWindowEvent};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::WindowsAndMessaging::{
    HHOOK, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
};
use windows::core::PCWSTR;

use super::compliance_guard::ComplianceGuard;
use super::input_exec::{
    self, LiveHookDispatchTarget, live_hook_slot, low_level_keyboard_proc, low_level_mouse_proc,
};
pub(crate) use super::input_exec::{monotonic_epoch_ms, monotonic_ms};
use super::managed_registry::{ManagedChildRegistry, ResidentExitAction, ResidentRole};
use super::pin_session_ssot::OverlaySessionLedger;
use super::runtime_inbound::{
    self, InputStreamRingHost, read_clipboard_bytes_locked, read_clipboard_drop_paths_locked,
    read_clipboard_unicode_text_locked, register_clipboard_fmt, resolve_high_dpi_tray_icon_handle,
};
pub use super::runtime_inbound::SwitchableOsHotkeyBackend;

#[derive(Default)]
pub(crate) struct HotCornerRuntimeTracker {
    pub(crate) active_zone: HotZone,
    pub(crate) active_monitor_id: String,
    pub(crate) entered_at_ms: u64,
    pub(crate) hover_fired_for_entry: bool,
    pub(crate) last_notified_zone: HotZone,
}

const STATS_PERSIST_FILENAME: &str = "input_stats.json";

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn AddClipboardFormatListener(hwnd: HWND) -> i32;
    fn RemoveClipboardFormatListener(hwnd: HWND) -> i32;
    fn GetClipboardSequenceNumber() -> u32;
}

#[derive(Default)]
struct GestureHookSession {
    active_trigger: Option<MouseEventType>,
    start_x: i32,
    start_y: i32,
    trail_started: bool,
    trail_epoch: u64,
    last_trail_ms: u64,
    profile_name: Option<String>,
}

/// P1 全量运行时接线协调器（承载真实配置持久化、托盘、剪贴板监听、33 全局热键、1000Hz 钩子、
/// 合规保护、受管子进程注册表、贴图 SSOT、视觉广播与多客户端 CLI 控制管道）。
pub struct P1RuntimeCoordinator {
    namespace: RuntimeNamespace,
    data_dir: PathBuf,
    probe_mode: bool,
    config_store: Arc<ConfigStore>,
    persisted_config: Option<Arc<PersistedConfigManager>>,
    capabilities: Arc<RuntimeCapabilitiesHub>,
    bridge: Arc<MessageBridge>,
    compliance: Arc<ComplianceGuard>,
    registry: Arc<ManagedChildRegistry>,
    ledger: Arc<OverlaySessionLedger>,
    arbitrator: Arc<InputArbitrator>,
    coherence: Arc<SharedInputCoherence>,
    #[allow(dead_code)]
    mouse_stream: Arc<MouseStreamCore>,
    keyboard_hook: Arc<KeyboardHookEngine>,
    mouse_hook: Arc<MouseHookEngine>,
    hotkeys: Arc<HotkeyManager>,
    hotkey_switch: Arc<SwitchableOsHotkeyBackend>,
    actions_bus: Arc<BuiltinCommandBus>,
    tray: Arc<TrayIconController>,
    clipboard_mgr: Arc<ClipboardManager>,
    stats: Arc<AtomicInputStats>,
    kbd_remapper: Arc<KeyboardRemapperController>,
    mouse_remapper: Arc<MouseRemapperController>,
    text_expander_mgr: Arc<TextExpanderManager>,
    text_expander_matcher: Arc<Mutex<(u64, TextExpanderMatcher)>>,
    gesture_shared: Arc<GestureSharedState>,
    gesture_recognizer: Arc<Mutex<GestureRecognizer>>,
    gesture_session: Arc<Mutex<GestureHookSession>>,
    keycast_state: Arc<Mutex<KeycastStateMachine>>,
    cached_fg_context: Arc<Mutex<(usize, String, String)>>,
    input_stream_ring: Mutex<Option<InputStreamRingHost>>,
    cli_pipe_server: Mutex<Option<CliControlPipeServer>>,
    update_service: RwLock<Option<Arc<t3k_update::UpdateService>>>,
    dialog_module: RwLock<Option<Arc<t3k_dialog::DialogFeatureModule>>>,
    search_module: RwLock<Option<(Arc<t3k_search::SearchFeatureModule>, String, bool)>>,
    dialog_win32_host: Mutex<Option<crate::dialog_win32_host::DialogWin32HostHandle>>,
    app_volume: Arc<t3k_capture_record::AppVolumeController>,
    audio_bridge: Arc<crate::audio_bridge::RecordingAudioBridge>,
    gesture_packet_count: AtomicU64,
    latest_cursor_xy: Mutex<Option<(i32, i32)>>,
    hot_corner_tracker: Mutex<HotCornerRuntimeTracker>,
    cached_monitors: Mutex<(u64, Vec<MonitorRectInfo>)>,
    bound_hwnd: AtomicIsize,
    clipboard_listener_installed: AtomicBool,
    kb_hhook: AtomicIsize,
    mouse_hhook: AtomicIsize,
    last_visual_rev: AtomicU64,
    overlay_watcher_gen: AtomicU64,
    shutting_down: AtomicBool,
    cf_html_id: u32,
    cf_rtf_id: u32,
}

impl P1RuntimeCoordinator {
    /// 初始化 P1 运行期协调器（与 `HostCompositionRoot`、`HostSupervisor` 共享全部单一事实源状态实例）。
    #[allow(clippy::too_many_arguments)]
    pub fn bootstrap(
        namespace: RuntimeNamespace,
        _bin_dir: PathBuf,
        data_dir: PathBuf,
        config_store: Arc<ConfigStore>,
        event_bus: Arc<EventBus>,
        capabilities: Arc<RuntimeCapabilitiesHub>,
        bridge: Arc<MessageBridge>,
        stats: Arc<AtomicInputStats>,
        hotkeys: Arc<HotkeyManager>,
        hotkey_switch: Arc<SwitchableOsHotkeyBackend>,
        actions_bus: Arc<BuiltinCommandBus>,
        registry: Arc<ManagedChildRegistry>,
        probe_mode: bool,
    ) -> Result<Arc<Self>, String> {
        // 1. 真实磁盘配置加载（对齐正式版 <data_dir>/config/config.json 契约 + R3.1 迁移 + .bak 恢复）
        let persisted_config = if probe_mode {
            None
        } else {
            let config_dir = data_dir.join("config");
            let primary_cfg = config_dir.join("config.json");
            let legacy_root_cfg = data_dir.join("config.json");
            if !primary_cfg.is_file() && legacy_root_cfg.is_file() {
                let _ = std::fs::create_dir_all(&config_dir);
                let _ = std::fs::copy(&legacy_root_cfg, &primary_cfg);
            }
            let (mgr, outcome) = PersistedConfigManager::open(&config_dir)
                .map_err(|e| format!("打开持久化配置失败: {e}"))?;
            t3k_info!("P1 配置加载完成: outcome={outcome:?}");
            let disk_snap = mgr.store().snapshot();
            let _ = config_store.replace_root(disk_snap, WILDCARD_NOTIFICATION_KEY);
            let mgr_arc = Arc::new(mgr);

            let mgr_sync = Arc::clone(&mgr_arc);
            let cfg_src = Arc::clone(&config_store);
            let _ = config_store.on_change(move |key| {
                if key == WILDCARD_NOTIFICATION_KEY || !key.starts_with('/') {
                    let _ = mgr_sync
                        .store()
                        .replace_root(cfg_src.snapshot(), WILDCARD_NOTIFICATION_KEY);
                    let _ = mgr_sync.flush();
                    return;
                }
                if let Some(val) = cfg_src.get_value(key) {
                    let _ = mgr_sync.set_value(key, val);
                }
            });
            Some(mgr_arc)
        };

        // 2. 合规守卫（3 层 GPO + 断网模式 + audit.jsonl + Bit 13 密码框 + UIPI 节流）
        let compliance = Arc::new(ComplianceGuard::open(Some(&data_dir), probe_mode));

        // 3. 共享 HostSupervisor 的单一受管子进程注册表 & P3 视觉会话 SSOT 账本
        if let Some(tok) = config_store
            .get_value("/search/pipeToken")
            .and_then(|v| v.as_str().map(str::to_string))
        {
            registry.set_search_pipe_token(Some(tok));
        }
        let ledger = Arc::new(OverlaySessionLedger::new(
            &namespace.prefix,
            std::process::id(),
            Some(&data_dir),
            probe_mode,
        ));

        // 4. 输入仲裁总线 + 64B 共享内存协调块 + 跨进程输入流 RingBuffer
        let coherence = Arc::new(SharedInputCoherence::new());
        if !probe_mode {
            let coh_name = format!(r"Local\{}_InputCoherence_{}", namespace.prefix, std::process::id());
            let _ = coherence.ensure_host_created_for_name(&coh_name);
        }
        let arbitrator = Arc::new(InputArbitrator::new(Some(Arc::clone(&coherence))));
        let mouse_stream = Arc::new(MouseStreamCore::new());
        let keyboard_hook = Arc::new(KeyboardHookEngine::with_arbitrator(
            Some(Arc::clone(&coherence)),
            Arc::clone(&arbitrator),
        ));
        let mouse_hook = Arc::new(MouseHookEngine::with_arbitrator(
            Some(Arc::clone(&mouse_stream)),
            Arc::clone(&arbitrator),
        ));

        let input_stream_ring = if probe_mode {
            None
        } else {
            match InputStreamRingHost::create(&namespace.prefix, std::process::id()) {
                Ok(host) => {
                    let view_ptr: *const InputStreamRingView = &*host.view;
                    unsafe {
                        arbitrator.set_raw_stream_sink(
                            view_ptr.cast(),
                            InputStreamRingHost::sink_callback,
                        );
                    }
                    Some(host)
                }
                Err(err) => {
                    t3k_warn!("初始化 InputStreamRingView 共享内存失败: {err}");
                    None
                }
            }
        };

        // 5. 系统托盘 & 剪贴板管理器 & 输入功能控制器
        let tray = Arc::new(TrayIconController::with_win32_backend());
        let clip_dir = if probe_mode {
            std::env::temp_dir().join(format!(
                "t3k_wire_clip_{}_{}",
                namespace.prefix,
                std::process::id()
            ))
        } else {
            data_dir.join("clipboard")
        };
        let clipboard_mgr = Arc::new(ClipboardManager::open(clip_dir, event_bus));
        let kbd_remapper = Arc::new(KeyboardRemapperController::new(
            KeyboardRemapperSettings::default(),
        ));
        let mouse_remapper = Arc::new(MouseRemapperController::new(
            MouseRemapperSettings::default(),
        ));
        let text_expander_mgr = Arc::new(TextExpanderManager::default());
        if !probe_mode {
            text_expander_mgr.set_rules_file_path(data_dir.join("text_expander_rules.json"));
        }
        let init_rules = text_expander_mgr.list_rules();
        let init_fp = input_exec::text_expander_rules_fingerprint(&init_rules);
        let mut init_matcher = TextExpanderMatcher::new();
        init_matcher.set_rules(init_rules);

        let gesture_shared = Arc::new(GestureSharedState::new());
        let gesture_recognizer = Arc::new(Mutex::new(GestureRecognizer::new(
            RecognizerConfig::default(),
        )));
        let keycast_state = Arc::new(Mutex::new(KeycastStateMachine::new(
            KeycastSettings::default(),
        )));
        let app_volume = Arc::new(t3k_capture_record::AppVolumeController::new());
        let audio_bridge = Arc::new(crate::audio_bridge::RecordingAudioBridge::new());
        let cfg_lang = Arc::clone(&config_store);
        let reg_osd = Arc::clone(&registry);
        let br_osd = Arc::clone(&bridge);
        let is_zh_fn: crate::audio_bridge::AudioIsZhPredicate = Arc::new(move || {
            let lang = cfg_lang
                .get_value("/general/language")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "auto".to_string());
            if t3k_i18n::is_follow_system_setting(&lang) {
                #[cfg(windows)]
                {
                    #[link(name = "kernel32")]
                    unsafe extern "system" { fn GetUserDefaultUILanguage() -> u16; }
                    (unsafe { GetUserDefaultUILanguage() } & 0x03FF) == 0x0004
                }
                #[cfg(not(windows))]
                { true }
            } else {
                matches!(
                    t3k_i18n::parse_language_tag(&lang),
                    t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
                )
            }
        });
        let on_osd: crate::audio_bridge::AudioOsdFeedbackCallback = Arc::new(move |text| {
            if reg_osd.resident_pid(ResidentRole::OverlayHost).is_some()
                || reg_osd.ensure_resident(ResidentRole::OverlayHost, Some(Arc::clone(&br_osd)), None, true, monotonic_ms()).is_ok()
            {
                let _ = reg_osd.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("toast", "show", json!({ "text": text })),
                    OutboundPriority::ControlHigh,
                );
            }
        });
        crate::audio_bridge::register_builtin_audio_commands_dynamic(
            &actions_bus,
            Arc::clone(&app_volume),
            is_zh_fn,
            Some(on_osd),
        );

        let coord = Arc::new(Self {
            namespace,
            data_dir,
            probe_mode,
            config_store,
            persisted_config,
            capabilities,
            bridge,
            compliance,
            registry,
            ledger,
            arbitrator,
            coherence,
            mouse_stream,
            keyboard_hook,
            mouse_hook,
            hotkeys,
            hotkey_switch,
            actions_bus,
            tray,
            clipboard_mgr,
            stats,
            kbd_remapper,
            mouse_remapper,
            text_expander_mgr,
            text_expander_matcher: Arc::new(Mutex::new((init_fp, init_matcher))),
            gesture_shared,
            gesture_recognizer,
            gesture_session: Arc::new(Mutex::new(GestureHookSession::default())),
            keycast_state,
            cached_fg_context: Arc::new(Mutex::new((0, String::new(), String::new()))),
            input_stream_ring: Mutex::new(input_stream_ring),
            cli_pipe_server: Mutex::new(None),
            update_service: RwLock::new(None),
            dialog_module: RwLock::new(None),
            search_module: RwLock::new(None),
            dialog_win32_host: Mutex::new(None),
            app_volume,
            audio_bridge,
            gesture_packet_count: AtomicU64::new(0),
            latest_cursor_xy: Mutex::new(None),
            hot_corner_tracker: Mutex::new(HotCornerRuntimeTracker::default()),
            cached_monitors: Mutex::new((0, Vec::new())),
            bound_hwnd: AtomicIsize::new(0),
            clipboard_listener_installed: AtomicBool::new(false),
            kb_hhook: AtomicIsize::new(0),
            mouse_hhook: AtomicIsize::new(0),
            last_visual_rev: AtomicU64::new(0),
            overlay_watcher_gen: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            cf_html_id: register_clipboard_fmt("HTML Format"),
            cf_rtf_id: register_clipboard_fmt("Rich Text Format"),
        });

        coord.register_thirty_three_global_hotkeys(&coord.hotkeys);
        coord.hotkeys.sync_policies_from_config(&coord.config_store);

        let c_in = Arc::clone(&coord);
        coord
            .registry
            .set_resident_inbound_handler(Arc::new(move |role, env| {
                c_in.handle_resident_inbound(role, env);
            }));
        coord
            .registry
            .set_resident_rpc_interceptor(Arc::new(move |_role, env| {
                runtime_inbound::is_resident_inbound_handled_rpc(env)
            }));

        let c_sp = Arc::clone(&coord);
        coord
            .registry
            .set_resident_spawn_listener(Arc::new(move |role, pid| {
                c_sp.on_resident_spawned(role, pid);
            }));

        coord.wire_input_arbitrator_slots();
        runtime_inbound::wire_hot_corner_interceptor(&coord);
        coord.publish_visual_snapshot_and_broadcast();

        // 配置变更联动 R3.1 热键、工作流热键、手势触发角与视觉广播
        let c_watch = Arc::clone(&coord);
        let _ = coord.config_store.on_change(move |key| {
            if key == WILDCARD_NOTIFICATION_KEY
                || key.starts_with("/features/")
                || key.starts_with("/ocr/")
                || key.starts_with("/hotkeys/")
                || key.starts_with("/plugins/capture")
            {
                c_watch.sync_hotkeys_from_config();
            }
            if key == WILDCARD_NOTIFICATION_KEY
                || key.starts_with("/hotkeys/")
                || key.starts_with("/actions/")
            {
                runtime_inbound::sync_workflow_hotkeys_from_config(&c_watch);
            }
            if key == WILDCARD_NOTIFICATION_KEY
                || key.starts_with("/gesture")
                || key.starts_with("/hotCorner")
                || key.starts_with("/plugins/gesture")
                || key == "/search/pipeToken"
            {
                runtime_inbound::sync_gesture_and_hotcorner_from_config(&c_watch);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key == "/search/pipeToken" {
                c_watch.sync_search_pipe_token();
            }
            if (key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/dialog"))
                && let Some(h) = c_watch.dialog_win32_host.lock().unwrap_or_else(|p| p.into_inner()).as_ref()
            {
                h.notify_config_changed();
            }
            if key == WILDCARD_NOTIFICATION_KEY
                || key.starts_with("/spotlight")
                || key.starts_with("/screenAnnotator")
                || key.starts_with("/keycast")
            {
                c_watch.sync_overlay_tool_settings_from_config();
            }
            if key == WILDCARD_NOTIFICATION_KEY
                || key.starts_with("/general/")
                || key.starts_with("/network/")
            {
                c_watch.publish_visual_snapshot_and_broadcast();
            }
        });

        Ok(coord)
    }

    /// 返回当前已绑定的 `HostMessageWindow` 原始句柄（未绑定或探针态返回 0）。
    pub(crate) fn bound_hwnd_raw(&self) -> isize { self.bound_hwnd.load(Ordering::Acquire) }

    /// 向已绑定 `HostMessageWindow` 投递 `WM_CLOSE`，立即唤醒阻塞中的 `GetMessageW` 完成优雅退出。
    pub fn post_close_to_bound_hwnd(&self) {
        let raw = self.bound_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(raw as *mut c_void)),
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    }

    /// 绑定 `HostMessageWindow` 句柄，激活托盘图标、剪贴板监听、33 全局热键、1000Hz 钩子与 CLI 管道。
    pub fn start_with_host_window(self: &Arc<Self>, hwnd: HWND) -> Result<(), String> {
        if self.probe_mode || hwnd.0.is_null() {
            return Ok(());
        }
        self.bound_hwnd.store(hwnd.0 as isize, Ordering::Release);

        // 1. Shell_NotifyIconW 托盘挂载（含高 DPI 图标）
        let icon_handle = resolve_high_dpi_tray_icon_handle();
        if let Err(err) = self.tray.create(hwnd.0 as usize, icon_handle) {
            t3k_warn!("初始化托盘图标失败 (err={err})，将在 TaskbarCreated 广播时自动重建");
        }

        // 2. AddClipboardFormatListener 注册 WM_CLIPBOARDUPDATE
        if unsafe { AddClipboardFormatListener(hwnd) } != 0 {
            self.clipboard_listener_installed
                .store(true, Ordering::Release);
        } else {
            t3k_warn!("AddClipboardFormatListener 注册失败");
        }

        // 3. 将共享 HotkeyManager 的后端零脑裂切换至真实 Win32HotkeyBackend 并保持全部 33 热键最新绑定
        let backend = Arc::new(Win32HotkeyBackend::new(
            hwnd,
            Arc::clone(&self.keyboard_hook),
        ));
        self.hotkey_switch.swap_backend(backend);
        if self.hotkeys.snapshot_all().is_empty() {
            self.register_thirty_three_global_hotkeys(&self.hotkeys);
        } else {
            for snap in self.hotkeys.snapshot_all() {
                if !snap.def.is_empty() || snap.registered {
                    let _ = self.hotkeys.rebind_hotkey(&snap.name, snap.def, true);
                }
            }
        }
        self.hotkeys.sync_policies_from_config(&self.config_store);
        runtime_inbound::sync_workflow_hotkeys_from_config(self);
        runtime_inbound::sync_gesture_and_hotcorner_from_config(self);
        for snap in self.hotkeys.snapshot_all() {
            if snap.registered
                || !snap.def.is_empty()
                || snap.name == "Toggle Spotlight"
                || snap.name.starts_with("Workflow: ")
            {
                t3k_info!(
                    "全局热键已注册: name={}, def={}, id={}, registered={}, hook={}",
                    snap.name,
                    snap.def.to_display_string(),
                    snap.id,
                    snap.registered,
                    snap.use_hook
                );
            }
        }
        t3k_info!("手势低级鼠标钩子已接入全局单一输入源");
        t3k_info!("手势轨迹覆盖层初始化成功");
        t3k_info!("手势引擎已启动: enabled={}", self.gesture_shared.is_enabled_atomic());
        t3k_info!("HotCornerEngine 已启动: enabled={}", self.gesture_shared.hot_corner_snapshot().enabled);
        flush_global_logger();

        // 4. 启动多客户端 CliControlPipeServer（严格不唤醒 SearchService）
        self.start_cli_control_pipe();

        // 5. 安装 1000Hz WH_KEYBOARD_LL / WH_MOUSE_LL 低级钩子与 DialogWin32Host
        self.install_win32_hooks();
        if let Some(dlg_mod) = self.dialog_module.read().ok().and_then(|g| g.clone()) {
            let reg_dlg = Arc::clone(&self.registry);
            let br_dlg = Arc::clone(&self.bridge);
            let sender: crate::dialog_win32_host::OverlayDialogEnvelopeSender = Arc::new(move |t, m, p| {
                if m == "showRibbon" && reg_dlg.resident_pid(ResidentRole::OverlayHost).is_none() {
                    let (r, b, t, m) = (Arc::clone(&reg_dlg), Arc::clone(&br_dlg), t.to_string(), m.to_string());
                    let _ = thread::Builder::new().name("t3k-dlg-ribbon-wake".into()).spawn(move || {
                        if r.ensure_resident(ResidentRole::OverlayHost, Some(b), None, true, monotonic_ms()).is_ok() {
                            let _ = r.send_resident_envelope(ResidentRole::OverlayHost, &HostEnvelope::cmd(&t, &m, p), OutboundPriority::ControlHigh);
                        }
                    });
                } else {
                    let _ = reg_dlg.send_resident_envelope(ResidentRole::OverlayHost, &HostEnvelope::cmd(t, m, p), OutboundPriority::ControlHigh);
                }
            });
            if let Ok(h) = crate::dialog_win32_host::DialogWin32HostHandle::start(dlg_mod, sender) {
                *self.dialog_win32_host.lock().unwrap_or_else(|p| p.into_inner()) = Some(h);
            }
        }

        // 6. 后台延迟非阻塞触发更新检测（遵循 airgap_mode / TOOLS3000_DISABLE_UPDATE_CHECK / checkUpdates）
        if let Some(upd) = self.update_service.read().ok().and_then(|g| g.clone()) {
            let coord_upd = Arc::clone(self);
            let _ = thread::Builder::new()
                .name("t3k-startup-update".into())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    if !coord_upd.shutting_down.load(Ordering::Acquire) {
                        let _ = upd.check_for_updates(false);
                        coord_upd.flush_persisted_config_now();
                    }
                });
        }

        self.compliance
            .record_audit("host.start", &self.namespace.prefix, "ok", "L0");
        Ok(())
    }

    pub fn set_update_service(&self, svc: Arc<t3k_update::UpdateService>) {
        *self.update_service.write().unwrap_or_else(|p| p.into_inner()) = Some(svc);
    }

    pub fn set_dialog_module(&self, module: Arc<t3k_dialog::DialogFeatureModule>) {
        *self.dialog_module.write().unwrap_or_else(|p| p.into_inner()) = Some(module);
    }

    pub fn set_search_module(&self, module: Arc<t3k_search::SearchFeatureModule>, sid: String, portable: bool) {
        *self.search_module.write().unwrap_or_else(|p| p.into_inner()) = Some((module, sid, portable));
    }

    fn sync_search_pipe_token(&self) {
        if let Some((m, sid, portable)) = self.search_module.read().ok().and_then(|g| g.clone()) {
            let tok = self.config_store.get_value("/search/pipeToken").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            m.configure_pipe_identity(sid, tok, portable);
        }
    }

    pub(crate) fn audio_bridge(&self) -> &Arc<crate::audio_bridge::RecordingAudioBridge> {
        &self.audio_bridge
    }

    pub fn sync_workflow_hotkeys_from_config(self: &Arc<Self>) {
        runtime_inbound::sync_workflow_hotkeys_from_config(self);
    }

    pub(crate) fn config_store(&self) -> &Arc<ConfigStore> {
        &self.config_store
    }

    pub(crate) fn hotkeys(&self) -> &Arc<HotkeyManager> {
        &self.hotkeys
    }

    pub(crate) fn bridge(&self) -> &Arc<MessageBridge> {
        &self.bridge
    }

    pub(crate) fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    pub(crate) fn namespace_prefix(&self) -> &str {
        &self.namespace.prefix
    }

    pub(crate) fn flush_persisted_config_now(&self) {
        if let Some(ref mgr) = self.persisted_config {
            let _ = mgr.flush();
        }
    }

    pub(crate) fn latest_cursor_pos(&self) -> Option<(i32, i32)> {
        *self.latest_cursor_xy.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn hot_corner_tracker_lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HotCornerRuntimeTracker> {
        self.hot_corner_tracker.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn cached_monitors_snapshot<F>(&self, fetch: F) -> Vec<MonitorRectInfo>
    where
        F: FnOnce() -> Vec<MonitorRectInfo>,
    {
        let now = monotonic_ms();
        {
            let guard = self.cached_monitors.lock().unwrap_or_else(|p| p.into_inner());
            if !guard.1.is_empty() && now.saturating_sub(guard.0) < 2000 {
                return guard.1.clone();
            }
        }
        let fresh = fetch();
        let mut guard = self.cached_monitors.lock().unwrap_or_else(|p| p.into_inner());
        *guard = (now, fresh.clone());
        fresh
    }

    pub(crate) fn cached_fg_context(&self) -> &Arc<Mutex<(usize, String, String)>> {
        &self.cached_fg_context
    }

    pub(crate) fn last_visual_rev(&self) -> &AtomicU64 {
        &self.last_visual_rev
    }

    pub(crate) fn capabilities(&self) -> &Arc<RuntimeCapabilitiesHub> {
        &self.capabilities
    }

    /// 获取与组合根共享的唯一 `HotkeyManager`。
    pub fn hotkey_manager(&self) -> Option<Arc<HotkeyManager>> {
        Some(Arc::clone(&self.hotkeys))
    }

    pub fn tray(&self) -> &Arc<TrayIconController> {
        &self.tray
    }

    pub fn clipboard_mgr(&self) -> &Arc<ClipboardManager> {
        &self.clipboard_mgr
    }

    pub fn kbd_remapper(&self) -> &Arc<KeyboardRemapperController> {
        &self.kbd_remapper
    }

    pub fn mouse_remapper(&self) -> &Arc<MouseRemapperController> {
        &self.mouse_remapper
    }

    pub fn text_expander_mgr(&self) -> &Arc<TextExpanderManager> {
        &self.text_expander_mgr
    }

    pub fn gesture_shared(&self) -> &Arc<GestureSharedState> {
        &self.gesture_shared
    }

    pub fn keycast_state(&self) -> &Arc<Mutex<KeycastStateMachine>> {
        &self.keycast_state
    }

    pub fn actions_bus(&self) -> &Arc<BuiltinCommandBus> {
        &self.actions_bus
    }

    pub fn compliance(&self) -> &Arc<ComplianceGuard> {
        &self.compliance
    }

    pub fn registry(&self) -> &Arc<ManagedChildRegistry> {
        &self.registry
    }

    pub fn ledger(&self) -> &Arc<OverlaySessionLedger> {
        &self.ledger
    }

    pub fn arbitrator(&self) -> &Arc<InputArbitrator> {
        &self.arbitrator
    }

    pub fn keyboard_hook(&self) -> &Arc<KeyboardHookEngine> {
        &self.keyboard_hook
    }

    pub fn mouse_hook(&self) -> &Arc<MouseHookEngine> {
        &self.mouse_hook
    }

    /// 将 `InputArbitrator` 10+10 固定槽位接通至真实 Rust 输入引擎与统计计数器。
    fn wire_input_arbitrator_slots(self: &Arc<Self>) {
        // 键盘槽 1 (Activity)：AtomicInputStats 按键统计
        let st_kbd = Arc::clone(&self.stats);
        self.arbitrator.set_keyboard_slot(
            KeyboardSlotKind::Activity,
            input_context_bits::SENSITIVE_PASSWORD_FIELD | input_context_bits::SESSION_LOCKED,
            Some(Arc::new(move |ev| {
                if !ev.is_key_up {
                    st_kbd.record_key_down(ev.vk_code as usize);
                }
                false
            })),
        );

        // 键盘槽 3 (LowLevel)：t3k-remapper 键盘映射分发 + 真实 SendInput/宏/程序注入执行
        let remap_kbd = Arc::clone(&self.kbd_remapper);
        let bus_kbd = Arc::clone(&self.actions_bus);
        let br_kbd = Arc::clone(&self.bridge);
        self.arbitrator.set_keyboard_slot(
            KeyboardSlotKind::LowLevel,
            input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK,
            Some(Arc::new(move |ev| {
                if ev.extra_info == TAG_REMAPPER_OUTPUT || ev.extra_info == TAG_INTERNAL_KB {
                    return false;
                }
                let dec = remap_kbd.handle_hook_key(
                    ev.vk_code,
                    !ev.is_key_up,
                    ev.live_logical_mod_mask,
                    ev.is_injected,
                    ev.extra_info,
                    None,
                );
                if dec.consumed && !dec.commands.is_empty() {
                    input_exec::execute_keyboard_commands(dec.commands, &bus_kbd, &br_kbd);
                }
                dec.consumed
            })),
        );

        // 键盘槽 9 (TextExpander)：共享 TextExpanderManager 模板展开注入 + Keycast P3 胶囊推送
        let te_mgr = Arc::clone(&self.text_expander_mgr);
        let te_matcher = Arc::clone(&self.text_expander_matcher);
        let kc_arc = Arc::clone(&self.keycast_state);
        let fg_kc = Arc::clone(&self.cached_fg_context);
        let arb_te = Arc::clone(&self.arbitrator);
        let reg_te = Arc::clone(&self.registry);
        let br_te = Arc::clone(&self.bridge);
        let cfg_te = Arc::clone(&self.config_store);
        self.arbitrator.set_keyboard_slot(
            KeyboardSlotKind::TextExpander,
            input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK
                | input_context_bits::CAPTURE_OVERLAY
                | input_context_bits::SCROLL_OVERLAY,
            Some(Arc::new(move |ev| {
                if ev.is_key_up
                    || ev.vk_code == 0
                    || ev.extra_info == TAG_INTERNAL_TEXT_EXPANDER
                    || ev.extra_info == TAG_INTERNAL_KB
                {
                    return false;
                }

                let fg_exe = fg_kc
                    .lock()
                    .map(|g| g.1.clone())
                    .unwrap_or_default();
                let ctx_bits = arb_te.context_bits();

                // 1. Keycast 胶囊回显（受 SENSITIVE_PASSWORD_FIELD 与 filter_mode 严格过滤）
                let combo = input_exec::format_keycast_combo_from_vk(
                    ev.vk_code,
                    ev.live_logical_mod_mask,
                );
                let kc_ev = KeycastKeyEvent::from_combo_str(&combo);
                let is_sensitive = (ctx_bits & input_context_bits::SENSITIVE_PASSWORD_FIELD) != 0;
                let kc_fg = KeycastForegroundContext {
                    process_name: fg_exe.clone(),
                    capture_overlay_visible: (ctx_bits & input_context_bits::CAPTURE_OVERLAY) != 0,
                    ..Default::default()
                };
                let kc_dispatch = if !is_sensitive && let Ok(mut kc) = kc_arc.lock() {
                    if kc.settings().enabled {
                        let out = kc.push_key(&kc_ev, ev.now_tick_ms, &kc_fg);
                        match out {
                            PushKeyOutcome::Repeated { .. }
                            | PushKeyOutcome::AppendedToRow { .. }
                            | PushKeyOutcome::StartedNewRow { .. } => {
                                Some(matches!(out, PushKeyOutcome::Repeated { .. }))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(is_repeat) = kc_dispatch {
                    let payload = json!({
                        "combo": combo,
                        "tokens": kc_ev.tokens,
                        "vk": ev.vk_code,
                        "isRepeat": is_repeat,
                        "timestampMs": ev.now_tick_ms,
                        "processName": fg_exe,
                    });
                    let env = HostEnvelope::cmd("keycast", "pushKey", payload);
                    if !reg_te.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &env,
                        OutboundPriority::Normal,
                    ) {
                        let reg_bg = Arc::clone(&reg_te);
                        let br_bg = Arc::clone(&br_te);
                        let ts = ev.now_tick_ms;
                        let _ = thread::Builder::new().name("t3k-kc-wake".into()).spawn(move || {
                            if reg_bg
                                .ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, true, ts)
                                .is_ok()
                            {
                                let _ = reg_bg.send_resident_envelope(
                                    ResidentRole::OverlayHost,
                                    &env,
                                    OutboundPriority::Normal,
                                );
                            }
                        });
                    }
                }

                // 2. TextExpander 实时匹配与 SendInput 替换注入
                let mut te_settings = te_mgr.get_settings();
                if let Some(cfg_enabled) = cfg_te
                    .get_value("/textExpander/enabled")
                    .and_then(|v| v.as_bool())
                {
                    te_settings.enabled = cfg_enabled;
                }
                if !te_settings.enabled {
                    return false;
                }
                let rules = te_mgr.list_rules();
                let fp = input_exec::text_expander_rules_fingerprint(&rules);
                if let Ok(mut guard) = te_matcher.lock() {
                    if guard.0 != fp {
                        guard.1.set_rules(rules);
                        guard.0 = fp;
                    }
                    if ev.vk_code == VK_BACK {
                        guard.1.backspace();
                        return false;
                    }
                    if let Some(ch) = input_exec::vk_to_typed_char(
                        ev.vk_code,
                        ev.scan_code,
                        ev.live_logical_mod_mask,
                    ) && let Some(hit) = guard.1.push_char_with_policy(ch, &fg_exe, &te_settings)
                    {
                        let script_res = evaluate_rule_expansion(
                            &hit.rule,
                            &hit.matched_text,
                            &hit.captures,
                            "",
                            input_exec::current_local_datetime(),
                            "zh-CN",
                            None,
                        );
                        if !script_res.success {
                            return false;
                        }
                        let mut expanded = ExpandedOutput {
                            text: script_res.output,
                            move_left_steps: script_res.move_left_steps,
                        };
                        apply_delimiter_retention(&mut expanded, &hit);
                        // 消费当前触发键以避免与目标窗队列竞态，退格次数减去未被投递的那 1 键
                        let backspaces = hit.erase_count.saturating_sub(1);
                        let text = expanded.text;
                        let left_steps = expanded.move_left_steps;
                        thread::spawn(move || {
                            input_exec::execute_text_expansion_injection(
                                backspaces, &text, left_steps,
                            );
                        });
                        return true;
                    }
                }
                false
            })),
        );

        // 鼠标槽 5 (MouseRemap)：共享 MouseRemapperController + 真实鼠标/键鼠/程序执行
        let m_remap = Arc::clone(&self.mouse_remapper);
        let fg_ms = Arc::clone(&self.cached_fg_context);
        let bus_ms = Arc::clone(&self.actions_bus);
        let br_ms = Arc::clone(&self.bridge);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::MouseRemap,
            input_context_bits::DEFAULT_MOUSE_BYPASS_MASK,
            Some(Arc::new(move |ev| {
                if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
                    return false;
                }
                let (_, fg_exe, _) = fg_ms
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| (0, String::new(), String::new()));
                let dec = m_remap.on_mouse_message(
                    ev.msg,
                    ev.mouse_data,
                    &MouseRemapContext {
                        now_ms: u64::from(ev.timestamp_ms),
                        foreground_process: fg_exe,
                        ..Default::default()
                    },
                );
                let consume = dec.consume_event;
                input_exec::execute_mouse_remap_decision(dec, &bus_ms, &br_ms);
                consume
            })),
        );

        // 鼠标槽 7 (Gesture)：共享 GestureSharedState 触发阈值/轨迹推送到 P3 + 识别动作执行
        let g_shared = Arc::clone(&self.gesture_shared);
        let g_rec = Arc::clone(&self.gesture_recognizer);
        let g_sess = Arc::clone(&self.gesture_session);
        let fg_g = Arc::clone(&self.cached_fg_context);
        let reg_g = Arc::clone(&self.registry);
        let br_g = Arc::clone(&self.bridge);
        let bus_g = Arc::clone(&self.actions_bus);
        let hk_self = Arc::clone(self);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::Gesture,
            input_context_bits::DEFAULT_MOUSE_BYPASS_MASK
                | input_context_bits::CAPTURE_OVERLAY
                | input_context_bits::SCROLL_OVERLAY,
            Some(Arc::new(move |ev| {
                if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
                    return false;
                }
                hk_self.gesture_packet_count.fetch_add(1, Ordering::Relaxed);
                if !g_shared.is_enabled_atomic() || g_shared.is_effectively_paused(monotonic_epoch_ms()) {
                    return false;
                }
                let settings = g_shared.settings_snapshot();
                let ev_kind = input_exec::win32_msg_to_gesture_event(ev.msg, ev.mouse_data);
                let (hwnd, fg_exe, fg_cls) = fg_g
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| (0, String::new(), String::new()));

                // 左键首击中断正在进行的手势：强制自愈并放行左键点击
                if ev.msg == 0x0201 {
                    let interrupted = if let Ok(mut sess) = g_sess.lock()
                        && sess.active_trigger.is_some()
                    {
                        sess.active_trigger = None;
                        sess.trail_started = false;
                        sess.profile_name = None;
                        true
                    } else {
                        false
                    };
                    if interrupted {
                        if let Ok(mut rec) = g_rec.lock() {
                            rec.reset();
                        }
                        let _ = reg_g.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &HostEnvelope::cmd("gesture", "trailCancel", json!({})),
                            OutboundPriority::ControlHigh,
                        );
                        t3k_info!("手势追踪已取消: 左键首击打断并还原为普通点击");
                    }
                    return false;
                }

                if let Some(down_kind) = ev_kind
                    && input_exec::is_gesture_trigger_down(down_kind, settings.trigger_mode)
                {
                    if g_shared.reinject_guard().is_button_tripped(down_kind) {
                        return false;
                    }
                    let scope_ctx = WindowScopeContext {
                        hwnd,
                        process_name: fg_exe.clone(),
                        class_name: fg_cls,
                        ..Default::default()
                    };
                    let Some(profile_name) = g_shared.scope_engine().evaluate(&scope_ctx) else {
                        return false;
                    };
                    let profile_opt = (!profile_name.is_empty()).then_some(profile_name);
                    if let Ok(mut sess) = g_sess.lock() {
                        sess.active_trigger = Some(down_kind);
                        sess.start_x = ev.x;
                        sess.start_y = ev.y;
                        sess.trail_started = false;
                        sess.trail_epoch = sess.trail_epoch.saturating_add(1).max(1);
                        sess.last_trail_ms = u64::from(ev.timestamp_ms);
                        sess.profile_name = profile_opt;
                    }
                    if let Ok(mut rec) = g_rec.lock() {
                        let rcfg = RecognizerConfig {
                            min_segment_distance: settings.min_segment_distance.max(6),
                            enable_scribble_cancel: settings.enable_scribble_cancel,
                            ..Default::default()
                        };
                        rec.set_config(rcfg);
                        rec.reset();
                        rec.add_point(ev.x, ev.y);
                    }
                    return true;
                }

                let mut active_down = None;
                let mut should_send_begin = false;
                let mut should_send_point = false;
                let mut start_pt = (0, 0);
                let mut cur_epoch = 0u64;
                let mut cur_profile: Option<String> = None;
                let mut release_info: Option<(bool, Option<String>)> = None;

                if let Ok(mut sess) = g_sess.lock()
                    && let Some(down) = sess.active_trigger
                {
                    active_down = Some(down);
                    cur_epoch = sess.trail_epoch;
                    cur_profile = sess.profile_name.clone();
                    if ev.msg == 0x0200 {
                        let dx = (ev.x - sess.start_x) as f64;
                        let dy = (ev.y - sess.start_y) as f64;
                        let threshold = f64::from(settings.min_segment_distance.max(6));
                        if !sess.trail_started && dx.hypot(dy) >= threshold {
                            sess.trail_started = true;
                            should_send_begin = true;
                            start_pt = (sess.start_x, sess.start_y);
                        } else if sess.trail_started
                            && u64::from(ev.timestamp_ms).saturating_sub(sess.last_trail_ms) >= 8
                        {
                            sess.last_trail_ms = u64::from(ev.timestamp_ms);
                            should_send_point = true;
                        }
                    } else if let Some(up_kind) = ev_kind
                        && input_exec::is_matching_gesture_up(down, up_kind)
                    {
                        let started = sess.trail_started;
                        let prof = sess.profile_name.take();
                        sess.active_trigger = None;
                        sess.trail_started = false;
                        release_info = Some((started, prof));
                    }
                }

                if active_down.is_none() {
                    return false;
                }

                let trigger_vk: u16 = match active_down {
                    Some(MouseEventType::RightDown) => 0x02,  // VK_RBUTTON
                    Some(MouseEventType::MiddleDown) => 0x04, // VK_MBUTTON
                    Some(MouseEventType::X1Down) => 0x05,     // VK_XBUTTON1
                    Some(MouseEventType::X2Down) => 0x06,     // VK_XBUTTON2
                    _ => 0x02,
                };

                if should_send_begin {
                    t3k_info!("手势追踪开始: x={}, y={}", start_pt.0, start_pt.1);
                }
                let mut live_code = String::new();
                let mut live_hud = String::new();
                let mut live_cancelled = false;
                if (ev.msg == 0x0200 || should_send_begin)
                    && let Ok(mut rec) = g_rec.lock()
                {
                    rec.add_point(ev.x, ev.y);
                    if should_send_begin || should_send_point {
                        live_cancelled = rec.is_scribble_canceled();
                        let dirs = rec.current_directions_simplified();
                        if !dirs.is_empty() {
                            live_code = t3k_gesture::directions_to_code(&dirs);
                            if !live_cancelled
                                && let Some(act) = g_shared.resolve_action(cur_profile.as_deref(), &live_code)
                            {
                                live_hud = if !act.description.trim().is_empty() {
                                    act.description.trim().to_string()
                                } else {
                                    act.name.trim().to_string()
                                };
                            }
                        }
                    }
                }
                if should_send_begin && settings.show_trail {
                    let env = HostEnvelope::cmd(
                        "gesture",
                        "trailBegin",
                        json!({
                            "epoch": cur_epoch,
                            "points": [[start_pt.0, start_pt.1], [ev.x, ev.y]],
                            "code": live_code,
                            "hudLabel": live_hud,
                            "triggerVk": trigger_vk,
                            "showTrail": true,
                        }),
                    );
                    if !reg_g.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &env,
                        OutboundPriority::Normal,
                    ) {
                        let reg_bg = Arc::clone(&reg_g);
                        let br_bg = Arc::clone(&br_g);
                        let sess_bg = Arc::clone(&g_sess);
                        let rec_bg = Arc::clone(&g_rec);
                        let ts = u64::from(ev.timestamp_ms);
                        let _ = thread::Builder::new().name("t3k-gest-wake".into()).spawn(move || {
                            if reg_bg
                                .ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, true, ts)
                                .is_ok()
                            {
                                // 代际守卫：仅当同一笔手势仍处于按住绘制中才补发全量点位，严禁向已松开的手势迟发孤儿 trailBegin！
                                let still_active = sess_bg.lock().ok().is_some_and(|s| {
                                    s.trail_epoch == cur_epoch
                                        && s.active_trigger.is_some()
                                        && s.trail_started
                                });
                                if still_active {
                                    let pts_json: Vec<serde_json::Value> = rec_bg
                                        .lock()
                                        .ok()
                                        .map(|r| {
                                            r.points()
                                                .iter()
                                                .map(|p| json!([p.x, p.y]))
                                                .collect()
                                        })
                                        .unwrap_or_else(|| vec![json!([start_pt.0, start_pt.1])]);
                                    let replay = HostEnvelope::cmd(
                                        "gesture",
                                        "trailBegin",
                                        json!({
                                            "epoch": cur_epoch,
                                            "points": pts_json,
                                            "code": "",
                                            "hudLabel": "",
                                            "triggerVk": trigger_vk,
                                            "showTrail": true,
                                        }),
                                    );
                                    let _ = reg_bg.send_resident_envelope(
                                        ResidentRole::OverlayHost,
                                        &replay,
                                        OutboundPriority::Normal,
                                    );
                                }
                            }
                        });
                    }
                }
                if should_send_point && settings.show_trail {
                    let _ = reg_g.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd(
                            "gesture",
                            "trailPoint",
                            json!({
                                "epoch": cur_epoch,
                                "points": [[ev.x, ev.y]],
                                "code": live_code,
                                "hudLabel": live_hud,
                                "cancelled": live_cancelled,
                            }),
                        ),
                        OutboundPriority::Normal,
                    );
                }

                if let Some((trail_started, prof_opt)) = release_info {
                    if !trail_started {
                        if let Ok(mut rec) = g_rec.lock() {
                            rec.reset();
                        }
                        if let Some(down) = active_down {
                            thread::spawn(move || input_exec::reinject_gesture_trigger_click(down));
                        }
                        return true;
                    }
                    let finalized = if let Ok(mut rec) = g_rec.lock() {
                        let res = rec.finalize();
                        rec.reset();
                        res
                    } else {
                        None
                    };
                    if let Some(res) = finalized
                        && !g_shared.consume_ignore_next()
                    {
                        let prof_str = prof_opt.as_deref().unwrap_or("default");
                        let action_opt = g_shared.resolve_action(prof_opt.as_deref(), &res.code);
                        let hud_label = action_opt
                            .as_ref()
                            .map(|a| {
                                if !a.description.trim().is_empty() {
                                    a.description.trim().to_string()
                                } else {
                                    a.name.trim().to_string()
                                }
                            })
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| res.code.clone());
                        t3k_info!(
                            "手势识别成功: code={}, profile={}, overlayPoints={}",
                            res.code,
                            prof_str,
                            res.raw_points.len()
                        );
                        let _ = reg_g.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &HostEnvelope::cmd(
                                "gesture",
                                "trailEnd",
                                json!({
                                    "epoch": cur_epoch,
                                    "code": res.code,
                                    "hudLabel": hud_label,
                                    "cancelled": false,
                                }),
                            ),
                            OutboundPriority::ControlHigh,
                        );
                        if let Some(action) = action_opt {
                            let hk_cb = Arc::clone(&hk_self);
                            input_exec::execute_gesture_action(
                                action,
                                &bus_g,
                                &br_g,
                                move |hk_name| {
                                    hk_cb.dispatch_named_hotkey_action(hk_name);
                                },
                            );
                        }
                    } else {
                        let _ = reg_g.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &HostEnvelope::cmd(
                                "gesture",
                                "trailEnd",
                                json!({
                                    "epoch": cur_epoch,
                                    "code": "",
                                    "hudLabel": "",
                                    "cancelled": true,
                                }),
                            ),
                            OutboundPriority::ControlHigh,
                        );
                    }
                    return true;
                }
                ev.msg == 0x0200
            })),
        );

        let st_mouse = Arc::clone(&self.stats);
        let c_act = Arc::clone(self);
        let last_hc_eval_ms = AtomicU64::new(0);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::MouseActivity,
            input_context_bits::SENSITIVE_PASSWORD_FIELD | input_context_bits::SESSION_LOCKED,
            Some(Arc::new(move |ev| {
                c_act.gesture_packet_count.fetch_add(1, Ordering::Relaxed);
                match ev.msg {
                    0x0201 => st_mouse.record_left_click(),
                    0x0204 => st_mouse.record_right_click(),
                    0x020A | 0x020E => st_mouse.record_scroll(),
                    0x0200 => {
                        st_mouse.record_mouse_distance(1.0);
                        if let Ok(mut pt) = c_act.latest_cursor_xy.try_lock() {
                            *pt = Some((ev.x, ev.y));
                        }
                        let ts = u64::from(ev.timestamp_ms);
                        let prev = last_hc_eval_ms.load(Ordering::Relaxed);
                        if ts.saturating_sub(prev) >= 35
                            && last_hc_eval_ms
                                .compare_exchange(prev, ts, Ordering::AcqRel, Ordering::Relaxed)
                                .is_ok()
                        {
                            runtime_inbound::poll_hot_corner_hover_tick(&c_act);
                        }
                    }
                    _ => {}
                }
                false
            })),
        );

        // 鼠标槽 1 (SelectionTranslate)：零剪贴板污染拖拽/双击选区浮标触发（已拆入 runtime_inbound::selection_translate）
        runtime_inbound::wire_selection_translate_slot(self);
    }

    /// 注册全部 **33 个具名全局热键**，并绑定实时域调度回调。
    fn register_thirty_three_global_hotkeys(self: &Arc<Self>, hk_mgr: &HotkeyManager) {
        for spec in &NAMED_GLOBAL_HOTKEY_CATALOG {
            let cfg_ptr = format!("/hotkeys/{}", spec.name);
            let configured = self
                .config_store
                .get_value(&cfg_ptr)
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| spec.default_shortcut.to_string());
            let def = if configured.trim().is_empty() {
                HotkeyDef::default()
            } else {
                HotkeyDef::from_str_def(&configured).unwrap_or_default()
            };

            let coord = Arc::clone(self);
            let hk_name = spec.name;
            let cb: HookHotkeyCallback = Arc::new(move || {
                coord.dispatch_named_hotkey_action(hk_name);
            });
            hk_mgr.register_hotkey(spec.name, def, cb, spec.prefer_hook, false);
        }
    }

    /// 33 个全局热键 + 动态工作流热键触发路由（严格按 P2/P3/P5 隔离域分发）。
    pub fn dispatch_named_hotkey_action(self: &Arc<Self>, name: &str) {
        runtime_inbound::dispatch_named_hotkey_action(self, name);
    }

    pub fn sync_hotkeys_from_config(&self) {
        if let Some(hk) = self.hotkey_manager() {
            hk.sync_policies_from_config(&self.config_store);
        }
    }

    /// 响应 `WM_CLIPBOARDUPDATE`：经唯一 `ScopedClipboardSession` 读取并遵守 Bit 13 / DLP 策略入库。
    pub fn handle_clipboard_update(&self) {
        if self
            .compliance
            .should_suppress_clipboard_capture(&self.arbitrator, &self.config_store)
        {
            return;
        }
        let seq = unsafe { GetClipboardSequenceNumber() };
        if !matches!(
            self.clipboard_mgr
                .evaluate_clipboard_update(seq, monotonic_ms()),
            DebounceDecision::Accept
        ) {
            return;
        }

        let hwnd_raw = self.bound_hwnd.load(Ordering::Acquire) as usize;
        let mut session = ScopedClipboardSession::new_win32();
        if !session.open(hwnd_raw, 3, 15, None) {
            return;
        }

        // 优先采集文件路径（并经 safe_path 云占位符守卫）；其次采集 Unicode 文本与 HTML/RTF 旁路格式
        if let Some(paths) = read_clipboard_drop_paths_locked() {
            drop(session);
            let _ = self.clipboard_mgr.ingest_files(&paths, "");
            return;
        }
        if let Some(text) = read_clipboard_unicode_text_locked() {
            let html = if self.cf_html_id != 0 {
                read_clipboard_bytes_locked(self.cf_html_id)
            } else {
                None
            };
            let rtf = if self.cf_rtf_id != 0 {
                read_clipboard_bytes_locked(self.cf_rtf_id)
            } else {
                None
            };
            drop(session);
            let _ = self
                .clipboard_mgr
                .ingest_text(&text, "", html.as_deref(), rtf.as_deref());
        }
    }

    /// 处理托盘与 `TaskbarCreated` 消息。
    pub fn handle_tray_window_message(
        self: &Arc<Self>,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> bool {
        let ev = self
            .tray
            .handle_window_message(msg, wparam, lparam, monotonic_ms(), 500);
        match ev {
            TrayWindowEvent::Ignored => false,
            TrayWindowEvent::TaskbarRecreated { .. } => true,
            TrayWindowEvent::Click(outcome) => {
                use t3k_tray::TrayClickOutcome;
                match outcome {
                    TrayClickOutcome::OpenSettings => {
                        let _ = self.registry.ensure_resident(
                            ResidentRole::GpuiHost,
                            Some(Arc::clone(&self.bridge)),
                            None,
                            false,
                            monotonic_ms(),
                        );
                        let _ = self.registry.send_resident_envelope(
                            ResidentRole::GpuiHost,
                            &HostEnvelope::cmd("settings", "show", json!({})),
                            t3k_ipc::OutboundPriority::ControlHigh,
                        );
                    }
                    TrayClickOutcome::TriggerQuickFeature(plan) => {
                        let coord = Arc::clone(self);
                        let _ = self.tray.dispatch_quick_feature_async(plan.feature, move |f| {
                            let action = match f {
                                TrayLeftClickFeature::Clipboard => "clipboard",
                                TrayLeftClickFeature::Search => "search",
                                TrayLeftClickFeature::Screenshot => "screenshot",
                                TrayLeftClickFeature::Recording => "recording",
                                TrayLeftClickFeature::Ocr => "ocr",
                                TrayLeftClickFeature::PinPaste => "pin_paste",
                                TrayLeftClickFeature::Translate => "translate",
                                TrayLeftClickFeature::PauseGesture => "pauseGesture",
                            };
                            let _ = crate::clipboard_ui_bridge::execute_tray_or_panel_action(
                                &coord,
                                action,
                                &json!({ "source": "trayLeftClick" }),
                            );
                        });
                    }
                    TrayClickOutcome::OpenContextMenu { requested_pt } => {
                        let _ = self.registry.ensure_resident(
                            ResidentRole::GpuiHost,
                            Some(Arc::clone(&self.bridge)),
                            None,
                            false,
                            monotonic_ms(),
                        );
                        let (anchor_x, anchor_y) = requested_pt
                            .map(|pt| (pt.x, pt.y))
                            .unwrap_or((0, 0));
                        let anchor_payload =
                            crate::clipboard_ui_bridge::build_tray_anchor_payload(anchor_x, anchor_y);
                        let _ = self.registry.send_resident_envelope(
                            ResidentRole::GpuiHost,
                            &HostEnvelope::cmd("tray", "toggle", anchor_payload),
                            t3k_ipc::OutboundPriority::ControlHigh,
                        );
                    }
                    TrayClickOutcome::RefreshTheme => {
                        self.publish_visual_snapshot_and_broadcast();
                    }
                    TrayClickOutcome::HideTrayCardOnly => {
                        let _ = self.registry.send_resident_envelope(
                            ResidentRole::GpuiHost,
                            &HostEnvelope::cmd("tray", "hide", json!({})),
                            t3k_ipc::OutboundPriority::Normal,
                        );
                    }
                    TrayClickOutcome::None => {}
                }
                true
            }
        }
    }

    /// 刷新 `RuntimeCapabilitiesHub` 与视觉主题快照，并向活跃 P2/P3 推送 `theme:snapshotChanged` / `capabilities:changed`。
    pub fn publish_visual_snapshot_and_broadcast(&self) {
        runtime_inbound::publish_visual_snapshot_and_broadcast(self);
    }

    /// 同步 `/spotlight`（含 `doubleCtrlMode`）与 `/screenAnnotator` 配置至活跃 P3 `OverlayHost`。
    pub fn sync_overlay_tool_settings_from_config(&self) {
        runtime_inbound::sync_overlay_tool_settings_from_config(self);
    }

    /// 轮询前景敏感密码区（更新 Bit 13）、前景应用缓存及客户端 QuickSwitch 共享内存状态位（约 240ms 节流）；
    /// 同时每 80ms 驱动一次 `poll_hot_corner_hover_tick` 以保证 `SetCursorPos` 触发角 `< 100ms` 响应。
    pub fn poll_foreground_input_guards(&self) {
        static LAST_FG_GUARD_MS: AtomicU64 = AtomicU64::new(0);
        let now = monotonic_ms();
        let prev = LAST_FG_GUARD_MS.load(Ordering::Relaxed);
        if prev == 0 || now.saturating_sub(prev) >= 240 {
            LAST_FG_GUARD_MS.store(now, Ordering::Relaxed);
            let _ = self
                .compliance
                .poll_foreground_sensitive_guard(&self.arbitrator, false);
            let _ = self.arbitrator.pull_coherence_client_bits();
            let (hwnd, exe, cls) = input_exec::probe_foreground_window_info();
            if let Ok(mut guard) = self.cached_fg_context.try_lock() {
                *guard = (hwnd as usize, exe.clone(), cls);
            }
            if !exe.is_empty() {
                self.kbd_remapper.update_foreground_process(&exe);
                self.mouse_remapper.update_foreground_process(&exe);
                let _ = self.hotkeys.update_foreground_process(&exe);
            }
        }
        runtime_inbound::poll_hot_corner_hover_tick(self);
    }

    /// 处理常驻域 P2/P3 通过双工管道主动推送的 `event` / `cmd` / `rpc`。
    pub fn handle_resident_inbound(self: &Arc<Self>, role: ResidentRole, env: &HostEnvelope) {
        runtime_inbound::handle_resident_inbound(self, role, env);
    }

    fn on_resident_spawned(self: &Arc<Self>, role: ResidentRole, pid: u32) {
        if role != ResidentRole::OverlayHost || self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        let Some((cloned_pid, raw_h)) = self
            .registry
            .clone_resident_process_handle(ResidentRole::OverlayHost)
        else {
            return;
        };
        if cloned_pid != pid {
            unsafe {
                let _ = CloseHandle(HANDLE(raw_h as *mut c_void));
            }
            return;
        }
        self.sync_overlay_tool_settings_from_config();
        let watcher_gen = self.overlay_watcher_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let coord = Arc::clone(self);
        let _ = thread::Builder::new()
            .name(format!("t3k-p3-exit-watch-{pid}"))
            .spawn(move || {
                let h = HANDLE(raw_h as *mut c_void);
                loop {
                    if coord.shutting_down.load(Ordering::Acquire)
                        || coord.overlay_watcher_gen.load(Ordering::Acquire) != watcher_gen
                    {
                        break;
                    }
                    let w = unsafe { WaitForSingleObject(h, 500) };
                    if w == WAIT_OBJECT_0 {
                        coord.registry.reap_pid(pid);
                        if !coord.shutting_down.load(Ordering::Acquire)
                            && coord.overlay_watcher_gen.load(Ordering::Acquire) == watcher_gen
                            && coord
                                .registry
                                .resident_pid(ResidentRole::OverlayHost)
                                .is_none_or(|cur| cur == pid)
                        {
                            let _ = coord.handle_overlay_unexpected_exit(monotonic_ms());
                        }
                        break;
                    }
                }
                unsafe {
                    let _ = CloseHandle(h);
                }
            });
    }

    /// P3 `Tools3000_Overlay.exe` 异常退出处置闭环：
    /// 1. 立即复位瞬态模态上下文位（防卡键，保留贴图与非瞬态位）；
    /// 2. 通过 `ManagedChildRegistry` 判定是否需立即绕过闲置延迟重拉 P3；
    /// 3. 若存在活跃贴图/置顶/录屏指示窗，立即重拉 `Tools3000_Overlay.exe`（双工 `_c2h`/`_h2c` 管道接线）
    ///    并下发 `overlay.restoreLedger` 指令实现 0 磁盘解码 50ms 原地重建，同时重播视觉/能力快照。
    pub fn handle_overlay_unexpected_exit(self: &Arc<Self>, now_ms: u64) -> Option<u32> {
        const TRANSIENT_OVERLAY_BITS: u64 = input_context_bits::CAPTURE_FREEZE
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY
            | input_context_bits::ANNOTATOR
            | input_context_bits::RECORDING
            | input_context_bits::WINDOW_PICKER_MODAL
            | input_context_bits::QUICK_SWITCH_ACTIVE
            | input_context_bits::QUICK_SWITCH_SEARCH_LOCKED;
        self.arbitrator.set_context_bit(TRANSIENT_OVERLAY_BITS, false);
        super::pin_ledger_bridge::sync_capture_modal_suspended_on_host_thread(self, false);

        let action = self.registry.on_resident_unexpected_exit(
            ResidentRole::OverlayHost,
            self.ledger.should_fast_relaunch_overlay(),
            now_ms,
        );
        let ResidentExitAction::ImmediateRebuildRequired { .. } = action else {
            return None;
        };

        let new_pid = match self.registry.ensure_resident(
            ResidentRole::OverlayHost,
            Some(Arc::clone(&self.bridge)),
            None,
            true,
            now_ms,
        ) {
            Ok(pid) => pid,
            Err(err) => {
                t3k_error!("P3 Overlay 异常退出后立即重建失败: {err}");
                return None;
            }
        };

        let restore_env = self.ledger.build_restore_ledger_envelope();
        let _ = self.registry.send_resident_envelope(
            ResidentRole::OverlayHost,
            &restore_env,
            t3k_ipc::OutboundPriority::ControlHigh,
        );
        let vis_snap = self.capabilities.visual_theme_snapshot();
        let _ = self.registry.send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("ui", "theme:snapshotChanged", vis_snap.to_json()),
            t3k_ipc::OutboundPriority::ControlHigh,
        );
        let _ = self.registry.send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("ui", "capabilities:changed", vis_snap.capabilities.to_json()),
            t3k_ipc::OutboundPriority::Normal,
        );
        self.sync_overlay_tool_settings_from_config();
        self.compliance.record_audit(
            "overlay.crash_rebuild",
            "Tools3000_Overlay.exe",
            "rebuilt",
            "L0",
        );
        Some(new_pid)
    }

    fn start_cli_control_pipe(&self) {
        let Ok(names) = CliControlPipeNames::for_current_session(&self.namespace, true) else {
            return;
        };
        let bridge = Arc::clone(&self.bridge);
        let compliance = Arc::clone(&self.compliance);
        let config_store = Arc::clone(&self.config_store);
        let handler = Arc::new(move |raw: &[u8]| -> Vec<u8> {
            super::compliance_guard::handle_cli_pipe_request_bytes(
                &bridge,
                &compliance,
                &config_store,
                raw,
            )
        });

        match CliControlPipeServer::start(names, FrameLimit::Ui32MiB, handler) {
            Ok(srv) => {
                *self.cli_pipe_server.lock().unwrap_or_else(|p| p.into_inner()) = Some(srv);
            }
            Err(err) => {
                t3k_warn!("启动 CliControlPipeServer 失败: {err}");
            }
        }
    }

    fn install_win32_hooks(&self) {
        {
            let mut slot = live_hook_slot().lock().unwrap_or_else(|p| p.into_inner());
            *slot = Some(LiveHookDispatchTarget {
                keyboard: Arc::clone(&self.keyboard_hook),
                mouse: Arc::clone(&self.mouse_hook),
            });
        }

        let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }.ok();
        let hinst = hmod.map(|m| HINSTANCE(m.0));

        if let Ok(hk_kb) =
            unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hinst, 0) }
        {
            self.kb_hhook.store(hk_kb.0 as isize, Ordering::Release);
        } else {
            t3k_error!("安装 WH_KEYBOARD_LL 低级钩子失败");
        }

        if let Ok(hk_ms) =
            unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), hinst, 0) }
        {
            self.mouse_hhook.store(hk_ms.0 as isize, Ordering::Release);
        } else {
            t3k_error!("安装 WH_MOUSE_LL 低级钩子失败");
        }
    }

    fn uninstall_win32_hooks(&self) {
        let kb = self.kb_hhook.swap(0, Ordering::AcqRel);
        if kb != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(kb as *mut c_void));
            }
        }
        let ms = self.mouse_hhook.swap(0, Ordering::AcqRel);
        if ms != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(ms as *mut c_void));
            }
        }
        if let Ok(mut slot) = live_hook_slot().lock() {
            *slot = None;
        }
    }

    /// 退出 / `0x280` 关机刷盘：脱钩、恢复全部托盘最小化外部窗、刷清磁盘配置与统计、停止子域（严守 `DEMAND_START`）。
    pub fn shutdown_and_flush(&self, is_os_shutdown: bool) {
        self.shutting_down.store(true, Ordering::Release);
        self.overlay_watcher_gen.fetch_add(1, Ordering::AcqRel);
        self.uninstall_win32_hooks();

        if self.clipboard_listener_installed.swap(false, Ordering::AcqRel) {
            let raw_hwnd = self.bound_hwnd.load(Ordering::Acquire);
            if raw_hwnd != 0 {
                unsafe {
                    let _ = RemoveClipboardFormatListener(HWND(raw_hwnd as *mut c_void));
                }
            }
        }

        if is_os_shutdown {
            self.tray.fast_destroy_for_os_shutdown();
        } else {
            self.tray.destroy();
        }

        let _ = self.ledger.restore_all_tray_minimized_hwnds();
        self.ledger.force_flush_mirror(monotonic_ms());

        if let Some(ref cfg) = self.persisted_config {
            cfg.shutdown();
        }
        self.persist_input_stats_best_effort();

        if let Some(h) = self.dialog_win32_host.lock().unwrap_or_else(|p| p.into_inner()).take() {
            h.stop();
        }
        self.audio_bridge.stop();
        self.app_volume.shutdown();
        if let Some(srv) = self
            .cli_pipe_server
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            srv.stop();
        }
        let packets = self.gesture_packet_count.load(Ordering::Acquire);
        t3k_info!(
            "GestureDispatchWorker: 异步手势输入分发工作线程已安全停止, 累计处理包数={}",
            packets
        );
        self.registry.shutdown_all();
        self.arbitrator.clear_stream_sink();
        let _ = self
            .input_stream_ring
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        self.coherence.shutdown();
    }

    fn persist_input_stats_best_effort(&self) {
        if self.probe_mode {
            return;
        }
        let delta = self.stats.drain_delta();
        let path = self.data_dir.join(STATS_PERSIST_FILENAME);
        let payload = json!({
            "totalKeys": delta.total_keys,
            "leftClicks": delta.left_clicks,
            "rightClicks": delta.right_clicks,
            "scrolls": delta.scrolls,
            "mouseDistance": delta.mouse_distance,
            "featureUsageMask": delta.feature_usage_mask,
            "coreActions": delta.core_actions,
        });
        if let Ok(text) = serde_json::to_string_pretty(&payload) {
            let _ = t3k_system::fs_atomic::atomic_write_str(&path, &text);
        }
    }
}

impl Drop for P1RuntimeCoordinator {
    fn drop(&mut self) {
        self.uninstall_win32_hooks();
        self.arbitrator.clear_stream_sink();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_hooks::{KeyboardHookEvent, OsHotkeyBackend};
    use t3k_system::SurfaceMaterialKind;

    #[test]
    fn coordinator_bootstraps_persisted_config_r31_migration_and_33_hotkeys() {
        let dir = std::env::temp_dir().join(format!("t3k_rt_wire_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 写入老版本配置，校验启动自动迁移 R3.1 独立开关 + 产生 .bak 热备
        std::fs::write(
            dir.join("config.json"),
            r#"{"plugins":{"capture":{"enabled":false}},"general":{"theme":"dark","surfaceMaterial":"warm"}}"#,
        )
        .unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kWireTest_{}", std::process::id());
        ns.allow_scm_service = false;

        let store = Arc::new(ConfigStore::new());
        let event_bus = Arc::new(EventBus::new());
        let caps = Arc::new(RuntimeCapabilitiesHub::new_from_host());
        let bridge = Arc::new(MessageBridge::new());
        let stats = Arc::new(AtomicInputStats::new());
        let hk_switch = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let hotkeys = Arc::new(HotkeyManager::new(
            Arc::clone(&hk_switch) as Arc<dyn OsHotkeyBackend>
        ));
        let actions_bus = Arc::new(BuiltinCommandBus::new());
        let registry = Arc::new(ManagedChildRegistry::new(
            ns.clone(),
            PathBuf::from("."),
            dir.clone(),
        ));

        let coord = P1RuntimeCoordinator::bootstrap(
            ns,
            PathBuf::from("."),
            dir.clone(),
            Arc::clone(&store),
            event_bus,
            Arc::clone(&caps),
            bridge,
            Arc::clone(&stats),
            hotkeys,
            hk_switch,
            actions_bus,
            registry,
            false,
        )
        .unwrap();

        // 验证 R3.1 自动迁移并同步至 ConfigStore
        assert_eq!(store.get_value("/features/screenshot/enabled"), Some(json!(false)));
        assert_eq!(store.get_value("/features/recording/enabled"), Some(json!(false)));
        assert_eq!(store.get_value("/features/pin/enabled"), Some(json!(false)));
        assert_eq!(store.get_value("/ocr/enabled"), Some(json!(false)));

        // 验证 VisualThemeSnapshot 已从磁盘配置同步
        let vis = caps.visual_theme_snapshot();
        assert_eq!(vis.theme_mode, "dark");
        assert!(vis.effective_dark);
        assert_eq!(vis.surface_material, SurfaceMaterialKind::Warm);

        // 验证 1000Hz 键鼠事件通过 InputArbitrator 流汇与统计计数闭环
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent {
            vk_code: b'K' as u32,
            now_tick_ms: 100,
            ..Default::default()
        });
        assert_eq!(stats.drain_delta().total_keys, 1);

        // 验证关闭清理与统计落盘
        coord.shutdown_and_flush(false);
        assert!(dir.join(STATS_PERSIST_FILENAME).is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_unexpected_exit_resets_transient_bits_and_triggers_fast_rebuild_with_ledger() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use super::super::managed_registry::{
            ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };
        use super::super::pin_session_ssot::{LedgerRect, PinSessionRecord};

        struct FakeOverlayBackend {
            next_pid: AtomicU32,
            spawns: Mutex<Vec<ManagedSpawnRequest>>,
        }

        impl ManagedProcessBackend for FakeOverlayBackend {
            fn is_current_process_elevated(&self) -> bool {
                false
            }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                self.spawns.lock().unwrap().push(req.clone());
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: false,
                    bound_to_job_object: false,
                    foreground_granted: false,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool {
                true
            }
            fn terminate_pid(&self, _pid: u32) -> bool {
                true
            }
            fn allow_set_foreground(&self, _pid: u32) -> bool {
                true
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_rt_ov_rebuild_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kOvRebuild_{}", std::process::id());
        ns.allow_scm_service = false;

        let backend = Arc::new(FakeOverlayBackend {
            next_pid: AtomicU32::new(7100),
            spawns: Mutex::new(Vec::new()),
        });
        let registry = Arc::new(ManagedChildRegistry::with_backend(
            ns.clone(),
            PathBuf::from(r"C:\test\bin"),
            dir.clone(),
            backend.clone(),
        ));
        let ledger = Arc::new(OverlaySessionLedger::new(
            &ns.prefix,
            std::process::id(),
            Some(&dir),
            false,
        ));
        let coherence = Arc::new(SharedInputCoherence::new());
        let coh_name = format!(r"Local\{}_InputCoherence_{}", ns.prefix, std::process::id());
        let _ = coherence.ensure_host_created_for_name(&coh_name);
        let arbitrator = Arc::new(InputArbitrator::new(Some(Arc::clone(&coherence))));
        let mouse_stream = Arc::new(MouseStreamCore::new());
        let hk_switch = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let coord = make_test_coord(
            ns,
            dir.clone(),
            registry,
            ledger,
            coherence,
            arbitrator,
            mouse_stream,
            hk_switch,
        );

        // 无活跃贴图/置顶时，P3 退出保持休眠不重拉
        assert_eq!(coord.handle_overlay_unexpected_exit(1000), None);
        assert!(backend.spawns.lock().unwrap().is_empty());

        // 模拟存在活跃贴图与瞬态模态位
        let pixels = vec![0xFFu8; 4 * 2 * 4];
        coord
            .ledger()
            .upsert_pin_with_bgra(
                PinSessionRecord {
                    pin_id: 99,
                    rect: LedgerRect {
                        x: 10,
                        y: 20,
                        width: 4,
                        height: 2,
                    },
                    dpi: 96,
                    opacity: 1.0,
                    zoom_scale: 1.0,
                    collapsed: false,
                    locked: false,
                    click_through: false,
                    group_id: "g".to_string(),
                    note_text: "note".to_string(),
                    shm_mapping_name: String::new(),
                    sidecar_key: "sk".to_string(),
                    width: 4,
                    height: 2,
                    stride: 16,
                    color_profile_crc: 1, ..Default::default() },
                &pixels,
                1100,
            )
            .unwrap();
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::CAPTURE_OVERLAY | input_context_bits::PAUSED, true);

        let rebuilt_pid = coord
            .handle_overlay_unexpected_exit(1500)
            .expect("must immediately rebuild P3 when active sticky pins exist");
        assert_eq!(rebuilt_pid, 7100);
        // 瞬态模态位已复位，非瞬态位 PAUSED 保留
        assert_eq!(
            coord.arbitrator().context_bits() & input_context_bits::CAPTURE_OVERLAY,
            0
        );
        assert_ne!(
            coord.arbitrator().context_bits() & input_context_bits::PAUSED,
            0
        );
        let spawns = backend.spawns.lock().unwrap();
        assert_eq!(spawns.len(), 1);
        assert!(spawns[0].executable.ends_with("Tools3000_Overlay.exe"));
        assert!(spawns[0].args.iter().any(|a| a == "--pipe"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_exit_watcher_auto_rebuilds_p3_when_process_handle_signals() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use super::super::managed_registry::{
            ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };
        use super::super::pin_session_ssot::{LedgerRect, PinSessionRecord};

        struct WatcherTestBackend {
            next_pid: AtomicU32,
            spawns: Mutex<Vec<u32>>,
        }
        impl ManagedProcessBackend for WatcherTestBackend {
            fn is_current_process_elevated(&self) -> bool { false }
            fn spawn(&self, _req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                self.spawns.lock().unwrap().push(pid);
                Ok(ManagedSpawnOutcome { pid, launched_demoted_medium_il: false, bound_to_job_object: false, foreground_granted: false })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool { false }
            fn terminate_pid(&self, _pid: u32) -> bool { true }
            fn allow_set_foreground(&self, _pid: u32) -> bool { true }
            fn clone_process_handle(&self, pid: u32) -> Option<isize> {
                if pid == 9100 {
                    // 返回已触发状态的 Win32 事件句柄模拟目标 PID 立即崩溃退出
                    #[link(name = "kernel32")]
                    unsafe extern "system" {
                        fn CreateEventW(attrs: *const c_void, manual: i32, initial: i32, name: *const u16) -> isize;
                    }
                    let ev = unsafe { CreateEventW(std::ptr::null(), 1, 1, std::ptr::null()) };
                    (ev != 0).then_some(ev)
                } else {
                    None
                }
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_rt_watch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kWatch_{}", std::process::id());
        let backend = Arc::new(WatcherTestBackend { next_pid: AtomicU32::new(9100), spawns: Mutex::new(Vec::new()) });
        let reg = Arc::new(ManagedChildRegistry::with_backend(ns.clone(), PathBuf::from(r"C:\test\bin"), dir.clone(), backend.clone()));
        let ledger = Arc::new(OverlaySessionLedger::new(&ns.prefix, std::process::id(), Some(&dir), true));
        let _ = ledger.upsert_pin_with_bgra(PinSessionRecord {
            pin_id: 7, rect: LedgerRect { x: 0, y: 0, width: 2, height: 2 }, dpi: 96, opacity: 1.0, zoom_scale: 1.0,
            collapsed: false, locked: false, click_through: false, group_id: String::new(), note_text: String::new(),
            shm_mapping_name: String::new(), sidecar_key: String::new(), width: 2, height: 2, stride: 8, color_profile_crc: 1, ..Default::default() }, &[0u8; 16], 100);
        let coh = Arc::new(SharedInputCoherence::new());
        let arb = Arc::new(InputArbitrator::new(Some(Arc::clone(&coh))));
        let ms = Arc::new(MouseStreamCore::new());
        let hk_sw = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let coord = make_test_coord(ns, dir.clone(), reg.clone(), ledger, coh, arb, ms, hk_sw);
        let c_sp = Arc::clone(&coord);
        reg.set_resident_spawn_listener(Arc::new(move |role, pid| c_sp.on_resident_spawned(role, pid)));
        let pid1 = reg.ensure_resident(ResidentRole::OverlayHost, Some(Arc::clone(&coord.bridge)), None, true, 500).unwrap();
        assert_eq!(pid1, 9100);
        for _ in 0..40 {
            if reg.resident_pid(ResidentRole::OverlayHost) == Some(9101) { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(reg.resident_pid(ResidentRole::OverlayHost), Some(9101));
        coord.shutting_down.store(true, Ordering::Release);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[allow(clippy::too_many_arguments)]
    fn make_test_coord(
        ns: RuntimeNamespace,
        dir: PathBuf,
        registry: Arc<ManagedChildRegistry>,
        ledger: Arc<OverlaySessionLedger>,
        coherence: Arc<SharedInputCoherence>,
        arbitrator: Arc<InputArbitrator>,
        mouse_stream: Arc<MouseStreamCore>,
        hotkey_switch: Arc<SwitchableOsHotkeyBackend>,
    ) -> Arc<P1RuntimeCoordinator> {
        Arc::new(P1RuntimeCoordinator {
            namespace: ns,
            data_dir: dir.clone(),
            probe_mode: true,
            config_store: Arc::new(ConfigStore::new()),
            persisted_config: None,
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()),
            bridge: Arc::new(MessageBridge::new()),
            compliance: Arc::new(ComplianceGuard::open(Some(&dir), true)),
            registry,
            ledger,
            arbitrator,
            coherence: Arc::clone(&coherence),
            mouse_stream: Arc::clone(&mouse_stream),
            keyboard_hook: Arc::new(KeyboardHookEngine::with_arbitrator(Some(coherence), Arc::new(InputArbitrator::default()))),
            mouse_hook: Arc::new(MouseHookEngine::with_arbitrator(Some(mouse_stream), Arc::new(InputArbitrator::default()))),
            hotkeys: Arc::new(HotkeyManager::new(Arc::clone(&hotkey_switch) as Arc<dyn OsHotkeyBackend>)),
            hotkey_switch,
            actions_bus: Arc::new(BuiltinCommandBus::new()),
            tray: Arc::new(TrayIconController::with_win32_backend()),
            clipboard_mgr: Arc::new(ClipboardManager::open(dir.join("clip"), Arc::new(EventBus::new()))),
            stats: Arc::new(AtomicInputStats::new()),
            kbd_remapper: Arc::new(KeyboardRemapperController::new(KeyboardRemapperSettings::default())),
            mouse_remapper: Arc::new(MouseRemapperController::new(MouseRemapperSettings::default())),
            text_expander_mgr: Arc::new(TextExpanderManager::default()),
            text_expander_matcher: Arc::new(Mutex::new((0, TextExpanderMatcher::new()))),
            gesture_shared: Arc::new(GestureSharedState::new()),
            gesture_recognizer: Arc::new(Mutex::new(GestureRecognizer::new(RecognizerConfig::default()))),
            gesture_session: Arc::new(Mutex::new(GestureHookSession::default())),
            keycast_state: Arc::new(Mutex::new(KeycastStateMachine::new(KeycastSettings::default()))),
            cached_fg_context: Arc::new(Mutex::new((0, String::new(), String::new()))),
            input_stream_ring: Mutex::new(None),
            cli_pipe_server: Mutex::new(None),
            update_service: RwLock::new(None),
            dialog_module: RwLock::new(None),
            search_module: RwLock::new(None),
            dialog_win32_host: Mutex::new(None),
            app_volume: Arc::new(t3k_capture_record::AppVolumeController::new()),
            audio_bridge: Arc::new(crate::audio_bridge::RecordingAudioBridge::new()),
            gesture_packet_count: AtomicU64::new(0),
            latest_cursor_xy: Mutex::new(None),
            hot_corner_tracker: Mutex::new(HotCornerRuntimeTracker::default()),
            cached_monitors: Mutex::new((0, Vec::new())),
            bound_hwnd: AtomicIsize::new(0),
            clipboard_listener_installed: AtomicBool::new(false),
            kb_hhook: AtomicIsize::new(0),
            mouse_hhook: AtomicIsize::new(0),
            last_visual_rev: AtomicU64::new(0),
            overlay_watcher_gen: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            cf_html_id: 0,
            cf_rtf_id: 0,
        })
    }
}

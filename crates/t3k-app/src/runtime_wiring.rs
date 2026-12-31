//! P1 主核运行期真实接线中枢 (`runtime_wiring.rs` — `P1RuntimeCoordinator`)。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;

use serde_json::json;
use t3k_actions::BuiltinCommandBus;
use t3k_clipboard::ClipboardManager;
use t3k_config::{ConfigStore, PersistedConfigManager, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_gesture::{
    HotZone, MonitorRectInfo, module::GestureSharedState,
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
use t3k_system::{
    AtomicInputStats, EventBus, QuietIdleWatermarkGuard, ResourceProfileSnapshot,
    RuntimeCapabilitiesHub, sample_process_memory_counters,
};
use t3k_text_expander::*;
use t3k_tray::TrayIconController;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Threading::WaitForSingleObject;

use super::compliance_guard::ComplianceGuard;
use super::gesture_runtime::GestureRuntime;
use super::input_exec;
use t3k_hooks::DedicatedInputHookThread;
pub(crate) use super::input_exec::{monotonic_epoch_ms, monotonic_ms};
use super::managed_registry::{ManagedChildRegistry, ResidentExitAction, ResidentRole};
use super::pin_session_ssot::OverlaySessionLedger;
use super::runtime_inbound::{
    self, InputStreamRingHost, resolve_high_dpi_tray_icon_handle_for_theme,
};
pub use super::runtime_inbound::SwitchableOsHotkeyBackend;

#[derive(Default)]
pub(crate) struct HotCornerRuntimeTracker {
    pub(crate) active_zone: HotZone,
    pub(crate) active_monitor_id: String,
    pub(crate) entered_at_ms: u64,
    pub(crate) hover_fired_for_entry: bool,
    pub(crate) last_notified_zone: HotZone,
    pub(crate) last_notified_monitor_id: String,
    pub(crate) last_notified_progress_pct: u8,
}

const STATS_PERSIST_FILENAME: &str = "stats.json";
const LEGACY_STATS_PERSIST_FILENAME: &str = "input_stats.json";

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn AddClipboardFormatListener(hwnd: HWND) -> i32;
    fn RemoveClipboardFormatListener(hwnd: HWND) -> i32;
}

/// P1 全量运行时接线协调器（承载真实配置持久化、托盘、剪贴板监听、33 全局热键、1000Hz 独立线程钩子、
/// 四线程无锁手势运行时、合规保护、受管子进程注册表、贴图 SSOT、视觉广播与多客户端 CLI 控制管道）。
pub struct P1RuntimeCoordinator {
    namespace: RuntimeNamespace,
    data_dir: PathBuf,
    probe_mode: bool,
    config_store: Arc<ConfigStore>,
    persisted_config: Option<Arc<PersistedConfigManager>>,
    capabilities: Arc<RuntimeCapabilitiesHub>,
    resource_profile: Arc<ResourceProfileSnapshot>,
    idle_watermark_guard: QuietIdleWatermarkGuard,
    force_no_keep_warm: AtomicBool,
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
    gesture_runtime: Mutex<Option<Arc<GestureRuntime>>>,
    input_hook_thread: Mutex<Option<DedicatedInputHookThread>>,
    keycast_state: Arc<Mutex<KeycastStateMachine>>,
    keycast_kb_tracker: Arc<Mutex<crate::keycast_bridge::KeycastKeyboardTracker>>,
    cached_fg_context: Arc<Mutex<(usize, String, String)>>,
    cached_fg_fullscreen: Arc<AtomicBool>,
    keycast_mouse_wake_enabled: Arc<AtomicBool>,
    keycast_mouse_wake_inflight: Arc<AtomicBool>,
    keycast_mouse_wake_last_ms: Arc<AtomicU64>,
    overlay_host_running: Arc<AtomicBool>,
    input_stream_ring: Mutex<Option<InputStreamRingHost>>,
    cli_pipe_server: Mutex<Option<CliControlPipeServer>>,
    update_service: RwLock<Option<Arc<t3k_update::UpdateService>>>,
    dialog_module: RwLock<Option<Arc<t3k_dialog::DialogFeatureModule>>>,
    search_module: RwLock<Option<(Arc<t3k_search::SearchFeatureModule>, String, bool)>>,
    dialog_win32_host: Mutex<Option<crate::dialog_win32_host::DialogWin32HostHandle>>,
    todo_reminder_daemon: Mutex<Option<crate::todo_reminder_daemon::TodoReminderDaemonHandle>>,
    app_volume: Arc<t3k_capture_record::AppVolumeController>,
    audio_bridge: Arc<crate::audio_bridge::RecordingAudioBridge>,
    gesture_packet_count: Arc<AtomicU64>,
    latest_cursor_xy: Mutex<Option<(i32, i32)>>,
    hot_corner_tracker: Mutex<HotCornerRuntimeTracker>,
    cached_monitors: Mutex<(u64, Vec<MonitorRectInfo>)>,
    bound_hwnd: AtomicIsize,
    clipboard_listener_installed: AtomicBool,
    last_visual_rev: AtomicU64,
    overlay_watcher_gen: AtomicU64,
    shutting_down: AtomicBool,
    probe_clip_dir: Mutex<Option<PathBuf>>,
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
        resource_profile: Arc<ResourceProfileSnapshot>,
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
        sync_atomic_stats_from_config_store(&config_store, &stats);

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
        let probe_clip_dir = if probe_mode {
            static PROBE_CLIP_SEQ: AtomicU64 = AtomicU64::new(1);
            let seq = PROBE_CLIP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            Some(std::env::temp_dir().join(format!(
                "t3k_wire_clip_{}_{}_{}_{}",
                namespace.prefix,
                std::process::id(),
                nanos,
                seq
            )))
        } else {
            None
        };
        let clip_dir = probe_clip_dir
            .clone()
            .unwrap_or_else(|| data_dir.join("clipboard"));
        let clipboard_mgr = Arc::new(ClipboardManager::open(clip_dir, event_bus));
        // 启动时立即从 config_store (/clipboard 及 /plugins/clipboard/enabled) 回灌剪贴板设置，杜绝默认值覆盖
        if let Some(clip_cfg) = config_store.get_value("/clipboard") {
            let _ = clipboard_mgr.hydrate_from_config_value(&clip_cfg);
        }
        if let Some(plug_en) = config_store
            .get_value("/plugins/clipboard/enabled")
            .and_then(|v| v.as_bool())
        {
            let mut s = clipboard_mgr.get_settings();
            if s.enabled != plug_en {
                s.enabled = plug_en;
                let _ = clipboard_mgr.update_settings(s);
            }
        }
        let kbd_remapper = Arc::new(KeyboardRemapperController::new(
            KeyboardRemapperSettings::default(),
        ));
        if let Some(kb_cfg) = config_store.get_value("/keyboardRemapper")
            && kb_cfg.is_object()
        {
            let _ = kbd_remapper.update_settings_json(&kb_cfg);
        }
        let mouse_remapper = Arc::new(MouseRemapperController::new(
            MouseRemapperSettings::default(),
        ));
        if let Some(ms_cfg) = config_store.get_value("/mouseRemapper")
            && ms_cfg.is_object()
        {
            let _ = mouse_remapper.update_settings_json(&ms_cfg);
        }
        let text_expander_mgr = Arc::new(TextExpanderManager::default());
        if let Some(te_cfg) = config_store.get_value("/textExpander")
            && te_cfg.is_object()
        {
            let _ = text_expander_mgr.update_settings(&te_cfg);
        }
        if !probe_mode {
            let te_cfg_dir = data_dir.join("config");
            let te_primary = te_cfg_dir.join("text_expander_rules.json");
            let te_legacy = data_dir.join("text_expander_rules.json");
            if !te_primary.is_file() && te_legacy.is_file() {
                let _ = std::fs::create_dir_all(&te_cfg_dir);
                let _ = std::fs::copy(&te_legacy, &te_primary);
            }
            text_expander_mgr.set_rules_file_path(te_primary);
            let _ = text_expander_mgr.load_rules_from_disk();
        }
        runtime_inbound::input_bridges::aux_runtime().sync_spotlight_mouse_flags(&config_store);
        let init_rules = text_expander_mgr.list_rules();
        let init_ver = text_expander_mgr.rules_version();
        let mut init_matcher = TextExpanderMatcher::new();
        init_matcher.set_rules(init_rules);

        let gesture_shared = Arc::new(GestureSharedState::new());
        let init_kc_settings =
            crate::keycast_bridge::hydrate_keycast_settings_from_config(&config_store);
        let kc_mouse_wake_init = init_kc_settings.enabled && init_kc_settings.show_mouse;
        let keycast_state = Arc::new(Mutex::new(KeycastStateMachine::new(init_kc_settings)));
        let keycast_kb_tracker =
            Arc::new(Mutex::new(crate::keycast_bridge::KeycastKeyboardTracker::new()));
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

        let is_hdd_host = resource_profile.hardware.system_drive_rotational
            || resource_profile.app_data_on_hdd;
        let idle_watermark_guard =
            QuietIdleWatermarkGuard::from_budgets(&resource_profile.budgets, is_hdd_host);
        let todo_reminder_daemon = if probe_mode {
            None
        } else {
            crate::todo_reminder_daemon::TodoReminderDaemonHandle::start(
                data_dir.clone(),
                Arc::clone(&config_store),
                Arc::clone(&registry),
            )
        };
        let coord = Arc::new(Self {
            namespace,
            data_dir,
            probe_mode,
            config_store,
            persisted_config,
            capabilities,
            resource_profile,
            idle_watermark_guard,
            force_no_keep_warm: AtomicBool::new(false),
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
            text_expander_matcher: Arc::new(Mutex::new((init_ver, init_matcher))),
            gesture_shared,
            gesture_runtime: Mutex::new(None),
            input_hook_thread: Mutex::new(None),
            keycast_state,
            keycast_kb_tracker,
            cached_fg_context: Arc::new(Mutex::new((0, String::new(), String::new()))),
            cached_fg_fullscreen: Arc::new(AtomicBool::new(false)),
            keycast_mouse_wake_enabled: Arc::new(AtomicBool::new(kc_mouse_wake_init)),
            keycast_mouse_wake_inflight: Arc::new(AtomicBool::new(false)),
            keycast_mouse_wake_last_ms: Arc::new(AtomicU64::new(0)),
            overlay_host_running: Arc::new(AtomicBool::new(false)),
            input_stream_ring: Mutex::new(input_stream_ring),
            cli_pipe_server: Mutex::new(None),
            update_service: RwLock::new(None),
            dialog_module: RwLock::new(None),
            search_module: RwLock::new(None),
            dialog_win32_host: Mutex::new(None),
            todo_reminder_daemon: Mutex::new(todo_reminder_daemon),
            app_volume,
            audio_bridge,
            gesture_packet_count: Arc::new(AtomicU64::new(0)),
            latest_cursor_xy: Mutex::new(None),
            hot_corner_tracker: Mutex::new(HotCornerRuntimeTracker::default()),
            cached_monitors: Mutex::new((0, Vec::new())),
            bound_hwnd: AtomicIsize::new(0),
            clipboard_listener_installed: AtomicBool::new(false),
            last_visual_rev: AtomicU64::new(0),
            overlay_watcher_gen: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            probe_clip_dir: Mutex::new(probe_clip_dir),
        });

        let c_hk_cb = Arc::clone(&coord);
        let gesture_rt = GestureRuntime::new(
            Arc::clone(&coord.gesture_shared),
            Arc::clone(&coord.registry),
            Arc::clone(&coord.bridge),
            Arc::clone(&coord.actions_bus),
            Arc::new(move |hk_name| c_hk_cb.dispatch_named_hotkey_action(hk_name)),
            Arc::clone(&coord.gesture_packet_count),
        );
        *coord.gesture_runtime.lock().unwrap_or_else(|p| p.into_inner()) = Some(gesture_rt);
        crate::gesture_runtime::action_dispatch::attach_gesture_config_persistence(
            &coord.gesture_shared,
            &coord.config_store,
            &coord.mouse_hook,
        );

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
                (env.kind == "rpc" && env.target == "clipboard" && env.method == "getDragPayload")
                    || runtime_inbound::is_resident_inbound_handled_rpc(env)
            }));

        let c_sp = Arc::clone(&coord);
        coord
            .registry
            .set_resident_spawn_listener(Arc::new(move |role, pid| {
                c_sp.on_resident_spawned(role, pid);
            }));

        coord.wire_input_arbitrator_slots();
        runtime_inbound::input_bridges::wire_native_capture_and_remote_hooks(&coord);
        runtime_inbound::wire_hot_corner_interceptor(&coord);
        coord.publish_visual_snapshot_and_broadcast();

        // 配置变更联动 R3.1 热键、工作流热键、手势触发角与视觉广播
        let c_watch = Arc::clone(&coord);
        let _ = coord.config_store.on_change(move |key| {
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/features/") || key.starts_with("/ocr/") || key.starts_with("/hotkeys/") || key.starts_with("/plugins/capture") {
                c_watch.sync_hotkeys_from_config();
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/hotkeys/") || key.starts_with("/actions/") {
                runtime_inbound::sync_workflow_hotkeys_from_config(&c_watch);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/gesture") || key.starts_with("/hotCorner") || key.starts_with("/plugins/gesture") || key == "/search/pipeToken" {
                c_watch.sync_gesture_keep_warm_from_config();
                if !crate::gesture_runtime::action_dispatch::is_gesture_config_echo_suppressed() {
                    runtime_inbound::sync_gesture_and_hotcorner_from_config(&c_watch);
                }
                crate::gesture_runtime::action_dispatch::sync_gesture_hook_policy_and_env_flags(
                    &c_watch.gesture_shared,
                    &c_watch.config_store,
                    &c_watch.mouse_hook,
                );
            }
            if key == WILDCARD_NOTIFICATION_KEY || key == "/stats" || key.starts_with("/stats/") {
                sync_atomic_stats_from_config_store(&c_watch.config_store, &c_watch.stats);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key == "/search/pipeToken" {
                c_watch.sync_search_pipe_token();
            }
            if (key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/dialog"))
                && let Some(h) = c_watch.dialog_win32_host.lock().unwrap_or_else(|p| p.into_inner()).as_ref()
            {
                h.notify_config_changed();
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/spotlight") || key == "/plugins/spotlight/enabled" || key.starts_with("/screenAnnotator") || key.starts_with("/windowManager") || key == "/plugins/window_manager/enabled" {
                c_watch.sync_overlay_tool_settings_from_config();
                if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/windowManager") || key == "/plugins/window_manager/enabled" {
                    crate::window_manager_ctrl::sync_window_manager_hotkeys(&c_watch);
                }
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/keyboardRemapper") || key == "/plugins/keyboard_remapper/enabled" {
                let mut patch = c_watch.config_store.get_value("/keyboardRemapper").unwrap_or_else(|| json!({}));
                if key == "/plugins/keyboard_remapper/enabled"
                    && let Some(en) = c_watch.config_store.get_value(key).and_then(|v| v.as_bool())
                    && let Some(obj) = patch.as_object_mut()
                {
                    obj.insert("enabled".to_string(), json!(en));
                }
                if patch.is_object() {
                    let _ = c_watch.kbd_remapper.update_settings_json(&patch);
                }
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/mouseRemapper") || key == "/plugins/mouse_remapper/enabled" {
                let mut patch = c_watch.config_store.get_value("/mouseRemapper").unwrap_or_else(|| json!({}));
                if key == "/plugins/mouse_remapper/enabled"
                    && let Some(en) = c_watch.config_store.get_value(key).and_then(|v| v.as_bool())
                    && let Some(obj) = patch.as_object_mut()
                {
                    obj.insert("enabled".to_string(), json!(en));
                }
                if patch.is_object() {
                    let _ = c_watch.mouse_remapper.update_settings_json(&patch);
                }
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/textExpander") || key == "/plugins/text_expander/enabled" {
                let mut patch = c_watch.config_store.get_value("/textExpander").unwrap_or_else(|| json!({}));
                if key == "/plugins/text_expander/enabled"
                    && let Some(en) = c_watch.config_store.get_value(key).and_then(|v| v.as_bool())
                    && let Some(obj) = patch.as_object_mut()
                {
                    obj.insert("enabled".to_string(), json!(en));
                }
                if patch.is_object() {
                    let _ = c_watch.text_expander_mgr.sync_settings_from_config(&patch);
                }
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/keycast") || key == "/plugins/keycast/enabled" {
                crate::keycast_bridge::sync_keycast_settings_from_config(&c_watch, key);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/remote_boost") || key.starts_with("/plugins/remote") || key == "/remote/targetClasses" {
                runtime_inbound::input_bridges::sync_remote_master_from_config(&c_watch);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/clipboard") || key == "/plugins/clipboard/enabled" {
                c_watch.sync_clipboard_settings_from_config(key);
                c_watch.sync_hotkeys_from_config();
            }
            if key == WILDCARD_NOTIFICATION_KEY || key == "/general" || key.starts_with("/general/") || key == "/network" || key.starts_with("/network/") {
                c_watch.sync_tray_settings_from_config();
                c_watch.publish_visual_snapshot_and_broadcast();
            }
            if should_push_resource_profile_for_config_key(key) {
                if c_watch.registry.resident_pid(ResidentRole::GpuiHost).is_some() {
                    c_watch.push_resource_profile_to_resident(ResidentRole::GpuiHost);
                }
                if c_watch.registry.resident_pid(ResidentRole::OverlayHost).is_some() {
                    c_watch.push_resource_profile_to_resident(ResidentRole::OverlayHost);
                }
            }
        });

        // 订阅剪贴板历史变更事件：窗口可见态实时推送最新快照（严格保留用户当前搜索词/分类/分组）
        let c_hist = Arc::downgrade(&coord);
        let _ = coord
            .clipboard_mgr
            .event_bus()
            .subscribe::<t3k_clipboard::ClipboardHistoryChangedEvent, _>(move |_ev| {
                if let Some(c) = c_hist.upgrade() {
                    crate::clipboard_ui_bridge::on_clipboard_history_changed_live(&c);
                }
            });

        Ok(coord)
    }

    /// 返回当前已绑定的 `HostMessageWindow` 原始句柄（未绑定或探针态返回 0）。
    pub fn bound_hwnd_raw(&self) -> isize { self.bound_hwnd.load(Ordering::Acquire) }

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

        // 1. Shell_NotifyIconW 托盘挂载（先从 ConfigStore 回灌左键动作/主题/语种 + 多主题高 DPI 图标 + 失败 2000ms 自愈）
        self.sync_tray_settings_from_config();
        let tray_theme = self
            .config_store
            .get_value("/general/trayIconTheme")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "system".to_string());
        let icon_handle = resolve_high_dpi_tray_icon_handle_for_theme(&tray_theme, hwnd.0 as usize);
        if let Err(err) = self.tray.create(hwnd.0 as usize, icon_handle) {
            t3k_warn!("初始化托盘图标失败 (err={err})，已启动 2000ms 自愈重试并等待 TaskbarCreated 广播");
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    Some(hwnd),
                    t3k_tray::constants::TIMER_ID_TRAY_RETRY,
                    t3k_tray::constants::TRAY_RETRY_INTERVAL_MS,
                    None,
                );
            }
        }
        // 注册 Raw Input (RIDEV_INPUTSINK) 追踪多鼠标 VID/PID + 启动 MouseRemapper 后台定时器线程
        let aux = runtime_inbound::input_bridges::aux_runtime();
        let _ = aux.raw_input_mouse.register_for_window(hwnd);
        if let Ok(mut slot) = aux.mouse_remap_timer.lock()
            && slot.is_none()
        {
            *slot = Some(runtime_inbound::input_bridges::MouseRemapTimerDriver::start(
                Arc::clone(&self.mouse_remapper),
                Arc::clone(&self.actions_bus),
                Arc::clone(&self.bridge),
            ));
        }
        // 预约启动后 5500ms 首次静默内存紧缩 & 30 分钟周期更新检查
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                Some(hwnd),
                crate::message_loop::TIMER_ID_QUIET_IDLE_TRIM,
                crate::message_loop::INITIAL_QUIET_IDLE_TRIM_DELAY_MS,
                None,
            );
            let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                Some(hwnd),
                crate::message_loop::TIMER_ID_PERIODIC_UPDATE_CHECK,
                crate::message_loop::PERIODIC_UPDATE_CHECK_MS,
                None,
            );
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
        crate::window_manager_ctrl::reconcile_window_manager_runtime(self);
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

        // 5. 启动四线程无锁手势运行时 + 独立 TIME_CRITICAL WH_KEYBOARD_LL/WH_MOUSE_LL 输入线程 + DialogWin32Host
        self.sync_gesture_keep_warm_from_config();
        let mem_sample = sample_process_memory_counters();
        self.idle_watermark_guard
            .set_baseline_private_ws(mem_sample.private_bytes);
        self.idle_watermark_guard.record_activity(monotonic_ms());
        if let Some(rt) = self
            .gesture_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            rt.start();
        }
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

        // 5b. 后台非阻塞恢复持久化贴图会话（受 /capture/restorePinsOnStartup 控制）
        if !self.shutting_down.load(Ordering::Acquire) {
            let coord_pin_restore = Arc::clone(self);
            let _ = thread::Builder::new().name("t3k-pin-startup-restore".into()).spawn(move || {
                let _ = crate::pin_ledger_bridge::restore_pins_on_startup_if_enabled(&coord_pin_restore, monotonic_ms());
            });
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
                        coord_upd.sync_update_badge_to_tray();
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

    pub(crate) fn sync_search_pipe_token(&self) {
        if let Some((m, sid, portable)) = self.search_module.read().ok().and_then(|g| g.clone()) {
            let tok = self.config_store.get_value("/search/pipeToken").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            m.configure_pipe_identity(sid, tok, portable);
        }
    }

    pub(crate) fn sync_searchable_workspaces(&self, workspaces: Vec<t3k_search::SearchableWorkspaceEntry>) {
        if let Some((m, _, _)) = self.search_module.read().ok().and_then(|g| g.clone()) {
            m.set_searchable_workspaces(workspaces);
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

    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    pub(crate) fn namespace_prefix(&self) -> &str {
        &self.namespace.prefix
    }

    pub fn flush_persisted_config_now(&self) {
        if let Some(ref mgr) = self.persisted_config {
            let _ = mgr.flush();
        }
    }

    pub fn sync_spotlight_mouse_flags_from_config(&self) {
        runtime_inbound::input_bridges::aux_runtime()
            .sync_spotlight_mouse_flags(&self.config_store);
    }

    pub(crate) fn needs_overlay_for_spotlight_mouse_features(&self) -> bool {
        runtime_inbound::input_bridges::aux_runtime().needs_overlay_for_spotlight_mouse_features()
    }

    pub fn handle_wm_input(&self, lparam: isize) {
        runtime_inbound::input_bridges::aux_runtime()
            .raw_input_mouse
            .handle_wm_input(lparam);
    }

    pub fn retry_tray_create_if_needed(&self) -> bool {
        if self.tray.is_created() {
            return true;
        }
        let hwnd = self.bound_hwnd.load(Ordering::Acquire) as usize;
        if hwnd == 0 {
            return false;
        }
        let theme = self
            .config_store
            .get_value("/general/trayIconTheme")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "system".to_string());
        let icon = resolve_high_dpi_tray_icon_handle_for_theme(&theme, hwnd);
        self.tray.create(hwnd, icon).is_ok()
    }

    pub fn refresh_tray_theme_icon(&self) {
        let theme = self
            .config_store
            .get_value("/general/trayIconTheme")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "system".to_string());
        self.tray.refresh_theme_icon(&theme);
    }

    /// 休眠/锁屏退场刷清：取消活跃手势、重置键鼠映射态、刷清粘滞修饰键并冷路径修剪物理内存。
    pub fn on_power_suspend_or_session_lock(&self) {
        self.cancel_active_gesture();
        self.kbd_remapper.reset_runtime_state();
        self.mouse_remapper.reset_runtime_state();
        let _ = input_exec::execute_emergency_modifier_flush();
        if !self.probe_mode {
            let _ = t3k_system::trim_working_set_guarded(true, false);
        }
    }

    /// 休眠唤醒/系统时钟变化校准 AutoTheme 调度器。
    pub fn on_power_resume_or_time_change(&self) {
        let at_cfg = self
            .config_store
            .get_value("/general/autoTheme")
            .unwrap_or_else(|| json!({}));
        let enabled = at_cfg
            .get("enabled")
            .and_then(|v| v.as_bool())
            .or_else(|| {
                self.config_store
                    .get_value("/general/autoThemeEnabled")
                    .and_then(|v| v.as_bool())
            })
            .unwrap_or(false);
        if enabled {
            crate::rpc_domains::system_ops::poll_auto_theme_schedule_tick(self);
            self.publish_visual_snapshot_and_broadcast();
        }
    }

    /// 同步 `UpdateService` 状态至托盘图标更新红/绿角标与 Tooltip。
    pub fn sync_update_badge_to_tray(&self) {
        if let Some(upd) = self.update_service.read().ok().and_then(|g| g.clone()) {
            let snap = upd.state_snapshot();
            let ready = snap.status.eq_ignore_ascii_case("ready")
                || snap.status.eq_ignore_ascii_case("readyToInstall")
                || snap.status.eq_ignore_ascii_case("downloaded");
            self.tray
                .set_update_badge(snap.has_update, ready, snap.latest_version);
        }
    }

    /// 30 分钟常规周期或唤醒解锁 20s 后后台非阻塞更新补检。
    pub fn run_periodic_update_check_async(self: &Arc<Self>) {
        if self.probe_mode || self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        let Some(upd) = self.update_service.read().ok().and_then(|g| g.clone()) else {
            return;
        };
        let coord = Arc::clone(self);
        let _ = thread::Builder::new()
            .name("t3k-periodic-update".to_string())
            .spawn(move || {
                if !coord.shutting_down.load(Ordering::Acquire) {
                    let _ = upd.check_for_updates(false);
                    coord.sync_update_badge_to_tray();
                    coord.flush_persisted_config_now();
                }
            });
    }

    /// 启动后 5500ms 首次静默冷态工作集紧缩（遵循 HDD 零换页铁律）。
    pub fn run_quiet_idle_trim_once(&self) {
        if self.probe_mode || self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        let is_hdd = self.resource_profile.hardware.system_drive_rotational
            || self.resource_profile.app_data_on_hdd;
        if !is_hdd {
            let _ = t3k_system::trim_working_set_guarded(false, false);
        }
    }

    /// 两阶段假死探活自愈 (`HungHostRecoveryPolicy`)：探活实锤假死后自动回收旧 PID 以便重拉。
    pub fn check_and_recover_hung_resident(&self, role: ResidentRole, now_ms: u64) -> bool {
        if self.probe_mode || self.shutting_down.load(Ordering::Acquire) {
            return false;
        }
        let Some(pid) = self.registry.resident_pid(role) else {
            return false;
        };
        if !crate::supervisor::probe_process_has_hung_top_window(
            pid,
            crate::constants::HUNG_HOST_PROBE_TIMEOUT_MS,
        ) {
            return false;
        }
        let Some(reclaim_pid) = self.registry.evaluate_resident_hung_recovery(role, now_ms) else {
            return false;
        };
        t3k_warn!(
            "HungHostRecoveryPolicy 检测到 {:?} (PID={}) 顶层窗口实锤假死，执行回收重建",
            role,
            reclaim_pid
        );
        self.registry.reap_pid(reclaim_pid);
        true
    }

    /// 向用户展示 Toast（P3 不可用时平滑回退系统托盘气泡）。
    pub fn show_toast_best_effort(&self, text: &str) {
        crate::clipboard_ui_bridge::tray_native::show_host_toast_or_balloon(self, text);
    }

    pub(crate) fn latest_cursor_pos(&self) -> Option<(i32, i32)> {
        *self.latest_cursor_xy.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn hot_corner_tracker_lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HotCornerRuntimeTracker> {
        self.hot_corner_tracker.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 供 `WH_MOUSE_LL` 触发角热路径非阻塞读取当前活跃热区（0 阻塞、`try_lock` 瞬退）。
    pub(crate) fn try_read_active_hot_zone_fast(&self) -> Option<(HotZone, String)> {
        let g = self.hot_corner_tracker.try_lock().ok()?;
        if g.active_zone == HotZone::None {
            return None;
        }
        Some((g.active_zone, g.active_monitor_id.clone()))
    }

    /// 休眠/会话变更时立即取消活跃手势追踪，防止锁屏唤醒后钩子残留触发态。
    pub fn cancel_active_gesture(&self) {
        if let Ok(g) = self.gesture_runtime.lock()
            && let Some(ref rt) = *g
        {
            rt.cancel_active_gesture();
        }
    }

    /// 探测当前是否存在活跃鼠标手势追踪或触发键按住残留（供电源唤醒精准决策是否应急刷清）。
    pub fn has_active_gesture_input(&self) -> bool {
        self.gesture_runtime
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|rt| rt.has_active_gesture_or_trigger()))
            .unwrap_or(false)
    }

    /// 电源息屏/休眠/锁屏时仅取消活跃手势与瞬态浮层（Spotlight / Annotator / Gesture Trail），
    /// 绝不误还原用户已最小化到托盘的外部窗口。
    pub fn cancel_transient_overlays_for_system_interruption(&self) {
        self.cancel_active_gesture();
        if self.registry.resident_pid(ResidentRole::OverlayHost).is_some() {
            let _ = self.registry.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("gesture", "trailCancel", json!({ "epoch": 0 })),
                OutboundPriority::ControlHigh,
            );
            let _ = self.registry.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("spotlight", "hide", json!({})),
                OutboundPriority::ControlHigh,
            );
            let _ = self.registry.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("annotator", "clear", json!({})),
                OutboundPriority::ControlHigh,
            );
        }
    }

    /// 将当前手势视觉配置与 `keepWarm` 保活策略同步至活跃 P3 `OverlayHost`。
    pub fn push_gesture_visual_config_to_overlay(&self) {
        if let Ok(g) = self.gesture_runtime.lock()
            && let Some(ref rt) = *g
        {
            rt.push_gesture_visual_config_to_overlay();
        }
    }

    pub fn set_force_no_keep_warm(&self, no_keep_warm: bool) {
        self.force_no_keep_warm.store(no_keep_warm, Ordering::Release);
        self.sync_gesture_keep_warm_from_config();
    }

    pub fn sync_gesture_keep_warm_from_config(&self) {
        let cfg_keep_warm = self
            .config_store
            .get_value("/gesture/keepWarm")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let eff = cfg_keep_warm && !self.force_no_keep_warm.load(Ordering::Acquire);
        if let Ok(g) = self.gesture_runtime.lock()
            && let Some(ref rt) = *g
        {
            rt.set_keep_warm_enabled(eff);
        }
    }

    pub(crate) fn evaluate_idle_watermark_trim(
        &self,
        now_ms: u64,
        current_private_ws_bytes: u64,
        is_busy: bool,
    ) -> bool {
        if is_busy {
            self.idle_watermark_guard.record_activity(now_ms);
            return false;
        }
        self.idle_watermark_guard
            .maybe_trim(now_ms, current_private_ws_bytes, false)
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

    pub fn stats(&self) -> &Arc<AtomicInputStats> {
        &self.stats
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

    pub fn foreground_process_name(&self) -> String {
        self.cached_fg_context
            .try_lock()
            .map(|g| g.1.clone())
            .unwrap_or_default()
    }

    pub fn gesture_shared(&self) -> &Arc<GestureSharedState> {
        &self.gesture_shared
    }

    pub fn keycast_state(&self) -> &Arc<Mutex<KeycastStateMachine>> {
        &self.keycast_state
    }

    pub(crate) fn is_probe_mode(&self) -> bool {
        self.probe_mode
    }

    pub(crate) fn sync_keycast_atomic_flags(&self, settings: &KeycastSettings) {
        self.keycast_mouse_wake_enabled.store(
            settings.enabled && settings.show_mouse,
            Ordering::Release,
        );
    }

    #[inline]
    pub(crate) fn is_keycast_mouse_wake_enabled(&self) -> bool {
        self.keycast_mouse_wake_enabled.load(Ordering::Relaxed)
    }

    #[inline]
    pub(crate) fn is_overlay_host_running_atomic(&self) -> bool {
        self.overlay_host_running.load(Ordering::Acquire)
    }

    #[inline]
    pub(crate) fn is_shutting_down_atomic(&self) -> bool {
        self.shutting_down.load(Ordering::Relaxed)
    }

    #[inline]
    pub(crate) fn keycast_mouse_wake_inflight(&self) -> &Arc<AtomicBool> {
        &self.keycast_mouse_wake_inflight
    }

    #[inline]
    pub(crate) fn keycast_mouse_wake_last_ms(&self) -> &Arc<AtomicU64> {
        &self.keycast_mouse_wake_last_ms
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
                if ev.is_key_up {
                    st_kbd.record_key_up(ev.vk_code as usize);
                } else {
                    st_kbd.record_key_down(ev.vk_code as usize);
                }
                false
            })),
        );

        // 键盘槽 3 (LowLevel)：t3k-remapper 键盘映射分发（全屏挂起态仅由 poll_foreground_input_guards 按 /general/fullscreenMode 统一维护，绝不每键裸覆写）
        let remap_kbd = Arc::clone(&self.kbd_remapper);
        let bus_kbd = Arc::clone(&self.actions_bus);
        let br_kbd = Arc::clone(&self.bridge);
        let fg_kbd = Arc::clone(&self.cached_fg_context);
        self.arbitrator.set_keyboard_slot(
            KeyboardSlotKind::LowLevel,
            input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK,
            Some(Arc::new(move |ev| {
                if ev.extra_info == TAG_REMAPPER_OUTPUT || ev.extra_info == TAG_INTERNAL_KB {
                    return false;
                }
                let fg_exe = fg_kbd
                    .try_lock()
                    .map(|g| g.1.clone())
                    .unwrap_or_default();
                let dec = remap_kbd.handle_hook_key(
                    ev.vk_code,
                    !ev.is_key_up,
                    ev.live_logical_mod_mask,
                    ev.is_injected,
                    ev.extra_info,
                    if fg_exe.is_empty() { None } else { Some(fg_exe.as_str()) },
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
        let cb_te = Arc::clone(&self.clipboard_mgr);
        let kc_arc = Arc::clone(&self.keycast_state);
        let kc_tracker = Arc::clone(&self.keycast_kb_tracker);
        let fg_kc = Arc::clone(&self.cached_fg_context);
        let fg_fs_kc = Arc::clone(&self.cached_fg_fullscreen);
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
                if ev.vk_code == 0
                    || ev.extra_info == TAG_INTERNAL_TEXT_EXPANDER
                    || ev.extra_info == TAG_INTERNAL_KB
                    || ev.extra_info == TAG_REMAPPER_OUTPUT
                {
                    return false;
                }

                let (fg_exe, fg_cls) = fg_kc
                    .lock()
                    .map(|g| (g.1.clone(), g.2.clone()))
                    .unwrap_or_default();
                let fg_is_fs = fg_fs_kc.load(Ordering::Relaxed);
                let ctx_bits = arb_te.context_bits();
                let is_sensitive = (ctx_bits & input_context_bits::SENSITIVE_PASSWORD_FIELD) != 0;

                // 1. Keycast 胶囊回显（完整 VK/AltGr/双修饰键前缀/OS连发过滤 + 全屏/隐私检测）
                let (kc_enabled, kc_show_kb, kc_filter, kc_inc_fn) = kc_arc
                    .lock()
                    .map(|g| {
                        let s = g.settings();
                        (
                            s.enabled || g.is_docked(),
                            s.show_keyboard,
                            s.filter_mode.clone(),
                            s.include_function_keys,
                        )
                    })
                    .unwrap_or((false, true, "smart_shortcuts".to_string(), false));

                let resolved_kc_ev = if let Ok(mut tr) = kc_tracker.lock() {
                    tr.process_key(
                        ev.vk_code,
                        ev.scan_code,
                        ev.is_key_up,
                        ev.is_injected,
                        ev.live_logical_mod_mask,
                        ev.now_tick_ms,
                        &kc_filter,
                        kc_inc_fn,
                    )
                } else {
                    None
                };

                if !is_sensitive
                    && kc_enabled
                    && kc_show_kb
                    && let Some(kc_ev) = resolved_kc_ev
                {
                    let kc_fg = KeycastForegroundContext {
                        process_name: fg_exe.clone(),
                        window_class: fg_cls.clone(),
                        is_fullscreen_exclusive: fg_is_fs,
                        capture_overlay_visible: (ctx_bits & input_context_bits::CAPTURE_OVERLAY)
                            != 0,
                        ..Default::default()
                    };
                    let kc_dispatch = if let Ok(mut kc) = kc_arc.lock() {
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
                    };
                    if let Some(is_repeat) = kc_dispatch {
                        let payload = json!({
                            "combo": kc_ev.raw_key,
                            "tokens": kc_ev.tokens,
                            "vk": ev.vk_code,
                            "isRepeat": is_repeat,
                            "preFiltered": true,
                            "timestampMs": ev.now_tick_ms,
                            "processName": fg_exe,
                            "windowClass": fg_cls,
                            "isFullscreenExclusive": fg_is_fs,
                        });
                        let env = HostEnvelope::cmd("keycast", "pushKey", payload);
                        if !reg_te.send_resident_envelope(ResidentRole::OverlayHost, &env, OutboundPriority::Normal) {
                            let (reg_bg, br_bg, ts) = (Arc::clone(&reg_te), Arc::clone(&br_te), ev.now_tick_ms);
                            let _ = thread::Builder::new().name("t3k-kc-wake".into()).spawn(move || {
                                if reg_bg.ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, true, ts).is_ok() {
                                    let _ = reg_bg.send_resident_envelope(ResidentRole::OverlayHost, &env, OutboundPriority::Normal);
                                }
                            });
                        }
                    }
                }

                if ev.is_key_up {
                    return false;
                }

                // 2. TextExpander 实时匹配与 #522 非阻塞剪贴板握手展开（委托至 input_bridges 模块）
                runtime_inbound::input_bridges::handle_text_expander_key_event(
                    ev,
                    &fg_exe,
                    &te_mgr,
                    &te_matcher,
                    &cb_te,
                    &cfg_te,
                )
            })),
        );

        // 鼠标槽 5 (MouseRemap)：共享 MouseRemapperController（Raw Input VID/PID + 后台定时器 + target_is_own_process + 全屏配置协同）
        let m_remap = Arc::clone(&self.mouse_remapper);
        let fg_ms = Arc::clone(&self.cached_fg_context);
        let bus_ms = Arc::clone(&self.actions_bus);
        let br_ms = Arc::clone(&self.bridge);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::MouseRemap,
            input_context_bits::DEFAULT_MOUSE_BYPASS_MASK,
            Some(Arc::new(move |ev| {
                let live_mods = query_live_modifier_mask_for_mouse();
                runtime_inbound::input_bridges::handle_mouse_remap_event(
                    ev,
                    live_mods,
                    &m_remap,
                    &fg_ms,
                    &bus_ms,
                    &br_ms,
                )
            })),
        );

        // 鼠标槽 7 (Gesture)：100% 纯原子无锁直通 GestureHookFilter -> Wait-Free SPSC 环形缓冲，
        // 彻底与 4 条后台手势线程隔离，0 互斥锁、0 堆分配、0 IPC、WM_MOUSEMOVE 恒返回 false！
        if let Some(gesture_rt) = self
            .gesture_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            self.arbitrator.set_mouse_slot(
                MouseSlotKind::Gesture,
                input_context_bits::DEFAULT_MOUSE_BYPASS_MASK
                    | input_context_bits::CAPTURE_OVERLAY
                    | input_context_bits::SCROLL_OVERLAY,
                Some(Arc::new(move |ev| {
                    if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
                        return false;
                    }
                    gesture_rt.on_low_level_mouse_event(ev)
                })),
            );
        }

        let st_mouse = Arc::clone(&self.stats);
        let te_clear_matcher = Arc::clone(&self.text_expander_matcher);
        let c_act = Arc::clone(self);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::MouseActivity,
            input_context_bits::SENSITIVE_PASSWORD_FIELD | input_context_bits::SESSION_LOCKED,
            Some(Arc::new(move |ev| {
                // 纯零阻塞活动统计 + 摇晃寻光标 + 鼠标点击清空 TextExpander 缓冲 + P3 鼠标特效冷唤醒
                let aux = runtime_inbound::input_bridges::aux_runtime();
                match ev.msg {
                    0x0201 => {
                        st_mouse.record_left_click();
                        if let Ok(mut g) = te_clear_matcher.try_lock() {
                            g.1.clear();
                        }
                        aux.on_mouse_click_for_spotlight(&c_act);
                    }
                    0x0204 => {
                        st_mouse.record_right_click();
                        if let Ok(mut g) = te_clear_matcher.try_lock() {
                            g.1.clear();
                        }
                        aux.on_mouse_click_for_spotlight(&c_act);
                    }
                    0x0207 => {
                        if let Ok(mut g) = te_clear_matcher.try_lock() {
                            g.1.clear();
                        }
                        aux.on_mouse_click_for_spotlight(&c_act);
                    }
                    0x020A | 0x020E => st_mouse.record_scroll(),
                    0x0200 => {
                        st_mouse.record_mouse_distance(1.0);
                        if let Ok(mut pt) = c_act.latest_cursor_xy.try_lock() {
                            *pt = Some((ev.x, ev.y));
                        }
                        aux.on_mouse_move_for_spotlight(&c_act, ev.x, ev.y, ev.timestamp_ms);
                    }
                    _ => {}
                }
                if ev.extra_info != TAG_INTERNAL_MOUSE && ev.extra_info != TAG_REMAPPER_OUTPUT {
                    crate::clipboard_ui_bridge::overlay_nav::on_clipboard_low_level_mouse_click(
                        &c_act, ev,
                    );
                }
                // 纯鼠标回显模式无锁原子 CAS 后台一次性冷唤醒 P3（仅离散点击与纵向滚轮，严禁阻塞热路径）
                if matches!(ev.msg, 0x0201 | 0x0204 | 0x0207 | 0x020A)
                    && ev.extra_info != TAG_INTERNAL_MOUSE
                    && ev.extra_info != TAG_REMAPPER_OUTPUT
                    && ev.extra_info != t3k_hooks::constants::TAG_SCROLL_CAPTURE_WHEEL
                {
                    crate::keycast_bridge::maybe_wake_overlay_for_keycast_mouse(
                        &c_act,
                        monotonic_ms(),
                    );
                }
                false
            })),
        );

        // 鼠标槽 1 (SelectionTranslate) & 键盘槽 8 (TripleSpace)
        runtime_inbound::wire_selection_translate_slot(self);
        runtime_inbound::wire_triple_space_translate_slot(self);
        // 剪贴板无焦点键盘导航 (#560) + 粘贴队列 Ctrl+V/Esc 低级接管 + 无焦点悬停滚轮转发
        crate::clipboard_ui_bridge::overlay_nav::wire_clipboard_overlay_interceptors(self);
        // 窗口管理 (WindowKit) P1 零阻塞键鼠仲裁桥接（Alt+Tab / 同应用速切 / Alt+拖拽 / 透明度滚轮 / 分屏右键与滚轮切布局）
        crate::window_manager_ctrl::wire_window_manager_input_slots(self);
    }

    /// 注册全部 **33 个具名全局热键** 与扩展具名热键（`"Toggle Screen Annotator"` / `"QuickTranslateZhConvert"`），并绑定实时域调度回调。
    fn register_thirty_three_global_hotkeys(self: &Arc<Self>, hk_mgr: &HotkeyManager) {
        let parse_def = |configured: &str| -> HotkeyDef {
            if configured.trim().is_empty() {
                HotkeyDef::default()
            } else {
                HotkeyDef::from_str_def(configured).unwrap_or_default()
            }
        };
        for spec in &NAMED_GLOBAL_HOTKEY_CATALOG {
            let cfg_ptr = format!("/hotkeys/{}", spec.name);
            let configured = self
                .config_store
                .get_value(&cfg_ptr)
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| spec.default_shortcut.to_string());
            let coord = Arc::clone(self);
            let hk_name = spec.name;
            let cb: HookHotkeyCallback = Arc::new(move || coord.dispatch_named_hotkey_action(hk_name));
            hk_mgr.register_hotkey(spec.name, parse_def(&configured), cb, spec.prefer_hook, false);
        }
        for &(hk_name, fallback_cfg_key) in &[
            ("Toggle Screen Annotator", Some("/hotkeys/Screen Annotator")),
            (HOTKEY_QUICK_TRANSLATE_ZH_CONVERT, None),
        ] {
            if hk_mgr.snapshot_all().iter().any(|s| s.name == hk_name) {
                continue;
            }
            let primary = format!("/hotkeys/{hk_name}");
            let configured = self
                .config_store
                .get_value(&primary)
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| {
                    fallback_cfg_key.and_then(|fb| {
                        self.config_store
                            .get_value(fb)
                            .and_then(|v| v.as_str().map(str::to_string))
                    })
                })
                .unwrap_or_default();
            let coord = Arc::clone(self);
            let cb: HookHotkeyCallback = Arc::new(move || coord.dispatch_named_hotkey_action(hk_name));
            hk_mgr.register_hotkey(hk_name, parse_def(&configured), cb, false, false);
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

    /// 同步 `/clipboard` 与 `/plugins/clipboard/enabled` 至运行态 `clipboard_mgr` 并通知 P2 GPUI 面板（防双向覆盖回滚）。
    pub fn sync_clipboard_settings_from_config(&self, changed_key: &str) {
        if changed_key == "/plugins/clipboard/enabled" {
            if let Some(plug_en) = self
                .config_store
                .get_value("/plugins/clipboard/enabled")
                .and_then(|v| v.as_bool())
            {
                let mut s = self.clipboard_mgr.get_settings();
                if s.enabled != plug_en {
                    s.enabled = plug_en;
                    let _ = self.clipboard_mgr.update_settings(s);
                }
                if self
                    .config_store
                    .get_value("/clipboard/enabled")
                    .and_then(|v| v.as_bool())
                    != Some(plug_en)
                {
                    let _ = self
                        .config_store
                        .set_value("/clipboard/enabled", json!(plug_en));
                }
            }
        } else {
            if let Some(clip_cfg) = self.config_store.get_value("/clipboard") {
                let _ = self.clipboard_mgr.hydrate_from_config_value(&clip_cfg);
            }
            let cur_en = self.clipboard_mgr.get_settings().enabled;
            if changed_key.starts_with("/clipboard") {
                if self
                    .config_store
                    .get_value("/plugins/clipboard/enabled")
                    .and_then(|v| v.as_bool())
                    != Some(cur_en)
                {
                    let _ = self
                        .config_store
                        .set_value("/plugins/clipboard/enabled", json!(cur_en));
                }
            } else if let Some(plug_en) = self
                .config_store
                .get_value("/plugins/clipboard/enabled")
                .and_then(|v| v.as_bool())
                && !plug_en
                && cur_en
            {
                let mut s = self.clipboard_mgr.get_settings();
                s.enabled = false;
                let _ = self.clipboard_mgr.update_settings(s);
            }
        }
        crate::clipboard_ui_bridge::push_clipboard_settings_to_gpui(self);
    }

    /// 响应 `WM_CLIPBOARDUPDATE`：0ms 非阻塞试探 + 5 级退避重试 + 错峰大图读取 + 录制态队列同步。
    pub fn handle_clipboard_update(self: &Arc<Self>) {
        crate::clipboard_ui_bridge::handle_clipboard_update_with_retry(self, false);
    }

    /// 消费一次性剪贴板后缘去抖 / 退避重试定时器 (`TIMER_ID_CLIPBOARD_DEBOUNCE`)。
    pub fn on_clipboard_debounce_timer(self: &Arc<Self>) {
        crate::clipboard_ui_bridge::handle_clipboard_update_with_retry(self, true);
    }

    /// 处理托盘与 `TaskbarCreated` 消息（系统双击阈值 + 多屏锚点 + Shift/0ms 原生降级菜单 + 禁用提示 Toast）。
    pub fn handle_tray_window_message(
        self: &Arc<Self>,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> bool {
        crate::clipboard_ui_bridge::tray_native::handle_tray_window_message_impl(
            self, msg, wparam, lparam,
        )
    }

    /// 同步 `/general/{trayLeftClickAction,trayLeftClickFeature,trayIconTheme,language}` 与通道标识至运行态 `TrayIconController`。
    pub fn sync_tray_settings_from_config(&self) {
        let mut settings = t3k_tray::TraySettings::default();
        if let Some(act) = self.config_store.get_value("/general/trayLeftClickAction").and_then(|v| v.as_str().map(str::to_string)) {
            settings.left_click_action = t3k_tray::TrayLeftClickAction::parse_or_default(&act);
        }
        if let Some(feat) = self.config_store.get_value("/general/trayLeftClickFeature").and_then(|v| v.as_str().map(str::to_string)) {
            settings.left_click_feature = t3k_tray::TrayLeftClickFeature::parse_or_default(&feat);
        }
        let theme = self.config_store.get_value("/general/trayIconTheme").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "system".to_string());
        settings.icon_theme = theme.clone();
        self.tray.update_settings(settings);

        let lang = self.config_store.get_value("/general/language").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "zh-CN".to_string());
        self.tray.set_language_tag(&lang);
        let is_beta = self.config_store.get_value("/update/channel").and_then(|v| v.as_str().map(|s| s.eq_ignore_ascii_case("beta"))).unwrap_or_else(|| crate::constants::APP_VERSION.contains('-'));
        self.tray.set_beta_channel(is_beta);
        if self.tray.is_created() {
            self.tray.refresh_theme_icon(&theme);
        }
    }

    /// 语言切换后立即向活跃 P3 `OverlayHost` 与 P2 剪贴板广播新语种与 RTL 标志。
    pub fn broadcast_language_change_to_residents(&self, resolved_lang: &str, is_rtl: bool) {
        if self.registry.resident_pid(ResidentRole::OverlayHost).is_some() {
            let _ = self.registry.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd(
                    "i18n",
                    "setLanguage",
                    json!({ "language": resolved_lang, "isRtl": is_rtl }),
                ),
                OutboundPriority::ControlHigh,
            );
        }
        if self.registry.resident_pid(ResidentRole::GpuiHost).is_some() {
            let _ = self.registry.send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(
                    "clipboard",
                    "setAppearance",
                    json!({ "languageTag": resolved_lang, "isRtl": is_rtl }),
                ),
                OutboundPriority::ControlHigh,
            );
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

    /// 轮询前景敏感密码区（更新 Bit 13）、全屏/远控热键让位、自动日夜主题巡检与客户端 QuickSwitch 状态位（100ms 节流）；
    /// 同时每 80ms 驱动一次 `poll_hot_corner_hover_tick` 以保证 `SetCursorPos` 触发角 `< 100ms` 响应。
    pub fn poll_foreground_input_guards(self: &Arc<Self>) {
        static LAST_FG_GUARD_MS: AtomicU64 = AtomicU64::new(0);
        static LAST_WATERMARK_CHECK_MS: AtomicU64 = AtomicU64::new(0);
        static LAST_ACTIVITY_PKTS: AtomicU64 = AtomicU64::new(0);
        let now = monotonic_ms();
        let prev = LAST_FG_GUARD_MS.load(Ordering::Relaxed);
        if prev == 0 || now.saturating_sub(prev) >= 100 {
            LAST_FG_GUARD_MS.store(now, Ordering::Relaxed);
            let _ = self
                .compliance
                .poll_foreground_sensitive_guard(&self.arbitrator, false);
            let _ = self.arbitrator.pull_coherence_client_bits();
            let (hwnd, exe, cls) = input_exec::probe_foreground_window_info();
            let is_fs = crate::keycast_bridge::is_keycast_fullscreen_exclusive(
                hwnd as usize,
                &cls,
                &exe,
            );
            self.cached_fg_fullscreen.store(is_fs, Ordering::Relaxed);
            if let Ok(mut guard) = self.cached_fg_context.try_lock() {
                *guard = (hwnd as usize, exe.clone(), cls.clone());
            }
            // 全屏/游戏模式暂停与远程桌面让位（严格对齐 main:main.cpp:270-335 顺序防死锁）
            let fs_mode = self
                .config_store
                .get_value("/general/fullscreenMode")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "smart".to_string());
            let fs_scope = if !is_fs {
                t3k_hooks::FullscreenSuspendScope::None
            } else if fs_mode.eq_ignore_ascii_case("strict") {
                t3k_hooks::FullscreenSuspendScope::StrictAll
            } else if fs_mode.eq_ignore_ascii_case("off") || fs_mode.eq_ignore_ascii_case("never") {
                t3k_hooks::FullscreenSuspendScope::None
            } else {
                t3k_hooks::FullscreenSuspendScope::SmartFullscreen
            };
            let _ = self.hotkeys.set_fullscreen_suspend_scope(fs_scope);
            let fs_suspended = fs_scope != t3k_hooks::FullscreenSuspendScope::None;
            self.kbd_remapper.set_fullscreen_suspended(fs_suspended);
            runtime_inbound::input_bridges::aux_runtime()
                .fullscreen_suspended
                .store(fs_suspended, Ordering::Relaxed);
            runtime_inbound::input_bridges::poll_remote_master_and_sync_muted(
                self,
                hwnd as usize,
                &exe,
                &cls,
                fs_suspended,
            );
            if !exe.is_empty() {
                self.kbd_remapper.update_foreground_process(&exe);
                self.mouse_remapper.update_foreground_process(&exe);
                let _ = self.hotkeys.update_foreground_process(&exe);
            }
            crate::clipboard_ui_bridge::overlay_nav::poll_clipboard_foreground_sync(self);
            crate::rpc_domains::system_ops::poll_auto_theme_schedule_tick(self);
            let ctx_bits = self.arbitrator.context_bits();
            let busy_bits = input_context_bits::CAPTURE_FREEZE
                | input_context_bits::CAPTURE_OVERLAY
                | input_context_bits::SCROLL_OVERLAY
                | input_context_bits::ANNOTATOR
                | input_context_bits::RECORDING
                | input_context_bits::WINDOW_PICKER_MODAL
                | input_context_bits::QUICK_SWITCH_ACTIVE;
            let cur_pkts = self.gesture_packet_count.load(Ordering::Relaxed);
            let prev_pkts = LAST_ACTIVITY_PKTS.swap(cur_pkts, Ordering::Relaxed);
            let is_busy = self.has_active_gesture_input()
                || (ctx_bits & busy_bits) != 0
                || cur_pkts != prev_pkts
                || self.shutting_down.load(Ordering::Acquire);
            let last_wm = LAST_WATERMARK_CHECK_MS.load(Ordering::Relaxed);
            if is_busy {
                self.idle_watermark_guard.record_activity(now);
            } else if !self.probe_mode && (last_wm == 0 || now.saturating_sub(last_wm) >= 1_000) {
                LAST_WATERMARK_CHECK_MS.store(now, Ordering::Relaxed);
                let sample = sample_process_memory_counters();
                let _ = self.evaluate_idle_watermark_trim(now, sample.private_bytes, false);
            }
        }
        runtime_inbound::poll_hot_corner_hover_tick(self);
    }

    /// 处理常驻域 P2/P3 通过双工管道主动推送的 `event` / `cmd` / `rpc`。
    pub fn handle_resident_inbound(self: &Arc<Self>, role: ResidentRole, env: &HostEnvelope) {
        if role == ResidentRole::OverlayHost && env.method == "pin.smartDropPasteFallback" {
            crate::clipboard_ui_bridge::smart_drop_paste::handle_pin_smart_drop_paste_fallback(
                self,
                &env.payload,
            );
            return;
        }
        runtime_inbound::handle_resident_inbound(self, role, env);
    }

    /// 向指定常驻子进程 (P2 `GpuiHost` / P3 `OverlayHost`) 推送硬件分档资源画像与记忆治理策略。
    pub fn push_resource_profile_to_resident(&self, role: ResidentRole) {
        let envs = crate::composition::build_resident_resource_profile_envelopes(
            &self.config_store,
            &self.resource_profile,
            role,
        );
        for env in envs {
            let _ = self
                .registry
                .send_resident_envelope(role, &env, t3k_ipc::OutboundPriority::Normal);
        }
    }

    fn on_resident_spawned(self: &Arc<Self>, role: ResidentRole, pid: u32) {
        if self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        if role == ResidentRole::GpuiHost {
            self.push_resource_profile_to_resident(ResidentRole::GpuiHost);
            return;
        }
        if role != ResidentRole::OverlayHost {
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
        self.overlay_host_running.store(true, Ordering::Release);
        self.push_resource_profile_to_resident(ResidentRole::OverlayHost);
        self.sync_overlay_tool_settings_from_config();
        self.push_gesture_visual_config_to_overlay();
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
                        coord.overlay_host_running.store(false, Ordering::Release);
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
        crate::window_manager_ctrl::WindowManagerLiveState::global().reset_transient_overlay_state();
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
        self.overlay_host_running.store(true, Ordering::Release);
        self.push_resource_profile_to_resident(ResidentRole::OverlayHost);
        self.sync_overlay_tool_settings_from_config();
        self.push_gesture_visual_config_to_overlay();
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
            Ok(srv) => { *self.cli_pipe_server.lock().unwrap_or_else(|p| p.into_inner()) = Some(srv); }
            Err(err) => { t3k_warn!("启动 CliControlPipeServer 失败: {err}"); }
        }
    }

    #[inline]
    pub(crate) fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    pub(crate) fn pin_startup_restore_done(&self) -> Arc<AtomicBool> {
        let map = pin_startup_restore_done_map();
        let mut g = map.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(g.entry(self as *const Self as usize).or_insert_with(|| Arc::new(AtomicBool::new(false))))
    }

    pub(crate) fn input_hook_thread_mutex(&self) -> &Mutex<Option<DedicatedInputHookThread>> {
        &self.input_hook_thread
    }

    fn install_win32_hooks(&self) {
        let mut slot = self.input_hook_thread.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_some() { return; }
        match DedicatedInputHookThread::start(Arc::clone(&self.keyboard_hook), Arc::clone(&self.mouse_hook)) {
            Ok(handle) => *slot = Some(handle),
            Err(err) => t3k_error!("启动独立低级输入钩子线程失败: {err}"),
        }
    }

    fn uninstall_win32_hooks(&self, is_os_shutdown: bool) {
        let handle = self.input_hook_thread.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(h) = handle {
            if is_os_shutdown { h.fast_detach_for_os_shutdown(); std::mem::forget(h); } else { h.stop(); }
        }
    }

    /// 退出 / `0x280` 关机刷盘：脱钩、恢复全部托盘最小化外部窗、刷清磁盘配置与统计、停止子域（严守 `DEMAND_START`）。
    pub fn shutdown_and_flush(&self, is_os_shutdown: bool) {
        self.shutting_down.store(true, Ordering::Release);
        self.overlay_host_running.store(false, Ordering::Release);
        self.overlay_watcher_gen.fetch_add(1, Ordering::AcqRel);
        self.uninstall_win32_hooks(is_os_shutdown);
        if let Ok(mut timer_slot) = runtime_inbound::input_bridges::aux_runtime()
            .mouse_remap_timer
            .lock()
            && let Some(driver) = timer_slot.take()
        {
            driver.stop();
        }
        if !is_os_shutdown {
            runtime_inbound::input_bridges::shutdown_te_clipboard_owner_host();
        }
        if let Some(mut rem_daemon) = self
            .todo_reminder_daemon
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            rem_daemon.stop();
        }
        if let Some(rt) = self
            .gesture_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            rt.stop(is_os_shutdown);
        }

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
        let _ = crate::pin_ledger_bridge::persist_pin_session_on_shutdown(self);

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
        crate::settings_compat_rpc::flush_stats_ledger_to_disk(&self.data_dir, &self.stats);
    }

    pub(crate) fn cleanup_probe_temp_dir(&self) {
        runtime_inbound::input_bridges::cleanup_coordinator_aux_state(self);
        if let Ok(mut g) = pin_startup_restore_done_map().lock() {
            g.remove(&(self as *const Self as usize));
        }
        if let Ok(mut g) = self.probe_clip_dir.lock()
            && let Some(dir) = g.take()
        {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

fn pin_startup_restore_done_map() -> &'static Mutex<HashMap<usize, Arc<AtomicBool>>> {
    static MAP: OnceLock<Mutex<HashMap<usize, Arc<AtomicBool>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sync_atomic_stats_from_config_store(config_store: &ConfigStore, stats: &AtomicInputStats) {
    let enabled = config_store.get_value("/stats/enabled").and_then(|v| v.as_bool()).unwrap_or(true);
    let count_repeat = config_store.get_value("/stats/countKeyRepeat").and_then(|v| v.as_bool()).unwrap_or(false);
    stats.set_collection_enabled(enabled);
    stats.set_count_key_repeat(count_repeat);
}

#[allow(dead_code)]
pub(crate) fn resolve_stats_persist_read_path(data_dir: &std::path::Path) -> PathBuf {
    let primary = data_dir.join("stats").join(STATS_PERSIST_FILENAME);
    if primary.is_file() { return primary; }
    let root_stats = data_dir.join(STATS_PERSIST_FILENAME);
    if root_stats.is_file() { return root_stats; }
    let legacy = data_dir.join(LEGACY_STATS_PERSIST_FILENAME);
    if legacy.is_file() { legacy } else { primary }
}

impl Drop for P1RuntimeCoordinator {
    fn drop(&mut self) {
        self.uninstall_win32_hooks(false);
        if let Ok(mut g) = self.gesture_runtime.lock()
            && let Some(rt) = g.take()
        {
            rt.stop(false);
        }
        self.arbitrator.clear_stream_sink();
        self.cleanup_probe_temp_dir();
    }
}

pub(crate) fn should_push_resource_profile_for_config_key(key: &str) -> bool {
    key == WILDCARD_NOTIFICATION_KEY
        || key == "/general"
        || key.starts_with("/general/")
        || key == "/search"
        || key.starts_with("/search/")
        || key == "/ocr"
        || key.starts_with("/ocr/")
}

fn query_live_modifier_mask_for_mouse() -> u8 {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let mut mask = 0u8;
        unsafe {
            if (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0 {
                mask |= t3k_hooks::constants::APP_MOD_MASK_CTRL;
            }
            if (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0 {
                mask |= t3k_hooks::constants::APP_MOD_MASK_SHIFT;
            }
            if (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0 {
                mask |= t3k_hooks::constants::APP_MOD_MASK_ALT;
            }
            if ((GetAsyncKeyState(i32::from(VK_LWIN.0)) as u16
                | GetAsyncKeyState(i32::from(VK_RWIN.0)) as u16)
                & 0x8000)
                != 0
            {
                mask |= t3k_hooks::constants::APP_MOD_MASK_WIN;
            }
        }
        mask
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(test)]
#[path = "runtime_wiring_tests.rs"]
mod tests;

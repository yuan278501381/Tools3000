//! P1 主核运行期真实接线中枢 (`runtime_wiring.rs` — `P1RuntimeCoordinator`)。

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

use serde_json::json;
use t3k_actions::BuiltinCommandBus;
use t3k_clipboard::{ClipboardManager, DebounceDecision};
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
use t3k_tray::{TrayIconController, TrayLeftClickFeature, TrayWindowEvent};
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
    self, InputStreamRingHost, resolve_high_dpi_tray_icon_handle,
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

const STATS_PERSIST_FILENAME: &str = "stats.json";
const LEGACY_STATS_PERSIST_FILENAME: &str = "input_stats.json";

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn AddClipboardFormatListener(hwnd: HWND) -> i32;
    fn RemoveClipboardFormatListener(hwnd: HWND) -> i32;
    fn GetClipboardSequenceNumber() -> u32;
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
            text_expander_matcher: Arc::new(Mutex::new((init_fp, init_matcher))),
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
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/features/") || key.starts_with("/ocr/") || key.starts_with("/hotkeys/") || key.starts_with("/plugins/capture") {
                c_watch.sync_hotkeys_from_config();
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/hotkeys/") || key.starts_with("/actions/") {
                runtime_inbound::sync_workflow_hotkeys_from_config(&c_watch);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/gesture") || key.starts_with("/hotCorner") || key.starts_with("/plugins/gesture") || key == "/search/pipeToken" {
                c_watch.sync_gesture_keep_warm_from_config();
                runtime_inbound::sync_gesture_and_hotcorner_from_config(&c_watch);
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
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/spotlight") || key.starts_with("/screenAnnotator") {
                c_watch.sync_overlay_tool_settings_from_config();
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/keycast") || key == "/plugins/keycast/enabled" {
                crate::keycast_bridge::sync_keycast_settings_from_config(&c_watch, key);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/clipboard") || key == "/plugins/clipboard/enabled" {
                c_watch.sync_clipboard_settings_from_config(key);
            }
            if key == WILDCARD_NOTIFICATION_KEY || key == "/general" || key.starts_with("/general/") || key == "/network" || key.starts_with("/network/") {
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

        // 鼠标槽 5 (MouseRemap)：共享 MouseRemapperController（try_lock 非阻塞快路径，杜绝钩子线程抢锁）
        let m_remap = Arc::clone(&self.mouse_remapper);
        let fg_ms = Arc::clone(&self.cached_fg_context);
        let bus_ms = Arc::clone(&self.actions_bus);
        let br_ms = Arc::clone(&self.bridge);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::MouseRemap,
            input_context_bits::DEFAULT_MOUSE_BYPASS_MASK,
            Some(Arc::new(move |ev| {
                if ev.msg == 0x0200
                    || ev.extra_info == TAG_INTERNAL_MOUSE
                    || ev.extra_info == TAG_REMAPPER_OUTPUT
                {
                    return false;
                }
                let (_, fg_exe, _) = fg_ms
                    .try_lock()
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
        let c_act = Arc::clone(self);
        self.arbitrator.set_mouse_slot(
            MouseSlotKind::MouseActivity,
            input_context_bits::SENSITIVE_PASSWORD_FIELD | input_context_bits::SESSION_LOCKED,
            Some(Arc::new(move |ev| {
                // 纯零阻塞活动统计（触发角悬停已由 80ms 主线程定时器安全评估，严禁在 WH_MOUSE_LL 热路径里调 EnumDisplayMonitors 或跨进程发管道！）
                match ev.msg {
                    0x0201 => st_mouse.record_left_click(),
                    0x0204 => st_mouse.record_right_click(),
                    0x020A | 0x020E => st_mouse.record_scroll(),
                    0x0200 => {
                        st_mouse.record_mouse_distance(1.0);
                        if let Ok(mut pt) = c_act.latest_cursor_xy.try_lock() {
                            *pt = Some((ev.x, ev.y));
                        }
                    }
                    _ => {}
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

        // 鼠标槽 1 (SelectionTranslate)：零剪贴板污染拖拽/双击选区浮标触发（已拆入 runtime_inbound::selection_translate）
        runtime_inbound::wire_selection_translate_slot(self);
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

    /// 响应 `WM_CLIPBOARDUPDATE`：经唯一 `ScopedClipboardSession` 读取，执行敏感格式拦截、
    /// 来源应用识别、Excel/WPS 表格保护与图片/文件/富文本全格式采集；命中 85ms 去抖窗口时自动挂载一次性后缘补采定时器，绝不丢单。
    pub fn handle_clipboard_update(&self) {
        if self
            .compliance
            .should_suppress_clipboard_capture(&self.arbitrator, &self.config_store)
        {
            return;
        }
        let seq = unsafe { GetClipboardSequenceNumber() };
        match self
            .clipboard_mgr
            .evaluate_clipboard_update(seq, monotonic_ms())
        {
            DebounceDecision::Accept => {}
            DebounceDecision::Debounced { retry_after_ms } => {
                let hwnd_raw = self.bound_hwnd.load(Ordering::Acquire);
                if hwnd_raw != 0 {
                    let delay = retry_after_ms.saturating_add(10).clamp(15, 250) as u32;
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                            Some(HWND(hwnd_raw as *mut c_void)),
                            crate::message_loop::TIMER_ID_CLIPBOARD_DEBOUNCE,
                            delay,
                            None,
                        );
                    }
                }
                return;
            }
            DebounceDecision::SuppressedInternal | DebounceDecision::DuplicateSequence => {
                return;
            }
        }

        let hwnd_raw = self.bound_hwnd.load(Ordering::Acquire) as usize;
        let _ = crate::clipboard_win32::capture_clipboard_update_into_manager(
            &self.clipboard_mgr,
            hwnd_raw,
        );
    }

    /// 消费一次性剪贴板后缘去抖定时器 (`TIMER_ID_CLIPBOARD_DEBOUNCE`)。
    pub fn on_clipboard_debounce_timer(&self) {
        let hwnd_raw = self.bound_hwnd.load(Ordering::Acquire);
        if hwnd_raw != 0 {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    crate::message_loop::TIMER_ID_CLIPBOARD_DEBOUNCE,
                );
            }
        }
        self.handle_clipboard_update();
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
        static LAST_WATERMARK_CHECK_MS: AtomicU64 = AtomicU64::new(0);
        static LAST_ACTIVITY_PKTS: AtomicU64 = AtomicU64::new(0);
        let now = monotonic_ms();
        let prev = LAST_FG_GUARD_MS.load(Ordering::Relaxed);
        if prev == 0 || now.saturating_sub(prev) >= 240 {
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
                *guard = (hwnd as usize, exe.clone(), cls);
            }
            if !exe.is_empty() {
                self.kbd_remapper.update_foreground_process(&exe);
                self.mouse_remapper.update_foreground_process(&exe);
                let _ = self.hotkeys.update_foreground_process(&exe);
            }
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
        let hotkeys = Arc::new(HotkeyManager::new(Arc::clone(&hk_switch) as Arc<dyn OsHotkeyBackend>));
        let actions_bus = Arc::new(BuiltinCommandBus::new());
        let registry = Arc::new(ManagedChildRegistry::new(ns.clone(), PathBuf::from("."), dir.clone()));
        let coord = P1RuntimeCoordinator::bootstrap(
            ns, PathBuf::from("."), dir.clone(), Arc::clone(&store), event_bus, Arc::clone(&caps),
            Arc::new(ResourceProfileSnapshot::probe_base_for_data_dir(&dir)), bridge,
            Arc::clone(&stats), hotkeys, hk_switch, actions_bus, registry, false,
        ).unwrap();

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

        // 验证 1000Hz 键鼠事件通过 InputArbitrator 流汇与 key_up 防卡键 + /stats 热配置同步
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'K' as u32, now_tick_ms: 100, ..Default::default() });
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'K' as u32, now_tick_ms: 105, ..Default::default() });
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'K' as u32, is_key_up: true, now_tick_ms: 110, ..Default::default() });
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'K' as u32, now_tick_ms: 115, ..Default::default() });
        assert_eq!(stats.drain_delta().total_keys, 2);
        let _ = store.set_value("/stats/enabled", json!(false));
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'M' as u32, now_tick_ms: 120, ..Default::default() });
        assert_eq!(stats.drain_delta().total_keys, 0);
        let _ = store.set_value("/stats/enabled", json!(true));
        let _ = store.set_value("/stats/countKeyRepeat", json!(true));
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'M' as u32, now_tick_ms: 125, ..Default::default() });
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'M' as u32, now_tick_ms: 130, ..Default::default() });
        assert_eq!(stats.drain_delta().total_keys, 2);
        // 留存 1 次未排空按键确保 shutdown_and_flush 触发 flush_stats_ledger_to_disk 落盘
        coord.keyboard_hook().dispatch_event(KeyboardHookEvent { vk_code: b'N' as u32, now_tick_ms: 135, ..Default::default() });

        // 验证关闭清理与统计落盘 (主路径 stats/stats.json + 依次回退兼容 data_dir/stats.json 与 input_stats.json)
        let (legacy_stats, root_stats, primary_stats) = (dir.join(LEGACY_STATS_PERSIST_FILENAME), dir.join(STATS_PERSIST_FILENAME), dir.join("stats").join("stats.json"));
        std::fs::write(&legacy_stats, "{}").unwrap();
        assert_eq!(resolve_stats_persist_read_path(&dir), legacy_stats);
        std::fs::write(&root_stats, "{}").unwrap();
        assert_eq!(resolve_stats_persist_read_path(&dir), root_stats);
        coord.shutdown_and_flush(false);
        assert!(primary_stats.is_file());
        assert_eq!(resolve_stats_persist_read_path(&dir), primary_stats);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_unexpected_exit_resets_transient_bits_and_triggers_fast_rebuild_with_ledger() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use super::super::managed_registry::{ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest};
        use super::super::pin_session_ssot::{LedgerRect, PinSessionRecord};
        struct FakeOverlayBackend { next_pid: AtomicU32, spawns: Mutex<Vec<ManagedSpawnRequest>> }
        impl ManagedProcessBackend for FakeOverlayBackend {
            fn is_current_process_elevated(&self) -> bool { false }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                self.spawns.lock().unwrap().push(req.clone());
                Ok(ManagedSpawnOutcome { pid, launched_demoted_medium_il: false, bound_to_job_object: false, foreground_granted: false })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool { true }
            fn terminate_pid(&self, _pid: u32) -> bool { true }
            fn allow_set_foreground(&self, _pid: u32) -> bool { true }
        }
        let dir = std::env::temp_dir().join(format!("t3k_rt_ov_rebuild_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kOvRebuild_{}", std::process::id());
        ns.allow_scm_service = false;
        let backend = Arc::new(FakeOverlayBackend { next_pid: AtomicU32::new(7100), spawns: Mutex::new(Vec::new()) });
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

    #[test]
    fn resource_profile_hot_push_matches_domain_root_keys_and_watermark_guard_enforces_idle_policy() {
        for key in [WILDCARD_NOTIFICATION_KEY, "/general", "/general/gpuiMemoryPolicy", "/search", "/search/keepWindowResident", "/ocr", "/ocr/backend"] {
            assert!(should_push_resource_profile_for_config_key(key), "expected hot push for {key}");
        }
        for key in ["/hotkeys/list", "/clipboard/enabled", "/gesture/keepWarm"] {
            assert!(!should_push_resource_profile_for_config_key(key), "unexpected hot push for {key}");
        }

        let dir = std::env::temp_dir().join(format!("t3k_rt_wm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kWm_{}", std::process::id());
        let reg = Arc::new(ManagedChildRegistry::new(ns.clone(), PathBuf::from("."), dir.clone()));
        let ledger = Arc::new(OverlaySessionLedger::new(&ns.prefix, std::process::id(), Some(&dir), true));
        let coh = Arc::new(SharedInputCoherence::new());
        let arb = Arc::new(InputArbitrator::new(Some(Arc::clone(&coh))));
        let ms = Arc::new(MouseStreamCore::new());
        let hk_sw = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let coord = make_test_coord(ns, dir.clone(), reg, ledger, coh, arb, ms, hk_sw);
        let threshold = coord.idle_watermark_guard.idle_threshold_ms();
        let over_ws = coord.idle_watermark_guard.watermark_bytes().saturating_add(4 * 1024 * 1024);
        assert!(!coord.evaluate_idle_watermark_trim(10_000, over_ws, true));
        assert!(!coord.evaluate_idle_watermark_trim(10_000 + threshold / 2, over_ws, false));
        assert!(coord.evaluate_idle_watermark_trim(10_000 + threshold + 500, over_ws, false));

        // 校验扩展全局热键 Toggle Screen Annotator (含 /hotkeys/Screen Annotator 回退) 与 QuickTranslateZhConvert 注册、重绑与触发闭环
        let _ = coord.config_store.set_value("/hotkeys/Screen Annotator", json!("Ctrl+Alt+F7"));
        coord.register_thirty_three_global_hotkeys(&coord.hotkeys);
        let snaps = coord.hotkeys.snapshot_all();
        assert!(snaps.iter().any(|s| s.name == "Toggle Screen Annotator" && s.def == HotkeyDef::from_str_def("Ctrl+Alt+F7").unwrap()));
        assert!(snaps.iter().any(|s| s.name == HOTKEY_QUICK_TRANSLATE_ZH_CONVERT));
        let rebound = HotkeyDef::from_str_def("Ctrl+Alt+F8").unwrap();
        assert!(coord.hotkeys.rebind_hotkey("Toggle Screen Annotator", rebound, false));
        let ann_id = coord.hotkeys.snapshot_all().into_iter().find(|s| s.name == "Toggle Screen Annotator").unwrap().id;
        assert!(coord.hotkeys.handle_wm_hotkey(ann_id));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[allow(clippy::too_many_arguments)]
    fn make_test_coord(
        ns: RuntimeNamespace, dir: PathBuf, registry: Arc<ManagedChildRegistry>, ledger: Arc<OverlaySessionLedger>,
        coherence: Arc<SharedInputCoherence>, arbitrator: Arc<InputArbitrator>, mouse_stream: Arc<MouseStreamCore>, hotkey_switch: Arc<SwitchableOsHotkeyBackend>,
    ) -> Arc<P1RuntimeCoordinator> {
        let profile = Arc::new(ResourceProfileSnapshot::default());
        let idle_watermark_guard = QuietIdleWatermarkGuard::from_budgets(&profile.budgets, true);
        Arc::new(P1RuntimeCoordinator {
            namespace: ns, data_dir: dir.clone(), probe_mode: true, config_store: Arc::new(ConfigStore::new()), persisted_config: None,
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()), resource_profile: profile, idle_watermark_guard,
            force_no_keep_warm: AtomicBool::new(false), bridge: Arc::new(MessageBridge::new()),
            compliance: Arc::new(ComplianceGuard::open(Some(&dir), true)), registry, ledger, arbitrator,
            coherence: Arc::clone(&coherence), mouse_stream: Arc::clone(&mouse_stream),
            keyboard_hook: Arc::new(KeyboardHookEngine::with_arbitrator(Some(coherence), Arc::new(InputArbitrator::default()))),
            mouse_hook: Arc::new(MouseHookEngine::with_arbitrator(Some(mouse_stream), Arc::new(InputArbitrator::default()))),
            hotkeys: Arc::new(HotkeyManager::new(Arc::clone(&hotkey_switch) as Arc<dyn OsHotkeyBackend>)), hotkey_switch,
            actions_bus: Arc::new(BuiltinCommandBus::new()), tray: Arc::new(TrayIconController::with_win32_backend()),
            clipboard_mgr: Arc::new(ClipboardManager::open(dir.join("clip"), Arc::new(EventBus::new()))),
            stats: Arc::new(AtomicInputStats::new()), kbd_remapper: Arc::new(KeyboardRemapperController::new(KeyboardRemapperSettings::default())),
            mouse_remapper: Arc::new(MouseRemapperController::new(MouseRemapperSettings::default())), text_expander_mgr: Arc::new(TextExpanderManager::default()),
            text_expander_matcher: Arc::new(Mutex::new((0, TextExpanderMatcher::new()))), gesture_shared: Arc::new(GestureSharedState::new()),
            gesture_runtime: Mutex::new(None), input_hook_thread: Mutex::new(None), keycast_state: Arc::new(Mutex::new(KeycastStateMachine::new(KeycastSettings::default()))),
            keycast_kb_tracker: Arc::new(Mutex::new(crate::keycast_bridge::KeycastKeyboardTracker::new())),
            cached_fg_context: Arc::new(Mutex::new((0, String::new(), String::new()))), cached_fg_fullscreen: Arc::new(AtomicBool::new(false)),
            keycast_mouse_wake_enabled: Arc::new(AtomicBool::new(true)), keycast_mouse_wake_inflight: Arc::new(AtomicBool::new(false)),
            keycast_mouse_wake_last_ms: Arc::new(AtomicU64::new(0)), overlay_host_running: Arc::new(AtomicBool::new(false)),
            input_stream_ring: Mutex::new(None), cli_pipe_server: Mutex::new(None), update_service: RwLock::new(None),
            dialog_module: RwLock::new(None), search_module: RwLock::new(None), dialog_win32_host: Mutex::new(None),
            app_volume: Arc::new(t3k_capture_record::AppVolumeController::new()), audio_bridge: Arc::new(crate::audio_bridge::RecordingAudioBridge::new()),
            gesture_packet_count: Arc::new(AtomicU64::new(0)), latest_cursor_xy: Mutex::new(None), hot_corner_tracker: Mutex::new(HotCornerRuntimeTracker::default()),
            cached_monitors: Mutex::new((0, Vec::new())), bound_hwnd: AtomicIsize::new(0), clipboard_listener_installed: AtomicBool::new(false),
            last_visual_rev: AtomicU64::new(0), overlay_watcher_gen: AtomicU64::new(0), shutting_down: AtomicBool::new(false),
        })
    }
}

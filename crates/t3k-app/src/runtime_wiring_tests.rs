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
            force_no_keep_warm: AtomicBool::new(false), autostart_launch: AtomicBool::new(false), bridge: Arc::new(MessageBridge::new()),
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
            keycast_docked: AtomicBool::new(false),
            keycast_worker: crate::keycast_bridge::KeycastKeyboardWorker::new(false),
            cached_fg_context: Arc::new(Mutex::new((0, String::new(), String::new()))), cached_fg_fullscreen: Arc::new(AtomicBool::new(false)),
            keycast_mouse_wake_enabled: Arc::new(AtomicBool::new(true)), keycast_mouse_wake_inflight: Arc::new(AtomicBool::new(false)),
            keycast_mouse_wake_last_ms: Arc::new(AtomicU64::new(0)), overlay_host_running: Arc::new(AtomicBool::new(false)),
            input_stream_ring: Mutex::new(None), cli_pipe_server: Mutex::new(None), update_service: RwLock::new(None),
            dialog_module: RwLock::new(None), search_module: RwLock::new(None),
            domain_sync: RwLock::new(None), domain_sync_scheduler: Mutex::new(None),
            overlays_module: RwLock::new(None), lua_execute_handler: RwLock::new(None),
            dialog_win32_host: Mutex::new(None),
            todo_reminder_daemon: Mutex::new(None),
            app_volume: Arc::new(t3k_capture_record::AppVolumeController::new()), audio_bridge: Arc::new(crate::audio_bridge::RecordingAudioBridge::new()),
            gesture_packet_count: Arc::new(AtomicU64::new(0)), latest_cursor_xy: Mutex::new(None), hot_corner_tracker: Mutex::new(HotCornerRuntimeTracker::default()),
            cached_monitors: Mutex::new((0, Vec::new())), bound_hwnd: AtomicIsize::new(0), clipboard_listener_installed: AtomicBool::new(false),
            last_visual_rev: AtomicU64::new(0), overlay_watcher_gen: AtomicU64::new(0), shutting_down: AtomicBool::new(false),
            probe_clip_dir: Mutex::new(None),
        })
    }

    #[test]
    fn p0_g1_g2_and_overlays_bridges_persist_sync_and_drive_ipc() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use t3k_extension_sdk::RpcRequest;
        use super::super::composition::{HostBootConfig, HostCompositionRoot};
        use super::super::managed_registry::{
            ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };

        let dir = std::env::temp_dir().join(format!("t3k_p0_bridges_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config")).unwrap();
        // 写入磁盘配置，验证启动时 OverlaysFeatureModule 水合 + QuickLook 统一默认值
        std::fs::write(
            dir.join("config").join("config.json"),
            r#"{"spotlight":{"doubleCtrlMode":"cinema_zoom","zoomFactor":2.4},"quickLook":{"adapters":{"totalCommander":false}},"tempDelete":{"flag":true}}"#,
        )
        .unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kBridgesTest_{}", std::process::id());
        ns.allow_scm_service = false;

        let root = HostCompositionRoot::bootstrap(HostBootConfig {
            namespace: ns.clone(),
            data_dir: dir.clone(),
            bin_dir: dir.clone(),
            probe_mode: false,
        })
        .expect("bootstrap non-probe root");

        // 1. P0-25: 启动统一 /quicklook 与 /plugins/quick_look/enabled 默认 true，且保留历史适配器字段
        assert_eq!(
            root.config().get_value("/plugins/quick_look/enabled"),
            Some(json!(true))
        );
        assert_eq!(
            root.config().get_value("/quicklook/enabled"),
            Some(json!(true))
        );
        assert_eq!(
            root.config().get_value("/quicklook/adapters/totalCommander"),
            Some(json!(false))
        );

        // 2. P0-A1: 启动后 OverlaysFeatureModule 已同步磁盘 /spotlight 配置
        let sp_get = root.dispatch_rpc(RpcRequest {
            method: "spotlight.getSettings".to_string(),
            trace_id: "ov-1".to_string(),
            payload: json!({}),
        });
        assert!(sp_get.ok);
        assert_eq!(sp_get.data.unwrap()["doubleCtrlMode"], json!("cinema_zoom"));

        // 3. P0-G2: remove() 与通配 replace_root 必须真落盘并在重载后保持一致
        let _ = root.config().remove("/tempDelete/flag").unwrap();
        let upd_sp = root.dispatch_rpc(RpcRequest {
            method: "spotlight.updateSettings".to_string(),
            trace_id: "ov-2".to_string(),
            payload: json!({ "doubleCtrlMode": "cinema_zoom_ring" }),
        });
        assert!(upd_sp.ok);
        root.coordinator().flush_persisted_config_now();

        let _ = root.config().replace_root(
            json!({
                "spotlight": { "doubleCtrlMode": "cinema_zoom_ring", "zoomFactor": 3.0 },
                "general": { "theme": "dark" }
            }),
            WILDCARD_NOTIFICATION_KEY,
        );
        root.coordinator().flush_persisted_config_now();
        root.coordinator().shutdown_and_flush(false);

        let (reloaded, _) = PersistedConfigManager::open(&dir.join("config")).unwrap();
        assert_eq!(reloaded.store().get_value("/tempDelete/flag"), None);
        assert_eq!(
            reloaded.store().get_value("/spotlight/doubleCtrlMode"),
            Some(json!("cinema_zoom_ring"))
        );
        assert_eq!(
            reloaded.store().get_value("/general/theme"),
            Some(json!("dark"))
        );
        drop(reloaded);

        // 4. P0-G1 & P0-A2 & P0-23: 经真实命名管道客户端连接 Mock GpuiHost 与 OverlayHost，校验 domainsInvalidated / translate:settingsChanged / SpotlightShow / AnnotatorToggle 真实发包
        use t3k_extension_sdk::FeatureModule;
        let captured_gpui: Arc<Mutex<Vec<HostEnvelope>>> = Arc::new(Mutex::new(Vec::new()));
        let captured_ov: Arc<Mutex<Vec<HostEnvelope>>> = Arc::new(Mutex::new(Vec::new()));
        struct MockUiBackend {
            next_pid: AtomicU32,
            gpui_sink: Arc<Mutex<Vec<HostEnvelope>>>,
            ov_sink: Arc<Mutex<Vec<HostEnvelope>>>,
        }
        impl ManagedProcessBackend for MockUiBackend {
            fn is_current_process_elevated(&self) -> bool { false }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                let pipe_prefix = req
                    .args
                    .windows(2)
                    .find(|w| w[0] == "--pipe")
                    .map(|w| w[1].clone());
                if let Some(prefix) = pipe_prefix {
                    let sink = if req.executable.to_string_lossy().contains("GpuiHost") {
                        Arc::clone(&self.gpui_sink)
                    } else {
                        Arc::clone(&self.ov_sink)
                    };
                    let names = t3k_ipc::DuplexPipeNames {
                        prefix: prefix.clone(),
                        c2h_pipe: format!("{prefix}_c2h"),
                        h2c_pipe: format!("{prefix}_h2c"),
                        sddl: String::new(),
                    };
                    std::thread::spawn(move || {
                        if let Ok(client) = t3k_ipc::DuplexPipeClient::connect(
                            &names,
                            std::time::Duration::from_secs(2),
                        ) {
                            while let Ok(env) = client.recv(t3k_ipc::FrameLimit::Ui32MiB) {
                                sink.lock().unwrap().push(env);
                            }
                        }
                    });
                }
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: false,
                    bound_to_job_object: false,
                    foreground_granted: false,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool { true }
            fn terminate_pid(&self, _pid: u32) -> bool { true }
            fn allow_set_foreground(&self, _pid: u32) -> bool { true }
        }
        let reg = Arc::new(ManagedChildRegistry::with_backend(
            ns.clone(),
            dir.clone(),
            dir.clone(),
            Arc::new(MockUiBackend {
                next_pid: AtomicU32::new(6100),
                gpui_sink: Arc::clone(&captured_gpui),
                ov_sink: Arc::clone(&captured_ov),
            }),
        ));
        let bridge = Arc::new(MessageBridge::new());
        let gpui_pid = reg
            .ensure_resident(ResidentRole::GpuiHost, Some(Arc::clone(&bridge)), None, true, 100)
            .unwrap();
        let ov_pid = reg
            .ensure_resident(ResidentRole::OverlayHost, Some(Arc::clone(&bridge)), None, true, 100)
            .unwrap();
        assert!(gpui_pid > 0 && ov_pid > 0);
        // 短暂等待命名管道读取线程就绪
        std::thread::sleep(std::time::Duration::from_millis(60));

        let ds = Arc::new(t3k_config::ConfigDomainSyncBridge::new());
        let tr = Arc::new(t3k_translate::TranslateService::new(Arc::new(ConfigStore::new())));
        let hk_sw = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let coord = make_test_coord(
            ns,
            dir.clone(),
            Arc::clone(&reg),
            Arc::new(OverlaySessionLedger::new("Test", std::process::id(), Some(&dir), true)),
            Arc::new(SharedInputCoherence::new()),
            Arc::new(InputArbitrator::default()),
            Arc::new(MouseStreamCore::new()),
            hk_sw,
        );
        runtime_wiring_sync::attach_foundation_sync_bridges(&ds, &tr, &coord);
        let ov_mod = runtime_wiring_sync::build_overlays_module_with_bridges(&coord, &ds);
        let mut ov_router = t3k_extension_sdk::RpcRouter::new();
        ov_mod.register_rpc(&mut ov_router).unwrap();

        // P0-G1: domain_sync.start() 已激活，on_config_key_changed + flush_pending 发出 settings:domainsInvalidated
        ds.on_config_key_changed("/capture/format");
        ds.flush_pending();

        // P0-23: TranslateService::update_settings_from_ui_json 触发 translate:settingsChanged & settings:domainsInvalidated
        let _ = tr.update_settings_from_ui_json(&json!({ "promptPreset": "fluent" })).unwrap();

        // P0-A2: spotlight.trigger / dismiss / screenAnnotator.toggle 真实推送 P3 OverlayHost
        let sp_trig = ov_router.dispatch(&RpcRequest {
            method: "spotlight.trigger".to_string(),
            trace_id: "ov-t".to_string(),
            payload: json!({ "x": 120, "y": 240, "nowMs": 1000 }),
        });
        assert!(sp_trig.ok);
        let sp_dis = ov_router.dispatch(&RpcRequest {
            method: "spotlight.dismiss".to_string(),
            trace_id: "ov-d".to_string(),
            payload: json!({ "nowMs": 1200 }),
        });
        assert!(sp_dis.ok);
        let ann_tog = ov_router.dispatch(&RpcRequest {
            method: "screenAnnotator.toggle".to_string(),
            trace_id: "an-t".to_string(),
            payload: json!({}),
        });
        assert!(ann_tog.ok);

        // 等待命名管道异步消费到达
        for _ in 0..40 {
            let g_len = captured_gpui.lock().unwrap().len();
            let o_len = captured_ov.lock().unwrap().len();
            if g_len >= 3 && o_len >= 4 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        {
            let gpui_msgs = captured_gpui.lock().unwrap();
            assert!(
                gpui_msgs.iter().any(|e| {
                    e.method == "settings:domainsInvalidated"
                        && e.payload["domains"] == json!(["capture"])
                }),
                "missing capture domainsInvalidated: {:?}",
                *gpui_msgs
            );
            assert!(
                gpui_msgs.iter().any(|e| e.method == "translate:settingsChanged"),
                "missing translate:settingsChanged: {:?}",
                *gpui_msgs
            );
            assert!(
                gpui_msgs.iter().any(|e| {
                    e.method == "settings:domainsInvalidated"
                        && e.payload["domains"] == json!(["translate"])
                }),
                "missing translate domainsInvalidated: {:?}",
                *gpui_msgs
            );
        }
        {
            let ov_msgs = captured_ov.lock().unwrap();
            assert!(
                ov_msgs.iter().any(|e| e.target == "spotlight" && e.method == "show"),
                "missing spotlight.show: {:?}",
                *ov_msgs
            );
            assert!(
                ov_msgs.iter().any(|e| e.target == "spotlight" && e.method == "hide"),
                "missing spotlight.hide: {:?}",
                *ov_msgs
            );
            assert!(
                ov_msgs.iter().any(|e| e.target == "screenAnnotator" && e.method == "toggle"),
                "missing screenAnnotator.toggle: {:?}",
                *ov_msgs
            );
        }

        reg.shutdown_all();
        coord.shutdown_and_flush(false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tray_update_settings_persists_general_keys_and_emits_general_domain_invalidated() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use t3k_extension_sdk::{FeatureModule, RpcRequest};
        use super::super::composition::{HostBootConfig, HostCompositionRoot};
        use super::super::managed_registry::{
            ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };

        let dir = std::env::temp_dir().join(format!("t3k_tray_persist_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config")).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kTrayPersistTest_{}", std::process::id());
        ns.allow_scm_service = false;

        // 1. 完整 HostCompositionRoot::bootstrap 下调用 tray.updateSettings：
        //    持久化 /general/tray* 至 ConfigStore 与磁盘，且回声抑制不覆写 tooltipClearDelayMs
        let root = HostCompositionRoot::bootstrap(HostBootConfig {
            namespace: ns.clone(),
            data_dir: dir.clone(),
            bin_dir: dir.clone(),
            probe_mode: false,
        })
        .expect("bootstrap non-probe root for tray persist");

        let upd = root.dispatch_rpc(RpcRequest {
            method: "tray.updateSettings".to_string(),
            trace_id: "tray-upd-1".to_string(),
            payload: json!({
                "leftClickAction": "trigger_feature",
                "leftClickFeature": "clipboard",
                "iconTheme": "dark",
                "tooltipClearDelayMs": 220,
            }),
        });
        assert!(upd.ok, "tray.updateSettings should succeed: {:?}", upd.error);
        assert_eq!(
            root.config().get_value("/general/trayLeftClickAction"),
            Some(json!("trigger_feature"))
        );
        assert_eq!(
            root.config().get_value("/general/trayLeftClickFeature"),
            Some(json!("clipboard"))
        );
        assert_eq!(
            root.config().get_value("/general/trayIconTheme"),
            Some(json!("dark"))
        );
        assert_eq!(
            root.config().get_value("/general/trayTooltipClearDelayMs"),
            Some(json!(220))
        );

        let got = root.dispatch_rpc(RpcRequest {
            method: "tray.getSettings".to_string(),
            trace_id: "tray-get-1".to_string(),
            payload: json!({}),
        });
        assert!(got.ok);
        let got_data = got.data.unwrap();
        assert_eq!(got_data["leftClickAction"], json!("trigger_feature"));
        assert_eq!(got_data["leftClickFeature"], json!("clipboard"));
        assert_eq!(got_data["iconTheme"], json!("dark"));
        assert_eq!(got_data["tooltipClearDelayMs"], json!(220));

        root.coordinator().flush_persisted_config_now();
        root.coordinator().shutdown_and_flush(false);
        drop(root);

        let (reloaded, _) = PersistedConfigManager::open(&dir.join("config")).unwrap();
        assert_eq!(
            reloaded.store().get_value("/general/trayLeftClickAction"),
            Some(json!("trigger_feature"))
        );
        assert_eq!(
            reloaded.store().get_value("/general/trayLeftClickFeature"),
            Some(json!("clipboard"))
        );
        assert_eq!(
            reloaded.store().get_value("/general/trayIconTheme"),
            Some(json!("dark"))
        );
        assert_eq!(
            reloaded.store().get_value("/general/trayTooltipClearDelayMs"),
            Some(json!(220))
        );
        drop(reloaded);

        // 2. 验证连接活跃 Mock GpuiHost 管道时，tray.updateSettings 通过 domain_sync 发出 settings:domainsInvalidated (["general"])
        let captured_gpui: Arc<Mutex<Vec<HostEnvelope>>> = Arc::new(Mutex::new(Vec::new()));
        struct MockGpuiBackend {
            next_pid: AtomicU32,
            gpui_sink: Arc<Mutex<Vec<HostEnvelope>>>,
        }
        impl ManagedProcessBackend for MockGpuiBackend {
            fn is_current_process_elevated(&self) -> bool { false }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                if let Some(prefix) = req
                    .args
                    .windows(2)
                    .find(|w| w[0] == "--pipe")
                    .map(|w| w[1].clone())
                {
                    let sink = Arc::clone(&self.gpui_sink);
                    let names = t3k_ipc::DuplexPipeNames {
                        prefix: prefix.clone(),
                        c2h_pipe: format!("{prefix}_c2h"),
                        h2c_pipe: format!("{prefix}_h2c"),
                        sddl: String::new(),
                    };
                    std::thread::spawn(move || {
                        if let Ok(client) = t3k_ipc::DuplexPipeClient::connect(
                            &names,
                            std::time::Duration::from_secs(2),
                        ) {
                            while let Ok(env) = client.recv(t3k_ipc::FrameLimit::Ui32MiB) {
                                sink.lock().unwrap().push(env);
                            }
                        }
                    });
                }
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: false,
                    bound_to_job_object: false,
                    foreground_granted: false,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool { true }
            fn terminate_pid(&self, _pid: u32) -> bool { true }
            fn allow_set_foreground(&self, _pid: u32) -> bool { true }
        }
        let pipe_dir = std::env::temp_dir().join(format!("t3k_tray_ipc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pipe_dir);
        std::fs::create_dir_all(&pipe_dir).unwrap();
        let mut ns_pipe = RuntimeNamespace::from_lookup(|_| None);
        ns_pipe.prefix = format!("T3kTrayIpcTest_{}", std::process::id());
        ns_pipe.allow_scm_service = false;

        let reg = Arc::new(ManagedChildRegistry::with_backend(
            ns_pipe.clone(),
            pipe_dir.clone(),
            pipe_dir.clone(),
            Arc::new(MockGpuiBackend {
                next_pid: AtomicU32::new(7100),
                gpui_sink: Arc::clone(&captured_gpui),
            }),
        ));
        let bridge = Arc::new(MessageBridge::new());
        let gpui_pid = reg
            .ensure_resident(ResidentRole::GpuiHost, Some(Arc::clone(&bridge)), None, true, 100)
            .unwrap();
        assert!(gpui_pid > 0);
        std::thread::sleep(std::time::Duration::from_millis(60));

        let ds = Arc::new(t3k_config::ConfigDomainSyncBridge::new());
        let tr = Arc::new(t3k_translate::TranslateService::new(Arc::new(ConfigStore::new())));
        let hk_sw = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let coord = make_test_coord(
            ns_pipe,
            pipe_dir.clone(),
            Arc::clone(&reg),
            Arc::new(OverlaySessionLedger::new("TestTray", std::process::id(), Some(&pipe_dir), true)),
            Arc::new(SharedInputCoherence::new()),
            Arc::new(InputArbitrator::default()),
            Arc::new(MouseStreamCore::new()),
            hk_sw,
        );
        runtime_wiring_sync::attach_foundation_sync_bridges(&ds, &tr, &coord);
        let tray_mod = t3k_tray::TrayModule::with_controller(Arc::clone(coord.tray()));
        runtime_wiring_sync::attach_tray_settings_persist_handler(
            &tray_mod,
            &coord,
            &ds,
            Arc::clone(coord.compliance()),
        );
        let mut tray_router = t3k_extension_sdk::RpcRouter::new();
        tray_mod.register_rpc(&mut tray_router).unwrap();

        let res = tray_router.dispatch(&RpcRequest {
            method: "tray.updateSettings".to_string(),
            trace_id: "tray-ipc-1".to_string(),
            payload: json!({
                "leftClickAction": "trigger_feature",
                "leftClickFeature": "search",
                "iconTheme": "light",
                "tooltipClearDelayMs": 150,
            }),
        });
        assert!(res.ok);
        assert_eq!(
            coord.config_store().get_value("/general/trayLeftClickFeature"),
            Some(json!("search"))
        );

        for _ in 0..40 {
            let hit = captured_gpui.lock().unwrap().iter().any(|e| {
                e.method == "settings:domainsInvalidated"
                    && e.payload["domains"] == json!(["general"])
            });
            if hit {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        {
            let msgs = captured_gpui.lock().unwrap();
            assert!(
                msgs.iter().any(|e| {
                    e.method == "settings:domainsInvalidated"
                        && e.payload["domains"] == json!(["general"])
                }),
                "missing general domainsInvalidated after tray.updateSettings: {:?}",
                *msgs
            );
        }

        reg.shutdown_all();
        coord.shutdown_and_flush(false);
        let _ = std::fs::remove_dir_all(&pipe_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn general_update_settings_merges_patch_before_broadcasting_language_and_appearance() {
        use t3k_extension_sdk::RpcRequest;
        use super::super::composition::{HostBootConfig, HostCompositionRoot};

        struct ScopedObserverReset;
        impl Drop for ScopedObserverReset {
            fn drop(&mut self) {
                runtime_wiring_sync::set_general_broadcast_observer_for_test(None);
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_gen_order_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(
            dir.join("config").join("config.json"),
            r#"{"general":{"language":"zh-CN","theme":"light","accentColor":"blue","uiScale":1.0}}"#,
        )
        .unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kGenOrderTest_{}", std::process::id());
        ns.allow_scm_service = false;

        let root = HostCompositionRoot::bootstrap(HostBootConfig {
            namespace: ns,
            data_dir: dir.clone(),
            bin_dir: dir.clone(),
            probe_mode: false,
        })
        .expect("bootstrap non-probe root for general ordering");

        type BroadcastSnap = (
            Option<serde_json::Value>,
            Option<serde_json::Value>,
            Option<serde_json::Value>,
            Option<serde_json::Value>,
            String,
            bool,
        );
        let observed: Arc<Mutex<Vec<BroadcastSnap>>> = Arc::new(Mutex::new(Vec::new()));
        let observed_cb = Arc::clone(&observed);
        runtime_wiring_sync::set_general_broadcast_observer_for_test(Some(Box::new(
            move |coord, resolved_lang, is_rtl| {
                let cfg = coord.config_store();
                observed_cb.lock().unwrap().push((
                    cfg.get_value("/general/language"),
                    cfg.get_value("/general/theme"),
                    cfg.get_value("/general/accentColor"),
                    cfg.get_value("/general/uiScale"),
                    resolved_lang.to_string(),
                    is_rtl,
                ));
            },
        )));
        let _reset_guard = ScopedObserverReset;

        let resp = root.dispatch_rpc(RpcRequest {
            method: "general.updateSettings".to_string(),
            trace_id: "gen-order-1".to_string(),
            payload: json!({
                "language": "ar",
                "theme": "dark",
                "accentColor": "emerald",
                "uiScale": 1.25,
            }),
        });
        assert!(resp.ok, "general.updateSettings should succeed: {:?}", resp.error);

        let snap = observed.lock().unwrap();
        assert_eq!(snap.len(), 1, "broadcast_general_language_update should be called once");
        assert_eq!(snap[0].0, Some(json!("ar")), "广播时刻 /general/language 必须已落库合并");
        assert_eq!(snap[0].1, Some(json!("dark")), "广播时刻 /general/theme 必须已更新，严禁读到旧 light");
        assert_eq!(snap[0].2, Some(json!("emerald")), "广播时刻 /general/accentColor 必须已更新");
        assert_eq!(snap[0].3, Some(json!(1.25)), "广播时刻 /general/uiScale 必须已更新");
        assert_eq!(snap[0].4, "ar-SA");
        assert!(snap[0].5);
        drop(snap);

        let i18n_state = root.dispatch_rpc(RpcRequest {
            method: "i18n.getLanguage".to_string(),
            trace_id: "gen-order-i18n".to_string(),
            payload: json!({}),
        });
        assert!(i18n_state.ok, "i18n.getLanguage failed: {:?}", i18n_state.error);
        let i18n_data = i18n_state.data.unwrap();
        assert_eq!(i18n_data["language"], json!("ar-SA"));
        assert_eq!(i18n_data["rtl"], json!(true));
        assert!(root.capabilities().visual_theme_snapshot().effective_dark);

        root.coordinator().shutdown_and_flush(false);
        drop(root);
        let _ = std::fs::remove_dir_all(&dir);
    }

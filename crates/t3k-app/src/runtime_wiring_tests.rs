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
            todo_reminder_daemon: Mutex::new(None),
            app_volume: Arc::new(t3k_capture_record::AppVolumeController::new()), audio_bridge: Arc::new(crate::audio_bridge::RecordingAudioBridge::new()),
            gesture_packet_count: Arc::new(AtomicU64::new(0)), latest_cursor_xy: Mutex::new(None), hot_corner_tracker: Mutex::new(HotCornerRuntimeTracker::default()),
            cached_monitors: Mutex::new((0, Vec::new())), bound_hwnd: AtomicIsize::new(0), clipboard_listener_installed: AtomicBool::new(false),
            last_visual_rev: AtomicU64::new(0), overlay_watcher_gen: AtomicU64::new(0), shutting_down: AtomicBool::new(false),
            probe_clip_dir: Mutex::new(None),
        })
    }

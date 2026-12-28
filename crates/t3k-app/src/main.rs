//! `Tools3000.exe` — 方案 A+ 域 1 极稳常驻内核主宿主入口点。
//!
//! 严守红线：
//! - 0 重型图形 / FFmpeg / ONNX / OpenCV 静态链接；
//! - 全 5 隔离域惰性按需启动，冷启动 0 子进程、绝不误拉搜索服务 (`DEMAND_START`)；
//! - `--probe-startup` 极速无副作用自检模式，直接输出完整 JSON 诊断并以退出码 0 退出。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use t3k_app::constants::APP_VERSION;
use t3k_app::message_loop::{
    HostMessageExtensions, TIMER_ID_CLIPBOARD_DEBOUNCE, TIMER_ID_FOREGROUND_GUARD,
};
use t3k_app::{
    ForwardCommand, HostBootConfig, HostCliOptions, HostCompositionRoot, HostMessageContext,
    HostMessageWindow, P1RuntimeCoordinator, ResidentRole, SingleInstanceOutcome,
    StartupLaunchIntent, forward_command_to_running_instance, resolve_host_bin_dir,
    run_startup_probe, try_acquire_single_instance,
};
use t3k_hooks::input_context_bits;
use t3k_ipc::OutboundPriority;
use t3k_isolation::RuntimeNamespace;
use t3k_logging::{
    LogLevel, RotatingSinkConfig, init_global_logger, shutdown_global_logger, t3k_error, t3k_info,
};
use t3k_search::SearchLifecycleTrigger;

fn resolve_default_roaming_root() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn dispatch_launch_intent(
    root: &HostCompositionRoot,
    coordinator: &Arc<P1RuntimeCoordinator>,
    intent: StartupLaunchIntent,
    settings_page: Option<&str>,
) {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u64);

    match intent {
        StartupLaunchIntent::Background => {}
        StartupLaunchIntent::Settings
        | StartupLaunchIntent::Todo
        | StartupLaunchIntent::Translate => {
            if let Err(err) = coordinator.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(root.bridge()),
                None,
                false,
                now_ms,
            ) {
                t3k_error!("按需拉起 P2 GpuiHost 失败: {err}");
            } else {
                let (target, target_cmd, payload) = match intent {
                    StartupLaunchIntent::Todo => ("todo", "show", serde_json::json!({})),
                    StartupLaunchIntent::Translate => ("translator", "show", serde_json::json!({})),
                    _ => match settings_page {
                        Some(p) if !p.trim().is_empty() => {
                            ("settings", "navigate", serde_json::json!({ "page": p.trim() }))
                        }
                        _ => ("settings", "show", serde_json::json!({})),
                    },
                };
                let _ = coordinator.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &t3k_ipc::HostEnvelope::cmd(target, target_cmd, payload),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        StartupLaunchIntent::Search => {
            if let Err(err) = coordinator.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(root.bridge()),
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                false,
                now_ms,
            ) {
                t3k_error!("按需拉起 P2 GpuiHost(Search) 失败: {err}");
            } else {
                let _ = coordinator.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &t3k_ipc::HostEnvelope::cmd("search", "show", serde_json::json!({})),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        StartupLaunchIntent::Clipboard => {
            t3k_app::clipboard_ui_bridge::show_clipboard_window_with_sync(
                coordinator,
                "cli",
                false,
            );
        }
    }
}

fn notify_shell_icon_cache_refresh() {
    unsafe {
        windows::Win32::UI::Shell::SHChangeNotify(
            windows::Win32::UI::Shell::SHCNE_ASSOCCHANGED,
            windows::Win32::UI::Shell::SHCNF_IDLIST,
            None,
            None,
        );
    }
}

fn persist_autostart_flag_in_config(data_dir: &std::path::Path, enabled: bool) {
    let config_dir = data_dir.join("config");
    if let Ok((mgr, _)) = t3k_config::PersistedConfigManager::open(&config_dir) {
        let _ = mgr.set_value("/general/autoStart", serde_json::json!(enabled));
        let _ = mgr.flush();
    }
}

fn wait_for_restarting_pid(pid: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    unsafe {
        if let Ok(h) = windows::Win32::System::Threading::OpenProcess(
            windows::Win32::System::Threading::PROCESS_SYNCHRONIZE,
            false,
            pid,
        ) {
            let _ = windows::Win32::System::Threading::WaitForSingleObject(h, 5_000);
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
}

fn run_host() -> Result<i32, String> {
    let cli = HostCliOptions::parse_from_env().map_err(|e| e.to_string())?;

    if cli.version {
        println!("Tools3000 {APP_VERSION} ({})", std::env::consts::ARCH);
        return Ok(0);
    }

    let bin_dir = resolve_host_bin_dir();
    let base_ns = RuntimeNamespace::from_env();
    let namespace = cli.build_runtime_namespace(base_ns, &bin_dir);
    let data_dir = if namespace.data_dir_override.is_some() || cli.portable {
        namespace.resolve_data_dir(&bin_dir, &resolve_default_roaming_root())
    } else {
        t3k_system::resolve_app_data_directory(&namespace).path
    };
    let role = cli.instance_role(std::process::id());

    // 极速无副作用启动诊断模式：绝不争抢单实例锁、绝不拉起任何子进程、绝不写入生产目录
    if cli.probe_startup {
        let report = run_startup_probe(namespace, &role, data_dir)?;
        let json_text = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("序列化启动自检报告失败: {e}"))?;
        println!("{json_text}");
        return Ok(if report.ok { 0 } else { 2 });
    }

    // `--quit`：向同命名空间已运行宿主转发优雅退出指令后立即返回
    if cli.quit {
        let forwarded =
            forward_command_to_running_instance(&namespace, &role, ForwardCommand::Quit);
        return Ok(if forwarded { 0 } else { 1 });
    }

    // `--migrate-data-dir <job.json>`：独立冷迁移执行入口，必须在获取单实例互斥锁之前运行
    if let Some(ref job_path) = cli.migrate_data_dir {
        let reg_subkey = if namespace.prefix == t3k_isolation::constants::PROD_NAMESPACE_PREFIX {
            None
        } else {
            Some(format!("Software\\{}", namespace.prefix))
        };
        let exit_code = t3k_system::data_dir_migration::run_cold_migration_job(
            job_path,
            reg_subkey.as_deref(),
        );
        return Ok(exit_code);
    }

    // 安装包与运维脚本同步调用的短命命令（ewWaitUntilTerminated），绝不争抢单实例锁或常驻！
    if cli.update_shortcuts {
        notify_shell_icon_cache_refresh();
        return Ok(0);
    }
    if cli.register_autostart {
        let current_exe = std::env::current_exe().unwrap_or_else(|_| bin_dir.join("Tools3000.exe"));
        let run_as_admin = t3k_app::elevation::read_persisted_run_as_admin_preference(&data_dir);
        let ok = t3k_app::input_exec::apply_windows_autostart_with_privilege(
            true,
            &current_exe,
            &namespace.prefix,
            false,
            run_as_admin,
        )
        .is_ok();
        persist_autostart_flag_in_config(&data_dir, ok);
        notify_shell_icon_cache_refresh();
        return Ok(if ok { 0 } else { 1 });
    }
    if cli.unregister_autostart {
        let current_exe = std::env::current_exe().unwrap_or_else(|_| bin_dir.join("Tools3000.exe"));
        let ok = t3k_app::input_exec::apply_windows_autostart(
            false,
            &current_exe,
            &namespace.prefix,
            false,
        )
        .is_ok();
        persist_autostart_flag_in_config(&data_dir, false);
        return Ok(if ok { 0 } else { 1 });
    }
    if let Some(ref unlock_target) = cli.unlock_path {
        let overlay_exe = bin_dir.join("Tools3000_Overlay.exe");
        if overlay_exe.is_file() {
            let _ = std::process::Command::new(&overlay_exe)
                .arg("--locksmith")
                .arg(unlock_target)
                .spawn();
            return Ok(0);
        }
        return Ok(1);
    }
    if let Some(prev_pid) = cli.restart_pid {
        wait_for_restarting_pid(prev_pid);
    }

    // 关闭 Windows 11 后台 EcoQoS 降频并提升主宿主优先级至 ABOVE_NORMAL，保障 100% CPU 满载下手势输入零卡顿
    t3k_app::elevation::disable_eco_qos_and_boost_host_priority(true);

    // 先抢占会话级 `Local\` 单实例互斥锁（同机多用户 / WinServer 多并发 RDP 互不阻塞）：
    // 若已有实例在运行则直接转发激活并退出（零冗余 UAC 弹窗）；确认未运行后再按需提权移交。
    let mut single_guard = match try_acquire_single_instance(&namespace, &role)? {
        SingleInstanceOutcome::Acquired(guard) => guard,
        SingleInstanceOutcome::AlreadyRunning { .. } => {
            let mut intent = cli.launch_intent();
            // 已运行时用户再次双击主程序快捷方式（无 --minimized）自动唤起设置中心
            if !cli.minimized && intent == StartupLaunchIntent::Background {
                intent = StartupLaunchIntent::Settings;
            }
            let _ = forward_command_to_running_instance(
                &namespace,
                &role,
                ForwardCommand::Activate(intent),
            );
            return Ok(0);
        }
    };

    // 1:1 对齐原版 src/main.cpp 启动自动提权：生产命名空间且 `/general/runAsAdmin == true`（默认开启）
    // 且当前为 Medium-IL 时，先释放单实例锁再经 `ShellExecuteExW(runas)` 移交管理员实例，确保鼠标手势与浮层
    // 完整覆盖 Antigravity / Argus / 任务管理器等提权窗口；若用户取消 UAC 则重新持锁并优雅降级以普通权限继续运行。
    let elevate_suppressed = t3k_app::elevation::is_auto_elevate_suppressed(
        &namespace.prefix,
        cli.no_elevate,
        cli.lifecycle_test_instance,
    );
    let want_admin = t3k_app::elevation::read_persisted_run_as_admin_preference(&data_dir);
    let currently_elevated = t3k_app::elevation::is_current_process_elevated();
    if t3k_app::elevation::should_auto_elevate_on_startup(
        want_admin,
        currently_elevated,
        elevate_suppressed,
    ) {
        single_guard.release_now();
        if t3k_app::elevation::launch_elevated_successor(&[], true).is_ok() {
            return Ok(0);
        }
        single_guard = match try_acquire_single_instance(&namespace, &role)? {
            SingleInstanceOutcome::Acquired(guard) => guard,
            SingleInstanceOutcome::AlreadyRunning { .. } => return Ok(0),
        };
    }

    // 初始化隔离数据目录异步轮转日志
    let log_dir = data_dir.join("logs");
    let mut sink_cfg = RotatingSinkConfig::new(log_dir);
    sink_cfg.log_file_stem = format!("{}_host", namespace.prefix);
    sink_cfg.min_level = LogLevel::Info;
    let _ = init_global_logger(sink_cfg);

    t3k_info!(
        "Tools3000 域 1 主宿主启动: version={}, ns={}, role={}, no_elevate={}",
        APP_VERSION,
        namespace.prefix,
        role,
        cli.no_elevate
    );

    let root = Arc::new(HostCompositionRoot::bootstrap(HostBootConfig {
        namespace: namespace.clone(),
        data_dir,
        bin_dir,
        probe_mode: false,
    })?);

    let coordinator = root.coordinator();
    coordinator
        .registry()
        .set_force_portable_search_service(cli.force_portable_search_service);

    let root_for_activate = Arc::clone(&root);
    let coord_for_activate = Arc::clone(&coordinator);
    let root_for_detach = Arc::clone(&root);
    let coord_for_detach = Arc::clone(&coordinator);
    let coord_for_flush = Arc::clone(&coordinator);
    let coord_for_soft = Arc::clone(&coordinator);
    let coord_for_em = Arc::clone(&coordinator);
    let coord_for_cancel = Arc::clone(&coordinator);
    let coord_for_pow = Arc::clone(&coordinator);
    let coord_for_ses = Arc::clone(&coordinator);
    let coord_for_active = Arc::clone(&coordinator);

    let msg_ctx = Arc::new(HostMessageContext {
        shutdown: root.shutdown(),
        capabilities: root.capabilities(),
        domain_sync: root.domain_sync(),
        hotkeys: root.hotkeys(),
        on_emergency_input_flush: Some(Arc::new(move || {
            // 仅取消并刷清手势/键鼠粘滞状态，绝不在刷清回调里锁死 POWER_SUSPENDED / SESSION_LOCKED
            coord_for_em.cancel_active_gesture();
        })),
        on_soft_input_flush: Some(Arc::new(move || {
            coord_for_soft.cancel_active_gesture();
        })),
        on_cancel_transient_ui: Some(Arc::new(move || {
            coord_for_cancel.cancel_transient_overlays_for_system_interruption();
        })),
        on_power_suspended_changed: Some(Arc::new(move |suspended| {
            coord_for_pow
                .arbitrator()
                .set_context_bit(input_context_bits::POWER_SUSPENDED, suspended);
            t3k_info!("电源状态跃迁: POWER_SUSPENDED={suspended}");
        })),
        on_session_locked_changed: Some(Arc::new(move |locked| {
            coord_for_ses
                .arbitrator()
                .set_context_bit(input_context_bits::SESSION_LOCKED, locked);
            t3k_info!("会话状态跃迁: SESSION_LOCKED={locked}");
        })),
        has_active_input_state: Some(Arc::new(move || {
            coord_for_active.has_active_gesture_input()
        })),
        on_activate_intent: Some(Arc::new(move |intent| {
            dispatch_launch_intent(&root_for_activate, &coord_for_activate, intent, None);
        })),
        on_fast_shutdown_detach: Some(Arc::new(move || {
            coord_for_detach.shutdown_and_flush(true);
            root_for_detach.supervisor().shutdown_managed_domains();
        })),
        on_fast_shutdown_flush: Some(Arc::new(move || {
            coord_for_flush.ledger().force_flush_mirror(0);
        })),
        fast_shutdown_terminate_override: None,
    });

    let msg_window = HostMessageWindow::create(&namespace, &role, msg_ctx)?;
    coordinator.start_with_host_window(msg_window.hwnd())?;

    let c_clip = Arc::clone(&coordinator);
    let c_tray = Arc::clone(&coordinator);
    let c_vis = Arc::clone(&coordinator);
    let c_timer = Arc::clone(&coordinator);
    let sd_timer = root.shutdown();
    let c_exit = Arc::clone(&coordinator);
    let c_hk = Arc::clone(&coordinator);
    let c_rec = Arc::clone(&coordinator);
    let c_modal = Arc::clone(&coordinator);
    msg_window.set_extensions(HostMessageExtensions {
        on_clipboard_update: Some(Arc::new(move || {
            c_clip.handle_clipboard_update();
        })),
        on_tray_message: Some(Arc::new(move |msg, wp, lp| {
            c_tray.handle_tray_window_message(msg, wp, lp)
        })),
        on_capabilities_or_theme_changed: Some(Arc::new(move || {
            c_vis.publish_visual_snapshot_and_broadcast();
        })),
        on_custom_timer: Some(Arc::new(move |timer_id| {
            if timer_id == TIMER_ID_FOREGROUND_GUARD {
                if sd_timer.is_manual_quit_requested() {
                    c_timer.post_close_to_bound_hwnd();
                    return;
                }
                c_timer.poll_foreground_input_guards();
            } else if timer_id == TIMER_ID_CLIPBOARD_DEBOUNCE {
                c_timer.on_clipboard_debounce_timer();
            }
        })),
        on_fast_shutdown_extras: Some(Arc::new(move |is_os| {
            c_exit.shutdown_and_flush(is_os);
        })),
        on_wm_hotkey: Some(Arc::new(move |id| {
            c_hk.hotkey_manager()
                .is_some_and(|mgr| mgr.handle_wm_hotkey(id))
        })),
        on_reconcile_timer: Some(Arc::new(move || {
            c_rec.hotkey_manager().and_then(|mgr| {
                let sum = mgr.on_reconcile_timer();
                if sum.retry_scheduled && sum.next_retry_delay_ms > 0 {
                    Some(sum.next_retry_delay_ms)
                } else {
                    None
                }
            })
        })),
        on_sync_capture_modal: Some(Arc::new(move |_stale_wparam| {
            t3k_app::pin_ledger_bridge::sync_capture_modal_from_arbitrator(&c_modal)
        })),
    });
    msg_window.start_foreground_guard_timer(80);

    // 若非静默启动且用户带显式交互参数，按需分发至对应隔离域
    let intent = cli.launch_intent();
    if !cli.minimized && intent != StartupLaunchIntent::Background {
        dispatch_launch_intent(
            &root,
            &coordinator,
            intent,
            cli.open_settings_page.as_deref(),
        );
    }

    let exit_code = msg_window.run_message_loop();

    coordinator.shutdown_and_flush(false);
    root.supervisor().shutdown_managed_domains();
    root.bridge().shutdown();
    drop(msg_window);
    single_guard.release_now();
    shutdown_global_logger();

    Ok(exit_code)
}

fn main() -> ExitCode {
    match run_host() {
        Ok(code) => ExitCode::from((code & 0xFF) as u8),
        Err(err) => {
            eprintln!("[ERROR] Tools3000 主宿主启动失败: {err}");
            ExitCode::FAILURE
        }
    }
}

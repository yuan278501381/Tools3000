//! `Tools3000.exe` — 方案 A+ 域 1 极稳常驻内核主宿主入口点。
//!
//! 严守红线：
//! - 0 重型图形 / FFmpeg / ONNX / OpenCV 静态链接；
//! - 全 5 隔离域惰性按需启动，冷启动 0 子进程、绝不误拉搜索服务 (`DEMAND_START`)；
//! - `--probe-startup` 极速无副作用自检模式，直接输出完整 JSON 诊断并以退出码 0 退出。

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use t3k_app::constants::APP_VERSION;
use t3k_app::{
    ForwardCommand, HostBootConfig, HostCliOptions, HostCompositionRoot, HostMessageContext,
    HostMessageWindow, SingleInstanceOutcome, StartupLaunchIntent, SupervisedDomain,
    forward_command_to_running_instance, resolve_host_bin_dir, run_startup_probe,
    try_acquire_single_instance,
};
use t3k_isolation::RuntimeNamespace;
use t3k_logging::{
    LogLevel, RotatingSinkConfig, init_global_logger, shutdown_global_logger, t3k_error, t3k_info,
};

fn resolve_default_roaming_root() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn dispatch_launch_intent(root: &HostCompositionRoot, intent: StartupLaunchIntent) {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u64);

    match intent {
        StartupLaunchIntent::Background => {}
        StartupLaunchIntent::Settings
        | StartupLaunchIntent::Search
        | StartupLaunchIntent::Todo
        | StartupLaunchIntent::Translate => {
            if let Err(err) = root
                .supervisor()
                .ensure_gpui_domain(SupervisedDomain::Domain2MainGpui, now_ms)
            {
                t3k_error!("按需拉起 Domain2MainGpui 失败: {err}");
            }
        }
        StartupLaunchIntent::Clipboard => {
            if let Err(err) = root
                .supervisor()
                .ensure_gpui_domain(SupervisedDomain::Domain3ClipboardGpui, now_ms)
            {
                t3k_error!("按需拉起 Domain3ClipboardGpui 失败: {err}");
            }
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
    let data_dir = namespace.resolve_data_dir(&bin_dir, &resolve_default_roaming_root());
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

    // 会话级 `Local\` 单实例互斥锁（同机多用户 / WinServer 多并发 RDP 互不阻塞）
    let mut single_guard = match try_acquire_single_instance(&namespace, &role)? {
        SingleInstanceOutcome::Acquired(guard) => guard,
        SingleInstanceOutcome::AlreadyRunning { .. } => {
            let intent = cli.launch_intent();
            let _ = forward_command_to_running_instance(
                &namespace,
                &role,
                ForwardCommand::Activate(intent),
            );
            return Ok(0);
        }
    };

    // 初始化隔离数据目录异步轮转日志
    let log_dir = data_dir.join("logs");
    let mut sink_cfg = RotatingSinkConfig::new(log_dir);
    sink_cfg.log_file_stem = format!("{}_host", namespace.prefix);
    sink_cfg.min_level = LogLevel::Info;
    let _ = init_global_logger(sink_cfg);

    t3k_info!(
        "Tools3000 域 1 主宿主启动: version={}, ns={}, role={}",
        APP_VERSION,
        namespace.prefix,
        role
    );

    let root = Arc::new(HostCompositionRoot::bootstrap(HostBootConfig {
        namespace: namespace.clone(),
        data_dir,
        bin_dir,
        probe_mode: false,
    })?);

    let root_for_activate = Arc::clone(&root);
    let root_for_detach = Arc::clone(&root);
    let msg_ctx = Arc::new(HostMessageContext {
        shutdown: root.shutdown(),
        capabilities: root.capabilities(),
        domain_sync: root.domain_sync(),
        hotkeys: root.hotkeys(),
        on_emergency_input_flush: None,
        on_soft_input_flush: None,
        on_cancel_transient_ui: None,
        on_activate_intent: Some(Arc::new(move |intent| {
            dispatch_launch_intent(&root_for_activate, intent);
        })),
        on_fast_shutdown_detach: Some(Arc::new(move || {
            root_for_detach.supervisor().shutdown_managed_domains();
        })),
        on_fast_shutdown_flush: None,
        fast_shutdown_terminate_override: None,
    });

    let msg_window = HostMessageWindow::create(&namespace, &role, msg_ctx)?;

    // 若非静默启动且用户带显式交互参数，按需分发至对应隔离域
    let intent = cli.launch_intent();
    if !cli.minimized && intent != StartupLaunchIntent::Background {
        dispatch_launch_intent(&root, intent);
    }

    let exit_code = msg_window.run_message_loop();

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

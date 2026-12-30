//! `Tools3000_Service` 纯 Rust 2024 入口（零 C++ 依赖，`windows 0.101.0`）。
//!
//! 入口优先级：
//! 1. **最高优先级拦截 `--ifilter-worker`**：绝不初始化日志/单实例锁/SCM/MFT/管道，立即进入短命 COM 隔离 Worker；
//! 2. 解析命令行、`TOOLS3000_DATA_ROOT`、`TOOLS3000_TEST_ONLY_DRIVE` 与 `t3k-isolation::RuntimeNamespace`；
//! 3. 获取隔离单实例互斥锁（`--portable-isolated` 使用 `Local\Tools3000_Service_Instance_<token>`，绝不抢占生产服务）；
//! 4. 按需运行 `--debug` 控制台、Windows SCM `StartServiceCtrlDispatcherW` 或独立便携后台管道模式。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Read;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use t3k_isolation::RuntimeNamespace;
use windows::Win32::Foundation::{ERROR_FAILED_SERVICE_CONTROLLER_CONNECT, GetLastError};
use windows::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    SetConsoleCtrlHandler,
};
use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SERVICE_TABLE_ENTRYW, StartServiceCtrlDispatcherW,
};
use windows::Win32::System::RemoteDesktop::WTSSESSION_NOTIFICATION;
use windows::core::{BOOL, PCWSTR, PWSTR};

use t3k_service::cli::{
    is_ifilter_worker_invocation, parse_cli_args, resolve_endpoint_config,
    resolve_service_runtime_namespace,
};
use t3k_service::content::ifilter_runner::run_ifilter_worker_entry;
use t3k_service::ipc::auth::{is_current_process_local_system, query_current_process_user_sid};
use t3k_service::ipc::dispatch::{ServiceRuntimeState, bootstrap_local_volumes};
use t3k_service::ipc::server::{NamedPipeServerHandle, PipeListenerConfig};
use t3k_service::lifecycle::compliance::ServiceComplianceSnapshot;
use t3k_service::lifecycle::daemons::ServiceBackgroundDaemons;
use t3k_service::lifecycle::memory_policy::{
    COMPAT_PIPE_WORKER_COUNT, compute_main_pipe_worker_count,
};
use t3k_service::lifecycle::runtime_support::{
    ServiceLogger, SingleInstanceLockResult, acquire_single_instance_lock, log_error, log_info,
    resolve_service_db_path,
};
use t3k_service::lifecycle::scm::{
    SEARCH_SERVICE_NAME, ScmStatusController, ShutdownHardWatchdog,
};
use t3k_service::win_utils::to_wide_null;

static GLOBAL_RUNTIME: OnceLock<Arc<ServiceRuntimeState>> = OnceLock::new();
static GLOBAL_SCM: OnceLock<Arc<ScmStatusController>> = OnceLock::new();

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
    match ctrl_type {
        CTRL_SHUTDOWN_EVENT | CTRL_LOGOFF_EVENT => {
            ShutdownHardWatchdog::global().arm("ConsoleCtrlShutdown");
            if let Some(st) = GLOBAL_RUNTIME.get() {
                st.history_registry.flush_all();
                let _ = st.persist_snapshot_if_needed(true, false);
                st.request_shutdown();
            }
            BOOL::from(true)
        }
        CTRL_CLOSE_EVENT | CTRL_C_EVENT | CTRL_BREAK_EVENT => {
            if let Some(st) = GLOBAL_RUNTIME.get() {
                st.history_registry.flush_all();
                let _ = st.persist_snapshot_if_needed(true, false);
                st.request_shutdown();
            }
            BOOL::from(true)
        }
        _ => BOOL::from(false),
    }
}

unsafe extern "system" fn scm_ctrl_handler_ex(
    control: u32,
    event_type: u32,
    event_data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    let logged_off_sid = if !event_data.is_null() {
        // SAFETY: WTS_SESSION_LOGOFF 投递的 event_data 指向 WTSSESSION_NOTIFICATION。
        let notif = unsafe { &*(event_data.cast::<WTSSESSION_NOTIFICATION>()) };
        Some(notif.dwSessionId)
    } else {
        None
    };
    if let Some(scm) = GLOBAL_SCM.get() {
        let rc = scm.handle_control_code(control, event_type, logged_off_sid);
        if scm.is_stop_signaled()
            && let Some(st) = GLOBAL_RUNTIME.get()
        {
            st.request_shutdown();
        }
        rc
    } else {
        0
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    let scm = Arc::clone(GLOBAL_SCM.get_or_init(|| Arc::new(ScmStatusController::new())));
    let mut svc_name = to_wide_null(SEARCH_SERVICE_NAME);
    let Ok(handle) = (unsafe {
        RegisterServiceCtrlHandlerExW(
            PCWSTR(svc_name.as_mut_ptr()),
            Some(scm_ctrl_handler_ex),
            None,
        )
    }) else {
        return;
    };
    scm.bind_handle(handle);

    let args: Vec<String> = std::env::args().collect();
    if let Err(err) = run_service_session(&args, scm.clone(), true, false) {
        log_error(&format!("SCM ServiceMain failed: {err}"));
        scm.report_stopped(1);
        return;
    }

    scm.report_stopped(0);
    ShutdownHardWatchdog::global().disarm();
}

fn run_service_session(
    args: &[String],
    scm: Arc<ScmStatusController>,
    as_scm_service: bool,
    debug_console: bool,
) -> Result<(), String> {
    let parsed = parse_cli_args(args, |k| std::env::var(k).ok());
    let env_has_runtime_ns = std::env::var(t3k_isolation::constants::ENV_RUNTIME_NS)
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    let (namespace, custom_ns_active) = resolve_service_runtime_namespace(
        &parsed,
        RuntimeNamespace::from_env(),
        env_has_runtime_ns,
    );
    let is_local_system = is_current_process_local_system();
    let proc_sid = query_current_process_user_sid();

    let endpoint = resolve_endpoint_config(
        &parsed,
        is_local_system,
        proc_sid.as_deref(),
        namespace.clone(),
        custom_ns_active,
    )?;

    let db_path = resolve_service_db_path(
        endpoint.custom_db_dir.as_deref(),
        is_local_system,
        &namespace,
    );

    let compliance = ServiceComplianceSnapshot::probe(&namespace, db_path.as_deref());
    if compliance.service_disabled_by_policy {
        return Err("Tools3000_Service disabled by enterprise GPO policy".to_string());
    }

    let state = Arc::new(ServiceRuntimeState::new(db_path, Arc::clone(&scm)));
    state.set_compliance_snapshot(compliance);
    let hw_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let main_workers = compute_main_pipe_worker_count(hw_threads);
    state
        .main_pipe_worker_count
        .store(main_workers, std::sync::atomic::Ordering::Release);
    let _ = GLOBAL_RUNTIME.set(Arc::clone(&state));

    if as_scm_service {
        scm.report_running();
    }

    // 先发布命名管道，使客户端立即获得初始化进度响应，再在后台线程装载各卷
    let main_server = NamedPipeServerHandle::start(
        Arc::clone(&state),
        PipeListenerConfig {
            pipe_name: endpoint.primary_pipe_name.clone(),
            expected_client_sid: endpoint.primary_client_sid.clone(),
            use_kernel_service_sddl: endpoint.use_kernel_service_sddl,
            worker_count: main_workers,
        },
    )?;

    let compat_server = if let Some(ref compat_name) = endpoint.compat_pipe_name {
        Some(NamedPipeServerHandle::start(
            Arc::clone(&state),
            PipeListenerConfig {
                pipe_name: compat_name.clone(),
                expected_client_sid: endpoint.compat_client_sid.clone(),
                use_kernel_service_sddl: false,
                worker_count: COMPAT_PIPE_WORKER_COUNT,
            },
        )?)
    } else {
        None
    };

    log_info(&format!(
        "Tools3000_Service listening on {} (workers={main_workers})",
        endpoint.primary_pipe_name
    ));

    let st_boot = Arc::clone(&state);
    let only_drive = endpoint.test_only_drive;
    let boot_thread = std::thread::Builder::new()
        .name("t3k-volume-bootstrap".to_string())
        .spawn(move || {
            bootstrap_local_volumes(&st_boot, only_drive);
        })
        .ok();

    let daemons = ServiceBackgroundDaemons::start(Arc::clone(&state));

    if debug_console {
        let mut buf = [0u8; 1];
        let _ = std::io::stdin().read(&mut buf);
        state.request_shutdown();
    } else {
        while !scm.is_stop_signaled() {
            if scm.wait_for_stop_timeout(Duration::from_millis(500)) {
                break;
            }
        }
    }

    state.request_shutdown();
    daemons.shutdown_and_join();
    state.history_registry.flush_all();
    let _ = state.persist_snapshot_if_needed(true, false);
    main_server.shutdown_and_join();
    if let Some(compat) = compat_server {
        compat.shutdown_and_join();
    }
    if let Some(bt) = boot_thread {
        let _ = bt.join();
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 1. 最高优先级拦截 --ifilter-worker：0 日志/0 锁/0 SCM/0 MFT/0 管道
    if is_ifilter_worker_invocation(&args) {
        run_ifilter_worker_entry();
    }

    let parsed = parse_cli_args(&args, |k| std::env::var(k).ok());
    let env_has_runtime_ns = std::env::var(t3k_isolation::constants::ENV_RUNTIME_NS)
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    let (namespace, _) = resolve_service_runtime_namespace(
        &parsed,
        RuntimeNamespace::from_env(),
        env_has_runtime_ns,
    );
    ServiceLogger::init(None, parsed.debug_console);

    let is_prod_global = cfg!(feature = "prod-namespace")
        && namespace.prefix == t3k_isolation::constants::PROD_NAMESPACE_PREFIX;

    let isolated_tok = if parsed.portable_isolated {
        parsed.pipe_token.as_deref()
    } else {
        None
    };

    let _instance_lock = match acquire_single_instance_lock(isolated_tok, &namespace, is_prod_global)
    {
        SingleInstanceLockResult::Acquired(lock) => lock,
        SingleInstanceLockResult::AlreadyRunning => {
            log_info("Another Tools3000_Service instance is already running; exiting cleanly");
            return;
        }
        SingleInstanceLockResult::Failed(err) => {
            log_error(&format!("Failed to acquire single-instance mutex (win32={err})"));
            std::process::exit(1);
        }
    };

    let scm = Arc::clone(GLOBAL_SCM.get_or_init(|| Arc::new(ScmStatusController::new())));

    if parsed.debug_console {
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
        }
        log_info("Running Tools3000_Service in --debug console mode");
        if let Err(err) = run_service_session(&args, scm, false, true) {
            log_error(&format!("Debug mode failed: {err}"));
            std::process::exit(1);
        }
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), false);
        }
        return;
    }

    // 非 --portable-isolated 且允许 SCM 时，先尝试作为 Windows SCM 服务启动；
    // 收到 ERROR_FAILED_SERVICE_CONTROLLER_CONNECT 时自动退化为独立便携后台进程。
    if !parsed.portable_isolated && namespace.allow_scm_service {
        let mut svc_name = to_wide_null(SEARCH_SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(svc_name.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW::default(),
        ];
        let dispatched = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if dispatched.is_ok() {
            return;
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_FAILED_SERVICE_CONTROLLER_CONNECT {
            log_error(&format!("StartServiceCtrlDispatcherW failed (win32={})", err.0));
            std::process::exit(1);
        }
    }

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }
    log_info("Running Tools3000_Service in standalone background mode");
    if let Err(err) = run_service_session(&args, scm, false, false) {
        log_error(&format!("Standalone service failed: {err}"));
        std::process::exit(1);
    }
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), false);
    }
    ShutdownHardWatchdog::global().disarm();
}

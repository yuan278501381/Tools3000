//! `Tools3000.exe` — 方案 A+ 域 1 极稳常驻内核主宿主入口点。
//!
//! 严守红线：
//! - 0 重型图形 / FFmpeg / ONNX / OpenCV 静态链接；
//! - 全 5 隔离域惰性按需启动，冷启动 0 子进程、绝不误拉搜索服务 (`DEMAND_START`)；
//! - `--probe-startup` 极速无副作用自检模式，直接输出完整 JSON 诊断并以退出码 0 退出。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod crash_guard;
mod explorer_type_to_search;
mod quicklook_compat_pipe;

use std::cell::RefCell;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use t3k_app::cli::{
    SHELL_ACTION_BROADCAST_NAME, consume_cli_shell_action_request, write_cli_shell_action_request,
};
use t3k_app::constants::{APP_VERSION, EXE_OVERLAY_HOST, EXE_VIEWER, SINGLE_INSTANCE_FORWARD_TIMEOUT_MS};
use t3k_app::message_loop::{
    HostMessageExtensions, PERIODIC_UPDATE_CHECK_MS, RESUME_UPDATE_CHECK_DELAY_MS,
    TIMER_ID_CLIPBOARD_DEBOUNCE, TIMER_ID_FOREGROUND_GUARD, TIMER_ID_PERIODIC_UPDATE_CHECK,
    TIMER_ID_QUIET_IDLE_TRIM,
};
use t3k_app::single_instance::{
    allow_foreground_for_window, find_existing_host_window, try_acquire_single_instance_with_wait,
};
use t3k_app::{
    ForwardCommand, HostBootConfig, HostCliOptions, HostCompositionRoot, HostMessageContext,
    HostMessageWindow, P1RuntimeCoordinator, ResidentRole, SingleInstanceOutcome,
    StartupLaunchIntent, forward_command_to_running_instance, resolve_host_bin_dir,
    run_startup_probe, try_acquire_single_instance,
};
use t3k_backup::package::{AutoBackupExitAction, evaluate_auto_backup_on_exit};
use t3k_backup::transport::create_backup_transport;
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::input_context_bits;
use t3k_ipc::OutboundPriority;
use t3k_isolation::RuntimeNamespace;
use t3k_logging::{
    DEFAULT_LOG_LEVEL, LogLevel, RotatingSinkConfig, global_log_level, init_global_logger,
    set_global_log_level, shutdown_global_logger, t3k_error, t3k_info, t3k_warn,
};
use t3k_search::SearchLifecycleTrigger;
use t3k_system::shell_integration::ShellIntegrationManager;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, ChangeWindowMessageFilterEx, GWLP_WNDPROC, KillTimer, MSGFLT_ALLOW,
    RegisterWindowMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SetTimer, SetWindowLongPtrW,
    WNDPROC,
};
use windows::core::PCWSTR;

const APP_AUMID: &str = "Yy1.Tools3000";
const RESTART_PID_WAIT_TIMEOUT_MS: u32 = 30_000;
const EXIT_WATCHDOG_TIMEOUT_MS: u64 = 8_000;

fn encode_wide_nul(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn register_shell_action_window_message() -> u32 {
    let wide = encode_wide_nul(SHELL_ACTION_BROADCAST_NAME);
    unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) }
}

struct ShellActionSubclassState {
    wm_shell_action: u32,
    prev_wnd_proc: isize,
    on_shell_action: Box<dyn Fn()>,
}

thread_local! {
    static SHELL_ACTION_SUBCLASS: RefCell<Option<ShellActionSubclassState>> = const { RefCell::new(None) };
}

unsafe extern "system" fn shell_action_subclass_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let mut handled = false;
    let mut prev_proc = 0isize;
    SHELL_ACTION_SUBCLASS.with(|cell| {
        if let Ok(g) = cell.try_borrow()
            && let Some(ref st) = *g
        {
            prev_proc = st.prev_wnd_proc;
            if st.wm_shell_action != 0 && msg == st.wm_shell_action {
                (st.on_shell_action)();
                handled = true;
            }
        }
    });
    if handled {
        return LRESULT(1);
    }
    if prev_proc != 0 {
        let orig: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(prev_proc) };
        return unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) };
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn dispatch_shell_action(
    root: &HostCompositionRoot,
    coordinator: &Arc<P1RuntimeCoordinator>,
    bin_dir: &Path,
    action: &str,
    raw_target_path: &str,
) {
    let norm_path = ShellIntegrationManager::normalize_shell_target_path(raw_target_path);
    if norm_path.is_empty() {
        return;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u64);

    match action {
        "search_folder" | "search-folder" => {
            if let Err(err) = coordinator.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(root.bridge()),
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                false,
                now_ms,
            ) {
                t3k_error!("ShellAction(search_folder) 拉起 GpuiHost 失败: {err}");
            } else {
                let _ = coordinator.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &t3k_ipc::HostEnvelope::cmd(
                        "search",
                        "show",
                        serde_json::json!({
                            "initialQuery": "",
                            "folderScope": norm_path,
                            "syncFolderScope": true,
                        }),
                    ),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "quicklook" => {
            if let Err(err) = coordinator.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(root.bridge()),
                None,
                false,
                now_ms,
            ) {
                t3k_error!("ShellAction(quicklook) 拉起 GpuiHost 失败: {err}");
            } else {
                let _ = coordinator.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &t3k_ipc::HostEnvelope::cmd(
                        "quicklook",
                        "show",
                        serde_json::json!({ "path": norm_path }),
                    ),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "dialog_add_favorite" | "dialog-favorite" => {
            let _ = root.bridge().dispatch_sync(RpcRequest {
                method: "dialog.addFavorite".to_string(),
                trace_id: String::new(),
                payload: serde_json::json!({ "path": norm_path }),
            });
        }
        "picasa_open" | "picasa-viewer" => {
            let viewer_picasa = bin_dir.join(EXE_VIEWER);
            let viewer_alt = bin_dir.join("Tools3000_Viewer.exe");
            let viewer_exe = if viewer_picasa.is_file() {
                Some(viewer_picasa)
            } else if viewer_alt.is_file() {
                Some(viewer_alt)
            } else {
                None
            };
            if let Some(exe) = viewer_exe
                && std::process::Command::new(&exe).arg(&norm_path).spawn().is_ok()
            {
                return;
            }
            let _ = root.bridge().dispatch_sync(RpcRequest {
                method: "picasaViewer.launchViewer".to_string(),
                trace_id: String::new(),
                payload: serde_json::json!({ "path": norm_path }),
            });
        }
        "pin_image" | "pin-image" => {
            let _ = root.bridge().dispatch_sync(RpcRequest {
                method: "capture.pinImageFile".to_string(),
                trace_id: "cli-pin-image".to_string(),
                payload: serde_json::json!({ "path": norm_path }),
            });
        }
        "ocr_image" | "ocr-image" => {
            let _ = root.bridge().dispatch_sync(RpcRequest {
                method: "capture.startOcr".to_string(),
                trace_id: "cli-ocr-image".to_string(),
                payload: serde_json::json!({ "path": norm_path, "imagePath": norm_path }),
            });
        }
        "launch_workspace" => {
            let _ = root.bridge().dispatch_sync(RpcRequest {
                method: "windowManager.launchWorkspace".to_string(),
                trace_id: "cli-launch-ws".to_string(),
                payload: serde_json::json!({ "id": raw_target_path.trim() }),
            });
        }
        "open_settings_page" => {
            dispatch_launch_intent(
                root,
                coordinator,
                StartupLaunchIntent::Settings,
                Some(raw_target_path.trim()),
                None,
                None,
            );
        }
        "open_todo_list" => {
            dispatch_launch_intent(
                root,
                coordinator,
                StartupLaunchIntent::Todo,
                None,
                Some(raw_target_path.trim()),
                None,
            );
        }
        "locksmith" | "file_locksmith" | "file-locksmith" => {
            let overlay_exe = bin_dir.join(EXE_OVERLAY_HOST);
            if overlay_exe.is_file() {
                let _ = std::process::Command::new(&overlay_exe)
                    .arg("--file-locksmith")
                    .arg(&norm_path)
                    .spawn();
            }
        }
        other => {
            t3k_info!("忽略未知 ShellAction 请求: action={other}");
        }
    }
}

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
    todo_list: Option<&str>,
    window_pos: Option<(i32, i32, i32, i32)>,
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
                let (target, target_cmd, mut payload) = match intent {
                    StartupLaunchIntent::Todo => match todo_list {
                        Some(v) if !v.trim().is_empty() => (
                            "todo",
                            "show",
                            serde_json::json!({ "view": v.trim(), "listId": v.trim() }),
                        ),
                        _ => ("todo", "show", serde_json::json!({})),
                    },
                    StartupLaunchIntent::Translate => ("translator", "show", serde_json::json!({})),
                    _ => match settings_page {
                        Some(p) if !p.trim().is_empty() => (
                            "settings",
                            "navigate",
                            serde_json::json!({ "page": p.trim() }),
                        ),
                        _ => ("settings", "show", serde_json::json!({})),
                    },
                };
                if intent == StartupLaunchIntent::Settings
                    && let Some((x, y, w, h)) = window_pos
                    && let Some(obj) = payload.as_object_mut()
                {
                    obj.insert(
                        "windowPos".to_string(),
                        serde_json::json!({ "x": x, "y": y, "width": w, "height": h }),
                    );
                }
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
            let _ = windows::Win32::System::Threading::WaitForSingleObject(
                h,
                RESTART_PID_WAIT_TIMEOUT_MS,
            );
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
}

fn run_host() -> Result<i32, String> {
    crash_guard::set_process_aumid_win32(APP_AUMID);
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
        let current_exe = std::env::current_exe().unwrap_or_else(|_| bin_dir.join("Tools3000.exe"));
        refresh_existing_shortcuts_aumid_and_icon(&current_exe);
        notify_shell_icon_cache_refresh();
        return Ok(0);
    }
    if cli.register_autostart {
        let current_exe = std::env::current_exe().unwrap_or_else(|_| bin_dir.join("Tools3000.exe"));
        let target_user = cli.autostart_for_user.as_deref();
        let target_data_dir = match target_user {
            Some(u) => t3k_app::autostart_manager::resolve_data_dir_for_target_user(
                u,
                &data_dir,
                &namespace.prefix,
            ),
            None => data_dir.clone(),
        };
        let run_as_admin = cli.autostart_admin_override.unwrap_or_else(|| {
            t3k_app::elevation::read_persisted_run_as_admin_preference(&target_data_dir)
        });
        let ok = t3k_app::autostart_manager::apply_autostart(
            true,
            &current_exe,
            &namespace.prefix,
            false,
            run_as_admin,
            false,
            target_user,
        )
        .is_ok();
        if ok {
            persist_autostart_flag_in_config(&target_data_dir, true);
        }
        refresh_existing_shortcuts_aumid_and_icon(&current_exe);
        notify_shell_icon_cache_refresh();
        return Ok(if ok { 0 } else { 1 });
    }
    if cli.unregister_autostart {
        let current_exe = std::env::current_exe().unwrap_or_else(|_| bin_dir.join("Tools3000.exe"));
        let target_user = cli.autostart_for_user.as_deref();
        let target_data_dir = match target_user {
            Some(u) => t3k_app::autostart_manager::resolve_data_dir_for_target_user(
                u,
                &data_dir,
                &namespace.prefix,
            ),
            None => data_dir.clone(),
        };
        let ok = t3k_app::autostart_manager::apply_autostart(
            false,
            &current_exe,
            &namespace.prefix,
            false,
            false,
            false,
            target_user,
        )
        .is_ok();
        if ok {
            persist_autostart_flag_in_config(&target_data_dir, false);
        }
        return Ok(if ok { 0 } else { 1 });
    }
    if let Some(ref unlock_target) = cli.unlock_path {
        let overlay_exe = bin_dir.join(EXE_OVERLAY_HOST);
        if overlay_exe.is_file() {
            let norm = ShellIntegrationManager::normalize_shell_target_path(
                &unlock_target.to_string_lossy(),
            );
            let target_arg = if norm.is_empty() {
                unlock_target.to_string_lossy().into_owned()
            } else {
                norm
            };
            let _ = std::process::Command::new(&overlay_exe)
                .arg("--file-locksmith")
                .arg(target_arg)
                .arg("--namespace")
                .arg(&namespace.prefix)
                .env(t3k_isolation::constants::ENV_RUNTIME_NS, &namespace.prefix)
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
    // 若带 `--restart-pid` 则最多等待 30s 并在超时后 Fail-Closed 退出，绝不静默误激活旧实例；
    // 若已有实例在运行则直接转发激活并退出（零冗余 UAC 弹窗）；确认未运行后再按需提权移交。
    let single_wait_ms = if cli.restart_pid.is_some() {
        RESTART_PID_WAIT_TIMEOUT_MS
    } else {
        0
    };
    let mut single_guard =
        match try_acquire_single_instance_with_wait(&namespace, &role, single_wait_ms)? {
            SingleInstanceOutcome::Acquired(guard) => guard,
            SingleInstanceOutcome::AlreadyRunning { .. } => {
                if let Some(prev_pid) = cli.restart_pid {
                    eprintln!(
                        "[ERROR] --restart-pid={prev_pid} 等待 {RESTART_PID_WAIT_TIMEOUT_MS}ms 后旧实例仍占用单实例锁，按 Fail-Closed 策略中止重启"
                    );
                    return Ok(1);
                }
                let forward_shell_payload = |act: &str, payload_val: &str| -> bool {
                    let config_dir = data_dir.join("config");
                    if write_cli_shell_action_request(&config_dir, act, payload_val).is_ok() {
                        let wm_shell = register_shell_action_window_message();
                        if wm_shell != 0
                            && let Some(hwnd) = find_existing_host_window(&namespace, &role)
                        {
                            allow_foreground_for_window(hwnd);
                            let mut res = 0usize;
                            let _ = unsafe {
                                SendMessageTimeoutW(
                                    hwnd,
                                    wm_shell,
                                    WPARAM(0),
                                    LPARAM(0),
                                    SMTO_ABORTIFHUNG,
                                    SINGLE_INSTANCE_FORWARD_TIMEOUT_MS,
                                    Some(&mut res),
                                )
                            };
                        }
                        return true;
                    }
                    false
                };
            if let Some((action, target_path)) = cli.shell_action_request() {
                if forward_shell_payload(action, &target_path.to_string_lossy()) {
                    return Ok(0);
                }
            } else if let Some(ref ws_id) = cli.launch_workspace_id {
                if forward_shell_payload("launch_workspace", ws_id) {
                    return Ok(0);
                }
            } else if let Some(ref page) = cli.open_settings_page {
                if forward_shell_payload("open_settings_page", page) {
                    return Ok(0);
                }
            } else if let Some(ref list_id) = cli.open_todo_list
                && forward_shell_payload("open_todo_list", list_id)
            {
                return Ok(0);
            }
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

    // 初始化隔离数据目录异步轮转日志 + 崩溃转储（惰性 dbghelp.dll）+ 异常会话哨兵
    let log_dir = data_dir.join("logs");
    let mut sink_cfg = RotatingSinkConfig::new(log_dir);
    sink_cfg.log_file_stem = format!("{}_host", namespace.prefix);
    let env_log_override = LogLevel::from_env_override();
    sink_cfg.min_level = env_log_override.unwrap_or(DEFAULT_LOG_LEVEL);
    let _ = init_global_logger(sink_cfg);
    crash_guard::install_crash_handler(&data_dir.join("crashes"));
    let _ = crash_guard::begin_crash_session_tracker(&data_dir, APP_VERSION);

    t3k_info!(
        "Tools3000 域 1 主宿主启动: version={}, ns={}, role={}, no_elevate={}, autostart={}, log_level={}",
        APP_VERSION,
        namespace.prefix,
        role,
        cli.no_elevate,
        cli.autostart_launch,
        global_log_level().as_str()
    );

    let root = Arc::new(HostCompositionRoot::bootstrap(HostBootConfig {
        namespace: namespace.clone(),
        data_dir: data_dir.clone(),
        bin_dir: bin_dir.clone(),
        probe_mode: false,
    })?);

    let coordinator = root.coordinator();
    let cfg_arc = root.config();
    if env_log_override.is_none() {
        set_global_log_level(cfg_arc.effective_log_level());
        let cfg_for_log = Arc::clone(&cfg_arc);
        let _ = cfg_arc.on_change(move |key| {
            if key == "*" || key.starts_with("/general") {
                set_global_log_level(cfg_for_log.effective_log_level());
            }
        });
    }
    crash_guard::apply_initial_modules_if_needed(&bin_dir, &cfg_arc, || {
        coordinator.flush_persisted_config_now();
    });
    coordinator.set_autostart_launch(cli.autostart_launch);
    coordinator.set_force_no_keep_warm(cli.no_keep_warm);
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
            if suspended {
                coord_for_pow.on_power_suspend_or_session_lock();
            } else {
                coord_for_pow.on_power_resume_or_time_change();
                let raw_h = coord_for_pow.bound_hwnd_raw();
                if raw_h != 0 {
                    unsafe {
                        let _ = SetTimer(
                            Some(HWND(raw_h as *mut c_void)),
                            TIMER_ID_PERIODIC_UPDATE_CHECK,
                            RESUME_UPDATE_CHECK_DELAY_MS,
                            None,
                        );
                    }
                }
            }
            t3k_info!("电源状态跃迁: POWER_SUSPENDED={suspended}");
        })),
        on_session_locked_changed: Some(Arc::new(move |locked| {
            coord_for_ses
                .arbitrator()
                .set_context_bit(input_context_bits::SESSION_LOCKED, locked);
            if locked {
                coord_for_ses.on_power_suspend_or_session_lock();
            } else {
                let raw_h = coord_for_ses.bound_hwnd_raw();
                if raw_h != 0 {
                    unsafe {
                        let _ = SetTimer(
                            Some(HWND(raw_h as *mut c_void)),
                            TIMER_ID_PERIODIC_UPDATE_CHECK,
                            RESUME_UPDATE_CHECK_DELAY_MS,
                            None,
                        );
                    }
                }
            }
            t3k_info!("会话状态跃迁: SESSION_LOCKED={locked}");
        })),
        has_active_input_state: Some(Arc::new(move || {
            coord_for_active.has_active_gesture_input()
        })),
        on_activate_intent: Some(Arc::new(move |intent| {
            dispatch_launch_intent(
                &root_for_activate,
                &coord_for_activate,
                intent,
                None,
                None,
                None,
            );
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

    let explorer_type_bridge = explorer_type_to_search::ExplorerTypeToSearchBridge::install(
        Arc::clone(&coordinator),
        root.config(),
        root.bridge(),
    );
    let quicklook_bridge = quicklook_compat_pipe::QuickLookRuntimeBridge::install(
        Arc::clone(&coordinator),
        root.config(),
        root.bridge(),
    );
    crash_guard::reinstall_crash_filter();
    if let Some(mig_toast) = crash_guard::consume_data_dir_migration_result_toast() {
        coordinator.show_toast_best_effort(&mig_toast);
    }

    let c_clip = Arc::clone(&coordinator);
    let c_tray = Arc::clone(&coordinator);
    let c_vis = Arc::clone(&coordinator);
    let c_timer = Arc::clone(&coordinator);
    let sd_timer = root.shutdown();
    let c_exit = Arc::clone(&coordinator);
    let c_hk = Arc::clone(&coordinator);
    let c_rec = Arc::clone(&coordinator);
    let c_modal = Arc::clone(&coordinator);
    let c_inp = Arc::clone(&coordinator);
    let c_time = Arc::clone(&coordinator);
    msg_window.set_extensions(HostMessageExtensions {
        on_clipboard_update: Some(Arc::new(move || {
            c_clip.handle_clipboard_update();
        })),
        on_tray_message: Some(Arc::new(move |msg, wp, lp| {
            c_tray.handle_tray_window_message(msg, wp, lp)
        })),
        on_capabilities_or_theme_changed: Some(Arc::new(move || {
            c_vis.refresh_tray_theme_icon();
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
            } else if timer_id == t3k_tray::constants::TIMER_ID_TRAY_RETRY {
                if c_timer.retry_tray_create_if_needed() {
                    let raw_h = c_timer.bound_hwnd_raw();
                    if raw_h != 0 {
                        unsafe {
                            let _ = KillTimer(
                                Some(HWND(raw_h as *mut c_void)),
                                t3k_tray::constants::TIMER_ID_TRAY_RETRY,
                            );
                        }
                    }
                }
            } else if timer_id == TIMER_ID_QUIET_IDLE_TRIM {
                let raw_h = c_timer.bound_hwnd_raw();
                if raw_h != 0 {
                    unsafe {
                        let _ = KillTimer(
                            Some(HWND(raw_h as *mut c_void)),
                            TIMER_ID_QUIET_IDLE_TRIM,
                        );
                    }
                }
                c_timer.run_quiet_idle_trim_once();
            } else if timer_id == TIMER_ID_PERIODIC_UPDATE_CHECK {
                let raw_h = c_timer.bound_hwnd_raw();
                if raw_h != 0 {
                    unsafe {
                        let _ = SetTimer(
                            Some(HWND(raw_h as *mut c_void)),
                            TIMER_ID_PERIODIC_UPDATE_CHECK,
                            PERIODIC_UPDATE_CHECK_MS,
                            None,
                        );
                    }
                }
                c_timer.run_periodic_update_check_async();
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
        on_wm_input: Some(Arc::new(move |lp| {
            c_inp.handle_wm_input(lp);
        })),
        on_time_change: Some(Arc::new(move || {
            c_time.on_power_resume_or_time_change();
        })),
    });
    // 35ms 周期对齐 v1.7.25 HotCorner 悬停响应精度（前景重型守卫内部自带 100ms 节流，0 额外开销）
    msg_window.start_foreground_guard_timer(35);

    let wm_shell_action = register_shell_action_window_message();
    let mut prev_wnd_proc = 0isize;
    if wm_shell_action != 0 && !msg_window.hwnd().0.is_null() {
        unsafe {
            let _ = ChangeWindowMessageFilterEx(msg_window.hwnd(), wm_shell_action, MSGFLT_ALLOW, None);
        }
        let config_dir_shell = data_dir.join("config");
        let root_shell = Arc::clone(&root);
        let coord_shell = Arc::clone(&coordinator);
        let bin_shell = bin_dir.clone();
        SHELL_ACTION_SUBCLASS.with(|cell| {
            *cell.borrow_mut() = Some(ShellActionSubclassState {
                wm_shell_action,
                prev_wnd_proc: 0,
                on_shell_action: Box::new(move || {
                    if let Some(req) = consume_cli_shell_action_request(&config_dir_shell) {
                        dispatch_shell_action(
                            &root_shell,
                            &coord_shell,
                            &bin_shell,
                            &req.action,
                            &req.target_path,
                        );
                    }
                }),
            });
        });
        let hook_ptr = shell_action_subclass_wnd_proc as *const () as usize as isize;
        prev_wnd_proc = unsafe { SetWindowLongPtrW(msg_window.hwnd(), GWLP_WNDPROC, hook_ptr) };
        SHELL_ACTION_SUBCLASS.with(|cell| {
            if let Ok(mut g) = cell.try_borrow_mut()
                && let Some(ref mut st) = *g
            {
                st.prev_wnd_proc = prev_wnd_proc;
            }
        });
    }

    // 1:1 对齐 main:src/main.cpp:1489-1496：非静默冷启（未带 --minimized/--silent/--autostart）
    // 且无特定单次动作（shell/workspace）时默认打开设置中心；显式参数则按意图直达
    let has_direct_action =
        cli.shell_action_request().is_some() || cli.launch_workspace_id.is_some();
    let mut intent = cli.launch_intent();
    if !cli.minimized && !has_direct_action && intent == StartupLaunchIntent::Background {
        intent = StartupLaunchIntent::Settings;
    }
    let startup_window_pos = crash_guard::parse_window_pos_arg(&cli.unknown_args);
    if !cli.minimized && intent != StartupLaunchIntent::Background {
        dispatch_launch_intent(
            &root,
            &coordinator,
            intent,
            cli.open_settings_page.as_deref(),
            cli.open_todo_list.as_deref(),
            startup_window_pos,
        );
    }
    if let Some(ref ws_id) = cli.launch_workspace_id {
        dispatch_shell_action(&root, &coordinator, &bin_dir, "launch_workspace", ws_id);
    } else if let Some((action, target_path)) = cli.shell_action_request() {
        dispatch_shell_action(
            &root,
            &coordinator,
            &bin_dir,
            action,
            &target_path.to_string_lossy(),
        );
    } else if let Some(req) = consume_cli_shell_action_request(&data_dir.join("config")) {
        dispatch_shell_action(
            &root,
            &coordinator,
            &bin_dir,
            &req.action,
            &req.target_path,
        );
    }

    let exit_code = msg_window.run_message_loop();
    crash_guard::arm_exit_watchdog(EXIT_WATCHDOG_TIMEOUT_MS);

    explorer_type_bridge.uninstall();
    quicklook_bridge.shutdown();

    if prev_wnd_proc != 0 && !msg_window.hwnd().0.is_null() {
        unsafe {
            SetWindowLongPtrW(msg_window.hwnd(), GWLP_WNDPROC, prev_wnd_proc);
        }
    }
    SHELL_ACTION_SUBCLASS.with(|cell| {
        *cell.borrow_mut() = None;
    });

    // 正常退出（非 OS 关机快车道、非自检模式）时严格经 evaluate_auto_backup_on_exit 防重与远端冲突守卫后执行备份
    let is_os_shutdown = root.shutdown().is_os_shutdown_in_progress();
    if !root.shutdown().should_skip_cloud_backup() && !cli.probe_startup {
        let resolved_backup = root.backup_service().resolve_runtime_config();
        let (remote_latest_id, remote_err) = if !is_os_shutdown
            && resolved_backup.settings.enabled
            && resolved_backup.settings.auto_backup_on_exit
        {
            match create_backup_transport(&resolved_backup) {
                Ok(transport) => match transport.list_snapshots() {
                    Ok(mut snaps) => {
                        snaps.sort_by(|a, b| b.id.cmp(&a.id));
                        (snaps.first().map(|s| s.id.clone()), None)
                    }
                    Err(err) => (None, Some(err)),
                },
                Err(err) => (None, Some(err)),
            }
        } else {
            (None, None)
        };
        let eval = evaluate_auto_backup_on_exit(
            &resolved_backup,
            &root.config().snapshot(),
            is_os_shutdown,
            remote_latest_id.as_deref(),
            remote_err.as_deref(),
        );
        match eval.action {
            AutoBackupExitAction::ProceedUpload => {
                if let Err(err) = root.backup_service().backup_now() {
                    t3k_error!("autoBackupOnExit 执行失败（不阻断退出）: {err}");
                } else {
                    t3k_info!("[OK] autoBackupOnExit 退出前自动备份完成");
                }
            }
            AutoBackupExitAction::SkipDisabledOrIncomplete => {}
            other => {
                t3k_warn!(
                    "autoBackupOnExit 守卫拦截跳过: action={:?}, reason={}, remote_latest={}",
                    other,
                    eval.reason,
                    eval.remote_latest_snapshot_id
                );
            }
        }
    }

    coordinator.shutdown_and_flush(is_os_shutdown);
    root.supervisor().shutdown_managed_domains();
    root.bridge().shutdown();
    drop(msg_window);
    single_guard.release_now();
    crash_guard::mark_clean_shutdown(&data_dir, APP_VERSION);
    crash_guard::disarm_exit_watchdog();
    shutdown_global_logger();

    Ok(exit_code)
}

fn refresh_existing_shortcuts_aumid_and_icon(host_exe: &std::path::Path) {
    let mut candidates = Vec::new();
    if let Some(sm) = t3k_app::todo_reminder_daemon::resolve_start_menu_programs_dir() {
        candidates.push(sm.join("Tools3000.lnk"));
        candidates.push(sm.join("Tools3000").join("Tools3000.lnk"));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        candidates.push(PathBuf::from(profile).join("Desktop").join("Tools3000.lnk"));
    }
    for lnk in candidates {
        if lnk.is_file() {
            let _ = t3k_app::todo_reminder_daemon::create_windows_shell_shortcut_lnk(
                &lnk,
                host_exe,
                "",
                "Tools3000 Desktop Productivity Suite",
                Some(host_exe),
                Some(APP_AUMID),
            );
        }
    }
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

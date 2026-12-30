//! 启动自动提权策略、真实 UAC 提权/Medium-IL 降权继任启动器与反 EcoQoS 电源节流加固 (`elevation.rs`)。
//!
//! 1:1 对齐原正式版 `src/core/utils/ElevationPolicy.h` 与 `src/main.cpp`:
//! - 默认 `/general/runAsAdmin == true`：生产实例冷启若处于 Medium-IL 且未显式抑制，经 `ShellExecuteExW(runas)`
//!   提权移交管理员实例，使 `WH_MOUSE_LL` 与 `Tools3000_Overlay.exe` 完整兼容 `Antigravity.exe` / `argus-admin.exe`
//!   等高权限窗口；
//! - 若用户在 UAC 弹窗点击取消，优雅降级以 Medium-IL 继续运行（绝不死循环弹窗）；
//! - 严格隔离护栏：任何非生产命名空间 (`!= "Tools3000"`)、`--no-elevate`、`--lifecycle-test-instance`、
//!   `--probe-startup`、`TOOLS3000_TEST_MODE=1`、`TOOLS3000_NO_AUTO_ELEVATE=1` 一律禁止自动提权；
//! - 同步关闭 Windows 11 EcoQoS (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`)，杜绝后台常驻宿主被系统压入低频小核导致
//!   CPU 100% 满载下手势输入或渲染卡顿。

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use t3k_isolation::{
    build_medium_il_demoted_token, constants::PROD_NAMESPACE_PREFIX, probe_current_process_privilege,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, HANDLE, HWND};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, GetCurrentProcess,
    PROCESS_INFORMATION, STARTUPINFOW, SetPriorityClass,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn CreateProcessAsUserW(
        hToken: HANDLE,
        lpApplicationName: *const u16,
        lpCommandLine: *mut u16,
        lpProcessAttributes: *const c_void,
        lpThreadAttributes: *const c_void,
        bInheritHandles: i32,
        dwCreationFlags: u32,
        lpEnvironment: *const c_void,
        lpCurrentDirectory: *const u16,
        lpStartupInfo: *const STARTUPINFOW,
        lpProcessInformation: *mut PROCESS_INFORMATION,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetProcessInformation(
        hProcess: HANDLE,
        ProcessInformationClass: i32,
        ProcessInformation: *const c_void,
        ProcessInformationSize: u32,
    ) -> i32;
}

const PROCESS_POWER_THROTTLING_INFO_CLASS: i32 = 4;
const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;

#[repr(C)]
struct ProcessPowerThrottlingState {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

/// 修改 `runAsAdmin` 后需要执行的权限切换动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationRestartAction {
    None,
    Elevate,
    DropElevation,
}

/// 纯策略：判断修改 `runAsAdmin` 后是否需要提权或降权重启。
#[inline]
pub const fn elevation_restart_after_setting(
    want_admin: bool,
    currently_elevated: bool,
) -> ElevationRestartAction {
    if want_admin && !currently_elevated {
        ElevationRestartAction::Elevate
    } else if !want_admin && currently_elevated {
        ElevationRestartAction::DropElevation
    } else {
        ElevationRestartAction::None
    }
}

/// 纯策略：启动早期是否应当自动触发管理员提权移交。
#[inline]
pub const fn should_auto_elevate_on_startup(
    want_admin: bool,
    currently_elevated: bool,
    elevate_suppressed: bool,
) -> bool {
    want_admin && !currently_elevated && !elevate_suppressed
}

/// 检测环境变量或隔离命名空间是否抑制自动提权（100% 保护 CI / 沙箱 / 隔离 E2E 不弹 UAC）。
pub fn is_auto_elevate_suppressed(
    namespace_prefix: &str,
    cli_no_elevate: bool,
    cli_lifecycle_test: bool,
) -> bool {
    if cfg!(test)
        || cli_no_elevate
        || cli_lifecycle_test
        || namespace_prefix != PROD_NAMESPACE_PREFIX
    {
        return true;
    }
    for key in [
        "TOOLS3000_NO_AUTO_ELEVATE",
        "TOOLS3000_TEST_MODE",
        "TOOLS3000_SANDBOX",
        "CI",
    ] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false") {
                return true;
            }
        }
    }
    false
}

/// 探测当前进程是否已运行在管理员提权完整性级别 (`ELEVATED`)。
pub fn is_current_process_elevated() -> bool {
    probe_current_process_privilege().is_ok_and(|p| p.integrity_level.is_elevated())
}

/// 从磁盘 `config/config.json` 轻量预读 `/general/runAsAdmin`（未配置或文件不存在时默认 `true`，对齐原版）。
pub fn read_persisted_run_as_admin_preference(data_dir: &Path) -> bool {
    let candidates = [
        data_dir.join("config").join("config.json"),
        data_dir.join("config.json"),
    ];
    for path in candidates {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(flag) = val.pointer("/general/runAsAdmin").and_then(|v| v.as_bool())
        {
            return flag;
        }
    }
    true
}

/// 关闭 Windows 11 后台 EcoQoS 电源降频节流，并按需将输入主宿主优先级提升至 `ABOVE_NORMAL_PRIORITY_CLASS`。
///
/// 仅用于消除 CPU 100% 满载时系统将后台无可见窗宿主塞入能效小核造成的调度饿死；
/// 闲置状态下全链路严格阻塞挂起在内核对象上，CPU 占用保持 `0.0%`。
pub fn disable_eco_qos_and_boost_host_priority(boost_priority_class: bool) {
    #[cfg(windows)]
    unsafe {
        let h_proc = GetCurrentProcess();
        let state = ProcessPowerThrottlingState {
            version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            state_mask: 0,
        };
        let _ = SetProcessInformation(
            h_proc,
            PROCESS_POWER_THROTTLING_INFO_CLASS,
            (&state as *const ProcessPowerThrottlingState).cast(),
            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
        );
        if boost_priority_class {
            let _ = SetPriorityClass(h_proc, ABOVE_NORMAL_PRIORITY_CLASS);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = boost_priority_class;
    }
}

/// 权限继任启动失败原因（区分用户主动取消 UAC 与系统错误）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElevationLaunchError {
    Cancelled,
    Win32 { code: u32, message: String },
}

impl std::fmt::Display for ElevationLaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "用户取消了管理员权限提升 (ERROR_CANCELLED)"),
            Self::Win32 { code, message } => write!(f, "{message} (win32Error={code})"),
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// 构建继任实例命令行参数（自动过滤旧 `--restart-pid` / `--no-elevate`，按模式注入新参数）。
pub fn build_successor_args(
    original_args: &[String],
    extra_args: &[String],
    current_pid: u32,
    strip_no_elevate: bool,
    append_no_elevate: bool,
) -> Vec<String> {
    let mut out = Vec::with_capacity(original_args.len() + extra_args.len() + 4);
    let mut skip_next = false;
    for arg in original_args {
        if skip_next {
            skip_next = false;
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if lower == "--restart-pid" {
            skip_next = true;
            continue;
        }
        if lower.starts_with("--restart-pid=") {
            continue;
        }
        if (strip_no_elevate || append_no_elevate) && lower == "--no-elevate" {
            continue;
        }
        out.push(arg.clone());
    }
    for arg in extra_args {
        let lower = arg.to_ascii_lowercase();
        if (strip_no_elevate || append_no_elevate) && lower == "--no-elevate" {
            continue;
        }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(arg)) {
            out.push(arg.clone());
        }
    }
    if append_no_elevate {
        out.push("--no-elevate".to_string());
    }
    if current_pid != 0 {
        out.push("--restart-pid".to_string());
        out.push(current_pid.to_string());
    }
    out
}

/// 经 Windows `ShellExecuteExW(lpVerb = "runas")` 真实拉起管理员权限继任实例。
pub fn launch_elevated_successor(
    extra_args: &[String],
    preserve_current_args: bool,
) -> Result<(), ElevationLaunchError> {
    let exe = std::env::current_exe().map_err(|e| ElevationLaunchError::Win32 {
        code: 0,
        message: format!("无法解析当前主程序路径: {e}"),
    })?;
    let orig: Vec<String> = if preserve_current_args {
        std::env::args().skip(1).collect()
    } else {
        Vec::new()
    };
    let final_args = build_successor_args(&orig, extra_args, std::process::id(), true, false);
    let params_str = final_args
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ");

    let verb_w = to_wide_null("runas");
    let file_w = to_wide_null(&exe.display().to_string());
    let params_w = to_wide_null(&params_str);
    let dir_w = exe
        .parent()
        .map(|p| to_wide_null(&p.display().to_string()))
        .unwrap_or_else(|| vec![0]);

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        lpDirectory: PCWSTR(dir_w.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok.is_err() {
        let err = unsafe { GetLastError() };
        if err == ERROR_CANCELLED {
            return Err(ElevationLaunchError::Cancelled);
        }
        return Err(ElevationLaunchError::Win32 {
            code: err.0,
            message: "ShellExecuteExW(runas) 启动管理员继任实例失败".to_string(),
        });
    }
    if !sei.hProcess.is_invalid() && !sei.hProcess.0.is_null() {
        unsafe {
            let _ = CloseHandle(sei.hProcess);
        }
    }
    Ok(())
}

/// 经 `build_medium_il_demoted_token` + `CreateProcessAsUserW` 真实拉起 Medium-IL 降权继任实例。
pub fn launch_unelevated_successor(extra_args: &[String]) -> Result<u32, ElevationLaunchError> {
    let exe = std::env::current_exe().map_err(|e| ElevationLaunchError::Win32 {
        code: 0,
        message: format!("无法解析当前主程序路径: {e}"),
    })?;
    let final_args = build_successor_args(&[], extra_args, std::process::id(), false, true);

    if !is_current_process_elevated() {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(&final_args);
        let child = cmd.spawn().map_err(|e| ElevationLaunchError::Win32 {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: format!("拉起普通权限继任实例失败: {e}"),
        })?;
        return Ok(child.id());
    }

    let token = build_medium_il_demoted_token().map_err(|e| ElevationLaunchError::Win32 {
        code: 0,
        message: format!("构建 Medium-IL 降权令牌失败: {e}"),
    })?;

    let mut cmd_parts = Vec::with_capacity(final_args.len() + 1);
    cmd_parts.push(quote_win_arg(&exe.display().to_string()));
    for a in &final_args {
        cmd_parts.push(quote_win_arg(a));
    }
    let cmd_line = cmd_parts.join(" ");

    let app_w = to_wide_null(&exe.display().to_string());
    let mut cmd_w = to_wide_null(&cmd_line);
    let dir_w = exe
        .parent()
        .map(|p| to_wide_null(&p.display().to_string()));

    let mut env_pairs: Vec<(String, String)> = std::env::vars().collect();
    env_pairs.sort_by_key(|a| a.0.to_ascii_lowercase());
    let mut env_block: Vec<u16> = Vec::new();
    for (k, v) in env_pairs {
        env_block.extend(OsStr::new(&format!("{k}={v}")).encode_wide());
        env_block.push(0);
    }
    env_block.push(0);

    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessAsUserW(
            token.raw_handle(),
            app_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW.0 | CREATE_UNICODE_ENVIRONMENT.0,
            env_block.as_ptr().cast(),
            dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        let code = unsafe { GetLastError().0 };
        return Err(ElevationLaunchError::Win32 {
            code,
            message: "CreateProcessAsUserW(Medium-IL) 启动降权继任实例失败".to_string(),
        });
    }
    let pid = pi.dwProcessId;
    unsafe {
        if !pi.hThread.is_invalid() && !pi.hThread.0.is_null() {
            let _ = CloseHandle(pi.hThread);
        }
        if !pi.hProcess.is_invalid() && !pi.hProcess.0.is_null() {
            let _ = CloseHandle(pi.hProcess);
        }
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_policy_matches_main_semantics() {
        assert_eq!(
            elevation_restart_after_setting(true, false),
            ElevationRestartAction::Elevate
        );
        assert_eq!(
            elevation_restart_after_setting(false, true),
            ElevationRestartAction::DropElevation
        );
        assert_eq!(
            elevation_restart_after_setting(true, true),
            ElevationRestartAction::None
        );
        assert_eq!(
            elevation_restart_after_setting(false, false),
            ElevationRestartAction::None
        );

        assert!(should_auto_elevate_on_startup(true, false, false));
        assert!(!should_auto_elevate_on_startup(true, true, false));
        assert!(!should_auto_elevate_on_startup(false, false, false));
        assert!(!should_auto_elevate_on_startup(true, false, true));
    }

    #[test]
    fn successor_args_strips_stale_restart_pid_and_handles_no_elevate() {
        let orig = vec![
            "--minimized".to_string(),
            "--restart-pid".to_string(),
            "999".to_string(),
            "--no-elevate".to_string(),
        ];
        let elev = build_successor_args(&orig, &[], 4242, true, false);
        assert_eq!(elev, vec!["--minimized", "--restart-pid", "4242"]);

        let dem = build_successor_args(&orig, &["--open-settings".to_string()], 4242, false, true);
        assert_eq!(
            dem,
            vec![
                "--minimized",
                "--open-settings",
                "--no-elevate",
                "--restart-pid",
                "4242"
            ]
        );
    }

    #[test]
    fn read_persisted_run_as_admin_defaults_true_and_respects_disk() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_elev_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(read_persisted_run_as_admin_preference(&dir));

        let cfg_dir = dir.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("config.json"),
            r#"{"general":{"runAsAdmin":false}}"#,
        )
        .unwrap();
        assert!(!read_persisted_run_as_admin_preference(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

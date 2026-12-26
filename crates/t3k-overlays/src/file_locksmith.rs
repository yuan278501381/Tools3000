//! 文件占用检测与安全解锁引擎 (`file_locksmith`)。
//!
//! 严格遵守零冷启预载红线：
//! - 绝不静态链接 `rstrtmgr.lib` / `rstrtmgr.dll`；
//! - 仅在用户实际发起占用扫描时经 `LoadLibraryW("rstrtmgr.dll")` + `GetProcAddress` 动态解析
//!   `RmStartSession` / `RmRegisterResources` / `RmGetList` / `RmEndSession` 并在扫描结束后释放；
//! - 完整分级保护系统关键进程（PID 0/4、`csrss.exe`、`lsass.exe`、`dwm.exe` 等），严禁误杀蓝屏。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME, FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::core::{PCSTR, PCWSTR};

const CCH_RM_SESSION_KEY: usize = 32;
const CCH_RM_MAX_APP_NAME: usize = 255;
const CCH_RM_MAX_SVC_NAME: usize = 63;

/// Windows Restart Manager `RM_UNIQUE_PROCESS` C-ABI 布局。
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RmUniqueProcess {
    dw_process_id: u32,
    process_start_time: FILETIME,
}

/// Windows Restart Manager `RM_PROCESS_INFO` C-ABI 布局（与 `restartmanager.h` 字节级对齐）。
#[repr(C)]
#[derive(Clone, Copy)]
struct RmProcessInfo {
    process: RmUniqueProcess,
    str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
    str_service_short_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
    application_type: u32,
    app_status: u32,
    ts_session_id: u32,
    b_restartable: i32,
}

impl Default for RmProcessInfo {
    fn default() -> Self {
        Self {
            process: RmUniqueProcess::default(),
            str_app_name: [0; CCH_RM_MAX_APP_NAME + 1],
            str_service_short_name: [0; CCH_RM_MAX_SVC_NAME + 1],
            application_type: 0,
            app_status: 0,
            ts_session_id: 0,
            b_restartable: 0,
        }
    }
}

type RmStartSessionFn = unsafe extern "system" fn(*mut u32, u32, *mut u16) -> u32;
type RmRegisterResourcesFn = unsafe extern "system" fn(
    u32,
    u32,
    *const *const u16,
    u32,
    *const RmUniqueProcess,
    u32,
    *const *const u16,
) -> u32;
type RmGetListFn =
    unsafe extern "system" fn(u32, *mut u32, *mut u32, *mut RmProcessInfo, *mut u32) -> u32;
type RmEndSessionFn = unsafe extern "system" fn(u32) -> u32;

/// 占用进程安全风险分级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockProcessRisk {
    #[default]
    Normal,
    Explorer,
    CriticalSystem,
}

/// 单个占用目标路径的进程摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLockProcessInfo {
    pub pid: u32,
    pub exe_name: String,
    pub exe_path: String,
    pub display_name: String,
    pub locked_paths: Vec<String>,
    pub risk: LockProcessRisk,
    pub via_restart_manager: bool,
    pub via_handle_scan: bool,
}

/// 一次文件占用扫描结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLockScanResult {
    pub ok: bool,
    pub is_directory: bool,
    pub restart_manager_loaded: bool,
    pub elapsed_ms: u64,
    pub target_path: String,
    pub processes: Vec<FileLockProcessInfo>,
}

/// 判定进程安全风险等级（硬保护系统关键进程防蓝屏，单独标记 `explorer.exe`）。
pub fn classify_process_risk(pid: u32, exe_name: &str) -> LockProcessRisk {
    if pid == 0 || pid == 4 {
        return LockProcessRisk::CriticalSystem;
    }
    let low = exe_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe_name)
        .trim()
        .to_ascii_lowercase();
    if low == "explorer.exe" {
        return LockProcessRisk::Explorer;
    }
    const CRITICAL_SYSTEM_PROCESSES: &[&str] = &[
        "system",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "winlogon.exe",
        "services.exe",
        "lsass.exe",
        "lsm.exe",
        "fontdrvhost.exe",
        "dwm.exe",
        "memory compression",
        "registry",
        "ntoskrnl.exe",
    ];
    if CRITICAL_SYSTEM_PROCESSES.iter().any(|&p| low == p) {
        LockProcessRisk::CriticalSystem
    } else {
        LockProcessRisk::Normal
    }
}

/// 安全终止准入判定（拒绝系统关键进程与当前自身进程）。
pub fn can_terminate_process_safely(pid: u32, exe_name: &str, self_pid: u32) -> bool {
    if pid == 0 || pid == 4 || pid == self_pid {
        return false;
    }
    classify_process_risk(pid, exe_name) != LockProcessRisk::CriticalSystem
}

/// 路径规范化（去扩展长路径前缀、统一反斜杠、去尾部斜杠并转小写）。
pub fn normalize_win_path_lower(raw: &str) -> String {
    let stripped = if raw.len() > 8 && raw[..8].eq_ignore_ascii_case(r"\\?\UNC\") {
        format!(r"\\{}", &raw[8..])
    } else if let Some(s) = raw.strip_prefix(r"\\?\") {
        s.to_string()
    } else {
        raw.to_string()
    };
    let mut norm = stripped.replace('/', "\\").to_ascii_lowercase();
    while norm.len() > 3 && norm.ends_with('\\') {
        norm.pop();
    }
    norm
}

/// 匹配句柄对应的 NT 路径是否命中目标文件或目标目录树。
pub fn nt_path_matches_target(
    candidate_lower: &str,
    target_nt_lower: &str,
    is_directory: bool,
) -> bool {
    if candidate_lower.is_empty() || target_nt_lower.is_empty() {
        return false;
    }
    if candidate_lower == target_nt_lower {
        return true;
    }
    is_directory
        && candidate_lower.len() > target_nt_lower.len()
        && candidate_lower.starts_with(target_nt_lower)
        && candidate_lower.as_bytes()[target_nt_lower.len()] == b'\\'
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

struct DynamicModuleGuard(HMODULE);

impl Drop for DynamicModuleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: 配对释放由 `LoadLibraryW` 加载的 `rstrtmgr.dll`，退出扫描零驻留。
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }
}

struct RmSessionGuard {
    end_fn: RmEndSessionFn,
    session: u32,
}

impl Drop for RmSessionGuard {
    fn drop(&mut self) {
        // SAFETY: 配对关闭由 `RmStartSession` 创建的 RestartManager 会话。
        let _ = unsafe { (self.end_fn)(self.session) };
    }
}

/// 惰性动态加载 `rstrtmgr.dll` 扫描文件占用进程（绝对零冷启预载，扫描结束即 `FreeLibrary`）。
pub fn scan_target_locks_via_restart_manager(target_path: &str) -> FileLockScanResult {
    let started = Instant::now();
    let trimmed = target_path.trim();
    let mut result = FileLockScanResult {
        ok: false,
        is_directory: Path::new(trimmed).is_dir(),
        restart_manager_loaded: false,
        elapsed_ms: 0,
        target_path: trimmed.to_string(),
        processes: Vec::new(),
    };
    if trimmed.is_empty() || !Path::new(trimmed).exists() {
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        return result;
    }

    let dll_w: Vec<u16> = "rstrtmgr.dll\0".encode_utf16().collect();
    // SAFETY: 仅在扫描热触发时按需动态加载系统 `rstrtmgr.dll`。
    let Ok(h_rm) = (unsafe { LoadLibraryW(PCWSTR(dll_w.as_ptr())) }) else {
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        return result;
    };
    let _mod_guard = DynamicModuleGuard(h_rm);
    result.restart_manager_loaded = true;

    let load_sym = |name: &[u8]| -> Option<*const c_void> {
        // SAFETY: `h_rm` 有效且 `name` 以 NUL 结尾。
        let proc = unsafe { GetProcAddress(h_rm, PCSTR(name.as_ptr())) }?;
        Some(proc as *const c_void)
    };
    let (Some(p_start), Some(p_reg), Some(p_get), Some(p_end)) = (
        load_sym(b"RmStartSession\0"),
        load_sym(b"RmRegisterResources\0"),
        load_sym(b"RmGetList\0"),
        load_sym(b"RmEndSession\0"),
    ) else {
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        return result;
    };

    // SAFETY: 符号签名与 Windows RestartManager ABI 100% 匹配。
    let (rm_start, rm_register, rm_get_list, rm_end): (
        RmStartSessionFn,
        RmRegisterResourcesFn,
        RmGetListFn,
        RmEndSessionFn,
    ) = unsafe {
        (
            std::mem::transmute::<*const c_void, RmStartSessionFn>(p_start),
            std::mem::transmute::<*const c_void, RmRegisterResourcesFn>(p_reg),
            std::mem::transmute::<*const c_void, RmGetListFn>(p_get),
            std::mem::transmute::<*const c_void, RmEndSessionFn>(p_end),
        )
    };

    let mut session: u32 = 0;
    let mut session_key = [0u16; CCH_RM_SESSION_KEY + 1];
    // SAFETY: 栈上有效缓冲。
    let start_err = unsafe { rm_start(&mut session, 0, session_key.as_mut_ptr()) };
    if start_err != ERROR_SUCCESS.0 {
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        return result;
    }
    let _sess_guard = RmSessionGuard {
        end_fn: rm_end,
        session,
    };

    let path_w: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    let files: [*const u16; 1] = [path_w.as_ptr()];
    // SAFETY: `files` 指向 NUL 结尾宽字符路径且生命周期覆盖本次调用。
    let reg_err = unsafe {
        rm_register(
            session,
            1,
            files.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    };
    if reg_err != ERROR_SUCCESS.0 {
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        return result;
    }

    result.ok = true;
    let mut needed: u32 = 0;
    let mut count: u32 = 0;
    let mut reason: u32 = 0;
    // SAFETY: 首次探测所需条目数。
    let probe_err = unsafe {
        rm_get_list(
            session,
            &mut needed,
            &mut count,
            std::ptr::null_mut(),
            &mut reason,
        )
    };
    if probe_err != ERROR_MORE_DATA.0 || needed == 0 {
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        return result;
    }

    let mut infos = vec![RmProcessInfo::default(); (needed as usize).saturating_add(4)];
    count = infos.len() as u32;
    // SAFETY: `infos` 容量 >= `count`。
    let list_err = unsafe {
        rm_get_list(
            session,
            &mut needed,
            &mut count,
            infos.as_mut_ptr(),
            &mut reason,
        )
    };
    if list_err == ERROR_SUCCESS.0 {
        // SAFETY: 读取当前进程 PID，避免把自身列入占用列表。
        let self_pid = unsafe { GetCurrentProcessId() };
        let mut by_pid: HashMap<u32, FileLockProcessInfo> = HashMap::new();
        for info in infos.iter().take(count as usize) {
            let pid = info.process.dw_process_id;
            if pid == 0 || pid == self_pid {
                continue;
            }
            let app_name = wide_buf_to_string(&info.str_app_name);
            let svc_name = wide_buf_to_string(&info.str_service_short_name);
            let display_name = if !app_name.is_empty() {
                app_name.clone()
            } else if !svc_name.is_empty() {
                svc_name
            } else {
                format!("PID {pid}")
            };
            let entry = by_pid.entry(pid).or_insert_with(|| FileLockProcessInfo {
                pid,
                exe_name: app_name.clone(),
                exe_path: String::new(),
                display_name,
                locked_paths: vec![trimmed.to_string()],
                risk: classify_process_risk(pid, &app_name),
                via_restart_manager: true,
                via_handle_scan: false,
            });
            entry.via_restart_manager = true;
        }
        let mut list: Vec<FileLockProcessInfo> = by_pid.into_values().collect();
        list.sort_by_key(|p| p.pid);
        result.processes = list;
    }

    result.elapsed_ms = started.elapsed().as_millis() as u64;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_risk_classification_protects_critical_system_processes() {
        assert_eq!(classify_process_risk(0, "System Idle"), LockProcessRisk::CriticalSystem);
        assert_eq!(classify_process_risk(4, "System"), LockProcessRisk::CriticalSystem);
        assert_eq!(classify_process_risk(512, "csrss.exe"), LockProcessRisk::CriticalSystem);
        assert_eq!(classify_process_risk(620, "LSASS.EXE"), LockProcessRisk::CriticalSystem);
        assert_eq!(classify_process_risk(1024, "explorer.exe"), LockProcessRisk::Explorer);
        assert_eq!(classify_process_risk(2048, "notepad.exe"), LockProcessRisk::Normal);

        assert!(!can_terminate_process_safely(512, "csrss.exe", 9999));
        assert!(!can_terminate_process_safely(9999, "Tools3000.exe", 9999));
        assert!(can_terminate_process_safely(2048, "notepad.exe", 9999));
    }

    #[test]
    fn nt_path_matching_and_lazy_restart_manager_scan() {
        assert!(nt_path_matches_target(
            r"\device\harddiskvolume3\work\sub\a.txt",
            r"\device\harddiskvolume3\work",
            true
        ));
        assert!(!nt_path_matches_target(
            r"\device\harddiskvolume3\workspace\a.txt",
            r"\device\harddiskvolume3\work",
            true
        ));
        assert_eq!(
            normalize_win_path_lower(r"\\?\C:\Temp\Demo\"),
            r"c:\temp\demo"
        );

        // 对临时文件执行惰性 RestartManager 扫描验证（扫描完即卸载 DLL）
        let tmp = std::env::temp_dir().join("t3k_locksmith_probe_test.tmp");
        let _ = std::fs::write(&tmp, b"locksmith-probe");
        let scan = scan_target_locks_via_restart_manager(&tmp.to_string_lossy());
        let _ = std::fs::remove_file(&tmp);
        assert!(scan.restart_manager_loaded);
        assert!(scan.ok);
    }
}

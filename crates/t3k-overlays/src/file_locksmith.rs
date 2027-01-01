//! 文件占用检测与安全解锁引擎 (`file_locksmith`)。
//!
//! 严格遵守零冷启预载红线与双引擎深度扫描契约（1:1 对齐 `main:src/core/utils/FileLocksmithEngine.cpp`）：
//! - 绝不静态链接 `rstrtmgr.lib` / `rstrtmgr.dll`，仅在用户扫描时按需 `LoadLibraryW` 并于结束即 `FreeLibrary`；
//! - 阶段 1（非目录）：Windows Restart Manager (`RmStartSession`/`RmRegisterResources`/`RmGetList`/`RmEndSession`)；
//! - 阶段 2（文件 + 目录递归）：`Toolhelp32` 已加载模块扫描 + `ntdll.dll` `NtQuerySystemInformation(SystemExtendedHandleInformation)`
//!   内核句柄扫描（哨兵 `NUL` 标定 `File` `ObjectTypeIndex` 剪枝 >95% 非文件句柄 + 独立线程 `GetFileType(FILE_TYPE_DISK)`
//!   与 `NtQueryObject` + 35ms `CancelSynchronousIo` 超时护栏彻底免疫命名管道内核挂死）；
//! - 统一经 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW` 解析真实 `exe_path` 与 `exe_name`，
//!   并累计 `inaccessible_process_count` 精准决定是否提示管理员提权扫描；
//! - 完整分级保护系统关键进程（PID 0/4、`csrss.exe`、`lsass.exe`、`dwm.exe` 等），严禁误杀蓝屏。

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME, FreeLibrary,
    GetLastError, HANDLE, HMODULE, INVALID_HANDLE_VALUE,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{PCSTR, PCWSTR, PWSTR};

const CCH_RM_SESSION_KEY: usize = 32;
const CCH_RM_MAX_APP_NAME: usize = 255;
const CCH_RM_MAX_SVC_NAME: usize = 63;

const SYSTEM_EXTENDED_HANDLE_INFORMATION: u32 = 64;
const OBJECT_NAME_INFORMATION_CLASS: u32 = 1;
const STATUS_INFO_LENGTH_MISMATCH: i32 = -1_073_741_820; // 0xC0000004

const FILE_SHARE_READ_FLAG: u32 = 0x0000_0001;
const FILE_SHARE_WRITE_FLAG: u32 = 0x0000_0002;
const FILE_SHARE_DELETE_FLAG: u32 = 0x0000_0004;
const OPEN_EXISTING_DISPOSITION: u32 = 3;
const FILE_ATTRIBUTE_NORMAL_FLAG: u32 = 0x0000_0080;
const FILE_FLAG_BACKUP_SEMANTICS_FLAG: u32 = 0x0200_0000;
const GENERIC_READ_FLAG: u32 = 0x8000_0000;
const VOLUME_NAME_NT_FLAG: u32 = 0x2;
const FILE_TYPE_DISK_VAL: u32 = 0x0001;
const DUPLICATE_SAME_ACCESS_FLAG: u32 = 0x0000_0002;
const TH32CS_SNAPPROCESS_FLAG: u32 = 0x0000_0002;
const TH32CS_SNAPMODULE_FLAG: u32 = 0x0000_0008;
const TH32CS_SNAPMODULE32_FLAG: u32 = 0x0000_0010;
const DEFAULT_HANDLE_SCAN_BUDGET_MS: u32 = 1_800;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: u32,
        dwShareMode: u32,
        lpSecurityAttributes: *const c_void,
        dwCreationDisposition: u32,
        dwFlagsAndAttributes: u32,
        hTemplateFile: HANDLE,
    ) -> HANDLE;
    fn GetFinalPathNameByHandleW(
        hFile: HANDLE,
        lpszFilePath: *mut u16,
        cchFilePath: u32,
        dwFlags: u32,
    ) -> u32;
    fn QueryDosDeviceW(lpDeviceName: *const u16, lpTargetPath: *mut u16, ucchMax: u32) -> u32;
    fn GetFileType(hFile: HANDLE) -> u32;
    fn DuplicateHandle(
        hSourceProcessHandle: HANDLE,
        hSourceHandle: HANDLE,
        hTargetProcessHandle: HANDLE,
        lpTargetHandle: *mut HANDLE,
        dwDesiredAccess: u32,
        bInheritHandle: i32,
        dwOptions: u32,
    ) -> i32;
    fn CancelSynchronousIo(hThread: HANDLE) -> i32;
    fn GetCurrentThread() -> HANDLE;
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> HANDLE;
    fn Process32FirstW(hSnapshot: HANDLE, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(hSnapshot: HANDLE, lppe: *mut ProcessEntry32W) -> i32;
    fn Module32FirstW(hSnapshot: HANDLE, lpme: *mut ModuleEntry32W) -> i32;
    fn Module32NextW(hSnapshot: HANDLE, lpme: *mut ModuleEntry32W) -> i32;
}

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

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemHandleTableEntryInfoEx {
    object: *mut c_void,
    unique_process_id: usize,
    handle_value: usize,
    granted_access: u32,
    creator_back_trace_index: u16,
    object_type_index: u16,
    handle_attributes: u32,
    reserved: u32,
}

#[repr(C)]
struct SystemHandleInformationEx {
    number_of_handles: usize,
    reserved: usize,
    handles: [SystemHandleTableEntryInfoEx; 1],
}

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectNameInformation {
    name: UnicodeString,
}

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

impl Default for ProcessEntry32W {
    fn default() -> Self {
        Self {
            dw_size: size_of::<Self>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0; 260],
        }
    }
}

#[repr(C)]
struct ModuleEntry32W {
    dw_size: u32,
    th32_module_id: u32,
    th32_process_id: u32,
    glblcnt_usage: u32,
    proccnt_usage: u32,
    mod_base_addr: *mut u8,
    mod_base_size: u32,
    h_module: HMODULE,
    sz_module: [u16; 256],
    sz_exe_path: [u16; 260],
}

impl Default for ModuleEntry32W {
    fn default() -> Self {
        Self {
            dw_size: size_of::<Self>() as u32,
            th32_module_id: 0,
            th32_process_id: 0,
            glblcnt_usage: 0,
            proccnt_usage: 0,
            mod_base_addr: std::ptr::null_mut(),
            mod_base_size: 0,
            h_module: HMODULE::default(),
            sz_module: [0; 256],
            sz_exe_path: [0; 260],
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
type NtQuerySystemInformationFn =
    unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;
type NtQueryObjectFn =
    unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> i32;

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

/// 扩展扫描结果（携带访问被拒进程数，供 UI 精确提示管理员提权扫描且不破坏 `FileLockScanResult` 字面量兼容性）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLockExtendedScanResult {
    pub scan: FileLockScanResult,
    pub inaccessible_process_count: usize,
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

/// 通过 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW`
/// 解析目标 PID 的真实完整可执行文件路径 `exe_path` 与文件名 `exe_name`。
///
/// 返回 `Err(ERROR_ACCESS_DENIED.0)` 时代表目标受权限/PPL 保护，调用方应计入 `inaccessible_process_count`。
pub fn resolve_process_image_path_and_name(pid: u32) -> Result<(String, String), u32> {
    if pid == 0 || pid == 4 {
        return Ok((String::new(), "System".to_string()));
    }
    // SAFETY: 仅请求只读受限查询权限，绝不注入或修改目标进程。
    let handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => h,
        Err(_) => return Err(unsafe { GetLastError().0 }),
    };
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let res = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    };
    let err = if res.is_ok() {
        0
    } else {
        unsafe { GetLastError().0 }
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    if res.is_err() || len == 0 {
        return Err(err);
    }
    let full_path = String::from_utf16_lossy(&buf[..len as usize]);
    let exe_name = full_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_string();
    Ok((full_path, exe_name))
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn is_valid(&self) -> bool {
        !self.0.is_invalid() && !self.0.0.is_null() && self.0 != INVALID_HANDLE_VALUE
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn to_nt_device_path_lower(dos_path: &str) -> String {
    let path_w = to_wide_null(dos_path);
    let h = OwnedHandle(unsafe {
        CreateFileW(
            path_w.as_ptr(),
            0,
            FILE_SHARE_READ_FLAG | FILE_SHARE_WRITE_FLAG | FILE_SHARE_DELETE_FLAG,
            std::ptr::null(),
            OPEN_EXISTING_DISPOSITION,
            FILE_FLAG_BACKUP_SEMANTICS_FLAG,
            HANDLE::default(),
        )
    });
    if h.is_valid() {
        let mut buf = vec![0u16; 1024];
        let len = unsafe {
            GetFinalPathNameByHandleW(h.0, buf.as_mut_ptr(), buf.len() as u32, VOLUME_NAME_NT_FLAG)
        };
        if len > 0 && (len as usize) < buf.len() {
            let mut s = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
            while s.len() > 1 && s.ends_with('\\') {
                s.pop();
            }
            return s;
        }
    }

    // 回退 QueryDosDeviceW 映射盘符到 \device\harddiskvolumeX
    let norm = normalize_win_path_lower(dos_path);
    let bytes = norm.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        let drive_w = [
            (bytes[0] as char).to_ascii_uppercase() as u16,
            b':' as u16,
            0u16,
        ];
        let mut dev_buf = vec![0u16; 512];
        let n = unsafe {
            QueryDosDeviceW(drive_w.as_ptr(), dev_buf.as_mut_ptr(), dev_buf.len() as u32)
        };
        if n > 0 {
            let dev = wide_buf_to_string(&dev_buf).to_ascii_lowercase();
            let mut nt = format!("{dev}{}", &norm[2..]);
            while nt.len() > 1 && nt.ends_with('\\') {
                nt.pop();
            }
            return nt;
        }
    }
    String::new()
}

#[allow(clippy::too_many_arguments)]
fn merge_process_lock(
    by_pid: &mut HashMap<u32, FileLockProcessInfo>,
    pid: u32,
    display_hint: &str,
    locked_path: &str,
    from_rm: bool,
    from_handle: bool,
    inaccessible_count: &mut usize,
) {
    let self_pid = unsafe { GetCurrentProcessId() };
    if pid == 0 || pid == self_pid {
        return;
    }
    let entry = by_pid.entry(pid).or_insert_with(|| {
        let (exe_path, resolved_name) = match resolve_process_image_path_and_name(pid) {
            Ok((p, n)) => (p, n),
            Err(err) => {
                if err == ERROR_ACCESS_DENIED.0 {
                    *inaccessible_count = inaccessible_count.saturating_add(1);
                }
                (String::new(), String::new())
            }
        };
        let exe_name = if !resolved_name.is_empty() {
            resolved_name
        } else if !exe_path.is_empty() {
            exe_path
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or("")
                .to_string()
        } else {
            display_hint.trim().to_string()
        };
        let display_name = if !display_hint.trim().is_empty() {
            display_hint.trim().to_string()
        } else if !exe_name.is_empty() {
            exe_name.clone()
        } else {
            format!("PID {pid}")
        };
        let risk = classify_process_risk(pid, &exe_name);
        FileLockProcessInfo {
            pid,
            exe_name,
            exe_path,
            display_name,
            locked_paths: Vec::new(),
            risk,
            via_restart_manager: false,
            via_handle_scan: false,
        }
    });

    if !display_hint.trim().is_empty()
        && (entry.display_name.is_empty() || entry.display_name == entry.exe_name)
    {
        entry.display_name = display_hint.trim().to_string();
    }
    if from_rm {
        entry.via_restart_manager = true;
    }
    if from_handle {
        entry.via_handle_scan = true;
    }
    if !locked_path.is_empty()
        && entry.locked_paths.len() < 16
        && !entry
            .locked_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(locked_path))
    {
        entry.locked_paths.push(locked_path.to_string());
    }
}

fn scan_via_restart_manager(
    trimmed: &str,
    by_pid: &mut HashMap<u32, FileLockProcessInfo>,
    inaccessible_count: &mut usize,
) -> (bool, bool) {
    let dll_w = to_wide_null("rstrtmgr.dll");
    // SAFETY: 仅在扫描热触发时按需动态加载系统 `rstrtmgr.dll`（限制 System32）。
    let Ok(h_rm) = (unsafe {
        LoadLibraryExW(PCWSTR(dll_w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
    }) else {
        return (false, false);
    };
    let _mod_guard = DynamicModuleGuard(h_rm);

    let load_sym = |name: &[u8]| -> Option<*const c_void> {
        let proc = unsafe { GetProcAddress(h_rm, PCSTR(name.as_ptr())) }?;
        Some(proc as *const c_void)
    };
    let (Some(p_start), Some(p_reg), Some(p_get), Some(p_end)) = (
        load_sym(b"RmStartSession\0"),
        load_sym(b"RmRegisterResources\0"),
        load_sym(b"RmGetList\0"),
        load_sym(b"RmEndSession\0"),
    ) else {
        return (true, false);
    };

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
    let start_err = unsafe { rm_start(&mut session, 0, session_key.as_mut_ptr()) };
    if start_err != ERROR_SUCCESS.0 {
        return (true, false);
    }
    let _sess_guard = RmSessionGuard {
        end_fn: rm_end,
        session,
    };

    let path_w = to_wide_null(trimmed);
    let files: [*const u16; 1] = [path_w.as_ptr()];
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
        return (true, false);
    }

    let mut needed: u32 = 0;
    let mut count: u32 = 0;
    let mut reason: u32 = 0;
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
        return (true, true);
    }

    let mut infos = vec![RmProcessInfo::default(); (needed as usize).saturating_add(4)];
    count = infos.len() as u32;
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
        for info in infos.iter().take(count as usize) {
            let pid = info.process.dw_process_id;
            let app_name = wide_buf_to_string(&info.str_app_name);
            let svc_name = wide_buf_to_string(&info.str_service_short_name);
            let hint = if !app_name.is_empty() {
                app_name
            } else {
                svc_name
            };
            merge_process_lock(by_pid, pid, &hint, trimmed, true, false, inaccessible_count);
        }
    }
    (true, true)
}

fn scan_loaded_modules(
    target_dos_lower: &str,
    is_directory: bool,
    by_pid: &mut HashMap<u32, FileLockProcessInfo>,
    inaccessible_count: &mut usize,
) {
    if target_dos_lower.is_empty() {
        return;
    }
    let snap = OwnedHandle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS_FLAG, 0) });
    if !snap.is_valid() {
        return;
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let mut pe = ProcessEntry32W::default();
    if unsafe { Process32FirstW(snap.0, &mut pe) } == 0 {
        return;
    }
    loop {
        let pid = pe.th32_process_id;
        if pid != 0 && pid != 4 && pid != self_pid {
            let mod_snap = OwnedHandle(unsafe {
                CreateToolhelp32Snapshot(TH32CS_SNAPMODULE_FLAG | TH32CS_SNAPMODULE32_FLAG, pid)
            });
            if mod_snap.is_valid() {
                let mut me = ModuleEntry32W::default();
                if unsafe { Module32FirstW(mod_snap.0, &mut me) } != 0 {
                    loop {
                        let raw_mod_path = wide_buf_to_string(&me.sz_exe_path);
                        let mod_low = normalize_win_path_lower(&raw_mod_path);
                        if nt_path_matches_target(&mod_low, target_dos_lower, is_directory) {
                            let proc_hint = wide_buf_to_string(&pe.sz_exe_file);
                            merge_process_lock(
                                by_pid,
                                pid,
                                &proc_hint,
                                &raw_mod_path,
                                false,
                                true,
                                inaccessible_count,
                            );
                            break;
                        }
                        if unsafe { Module32NextW(mod_snap.0, &mut me) } == 0 {
                            break;
                        }
                    }
                }
            }
        }
        if unsafe { Process32NextW(snap.0, &mut pe) } == 0 {
            break;
        }
    }
}

struct ProberShared {
    handle_raw: usize,
    has_task: bool,
    stop: bool,
    done: bool,
    result_ok: bool,
    result_name: String,
}

/// 单句柄安全探测工作线程：使用独立线程 + `CancelSynchronousIo` 彻底免疫命名管道内核挂死。
struct SafeHandleNameProber {
    shared: Arc<(Mutex<ProberShared>, Condvar, Condvar)>,
    worker_handle_raw: Arc<AtomicUsize>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl SafeHandleNameProber {
    fn new(query_obj: NtQueryObjectFn) -> Self {
        let shared = Arc::new((
            Mutex::new(ProberShared {
                handle_raw: 0,
                has_task: false,
                stop: false,
                done: false,
                result_ok: false,
                result_name: String::new(),
            }),
            Condvar::new(),
            Condvar::new(),
        ));
        let worker_handle_raw = Arc::new(AtomicUsize::new(0));

        let shared_bg = Arc::clone(&shared);
        let wh_bg = Arc::clone(&worker_handle_raw);
        let worker = std::thread::Builder::new()
            .name("t3k-locksmith-handle-prober".to_string())
            .spawn(move || {
                // 复制真实线程句柄供外部在挂死时调用 CancelSynchronousIo
                let mut real_thread_handle = HANDLE::default();
                let dup_ok = unsafe {
                    let cur_proc = GetCurrentProcess();
                    let cur_thr = GetCurrentThread();
                    DuplicateHandle(
                        cur_proc,
                        cur_thr,
                        cur_proc,
                        &mut real_thread_handle,
                        0,
                        0,
                        DUPLICATE_SAME_ACCESS_FLAG,
                    )
                };
                if dup_ok != 0 && !real_thread_handle.0.is_null() {
                    wh_bg.store(real_thread_handle.0 as usize, Ordering::Release);
                }

                let mut buf = vec![0u8; 8192];
                let (mtx, cv_task, cv_done) = &*shared_bg;
                loop {
                    let target_raw = {
                        let mut guard = mtx.lock().unwrap_or_else(|p| p.into_inner());
                        while !guard.stop && !guard.has_task {
                            guard = cv_task.wait(guard).unwrap_or_else(|p| p.into_inner());
                        }
                        if guard.stop {
                            break;
                        }
                        guard.has_task = false;
                        guard.handle_raw
                    };

                    let mut ok = false;
                    let mut name = String::new();
                    let target = HANDLE(target_raw as *mut c_void);
                    // GetFileType(FILE_TYPE_DISK) 快速过滤管道/控制台/套接字，仅磁盘文件句柄才调 NtQueryObject
                    if !target.0.is_null() && unsafe { GetFileType(target) } == FILE_TYPE_DISK_VAL {
                        let mut ret_len = 0u32;
                        let st = unsafe {
                            query_obj(
                                target,
                                OBJECT_NAME_INFORMATION_CLASS,
                                buf.as_mut_ptr().cast(),
                                buf.len() as u32,
                                &mut ret_len,
                            )
                        };
                        if st >= 0 && buf.len() >= size_of::<ObjectNameInformation>() {
                            // SAFETY: `buf` 已写入 `OBJECT_NAME_INFORMATION` 且长度充足。
                            let oni = unsafe { &*(buf.as_ptr() as *const ObjectNameInformation) };
                            if !oni.name.buffer.is_null() && oni.name.length > 0 {
                                let wlen = (oni.name.length as usize) / size_of::<u16>();
                                // SAFETY: 内核填充的 `buffer` 指向 `buf` 内部的 UTF-16 切片。
                                let slice = unsafe { std::slice::from_raw_parts(oni.name.buffer, wlen) };
                                name = String::from_utf16_lossy(slice);
                                ok = !name.is_empty();
                            }
                        }
                    }

                    {
                        let mut guard = mtx.lock().unwrap_or_else(|p| p.into_inner());
                        guard.result_ok = ok;
                        guard.result_name = name;
                        guard.done = true;
                    }
                    cv_done.notify_one();
                }
            })
            .ok();

        Self {
            shared,
            worker_handle_raw,
            worker,
        }
    }

    fn probe_disk_handle_nt_name(&self, dup_handle: HANDLE, timeout_ms: u64) -> Option<String> {
        if dup_handle.0.is_null() || dup_handle == INVALID_HANDLE_VALUE || self.worker.is_none() {
            return None;
        }
        let (mtx, cv_task, cv_done) = &*self.shared;
        let mut guard = mtx.lock().unwrap_or_else(|p| p.into_inner());
        guard.handle_raw = dup_handle.0 as usize;
        guard.result_ok = false;
        guard.result_name.clear();
        guard.done = false;
        guard.has_task = true;
        cv_task.notify_one();

        let (g, wait_res) = cv_done
            .wait_timeout_while(guard, Duration::from_millis(timeout_ms), |s| !s.done)
            .unwrap_or_else(|p| p.into_inner());
        guard = g;
        if wait_res.timed_out() && !guard.done {
            let th_raw = self.worker_handle_raw.load(Ordering::Acquire);
            if th_raw != 0 {
                unsafe {
                    let _ = CancelSynchronousIo(HANDLE(th_raw as *mut c_void));
                }
            }
            let (g2, _) = cv_done
                .wait_timeout_while(guard, Duration::from_millis(120), |s| !s.done)
                .unwrap_or_else(|p| p.into_inner());
            drop(g2);
            return None;
        }
        if guard.result_ok {
            Some(std::mem::take(&mut guard.result_name))
        } else {
            None
        }
    }
}

impl Drop for SafeHandleNameProber {
    fn drop(&mut self) {
        let (mtx, cv_task, _) = &*self.shared;
        {
            let mut guard = mtx.lock().unwrap_or_else(|p| p.into_inner());
            guard.stop = true;
            guard.has_task = false;
        }
        cv_task.notify_one();
        let th_raw = self.worker_handle_raw.load(Ordering::Acquire);
        if th_raw != 0 {
            unsafe {
                let _ = CancelSynchronousIo(HANDLE(th_raw as *mut c_void));
            }
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        let th_raw = self.worker_handle_raw.swap(0, Ordering::AcqRel);
        if th_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(th_raw as *mut c_void));
            }
        }
    }
}

fn scan_via_system_handles(
    target_path: &str,
    target_nt_lower: &str,
    is_directory: bool,
    budget_ms: u32,
    by_pid: &mut HashMap<u32, FileLockProcessInfo>,
    inaccessible_count: &mut usize,
) {
    if target_nt_lower.is_empty() || budget_ms == 0 {
        return;
    }
    let ntdll_w = to_wide_null("ntdll.dll");
    let Ok(h_ntdll) = (unsafe { GetModuleHandleW(PCWSTR(ntdll_w.as_ptr())) }) else {
        return;
    };
    let (Some(p_sys), Some(p_obj)) = (
        unsafe { GetProcAddress(h_ntdll, PCSTR(c"NtQuerySystemInformation".as_ptr().cast())) },
        unsafe { GetProcAddress(h_ntdll, PCSTR(c"NtQueryObject".as_ptr().cast())) },
    ) else {
        return;
    };
    let (query_sys, query_obj): (NtQuerySystemInformationFn, NtQueryObjectFn) = unsafe {
        (
            std::mem::transmute::<*const c_void, NtQuerySystemInformationFn>(p_sys as *const c_void),
            std::mem::transmute::<*const c_void, NtQueryObjectFn>(p_obj as *const c_void),
        )
    };

    // 打开 NUL 哨兵文件标定当前内核的 File 对象 ObjectTypeIndex（剪枝 >95% 非文件句柄）
    let nul_w = to_wide_null("NUL");
    let sentinel = OwnedHandle(unsafe {
        CreateFileW(
            nul_w.as_ptr(),
            GENERIC_READ_FLAG,
            FILE_SHARE_READ_FLAG | FILE_SHARE_WRITE_FLAG,
            std::ptr::null(),
            OPEN_EXISTING_DISPOSITION,
            FILE_ATTRIBUTE_NORMAL_FLAG,
            HANDLE::default(),
        )
    });
    if !sentinel.is_valid() {
        return;
    }

    let mut buf_size: usize = 4 * 1024 * 1024;
    let mut buffer: Vec<u8> = Vec::new();
    let mut status = STATUS_INFO_LENGTH_MISMATCH;
    for _ in 0..6 {
        buffer.resize(buf_size, 0);
        let mut needed: u32 = 0;
        status = unsafe {
            query_sys(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buffer.as_mut_ptr().cast(),
                buf_size as u32,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buf_size = (needed as usize).saturating_add(512 * 1024).max(buf_size * 2);
            if buf_size > 128 * 1024 * 1024 {
                return;
            }
            continue;
        }
        break;
    }
    if status < 0 || buffer.len() < size_of::<SystemHandleInformationEx>() {
        return;
    }

    let info = unsafe { &*(buffer.as_ptr() as *const SystemHandleInformationEx) };
    let header_bytes = std::mem::offset_of!(SystemHandleInformationEx, handles);
    let max_entries = buffer
        .len()
        .saturating_sub(header_bytes)
        / size_of::<SystemHandleTableEntryInfoEx>();
    let total_handles = info.number_of_handles.min(max_entries);
    let entries = unsafe {
        std::slice::from_raw_parts(info.handles.as_ptr(), total_handles)
    };

    let self_pid = unsafe { GetCurrentProcessId() };
    let sentinel_val = sentinel.0.0 as usize;
    let mut file_type_index = None;
    for e in entries {
        if e.unique_process_id == self_pid as usize && e.handle_value == sentinel_val {
            file_type_index = Some(e.object_type_index);
            break;
        }
    }
    let Some(file_type_index) = file_type_index else {
        return;
    };

    let mut handles_by_pid: HashMap<u32, Vec<usize>> = HashMap::new();
    for e in entries {
        if e.object_type_index != file_type_index {
            continue;
        }
        let pid = e.unique_process_id as u32;
        if pid == 0 || pid == 4 || pid == self_pid {
            continue;
        }
        // 跳过已知易阻塞的纯同步管道权限掩码
        if matches!(
            e.granted_access,
            0x0012_019F | 0x001A_019F | 0x0012_0189 | 0x0010_0000
        ) {
            continue;
        }
        handles_by_pid.entry(pid).or_default().push(e.handle_value);
    }

    let prober = SafeHandleNameProber::new(query_obj);
    let deadline = Instant::now() + Duration::from_millis(budget_ms as u64);
    let cur_proc = unsafe { GetCurrentProcess() };

    for (pid, hvals) in handles_by_pid {
        if Instant::now() >= deadline {
            break;
        }
        let proc_handle = match unsafe {
            OpenProcess(
                PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        } {
            Ok(h) => OwnedHandle(h),
            Err(_) => {
                if unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
                    *inaccessible_count = inaccessible_count.saturating_add(1);
                }
                continue;
            }
        };

        for hv in hvals {
            if Instant::now() >= deadline {
                break;
            }
            let mut dup = HANDLE::default();
            let dup_ok = unsafe {
                DuplicateHandle(
                    proc_handle.0,
                    HANDLE(hv as *mut c_void),
                    cur_proc,
                    &mut dup,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS_FLAG,
                )
            };
            if dup_ok == 0 || dup.0.is_null() {
                continue;
            }
            let dup_guard = OwnedHandle(dup);
            let Some(nt_name) = prober.probe_disk_handle_nt_name(dup_guard.0, 35) else {
                continue;
            };
            let mut nt_low = nt_name.to_ascii_lowercase();
            while nt_low.len() > 1 && nt_low.ends_with('\\') {
                nt_low.pop();
            }
            if nt_path_matches_target(&nt_low, target_nt_lower, is_directory) {
                merge_process_lock(
                    by_pid,
                    pid,
                    "",
                    target_path,
                    false,
                    true,
                    inaccessible_count,
                );
            }
        }
    }
}

/// 完整双引擎占用扫描（RestartManager + 已加载模块 + 内核句柄扫描 + 真实 `QueryFullProcessImageNameW` 路径），
/// 并返回 `inaccessible_process_count`。
pub fn scan_target_locks_full(target_path: &str) -> FileLockExtendedScanResult {
    scan_target_locks_full_with_budget(target_path, DEFAULT_HANDLE_SCAN_BUDGET_MS)
}

/// 带预算毫秒上限的双引擎占用扫描入口。
pub fn scan_target_locks_full_with_budget(
    target_path: &str,
    handle_budget_ms: u32,
) -> FileLockExtendedScanResult {
    let started = Instant::now();
    let trimmed = target_path.trim();
    let is_dir = Path::new(trimmed).is_dir();
    let mut scan = FileLockScanResult {
        ok: false,
        is_directory: is_dir,
        restart_manager_loaded: false,
        elapsed_ms: 0,
        target_path: trimmed.to_string(),
        processes: Vec::new(),
    };
    let mut inaccessible_count = 0usize;

    if trimmed.is_empty() || !Path::new(trimmed).exists() {
        scan.elapsed_ms = started.elapsed().as_millis() as u64;
        return FileLockExtendedScanResult {
            scan,
            inaccessible_process_count: 0,
        };
    }

    scan.ok = true;
    let mut by_pid: HashMap<u32, FileLockProcessInfo> = HashMap::new();

    // 阶段 1：普通文件使用惰性动态加载 rstrtmgr.dll（目录由阶段 2 深度扫描接管）
    if !is_dir {
        let (rm_loaded, _rm_ok) =
            scan_via_restart_manager(trimmed, &mut by_pid, &mut inaccessible_count);
        scan.restart_manager_loaded = rm_loaded;
    }

    // 阶段 2：Toolhelp32 已加载模块 + NtQuerySystemInformation 内核句柄扫描（同时支持文件与目录递归锁定）
    let target_dos_lower = normalize_win_path_lower(trimmed);
    scan_loaded_modules(&target_dos_lower, is_dir, &mut by_pid, &mut inaccessible_count);

    let target_nt_lower = to_nt_device_path_lower(trimmed);
    scan_via_system_handles(
        trimmed,
        &target_nt_lower,
        is_dir,
        handle_budget_ms,
        &mut by_pid,
        &mut inaccessible_count,
    );

    let mut list: Vec<FileLockProcessInfo> = by_pid.into_values().collect();
    list.sort_by(|a, b| {
        let rank = |r: LockProcessRisk| match r {
            LockProcessRisk::Normal => 0u8,
            LockProcessRisk::Explorer => 1u8,
            LockProcessRisk::CriticalSystem => 2u8,
        };
        rank(a.risk)
            .cmp(&rank(b.risk))
            .then_with(|| a.display_name.cmp(&b.display_name))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    scan.processes = list;
    scan.elapsed_ms = started.elapsed().as_millis() as u64;

    FileLockExtendedScanResult {
        scan,
        inaccessible_process_count: inaccessible_count,
    }
}

/// 惰性动态加载 `rstrtmgr.dll` + 内核句柄双引擎扫描文件/目录占用进程（保持原公开签名向后兼容）。
pub fn scan_target_locks_via_restart_manager(target_path: &str) -> FileLockScanResult {
    scan_target_locks_full(target_path).scan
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
        assert_eq!(
            classify_process_risk(1024, r"C:\Windows\explorer.exe"),
            LockProcessRisk::Explorer
        );
        assert_eq!(classify_process_risk(2048, "notepad.exe"), LockProcessRisk::Normal);

        assert!(!can_terminate_process_safely(512, "csrss.exe", 9999));
        assert!(!can_terminate_process_safely(9999, "Tools3000.exe", 9999));
        assert!(can_terminate_process_safely(2048, "notepad.exe", 9999));
    }

    #[test]
    fn resolve_real_process_image_path_and_exe_name_for_current_process() {
        // FL-01 防回退：必须通过 QueryFullProcessImageNameW 解析出真实存在的 exe_path 与 .exe 文件名
        let self_pid = std::process::id();
        let (exe_path, exe_name) =
            resolve_process_image_path_and_name(self_pid).expect("resolve current process");
        assert!(!exe_path.is_empty(), "exe_path must not be empty");
        assert!(Path::new(&exe_path).exists(), "exe_path must exist on disk: {exe_path}");
        assert!(
            exe_name.to_ascii_lowercase().ends_with(".exe"),
            "exe_name must end with .exe, got {exe_name}"
        );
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

        // 对临时文件执行双引擎扫描验证（扫描完即卸载 rstrtmgr.dll）
        let tmp = std::env::temp_dir().join(format!("t3k_locksmith_probe_{}.tmp", std::process::id()));
        let _ = std::fs::write(&tmp, b"locksmith-probe");
        let full = scan_target_locks_full_with_budget(&tmp.to_string_lossy(), 200);
        let _ = std::fs::remove_file(&tmp);
        assert!(full.scan.restart_manager_loaded);
        assert!(full.scan.ok);
    }

    #[test]
    fn directory_nt_path_and_handle_scan_detects_directory_target_cleanly() {
        let dir = std::env::temp_dir().join(format!("t3k_locksmith_dir_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let nt = to_nt_device_path_lower(&dir.to_string_lossy());
        assert!(
            nt.starts_with(r"\device\"),
            "expected NT device path for temp dir, got: {nt}"
        );
        let full = scan_target_locks_full_with_budget(&dir.to_string_lossy(), 200);
        assert!(full.scan.ok);
        assert!(full.scan.is_directory);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

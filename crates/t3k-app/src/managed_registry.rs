//! P1 三类受管子进程语义注册表 (`managed_registry.rs` — `ManagedChildRegistry`)。
//!
//! 严格实现 SPEC §2.2 / §2.3 / §7.2 三类进程隔离语义：
//! 1. `OnDemandResident`（`Tools3000_GpuiHost.exe`、`Tools3000_Overlay.exe`、`Tools3000_Service.exe`）：
//!    - `Tools3000_Service.exe` 严守 `DEMAND_START` 红线（仅用户显式触发搜索允许启动）；
//!    - 支持 `HungHostRecoveryPolicy`（3,000ms 宽限 + 150ms 两阶段实锤 + 15,000ms 冷却）与
//!      `AllowSetForegroundWindow`（`preserveFocus=true` 绝不抢焦）；
//!    - 支持 P1 <-> P2 / P1 <-> P3 OVERLAPPED 双管会话管理与 P3 异常退出 `<= 50ms` 立即重建信号；
//! 2. `EphemeralWorker`（`Tools3000_Worker.exe` 9 模式 + `Tools3000_Service.exe --ifilter-worker`）：
//!    - 强制纳入 `crate::window_manager_ctrl::lifecycle::JobObjectGuard` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)；
//!    - 连续崩溃触发熔断器，**绝不无脑自动重启**；
//!    - 拉起 `shell-dialog` / `shell-menu` 时立即二次调用 `AllowSetForegroundWindow(worker_pid)`；
//! 3. `ElevatedSuccessor`：便携态提权/降权继任者实例交接。
//!
//! 权限降级铁律：若当前 P1 运行于高完整性提权态 (`Level3ElevatedCoreOnly`)，派生 P2/P3/P4/P6
//! 一律强制调用 `t3k_isolation::build_medium_il_demoted_token()` 经 `CreateProcessAsUserW` 降回 Medium-IL。

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_ipc::{
    DuplexPipeHostSession, DuplexPipeNames, FrameLimit, HostEnvelope, InboundHostCallback,
    InboundHostRpcInterceptor, MessageBridge, OutboundPriority,
};
use crate::window_manager_ctrl::lifecycle::JobObjectGuard;
use t3k_isolation::{
    RuntimeNamespace, build_medium_il_demoted_token, probe_current_process_privilege,
    probe_current_session_identity,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_search::{SearchLifecycleTrigger, ViewportFilterOptions, evaluate_demand_start_guard};
use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, STILL_ACTIVE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, GetCurrentProcess, GetExitCodeProcess,
    OpenProcess, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn CreateProcessAsUserW(
        hToken: HANDLE,
        lpApplicationName: *const u16,
        lpCommandLine: *mut u16,
        lpProcessAttributes: *const core::ffi::c_void,
        lpThreadAttributes: *const core::ffi::c_void,
        bInheritHandles: i32,
        dwCreationFlags: u32,
        lpEnvironment: *const core::ffi::c_void,
        lpCurrentDirectory: *const u16,
        lpStartupInfo: *const STARTUPINFOW,
        lpProcessInformation: *mut PROCESS_INFORMATION,
    ) -> i32;
}

pub(crate) const EXE_HOST_CORE: &str = crate::constants::EXE_HOST_CORE;
const EXE_GPUI_HOST: &str = crate::constants::EXE_GPUI_HOST;
const EXE_OVERLAY_HOST: &str = crate::constants::EXE_OVERLAY_HOST;
const EXE_WORKER: &str = crate::constants::EXE_WORKER;
const EXE_SEARCH_SERVICE: &str = crate::constants::EXE_SEARCH_SERVICE;
pub(crate) const EXE_VIEWER: &str = crate::constants::EXE_VIEWER;

const EPHEMERAL_BREAKER_WINDOW_MS: u64 = 60_000;
const EPHEMERAL_BREAKER_MAX_FAILURES: usize = 2;
const RESIDENT_STARTUP_GRACE_MS: u64 = 3_000;
const RESIDENT_RECOVERY_COOLDOWN_MS: u64 = 15_000;
const GPUI_PIPE_HANDSHAKE_TIMEOUT_MS: u64 = 2_500;
const GPUI_PIPE_HANDSHAKE_POLL_MS: u64 = 40;

/// 三类受管子进程语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildSemanticsClass {
    OnDemandResident,
    EphemeralWorker,
    ElevatedSuccessor,
}

/// 按需常驻子域标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResidentRole {
    GpuiHost,
    OverlayHost,
    SearchService,
}

impl ResidentRole {
    pub const fn executable_name(self) -> &'static str {
        match self {
            Self::GpuiHost => EXE_GPUI_HOST,
            Self::OverlayHost => EXE_OVERLAY_HOST,
            Self::SearchService => EXE_SEARCH_SERVICE,
        }
    }

    pub const fn pipe_tag(self) -> &'static str {
        match self {
            Self::GpuiHost => "gpui",
            Self::OverlayHost => "overlay",
            Self::SearchService => "search",
        }
    }
}

/// P4 短命 Worker 10 大受控模式（+ Search IFilter 沙箱）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerMode {
    RecordEncode,
    StudioExport,
    MediaProbe,
    Ocr,
    Inpaint,
    ShellDialog,
    ShellMenu,
    OfficePdf,
    OleDrag,
    RichPreview,
    ExtractAppsFolderIcon,
    SearchIFilter,
}

impl WorkerMode {
    pub const fn as_flag(self) -> &'static str {
        match self {
            Self::RecordEncode => "record-encode",
            Self::StudioExport => "studio-export",
            Self::MediaProbe => "media-probe",
            Self::Ocr => "ocr",
            Self::Inpaint => "inpaint",
            Self::ShellDialog => "shell-dialog",
            Self::ShellMenu => "shell-menu",
            Self::OfficePdf => "office-pdf",
            Self::OleDrag => "ole-drag",
            Self::RichPreview => "rich-preview",
            Self::ExtractAppsFolderIcon => "extract-apps-folder-icon",
            Self::SearchIFilter => "ifilter-worker",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "record-encode" | "record_encode" => Some(Self::RecordEncode),
            "studio-export" | "studio_export" => Some(Self::StudioExport),
            "media-probe" | "media_probe" => Some(Self::MediaProbe),
            "ocr" => Some(Self::Ocr),
            "inpaint" => Some(Self::Inpaint),
            "shell-dialog" | "shell_dialog" => Some(Self::ShellDialog),
            "shell-menu" | "shell_menu" => Some(Self::ShellMenu),
            "office-pdf" | "office_pdf" => Some(Self::OfficePdf),
            "ole-drag" | "ole_drag" => Some(Self::OleDrag),
            "rich-preview" | "rich_preview" => Some(Self::RichPreview),
            "extract-apps-folder-icon" | "extract_apps_folder_icon" => {
                Some(Self::ExtractAppsFolderIcon)
            }
            "ifilter-worker" | "ifilter_worker" => Some(Self::SearchIFilter),
            _ => None,
        }
    }

    #[inline]
    pub const fn needs_foreground_handoff(self) -> bool {
        matches!(self, Self::ShellDialog | Self::ShellMenu)
    }

    #[inline]
    pub const fn executable_name(self) -> &'static str {
        match self {
            Self::SearchIFilter => EXE_SEARCH_SERVICE,
            _ => EXE_WORKER,
        }
    }
}

/// 统一子进程启动规格。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedSpawnRequest {
    pub semantics: ChildSemanticsClass,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub env_vars: Vec<(String, String)>,
    pub require_medium_il_demotion: bool,
    pub attach_job_object: bool,
    pub grant_foreground_to_child: bool,
}

/// 子进程创建回执。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManagedSpawnOutcome {
    pub pid: u32,
    pub launched_demoted_medium_il: bool,
    pub bound_to_job_object: bool,
    pub foreground_granted: bool,
}

/// 依赖倒置子进程拉起与操控后端。
pub trait ManagedProcessBackend: Send + Sync {
    fn is_current_process_elevated(&self) -> bool;
    fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String>;
    fn is_pid_alive(&self, pid: u32) -> bool;
    fn terminate_pid(&self, pid: u32) -> bool;
    fn allow_set_foreground(&self, pid: u32) -> bool;

    /// 复制一份可安全跨线程用于 `WaitForSingleObject` 的内核进程句柄（返回原始 `HANDLE` 整型值）。
    fn clone_process_handle(&self, _pid: u32) -> Option<isize> {
        None
    }

    /// 有限超时等待指定 PID 退出并回收其句柄，返回退出码（超时返回 `Ok(None)`）。
    fn wait_for_exit(&self, _pid: u32, _timeout_ms: u32) -> Result<Option<u32>, String> {
        Ok(Some(0))
    }

    /// 标准安装模式优先经 Windows SCM 唤醒已安装的 LocalSystem `Tools3000_SearchService`
    /// （安装包已为普通用户授予 `SERVICE_START` + `SERVICE_QUERY_STATUS`，LocalSystem 1~2 秒直读 NTFS MFT，
    /// 彻底避免非管理员权限退化为全盘暴力目录遍历消耗数百 MB 内存与磁盘 I/O）。
    fn try_start_installed_scm_search_service(&self) -> Option<u32> {
        None
    }

    /// 显式回收并释放受管后端中保留的子进程句柄。
    fn reap_pid(&self, _pid: u32) {}

    /// 是否在拉起携带双工命名管道的 `GpuiHost` 后同步等待首次 `hello` 握手就绪。
    fn supports_pipe_handshake_wait(&self) -> bool {
        false
    }
}

enum TrackedProcessHandle {
    StdChild(std::process::Child),
    RawHandle(HANDLE),
}

// Win32 进程内核句柄仅作跨线程存储/等待/CloseHandle 使用
unsafe impl Send for TrackedProcessHandle {}
unsafe impl Sync for TrackedProcessHandle {}

impl Drop for TrackedProcessHandle {
    fn drop(&mut self) {
        if let Self::RawHandle(h) = self
            && !h.is_invalid()
        {
            unsafe {
                let _ = CloseHandle(*h);
            }
        }
    }
}

impl TrackedProcessHandle {
    fn raw_handle(&self) -> HANDLE {
        match self {
            Self::StdChild(c) => HANDLE(c.as_raw_handle().cast()),
            Self::RawHandle(h) => *h,
        }
    }

    fn try_has_exited(&mut self) -> bool {
        match self {
            Self::StdChild(c) => matches!(c.try_wait(), Ok(Some(_))),
            Self::RawHandle(h) => unsafe { WaitForSingleObject(*h, 0) == WAIT_OBJECT_0 },
        }
    }

    fn take_exit_code_if_finished(&mut self) -> Option<u32> {
        match self {
            Self::StdChild(c) => match c.try_wait() {
                Ok(Some(st)) => Some(st.code().unwrap_or(1) as u32),
                _ => None,
            },
            Self::RawHandle(h) => {
                if unsafe { WaitForSingleObject(*h, 0) } != WAIT_OBJECT_0 {
                    return None;
                }
                let mut code = 1u32;
                let ok = unsafe { GetExitCodeProcess(*h, &mut code) };
                if ok.is_ok() && code != STILL_ACTIVE.0 as u32 {
                    Some(code)
                } else {
                    Some(1)
                }
            }
        }
    }
}

/// 生产级 Win32 子进程后端：
/// - 提权便携 P1 下派生 P2/P3/P4/P6 时强制使用 `build_medium_il_demoted_token` + `CreateProcessAsUserW`；
/// - `EphemeralWorker` 强制纳入 `JobObjectGuard` (`KILL_ON_JOB_CLOSE`)；
/// - `shell-dialog`/`shell-menu` 及交互显隐命令调用 `AllowSetForegroundWindow(pid)`；
/// - 全部子进程句柄纳入 `tracked_handles` 精确生命周期托管与回收，零 `mem::forget` 句柄泄漏。
pub struct Win32ManagedProcessBackend {
    job_guard: Mutex<Option<JobObjectGuard>>,
    tracked_handles: Mutex<HashMap<u32, TrackedProcessHandle>>,
}

impl Default for Win32ManagedProcessBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32ManagedProcessBackend {
    pub fn new() -> Self {
        let job_guard = JobObjectGuard::create_kill_on_close().ok();
        Self {
            job_guard: Mutex::new(job_guard),
            tracked_handles: Mutex::new(HashMap::new()),
        }
    }

    fn assign_to_job_if_needed(&self, handle: HANDLE, attach: bool) -> bool {
        if !attach {
            return false;
        }
        let guard = self.job_guard.lock().unwrap_or_else(|p| p.into_inner());
        let Some(ref job) = *guard else {
            return false;
        };
        job.assign_process(handle).is_ok()
    }

    fn reap_finished_locked(handles: &mut HashMap<u32, TrackedProcessHandle>) {
        handles.retain(|_, h| !h.try_has_exited());
    }

    fn duplicate_wait_handle(&self, pid: u32) -> Option<HANDLE> {
        if pid == 0 {
            return None;
        }
        {
            let mut handles = self.tracked_handles.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(entry) = handles.get(&pid) {
                let raw = entry.raw_handle();
                if !raw.is_invalid() {
                    let mut dup = HANDLE::default();
                    let cur = unsafe { GetCurrentProcess() };
                    let ok = unsafe {
                        DuplicateHandle(cur, raw, cur, &mut dup, 0, false, DUPLICATE_SAME_ACCESS)
                    };
                    if ok.is_ok() && !dup.is_invalid() {
                        return Some(dup);
                    }
                }
            }
            // 同时趁锁清掉已死亡旧条目，控制内存与内核句柄表上限
            Self::reap_finished_locked(&mut handles);
        }
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }
            .ok()
    }
}

impl ManagedProcessBackend for Win32ManagedProcessBackend {
    fn is_current_process_elevated(&self) -> bool {
        probe_current_process_privilege().is_ok_and(|p| p.integrity_level.is_elevated())
    }

    fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
        if !req.executable.is_file() {
            return Err(format!(
                "受管子进程可执行文件不存在: {}",
                req.executable.display()
            ));
        }

        let need_demotion = req.require_medium_il_demotion && self.is_current_process_elevated();
        let (pid, bound_to_job_object, launched_demoted_medium_il) = if need_demotion {
            let token = build_medium_il_demoted_token()?;
            let cmd_line = build_windows_command_line(&req.executable, &req.args);
            let env_block = build_unicode_environment_block(&req.env_vars);
            let app_w = to_wide_null_os(req.executable.as_os_str());
            let mut cmd_w = to_wide_null(&cmd_line);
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
                    std::ptr::null(),
                    &si,
                    &mut pi,
                )
            };
            if ok == 0 {
                return Err(format!(
                    "CreateProcessAsUserW(Medium-IL) 拉起 {} 失败",
                    req.executable.display()
                ));
            }
            let bound = self.assign_to_job_if_needed(pi.hProcess, req.attach_job_object);
            let pid = pi.dwProcessId;
            unsafe {
                let _ = CloseHandle(pi.hThread);
            }
            let mut handles = self.tracked_handles.lock().unwrap_or_else(|p| p.into_inner());
            Self::reap_finished_locked(&mut handles);
            handles.insert(pid, TrackedProcessHandle::RawHandle(pi.hProcess));
            (pid, bound, true)
        } else {
            let mut cmd = Command::new(&req.executable);
            cmd.creation_flags(CREATE_NO_WINDOW.0);
            cmd.stdin(std::process::Stdio::null());
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
            cmd.args(&req.args);
            for (k, v) in &req.env_vars {
                cmd.env(k, v);
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("拉起受管进程 {} 失败: {e}", req.executable.display()))?;
            let pid = child.id();
            let raw_h = HANDLE(child.as_raw_handle().cast());
            let bound = self.assign_to_job_if_needed(raw_h, req.attach_job_object);
            let mut handles = self.tracked_handles.lock().unwrap_or_else(|p| p.into_inner());
            Self::reap_finished_locked(&mut handles);
            handles.insert(pid, TrackedProcessHandle::StdChild(child));
            (pid, bound, false)
        };

        let foreground_granted = if req.grant_foreground_to_child {
            self.allow_set_foreground(pid)
        } else {
            false
        };

        Ok(ManagedSpawnOutcome {
            pid,
            launched_demoted_medium_il,
            bound_to_job_object,
            foreground_granted,
        })
    }

    fn is_pid_alive(&self, pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let Ok(h) =
            (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) })
        else {
            return false;
        };
        let alive = unsafe { WaitForSingleObject(h, 0) } != WAIT_OBJECT_0;
        unsafe {
            let _ = CloseHandle(h);
        }
        alive
    }

    fn terminate_pid(&self, pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let ok = if let Ok(h) =
            unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) }
        {
            let res = unsafe { TerminateProcess(h, 1).is_ok() };
            let exited = if res {
                unsafe { WaitForSingleObject(h, 1500) == WAIT_OBJECT_0 }
            } else {
                unsafe { WaitForSingleObject(h, 0) == WAIT_OBJECT_0 }
            };
            if res && !exited {
                t3k_warn!("TerminateProcess 后等待子进程退出内核表超时 (1500ms): pid={pid}");
            }
            unsafe {
                let _ = CloseHandle(h);
            }
            res || exited
        } else {
            false
        };
        self.reap_pid(pid);
        ok
    }

    fn allow_set_foreground(&self, pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        unsafe { AllowSetForegroundWindow(pid).is_ok() }
    }

    fn clone_process_handle(&self, pid: u32) -> Option<isize> {
        self.duplicate_wait_handle(pid).map(|h| h.0 as isize)
    }

    fn try_start_installed_scm_search_service(&self) -> Option<u32> {
        #[repr(C)]
        #[derive(Default)]
        struct ServiceStatusProcess {
            service_type: u32,
            current_state: u32,
            controls_accepted: u32,
            win32_exit_code: u32,
            service_specific_exit_code: u32,
            check_point: u32,
            wait_hint: u32,
            process_id: u32,
            service_flags: u32,
        }
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn OpenSCManagerW(machine: *const u16, db: *const u16, access: u32) -> isize;
            fn OpenServiceW(scm: isize, name: *const u16, access: u32) -> isize;
            fn StartServiceW(svc: isize, num_args: u32, args: *const *const u16) -> i32;
            fn QueryServiceStatusEx(
                svc: isize,
                info_level: u32,
                buf: *mut u8,
                buf_size: u32,
                bytes_needed: *mut u32,
            ) -> i32;
            fn CloseServiceHandle(handle: isize) -> i32;
        }
        const SC_MANAGER_CONNECT: u32 = 0x0001;
        const SERVICE_QUERY_STATUS: u32 = 0x0004;
        const SERVICE_START: u32 = 0x0010;
        const SC_STATUS_PROCESS_INFO: u32 = 0;
        const SERVICE_RUNNING: u32 = 4;
        const SERVICE_START_PENDING: u32 = 2;

        let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
        if scm == 0 {
            return None;
        }
        let svc_name: Vec<u16> = "Tools3000_SearchService"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let svc = unsafe {
            OpenServiceW(scm, svc_name.as_ptr(), SERVICE_START | SERVICE_QUERY_STATUS)
        };
        if svc == 0 {
            unsafe {
                let _ = CloseServiceHandle(scm);
            }
            return None;
        }

        let query_status = |h: isize| -> Option<ServiceStatusProcess> {
            let mut ssp = ServiceStatusProcess::default();
            let mut needed = 0u32;
            let ok = unsafe {
                QueryServiceStatusEx(
                    h,
                    SC_STATUS_PROCESS_INFO,
                    (&mut ssp as *mut ServiceStatusProcess).cast::<u8>(),
                    std::mem::size_of::<ServiceStatusProcess>() as u32,
                    &mut needed,
                )
            };
            if ok != 0 { Some(ssp) } else { None }
        };

        let mut resolved_pid: Option<u32> = None;
        if let Some(st) = query_status(svc) {
            if st.current_state == SERVICE_RUNNING && st.process_id != 0 {
                resolved_pid = Some(st.process_id);
            } else {
                if st.current_state != SERVICE_START_PENDING {
                    unsafe {
                        let _ = StartServiceW(svc, 0, std::ptr::null());
                    }
                }
                for _ in 0..20 {
                    if let Some(cur) = query_status(svc)
                        && (cur.current_state == SERVICE_RUNNING
                            || cur.current_state == SERVICE_START_PENDING)
                        && cur.process_id != 0
                    {
                        resolved_pid = Some(cur.process_id);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }

        unsafe {
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
        }
        if let Some(pid) = resolved_pid {
            t3k_info!(
                "已通过 Windows SCM 按需唤醒 LocalSystem 搜索服务 Tools3000_SearchService (pid={pid})"
            );
        }
        resolved_pid
    }

    fn wait_for_exit(&self, pid: u32, timeout_ms: u32) -> Result<Option<u32>, String> {
        if pid == 0 {
            return Err("无效子进程 PID=0".to_string());
        }
        let initial_entry = {
            self.tracked_handles
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&pid)
        };
        if let Some(mut entry) = initial_entry {
            if let Some(code) = entry.take_exit_code_if_finished() {
                return Ok(Some(code));
            }
            // 尚未退出：先放回表并复制可等待句柄，锁外等待避免阻塞并发 spawn
            self.tracked_handles
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(pid, entry);
        }

        let Some(wait_h) = self.duplicate_wait_handle(pid) else {
            return Ok(Some(0));
        };
        let wait_res = unsafe { WaitForSingleObject(wait_h, timeout_ms) };
        if wait_res != WAIT_OBJECT_0 {
            unsafe {
                let _ = CloseHandle(wait_h);
            }
            return Ok(None);
        }

        let mut exit_code = 1u32;
        let finished_entry = {
            self.tracked_handles
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&pid)
        };
        if let Some(mut entry) = finished_entry {
            if let Some(code) = entry.take_exit_code_if_finished() {
                exit_code = code;
            }
        } else {
            let mut raw_code = 1u32;
            if unsafe { GetExitCodeProcess(wait_h, &mut raw_code) }.is_ok()
                && raw_code != STILL_ACTIVE.0 as u32
            {
                exit_code = raw_code;
            }
        }
        unsafe {
            let _ = CloseHandle(wait_h);
        }
        Ok(Some(exit_code))
    }

    fn reap_pid(&self, pid: u32) {
        if pid == 0 {
            return;
        }
        let _ = self
            .tracked_handles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&pid);
    }

    fn supports_pipe_handshake_wait(&self) -> bool {
        true
    }
}

/// 短命 Worker 熔断器（崩溃绝不自动重启，连续失败超限后熔断并阻断后续重拉直至显式重置）。
#[derive(Debug, Clone)]
pub struct EphemeralCircuitBreaker {
    window_ms: u64,
    max_failures: usize,
    failures_ms: VecDeque<u64>,
    tripped: bool,
}

impl Default for EphemeralCircuitBreaker {
    fn default() -> Self {
        Self {
            window_ms: EPHEMERAL_BREAKER_WINDOW_MS,
            max_failures: EPHEMERAL_BREAKER_MAX_FAILURES,
            failures_ms: VecDeque::new(),
            tripped: false,
        }
    }
}

impl EphemeralCircuitBreaker {
    pub fn record_crash(&mut self, now_ms: u64) -> bool {
        while let Some(&front) = self.failures_ms.front() {
            if now_ms.saturating_sub(front) > self.window_ms {
                self.failures_ms.pop_front();
            } else {
                break;
            }
        }
        self.failures_ms.push_back(now_ms);
        if self.failures_ms.len() >= self.max_failures {
            self.tripped = true;
        }
        self.tripped
    }

    #[inline]
    pub const fn is_tripped(&self) -> bool {
        self.tripped
    }

    pub fn reset(&mut self) {
        self.tripped = false;
        self.failures_ms.clear();
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ResidentState {
    pid: Option<u32>,
    connected_since_ms: u64,
    last_recovery_ms: u64,
    launch_count: u64,
}

/// `OnDemandResident` 异常退出处置决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidentExitAction {
    /// 正常退场或非粘性域：保持休眠待机 0 MB。
    StayDormant,
    /// P3 存在活跃贴图/置顶：绕过闲置延迟 `<= 50ms` 立即重建。
    ImmediateRebuildRequired { role: ResidentRole },
    /// 触发冷却节流。
    CooldownSuppressed { role: ResidentRole },
}

pub type ResidentInboundHandler = Arc<dyn Fn(ResidentRole, &HostEnvelope) + Send + Sync>;
pub type ResidentRpcInterceptor = Arc<dyn Fn(ResidentRole, &HostEnvelope) -> bool + Send + Sync>;
pub type ResidentSpawnListener = Arc<dyn Fn(ResidentRole, u32) + Send + Sync>;

type PendingRpcMap = Arc<Mutex<HashMap<u64, Arc<(Mutex<Option<Value>>, Condvar)>>>>;

struct RegistryInner {
    namespace: RuntimeNamespace,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    self_pid: u32,
    pipe_seq: u64,
    rpc_seq: u64,
    force_portable_search_service: bool,
    configured_pipe_token: Option<String>,
    manually_stopped_residents: std::collections::HashSet<ResidentRole>,
    residents: HashMap<ResidentRole, ResidentState>,
    resident_pipes: HashMap<ResidentRole, DuplexPipeHostSession>,
    ephemeral_breakers: HashMap<WorkerMode, EphemeralCircuitBreaker>,
    active_workers: HashMap<u32, WorkerMode>,
    successor_pid: Option<u32>,
    resident_inbound_handler: Option<ResidentInboundHandler>,
    resident_rpc_interceptor: Option<ResidentRpcInterceptor>,
    resident_spawn_listener: Option<ResidentSpawnListener>,
    pending_rpcs: PendingRpcMap,
}

/// P1 统一子进程语义注册表 (`ManagedChildRegistry`)。
pub struct ManagedChildRegistry {
    backend: Arc<dyn ManagedProcessBackend>,
    inner: Mutex<RegistryInner>,
    shutting_down: AtomicBool,
    search_wake_inflight: AtomicBool,
    gpui_launch_gate: Mutex<()>,
    overlay_launch_gate: Mutex<()>,
    search_launch_gate: Mutex<()>,
}

/// 兼容跨模块引用别名（`rpc_domains/hotkey_i18n_stats.rs` 等引用旧名 `ManagedProcessRegistry`）。
pub type ManagedProcessRegistry = ManagedChildRegistry;

impl ManagedChildRegistry {
    pub fn new(namespace: RuntimeNamespace, bin_dir: PathBuf, data_dir: PathBuf) -> Self {
        Self::with_backend(
            namespace,
            bin_dir,
            data_dir,
            Arc::new(Win32ManagedProcessBackend::new()),
        )
    }

    pub fn with_backend(
        namespace: RuntimeNamespace,
        bin_dir: PathBuf,
        data_dir: PathBuf,
        backend: Arc<dyn ManagedProcessBackend>,
    ) -> Self {
        Self {
            backend,
            inner: Mutex::new(RegistryInner {
                namespace,
                bin_dir,
                data_dir,
                self_pid: std::process::id(),
                pipe_seq: 1,
                rpc_seq: 1,
                force_portable_search_service: false,
                configured_pipe_token: None,
                manually_stopped_residents: std::collections::HashSet::new(),
                residents: HashMap::new(),
                resident_pipes: HashMap::new(),
                ephemeral_breakers: HashMap::new(),
                active_workers: HashMap::new(),
                successor_pid: None,
                resident_inbound_handler: None,
                resident_rpc_interceptor: None,
                resident_spawn_listener: None,
                pending_rpcs: Arc::new(Mutex::new(HashMap::new())),
            }),
            gpui_launch_gate: Mutex::new(()),
            overlay_launch_gate: Mutex::new(()),
            search_launch_gate: Mutex::new(()),
            shutting_down: AtomicBool::new(false),
            search_wake_inflight: AtomicBool::new(false),
        }
    }

    /// 非阻塞按需唤醒搜索服务（严守 `DEMAND_START` 红线，合并并发唤醒，避免首呼搜索窗阻塞 1s 等待 SCM）。
    pub fn ensure_search_service_async(
        self: &Arc<Self>,
        trigger: SearchLifecycleTrigger,
        now_ms: u64,
    ) -> Result<(), String> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("registry is shutting down".to_string());
        }
        let (ns_allow, force_portable, cached_pid) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (
                g.namespace.allow_scm_service,
                g.force_portable_search_service,
                g.residents.get(&ResidentRole::SearchService).and_then(|s| s.pid),
            )
        };
        let decision = evaluate_demand_start_guard(
            trigger,
            "user_query",
            false,
            &ViewportFilterOptions::default(),
            ns_allow || force_portable,
        );
        if !decision.allow_start_service {
            return Err(format!(
                "DEMAND_START 拦截非显式搜索触发启动 Tools3000_Service.exe: {}",
                decision.reason
            ));
        }
        if let Some(pid) = cached_pid
            && self.backend.is_pid_alive(pid)
        {
            return Ok(());
        }
        if self
            .search_wake_inflight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(());
        }
        let this = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("t3k-search-wake".to_string())
            .spawn(move || {
                struct InflightReset<'a>(&'a AtomicBool);
                impl Drop for InflightReset<'_> {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _reset = InflightReset(&this.search_wake_inflight);
                let _ = this.ensure_resident(
                    ResidentRole::SearchService,
                    None,
                    Some(trigger),
                    true,
                    now_ms,
                );
            })
        {
            self.search_wake_inflight.store(false, Ordering::Release);
            return Err(format!("spawn search wake thread failed: {err}"));
        }
        Ok(())
    }

    /// 查询注册表是否已进入停机回收阶段。
    #[inline]
    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    fn launch_gate(&self, role: ResidentRole) -> &Mutex<()> {
        match role {
            ResidentRole::GpuiHost => &self.gpui_launch_gate,
            ResidentRole::OverlayHost => &self.overlay_launch_gate,
            ResidentRole::SearchService => &self.search_launch_gate,
        }
    }

    pub fn set_resident_inbound_handler(&self, handler: ResidentInboundHandler) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resident_inbound_handler = Some(handler);
    }

    pub fn set_resident_rpc_interceptor(&self, interceptor: ResidentRpcInterceptor) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resident_rpc_interceptor = Some(interceptor);
    }

    pub fn set_resident_spawn_listener(&self, listener: ResidentSpawnListener) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resident_spawn_listener = Some(listener);
    }

    /// 返回当前受管注册表所属命名空间前缀。
    pub fn namespace_prefix(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .namespace
            .prefix
            .clone()
    }

    /// 显式开启隔离便携搜索服务模式（供 `--force-portable-search-service` 生命周期测试与绿色便携按需拉起同目录服务使用）。
    pub fn set_force_portable_search_service(&self, enabled: bool) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .force_portable_search_service = enabled;
    }

    /// 同步配置层 (`/search/pipeToken`) 中的搜索管道令牌。
    pub fn set_search_pipe_token(&self, token: Option<String>) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .configured_pipe_token = token.filter(|s| !s.trim().is_empty());
    }

    /// 读取当前生效的搜索服务管道令牌（含 `--force-portable-search-service` 动态生成后回写的令牌）。
    pub fn active_search_pipe_token(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .configured_pipe_token
            .clone()
    }

    fn base_env_vars(ns: &RuntimeNamespace, data_dir: &Path) -> Vec<(String, String)> {
        vec![
            (
                "TOOLS3000_DATA_ROOT".to_string(),
                data_dir.display().to_string(),
            ),
            ("TOOLS3000_RUNTIME_NS".to_string(), ns.prefix.clone()),
            (
                "TOOLS3000_ALLOW_SCM_SERVICE".to_string(),
                if ns.allow_scm_service { "1" } else { "0" }.to_string(),
            ),
        ]
    }

    /// 类别 1：按需拉起常驻宿主（P2 GPUI / P3 Overlay / P5 搜索服务严格 `DEMAND_START`）。
    pub fn ensure_resident(
        &self,
        role: ResidentRole,
        bridge: Option<Arc<MessageBridge>>,
        search_trigger: Option<SearchLifecycleTrigger>,
        preserve_focus: bool,
        now_ms: u64,
    ) -> Result<u32, String> {
        let _launch_guard = self.launch_gate(role).lock().unwrap_or_else(|p| p.into_inner());
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("registry is shutting down".to_string());
        }

        if role == ResidentRole::SearchService {
            let trig = search_trigger.unwrap_or(SearchLifecycleTrigger::AppStartup);
            let (ns_allow, force_portable, is_prod_ns, cached_pid) = {
                let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                (
                    g.namespace.allow_scm_service,
                    g.force_portable_search_service,
                    g.namespace.prefix == t3k_isolation::constants::PROD_NAMESPACE_PREFIX,
                    g.residents.get(&ResidentRole::SearchService).and_then(|s| s.pid),
                )
            };
            let decision = evaluate_demand_start_guard(
                trig,
                "user_query",
                false,
                &ViewportFilterOptions::default(),
                ns_allow || force_portable,
            );
            if !decision.allow_start_service {
                return Err(format!(
                    "DEMAND_START 拦截非显式搜索触发启动 Tools3000_Service.exe: {}",
                    decision.reason
                ));
            }
            if let Some(pid) = cached_pid
                && self.backend.is_pid_alive(pid)
            {
                return Ok(pid);
            }
            // 标准安装版优先经 Windows SCM 唤醒 LocalSystem `Tools3000_SearchService`，
            // 并立即将真实 SCM PID 缓存至 residents 表，后续显式搜索 0ms 命中！
            if ns_allow
                && !force_portable
                && is_prod_ns
                && let Some(scm_pid) = self.backend.try_start_installed_scm_search_service()
            {
                let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                if !self.shutting_down.load(Ordering::Acquire) {
                    let entry = g.residents.entry(ResidentRole::SearchService).or_default();
                    entry.pid = Some(scm_pid);
                    entry.connected_since_ms = now_ms.max(1);
                    entry.launch_count = entry.launch_count.saturating_add(1);
                }
                return Ok(scm_pid);
            }
        }

        let (req, pipe_names_opt, inbound_opt, rpc_intercept_opt, pending_rpcs) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if self.shutting_down.load(Ordering::Acquire) {
                return Err("registry is shutting down".to_string());
            }
            g.manually_stopped_residents.remove(&role);
            if let Some(st) = g.residents.get(&role)
                && let Some(pid) = st.pid
                && self.backend.is_pid_alive(pid)
                && g.resident_pipes
                    .get(&role)
                    .is_none_or(DuplexPipeHostSession::is_running)
            {
                if !preserve_focus {
                    let _ = self.backend.allow_set_foreground(pid);
                }
                return Ok(pid);
            }
            // 若旧管道已断而进程残余，回收旧管道句柄确保新建会话干净
            if let Some(old_sess) = g.resident_pipes.remove(&role) {
                old_sess.stop();
            }

            let pipe_prefix_opt = if matches!(role, ResidentRole::GpuiHost | ResidentRole::OverlayHost)
            {
                let seq = g.pipe_seq;
                g.pipe_seq = g.pipe_seq.saturating_add(1);
                let sid_info = probe_current_session_identity();
                let (sid, user_sid) = match sid_info {
                    Ok(id) => (id.session_id, id.user_sid),
                    Err(_) => (0, String::new()),
                };
                let prefix = format!(
                    "{}_{}_{}",
                    g.namespace.scoped_pipe_name(role.pipe_tag(), sid, &user_sid),
                    g.self_pid,
                    seq
                );
                let sddl = t3k_isolation::build_current_user_pipe_sddl(&user_sid, true);
                Some((
                    prefix.clone(),
                    DuplexPipeNames {
                        prefix: prefix.clone(),
                        c2h_pipe: format!("{prefix}_c2h"),
                        h2c_pipe: format!("{prefix}_h2c"),
                        sddl,
                    },
                ))
            } else {
                None
            };

            let mut args = Vec::new();
            if role == ResidentRole::GpuiHost {
                args.push("--role".to_string());
                args.push("main".to_string());
            }
            if let Some((ref prefix, _)) = pipe_prefix_opt {
                args.push("--pipe".to_string());
                args.push(prefix.clone());
                args.push("--parent-pid".to_string());
                args.push(g.self_pid.to_string());
                args.push("--app-dir".to_string());
                args.push(g.bin_dir.display().to_string());
            } else if g.force_portable_search_service {
                let sid = probe_current_session_identity()
                    .map(|id| id.user_sid)
                    .unwrap_or_else(|_| "S-1-5-18".to_string());
                let token = std::env::var("TOOLS3000_PIPE_TOKEN")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| g.configured_pipe_token.clone())
                    .unwrap_or_else(|| {
                        let generated = format!(
                            "{:08x}{:08x}{:016x}",
                            g.self_pid,
                            (g.pipe_seq as u32),
                            now_ms
                        );
                        g.configured_pipe_token = Some(generated.clone());
                        generated
                    });
                let db_dir = g.data_dir.join("search_db");
                args.push("--portable-isolated".to_string());
                args.push(format!("--pipe-token={token}"));
                args.push(format!("--client-sid={sid}"));
                args.push(format!("--db-dir={}", db_dir.display()));
            } else {
                args.push("--demand-start".to_string());
                args.push("--namespace".to_string());
                args.push(g.namespace.prefix.clone());
            }

            let req = ManagedSpawnRequest {
                semantics: ChildSemanticsClass::OnDemandResident,
                executable: g.bin_dir.join(role.executable_name()),
                args,
                env_vars: Self::base_env_vars(&g.namespace, &g.data_dir),
                // 仅 GpuiHost 需强制降回 Medium-IL（保障原生 OLE 拖放）；OverlayHost 与宿主同级以支持跨提权窗口抓帧与 SendInput 自动滚动
                require_medium_il_demotion: role == ResidentRole::GpuiHost,
                attach_job_object: false,
                grant_foreground_to_child: !preserve_focus
                    && matches!(role, ResidentRole::GpuiHost | ResidentRole::OverlayHost),
            };
            (
                req,
                pipe_prefix_opt.map(|(_, names)| names),
                g.resident_inbound_handler.clone(),
                g.resident_rpc_interceptor.clone(),
                Arc::clone(&g.pending_rpcs),
            )
        };

        let handshake_ready = if matches!(role, ResidentRole::GpuiHost | ResidentRole::OverlayHost)
        {
            Some(Arc::new((Mutex::new(false), Condvar::new())))
        } else {
            None
        };

        // 先启动双工 OVERLAPPED 命名管道服务端再拉起子进程
        let pipe_session = if let (Some(names), Some(msg_bridge)) = (pipe_names_opt, bridge) {
            let pending_cb = Arc::clone(&pending_rpcs);
            let inbound_cb = inbound_opt;
            let handshake_cb = handshake_ready.clone();
            let on_inbound: InboundHostCallback = Arc::new(move |env| {
                if let Some(ref sig) = handshake_cb {
                    let (lock, cv) = &**sig;
                    let mut ready = lock.lock().unwrap_or_else(|p| p.into_inner());
                    if !*ready {
                        *ready = true;
                        cv.notify_all();
                    }
                }
                if env.kind == "rpc_resp" && env.id != 0 {
                    let waiter = {
                        pending_cb
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .remove(&env.id)
                    };
                    if let Some(pair) = waiter {
                        let (lock, cv) = &*pair;
                        *lock.lock().unwrap_or_else(|p| p.into_inner()) = Some(env.payload.clone());
                        cv.notify_all();
                        return;
                    }
                }
                if let Some(ref handler) = inbound_cb {
                    handler(role, env);
                }
            });
            let rpc_interceptor: Option<InboundHostRpcInterceptor> = rpc_intercept_opt.map(|ic| {
                let intercept_cb = ic;
                Arc::new(move |env: &HostEnvelope| intercept_cb(role, env))
                    as InboundHostRpcInterceptor
            });
            Some(DuplexPipeHostSession::start_with_interceptor(
                names,
                msg_bridge,
                FrameLimit::Ui32MiB,
                Some(on_inbound),
                rpc_interceptor,
            )?)
        } else {
            None
        };

        let has_pipe = pipe_session.is_some();
        let outcome = self.backend.spawn(&req)?;
        if self.shutting_down.load(Ordering::Acquire) {
            if let Some(sess) = pipe_session {
                let _ = sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                sess.stop();
            }
            let _ = self.backend.terminate_pid(outcome.pid);
            return Err("registry is shutting down".to_string());
        }
        let spawn_listener = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if self.shutting_down.load(Ordering::Acquire) {
                drop(g);
                if let Some(sess) = pipe_session {
                    let _ = sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                    sess.stop();
                }
                let _ = self.backend.terminate_pid(outcome.pid);
                return Err("registry is shutting down".to_string());
            }
            let entry = g.residents.entry(role).or_default();
            entry.pid = Some(outcome.pid);
            entry.connected_since_ms = now_ms.max(1);
            entry.launch_count = entry.launch_count.saturating_add(1);
            if let Some(sess) = pipe_session {
                g.resident_pipes.insert(role, sess);
            }
            g.resident_spawn_listener.clone()
        };

        // 冷启 GpuiHost / OverlayHost 后同步等待双工管道 hello 握手就绪，彻底杜绝首条指令竞态丢失与冷启授焦失效
        if has_pipe
            && matches!(role, ResidentRole::GpuiHost | ResidentRole::OverlayHost)
            && self.backend.supports_pipe_handshake_wait()
            && let Some(ref sig) = handshake_ready
        {
            let wait_res = wait_for_resident_pipe_handshake(
                sig,
                Duration::from_millis(GPUI_PIPE_HANDSHAKE_TIMEOUT_MS),
                || !self.shutting_down.load(Ordering::Acquire) && self.backend.is_pid_alive(outcome.pid),
                || {
                    self.inner
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .resident_pipes
                        .get(&role)
                        .is_some_and(DuplexPipeHostSession::is_running)
                },
            );
            if self.shutting_down.load(Ordering::Acquire) {
                let sess_opt = {
                    let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(st) = g.residents.get_mut(&role)
                        && st.pid == Some(outcome.pid)
                    {
                        st.pid = None;
                    }
                    g.resident_pipes.remove(&role)
                };
                if let Some(sess) = sess_opt {
                    let _ = sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
                    sess.stop();
                }
                let _ = self.backend.terminate_pid(outcome.pid);
                return Err("registry is shutting down".to_string());
            }
            if let Err(reason) = wait_res {
                t3k_warn!(
                    "{:?} (pid={}) 双工管道就绪等待未常规收敛: {reason}",
                    role,
                    outcome.pid
                );
            } else if !preserve_focus {
                let _ = self.backend.allow_set_foreground(outcome.pid);
            }
        }

        t3k_info!(
            "拉起常驻域 {:?} 成功: pid={}, demoted_medium_il={}",
            role,
            outcome.pid,
            outcome.launched_demoted_medium_il
        );
        if let Some(listener) = spawn_listener {
            listener(role, outcome.pid);
        }
        Ok(outcome.pid)
    }

    /// 显式授予活跃 GPUI / Overlay 宿主前台激活权（`preserveFocus=true` 绝不抢焦）。
    pub fn grant_foreground_if_needed(&self, role: ResidentRole, preserve_focus: bool) -> bool {
        if preserve_focus {
            return false;
        }
        let pid = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .residents
            .get(&role)
            .and_then(|s| s.pid)
            .unwrap_or(0);
        self.backend.allow_set_foreground(pid)
    }

    /// 向活跃常驻域发送异步信封事件（如 `theme:snapshotChanged` / `capabilities:changed` / `overlay.restoreLedger`）。
    pub fn send_resident_envelope(
        &self,
        role: ResidentRole,
        env: &HostEnvelope,
        priority: OutboundPriority,
    ) -> bool {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let Some(sess) = g.resident_pipes.get(&role) else {
            return false;
        };
        if !sess.is_running() {
            return false;
        }
        sess.send_envelope(env, priority).is_ok()
    }

    /// 向活跃常驻域发起双向 RPC 请求并同步等待响应（须在异步 RPC 工作线程中调用）。
    pub fn request_resident_rpc(
        &self,
        role: ResidentRole,
        target: &str,
        method: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let (rpc_id, pending_rpcs, sent) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let id = g.rpc_seq.max(1);
            g.rpc_seq = id.saturating_add(1);
            let pending = Arc::clone(&g.pending_rpcs);
            let pair = Arc::new((Mutex::new(None), Condvar::new()));
            pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id, Arc::clone(&pair));
            let sent = if let Some(sess) = g.resident_pipes.get(&role)
                && sess.is_running()
            {
                let env = HostEnvelope::rpc(id, target, method, payload);
                sess.send_envelope(&env, OutboundPriority::ControlHigh).is_ok()
            } else {
                false
            };
            (id, pending, (sent, pair))
        };
        let (ok_sent, pair) = sent;
        if !ok_sent {
            pending_rpcs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&rpc_id);
            return Err(format!("常驻域 {:?} 未连接或双工管道未就绪", role));
        }

        let (lock, cv) = &*pair;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(50));
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        while guard.is_none() {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next_g, timeout_res) = cv
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .unwrap_or_else(|p| p.into_inner());
            guard = next_g;
            if timeout_res.timed_out() && guard.is_none() {
                break;
            }
        }
        let result = guard.take();
        drop(guard);
        pending_rpcs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&rpc_id);
        result.ok_or_else(|| format!("等待常驻域 {:?} RPC `{}.{}` 超时 ({}ms)", role, target, method, timeout_ms))
    }

    /// 显式停止指定常驻宿主进程并释放管道（标记有意停机防止触发崩溃自动重启）。
    pub fn stop_resident(&self, role: ResidentRole) -> bool {
        let (pid_opt, sess_opt) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.manually_stopped_residents.insert(role);
            let pid = g.residents.get_mut(&role).and_then(|st| {
                st.connected_since_ms = 0;
                st.pid.take()
            });
            let sess = g.resident_pipes.remove(&role);
            (pid, sess)
        };
        if let Some(sess) = sess_opt {
            let _ = sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
            sess.stop();
        }
        if let Some(pid) = pid_opt {
            self.backend.terminate_pid(pid)
        } else {
            false
        }
    }

    /// 终结并回收实锤假死的常驻宿主：
    /// 1. 持短锁校验 `residents[role].pid == Some(expected_pid)`，清空 `pid` 与 `connected_since_ms`
    ///    （保留 `last_recovery_ms` 15s 冷却戳，且严禁写入 `manually_stopped_residents`）；
    /// 2. 摘出并解锁后向旧双工管道发送 `shutdown` 并停止会话；
    /// 3. 解锁调用 `backend.terminate_pid(expected_pid)` 真实终结旧假死进程，确保后续 `ensure_resident` 自动重拉。
    pub fn terminate_hung_resident(&self, role: ResidentRole, expected_pid: u32) -> bool {
        if expected_pid == 0 {
            return false;
        }
        let sess_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(st) = g.residents.get_mut(&role) else {
                return false;
            };
            if st.pid != Some(expected_pid) {
                return false;
            }
            st.pid = None;
            st.connected_since_ms = 0;
            g.resident_pipes.remove(&role)
        };
        if let Some(sess) = sess_opt {
            let _ = sess.send_envelope(&HostEnvelope::shutdown(), OutboundPriority::ControlHigh);
            sess.stop();
        }
        self.backend.terminate_pid(expected_pid)
    }

    /// 为指定常驻宿主复制一份用于内核退出监听的进程 `HANDLE`（调用方负责 `CloseHandle`）。
    pub fn clone_resident_process_handle(&self, role: ResidentRole) -> Option<(u32, isize)> {
        let pid = self.resident_pid(role)?;
        self.backend
            .clone_process_handle(pid)
            .map(|h| (pid, h))
    }

    /// 等待指定短命或受管 PID 退出（有限超时），清理托管状态并返回退出码。
    pub fn wait_for_pid_exit(&self, pid: u32, timeout_ms: u32) -> Result<Option<u32>, String> {
        let code = self.backend.wait_for_exit(pid, timeout_ms)?;
        if code.is_some() {
            self.mark_ephemeral_worker_finished(pid);
        }
        Ok(code)
    }

    pub fn reap_pid(&self, pid: u32) {
        self.backend.reap_pid(pid);
        self.mark_ephemeral_worker_finished(pid);
    }

    pub fn terminate_pid(&self, pid: u32) -> bool {
        self.backend.terminate_pid(pid)
    }

    /// 向全部当前已连接的 P2 / P3 常驻域广播异步事件。
    pub fn broadcast_to_active_ui_residents(&self, env: &HostEnvelope) -> usize {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut sent = 0usize;
        for role in [ResidentRole::GpuiHost, ResidentRole::OverlayHost] {
            if let Some(sess) = g.resident_pipes.get(&role)
                && sess.is_running()
                && sess.send_envelope(env, OutboundPriority::Normal).is_ok()
            {
                sent += 1;
            }
        }
        sent
    }

    /// 检查 `OnDemandResident` 是否已度过启动宽限期并可探活，若假死且通过冷却期则记录回收时刻。
    pub fn evaluate_resident_hung_recovery(&self, role: ResidentRole, now_ms: u64) -> Option<u32> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let st = g.residents.get_mut(&role)?;
        let pid = st.pid?;
        if st.connected_since_ms == 0
            || now_ms.saturating_sub(st.connected_since_ms) < RESIDENT_STARTUP_GRACE_MS
        {
            return None;
        }
        if st.last_recovery_ms != 0
            && now_ms.saturating_sub(st.last_recovery_ms) < RESIDENT_RECOVERY_COOLDOWN_MS
        {
            return None;
        }
        st.last_recovery_ms = now_ms;
        Some(pid)
    }

    /// 处理常驻域意外退出：若为 `OverlayHost` 且存在活跃贴图/置顶（且非有意停机），要求立即 `<= 50ms` 重建。
    pub fn on_resident_unexpected_exit(
        &self,
        role: ResidentRole,
        has_active_sticky_overlay: bool,
        now_ms: u64,
    ) -> ResidentExitAction {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(sess) = g.resident_pipes.remove(&role) {
            sess.stop();
        }
        let was_manually_stopped = g.manually_stopped_residents.remove(&role);
        let st = g.residents.entry(role).or_default();
        st.pid = None;
        st.connected_since_ms = 0;
        if was_manually_stopped {
            return ResidentExitAction::StayDormant;
        }
        if role == ResidentRole::OverlayHost && has_active_sticky_overlay {
            if st.last_recovery_ms != 0 && now_ms.saturating_sub(st.last_recovery_ms) < 200 {
                return ResidentExitAction::CooldownSuppressed { role };
            }
            st.last_recovery_ms = now_ms;
            return ResidentExitAction::ImmediateRebuildRequired { role };
        }
        ResidentExitAction::StayDormant
    }

    /// 类别 2：拉起用完即焚短命 Worker（Job Object + 熔断不自动重启 + `shell-dialog`/`shell-menu` 二次前景授权）。
    pub fn spawn_ephemeral_worker(
        &self,
        mode: WorkerMode,
        extra_args: &[String],
    ) -> Result<ManagedSpawnOutcome, String> {
        let req = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.ephemeral_breakers
                .get(&mode)
                .is_some_and(EphemeralCircuitBreaker::is_tripped)
            {
                return Err(format!(
                    "短命 Worker ({}) 已触发崩溃熔断器，拒绝自动重启",
                    mode.as_flag()
                ));
            }
            let mut args = vec![
                format!("--worker={}", mode.as_flag()),
                "--parent-pid".to_string(),
                g.self_pid.to_string(),
                "--namespace".to_string(),
                g.namespace.prefix.clone(),
            ];
            args.extend(extra_args.iter().cloned());

            ManagedSpawnRequest {
                semantics: ChildSemanticsClass::EphemeralWorker,
                executable: g.bin_dir.join(mode.executable_name()),
                args,
                env_vars: Self::base_env_vars(&g.namespace, &g.data_dir),
                require_medium_il_demotion: true,
                attach_job_object: true,
                grant_foreground_to_child: mode.needs_foreground_handoff(),
            }
        };

        let outcome = self.backend.spawn(&req)?;
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.active_workers.insert(outcome.pid, mode);
        Ok(outcome)
    }

    /// 记录短命 Worker 崩溃退出：**绝不自动重启**，累计超限触发熔断。
    pub fn record_ephemeral_worker_crash(&self, pid: u32, now_ms: u64) -> Option<(WorkerMode, bool)> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mode = g.active_workers.remove(&pid)?;
        let tripped = g
            .ephemeral_breakers
            .entry(mode)
            .or_default()
            .record_crash(now_ms);
        if tripped {
            t3k_warn!(
                "短命 Worker ({}) 连续崩溃触发熔断器，保持降级不自动重启",
                mode.as_flag()
            );
        }
        Some((mode, tripped))
    }

    pub fn mark_ephemeral_worker_finished(&self, pid: u32) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active_workers
            .remove(&pid);
    }

    pub fn is_worker_circuit_breaker_tripped(&self, mode: WorkerMode) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .ephemeral_breakers
            .get(&mode)
            .is_some_and(EphemeralCircuitBreaker::is_tripped)
    }

    pub fn reset_worker_circuit_breaker(&self, mode: WorkerMode) {
        if let Some(b) = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .ephemeral_breakers
            .get_mut(&mode)
        {
            b.reset();
        }
    }

    /// 启动独立 P6 看图器 (`Tools3000_Picasa_Viewer.exe`)，提权 P1 下强制降回 Medium-IL。
    pub fn spawn_viewer_demoted(&self, extra_args: &[String]) -> Result<ManagedSpawnOutcome, String> {
        let req = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            ManagedSpawnRequest {
                semantics: ChildSemanticsClass::EphemeralWorker,
                executable: g.bin_dir.join(EXE_VIEWER),
                args: extra_args.to_vec(),
                env_vars: Self::base_env_vars(&g.namespace, &g.data_dir),
                require_medium_il_demotion: true,
                attach_job_object: false,
                grant_foreground_to_child: true,
            }
        };
        self.backend.spawn(&req)
    }

    /// 类别 3：拉起继任宿主实例（便携版提权/降权交接），返回继任者 PID。
    pub fn spawn_elevated_successor(&self, extra_args: &[String]) -> Result<u32, String> {
        let req = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let mut args = vec![
                "--restart-pid".to_string(),
                g.self_pid.to_string(),
                "--namespace".to_string(),
                g.namespace.prefix.clone(),
            ];
            args.extend(extra_args.iter().cloned());
            ManagedSpawnRequest {
                semantics: ChildSemanticsClass::ElevatedSuccessor,
                executable: g.bin_dir.join(EXE_HOST_CORE),
                args,
                env_vars: Self::base_env_vars(&g.namespace, &g.data_dir),
                require_medium_il_demotion: false,
                attach_job_object: false,
                grant_foreground_to_child: false,
            }
        };
        let outcome = self.backend.spawn(&req)?;
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .successor_pid = Some(outcome.pid);
        Ok(outcome.pid)
    }

    pub fn resident_pid(&self, role: ResidentRole) -> Option<u32> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .residents
            .get(&role)
            .and_then(|s| s.pid)
    }

    /// 停机回收所有由 P1 直接托管的 UI 与短命子进程（严守 `DEMAND_START`，绝不停止独立 SearchService）。
    pub fn shutdown_all(&self) {
        self.shutting_down.store(true, Ordering::Release);
        let (pids, pipes) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.manually_stopped_residents.insert(ResidentRole::GpuiHost);
            g.manually_stopped_residents.insert(ResidentRole::OverlayHost);
            let mut pids = Vec::new();
            for role in [ResidentRole::GpuiHost, ResidentRole::OverlayHost] {
                if let Some(st) = g.residents.get_mut(&role)
                    && let Some(pid) = st.pid.take()
                {
                    pids.push(pid);
                }
            }
            for (pid, _) in g.active_workers.drain() {
                pids.push(pid);
            }
            let pipes: Vec<DuplexPipeHostSession> = g.resident_pipes.drain().map(|(_, s)| s).collect();
            (pids, pipes)
        };

        let shutdown_env = HostEnvelope::shutdown();
        for sess in &pipes {
            let _ = sess.send_envelope(&shutdown_env, OutboundPriority::ControlHigh);
            sess.stop();
        }
        for pid in pids {
            let _ = self.backend.terminate_pid(pid);
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn to_wide_null_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            out.push_str(&"\\".repeat(backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.push_str(&"\\".repeat(backslashes));
            backslashes = 0;
            out.push(ch);
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

fn build_windows_command_line(exe: &Path, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(quote_win_arg(&exe.display().to_string()));
    for arg in args {
        parts.push(quote_win_arg(arg));
    }
    parts.join(" ")
}

fn build_unicode_environment_block(overrides: &[(String, String)]) -> Vec<u16> {
    let mut env_map: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    for (k, v) in overrides {
        env_map.insert(k.clone(), v.clone());
    }
    let mut wide = Vec::new();
    for (k, v) in env_map {
        wide.extend(OsStr::new(&format!("{k}={v}")).encode_wide());
        wide.push(0);
    }
    wide.push(0);
    wide
}

fn wait_for_resident_pipe_handshake<FAlive, FRunning>(
    ready_signal: &(Mutex<bool>, Condvar),
    timeout: Duration,
    mut is_pid_alive: FAlive,
    mut is_pipe_running: FRunning,
) -> Result<(), String>
where
    FAlive: FnMut() -> bool,
    FRunning: FnMut() -> bool,
{
    let (lock, cv) = ready_signal;
    let deadline = Instant::now() + timeout;
    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    while !*guard {
        if !is_pipe_running() {
            return Err("双工管道会话在握手完成前已中止".to_string());
        }
        if !is_pid_alive() {
            return Err("子进程在管道握手完成前已退出".to_string());
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(format!("等待双工管道 hello 握手超时 ({}ms)", timeout.as_millis()));
        }
        let slice = (deadline - now).min(Duration::from_millis(GPUI_PIPE_HANDSHAKE_POLL_MS));
        let (next_g, _) = cv
            .wait_timeout(guard, slice)
            .unwrap_or_else(|p| p.into_inner());
        guard = next_g;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    struct MockManagedBackend {
        elevated: bool,
        next_pid: AtomicU32,
        spawns: Mutex<Vec<ManagedSpawnRequest>>,
        foreground_grants: Mutex<Vec<u32>>,
        terminated: Mutex<Vec<u32>>,
    }

    impl MockManagedBackend {
        fn new(elevated: bool) -> Self {
            Self {
                elevated,
                next_pid: AtomicU32::new(5000),
                spawns: Mutex::new(Vec::new()),
                foreground_grants: Mutex::new(Vec::new()),
                terminated: Mutex::new(Vec::new()),
            }
        }
    }

    impl ManagedProcessBackend for MockManagedBackend {
        fn is_current_process_elevated(&self) -> bool {
            self.elevated
        }

        fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
            let pid = self.next_pid.fetch_add(1, Ordering::Relaxed);
            self.spawns.lock().unwrap().push(req.clone());
            if req.grant_foreground_to_child {
                self.foreground_grants.lock().unwrap().push(pid);
            }
            Ok(ManagedSpawnOutcome {
                pid,
                launched_demoted_medium_il: self.elevated && req.require_medium_il_demotion,
                bound_to_job_object: req.attach_job_object,
                foreground_granted: req.grant_foreground_to_child,
            })
        }

        fn is_pid_alive(&self, _pid: u32) -> bool {
            true
        }

        fn terminate_pid(&self, pid: u32) -> bool {
            self.terminated.lock().unwrap().push(pid);
            true
        }

        fn allow_set_foreground(&self, pid: u32) -> bool {
            self.foreground_grants.lock().unwrap().push(pid);
            true
        }
    }

    #[test]
    fn three_child_semantics_demotion_job_object_foreground_and_demand_start() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = "T3kRegistryTest".to_string();
        ns.allow_scm_service = false;
        let backend = Arc::new(MockManagedBackend::new(true));
        let reg = ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend.clone(),
        );

        // 1. SearchService 严守 DEMAND_START：非用户显式搜索绝不允许启动
        assert!(
            reg.ensure_resident(
                ResidentRole::SearchService,
                None,
                Some(SearchLifecycleTrigger::AppStartup),
                false,
                1000,
            )
            .is_err()
        );
        assert!(
            reg.ensure_resident(
                ResidentRole::SearchService,
                None,
                Some(SearchLifecycleTrigger::SettingsPoll),
                false,
                1000,
            )
            .is_err()
        );

        // 2. 提权 P1 下拉起 P2 (GpuiHost) 与 P4 (shell-dialog) 必须降回 Medium-IL；
        //    shell-dialog 必须绑定 Job Object 并立即获得二次 AllowSetForegroundWindow(worker_pid)
        let gpui_pid = reg
            .ensure_resident(ResidentRole::GpuiHost, None, None, false, 2000)
            .unwrap();
        assert!(gpui_pid >= 5000);
        assert!(!reg.grant_foreground_if_needed(ResidentRole::GpuiHost, true));
        assert!(reg.grant_foreground_if_needed(ResidentRole::GpuiHost, false));

        let dlg_out = reg.spawn_ephemeral_worker(WorkerMode::ShellDialog, &[]).unwrap();
        assert!(dlg_out.launched_demoted_medium_il);
        assert!(dlg_out.bound_to_job_object);
        assert!(dlg_out.foreground_granted);
        assert!(backend.foreground_grants.lock().unwrap().contains(&dlg_out.pid));

        // 3. 短命 Worker 崩溃熔断：绝不自动重启，连续 2 次崩溃后拒绝后续启动
        assert_eq!(
            reg.record_ephemeral_worker_crash(dlg_out.pid, 3000),
            Some((WorkerMode::ShellDialog, false))
        );
        let dlg_out2 = reg.spawn_ephemeral_worker(WorkerMode::ShellDialog, &[]).unwrap();
        assert_eq!(
            reg.record_ephemeral_worker_crash(dlg_out2.pid, 4000),
            Some((WorkerMode::ShellDialog, true))
        );
        assert!(reg.is_worker_circuit_breaker_tripped(WorkerMode::ShellDialog));
        assert!(reg.spawn_ephemeral_worker(WorkerMode::ShellDialog, &[]).is_err());

        // 4. P3 Overlay 异常退出：若存在活跃贴图则立即触发重建决策；主动 stop_resident 则抑制重启
        let ov_pid = reg
            .ensure_resident(ResidentRole::OverlayHost, None, None, true, 4500)
            .unwrap();
        assert!(ov_pid >= 5000);
        assert_eq!(
            reg.on_resident_unexpected_exit(ResidentRole::OverlayHost, true, 5000),
            ResidentExitAction::ImmediateRebuildRequired {
                role: ResidentRole::OverlayHost
            }
        );

        let ov_pid2 = reg
            .ensure_resident(ResidentRole::OverlayHost, None, None, true, 5500)
            .unwrap();
        assert!(ov_pid2 > ov_pid);
        assert!(reg.stop_resident(ResidentRole::OverlayHost));
        assert_eq!(
            reg.on_resident_unexpected_exit(ResidentRole::OverlayHost, true, 5600),
            ResidentExitAction::StayDormant
        );

        // 4b. --force-portable-search-service 使用配置与环境 pipeToken
        reg.set_force_portable_search_service(true);
        reg.set_search_pipe_token(Some("custom_tok_abc".to_string()));
        let sch_pid = reg
            .ensure_resident(
                ResidentRole::SearchService,
                None,
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                true,
                6000,
            )
            .unwrap();
        assert!(sch_pid >= 5000);
        assert!(backend.spawns.lock().unwrap().iter().any(|s| {
            s.args.iter().any(|a| a == "--portable-isolated")
                && s.args.iter().any(|a| a == "--pipe-token=custom_tok_abc")
        }));

        // 5. ElevatedSuccessor 提权继任交接
        let succ_pid = reg.spawn_elevated_successor(&["--portable".to_string()]).unwrap();
        assert!(succ_pid >= 5000);
    }

    #[test]
    fn overlay_host_foreground_grant_respects_preserve_focus_contract() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = "T3kOverlayFgTest".to_string();
        ns.allow_scm_service = false;
        let backend = Arc::new(MockManagedBackend::new(false));
        let reg = ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend.clone(),
        );

        // 1. preserve_focus=false 拉起 OverlayHost 时允许授焦，且 grant_foreground_if_needed 遵循保焦位
        let ov_pid = reg
            .ensure_resident(ResidentRole::OverlayHost, None, None, false, 1000)
            .unwrap();
        assert!(
            backend
                .spawns
                .lock()
                .unwrap()
                .iter()
                .any(|s| s.executable.ends_with(EXE_OVERLAY_HOST) && s.grant_foreground_to_child)
        );
        assert!(backend.foreground_grants.lock().unwrap().contains(&ov_pid));

        let grants_before = backend.foreground_grants.lock().unwrap().len();
        assert!(!reg.grant_foreground_if_needed(ResidentRole::OverlayHost, true));
        assert_eq!(backend.foreground_grants.lock().unwrap().len(), grants_before);

        assert!(reg.grant_foreground_if_needed(ResidentRole::OverlayHost, false));
        assert_eq!(
            backend.foreground_grants.lock().unwrap().len(),
            grants_before + 1
        );

        // 2. preserve_focus=true 拉起 OverlayHost 时严禁授焦
        let backend_quiet = Arc::new(MockManagedBackend::new(false));
        let reg_quiet = ManagedChildRegistry::with_backend(
            RuntimeNamespace::from_lookup(|_| None),
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend_quiet.clone(),
        );
        let _ = reg_quiet
            .ensure_resident(ResidentRole::OverlayHost, None, None, true, 2000)
            .unwrap();
        assert!(
            backend_quiet
                .spawns
                .lock()
                .unwrap()
                .iter()
                .all(|s| !s.grant_foreground_to_child)
        );
        assert!(backend_quiet.foreground_grants.lock().unwrap().is_empty());
    }

    #[test]
    fn win32_backend_wait_and_reap_no_handle_leak() {
        let cmd_path = PathBuf::from(r"C:\Windows\System32\cmd.exe");
        if !cmd_path.is_file() {
            return;
        }
        let backend = Win32ManagedProcessBackend::new();
        let req = ManagedSpawnRequest {
            semantics: ChildSemanticsClass::EphemeralWorker,
            executable: cmd_path,
            args: vec!["/c".to_string(), "exit".to_string(), "7".to_string()],
            env_vars: Vec::new(),
            require_medium_il_demotion: false,
            attach_job_object: true,
            grant_foreground_to_child: false,
        };
        let out = backend.spawn(&req).unwrap();
        let cloned = backend.clone_process_handle(out.pid);
        assert!(cloned.is_some());
        if let Some(raw_h) = cloned {
            unsafe {
                let _ = CloseHandle(HANDLE(raw_h as *mut _));
            }
        }
        let exit_code = backend.wait_for_exit(out.pid, 5000).unwrap();
        assert_eq!(exit_code, Some(7));
        assert!(
            !backend
                .tracked_handles
                .lock()
                .unwrap()
                .contains_key(&out.pid)
        );
    }

    #[test]
    fn resident_pipe_handshake_wait_succeeds_aborts_on_exit_and_deduplicates_concurrent_spawn() {
        // 1. 收到异步握手唤醒时毫秒级返回 Ok(())
        let sig = Arc::new((Mutex::new(false), Condvar::new()));
        let sig_bg = Arc::clone(&sig);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let (lock, cv) = &*sig_bg;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        });
        assert!(
            wait_for_resident_pipe_handshake(&sig, Duration::from_millis(500), || true, || true)
                .is_ok()
        );

        // 2. 子进程早退时立即中止等待，不空等超时
        let dead_sig = (Mutex::new(false), Condvar::new());
        let err = wait_for_resident_pipe_handshake(
            &dead_sig,
            Duration::from_millis(1000),
            || false,
            || true,
        )
        .unwrap_err();
        assert!(err.contains("已退出"));

        // 3. 并发调用 ensure_resident(GpuiHost) 只会拉起一次常驻进程
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = "T3kConcurrentLaunchTest".to_string();
        ns.allow_scm_service = false;
        let backend = Arc::new(MockManagedBackend::new(false));
        let reg = Arc::new(ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend.clone(),
        ));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let r = Arc::clone(&reg);
            handles.push(std::thread::spawn(move || {
                r.ensure_resident(ResidentRole::GpuiHost, None, None, false, 1000)
                    .unwrap()
            }));
        }
        let pids: Vec<u32> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(pids.windows(2).all(|w| w[0] == w[1]));
        assert_eq!(backend.spawns.lock().unwrap().len(), 1);
    }

    #[test]
    fn shutdown_all_blocks_new_ensure_resident_and_terminates_concurrent_spawn() {
        struct RaceBackend {
            next_pid: AtomicU32,
            terminated: Mutex<Vec<u32>>,
            on_spawn: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        }
        impl ManagedProcessBackend for RaceBackend {
            fn is_current_process_elevated(&self) -> bool {
                false
            }
            fn spawn(&self, _req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, Ordering::Relaxed);
                if let Some(hook) = self.on_spawn.lock().unwrap().take() {
                    hook();
                }
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: false,
                    bound_to_job_object: false,
                    foreground_granted: false,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool {
                true
            }
            fn terminate_pid(&self, pid: u32) -> bool {
                self.terminated.lock().unwrap().push(pid);
                true
            }
            fn allow_set_foreground(&self, _pid: u32) -> bool {
                true
            }
        }

        // 1. 并发在 backend.spawn 返回前触发 shutdown_all：必须立刻 terminate_pid 并发子进程并报错拒绝入表
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = "T3kShutdownRace".to_string();
        ns.allow_scm_service = false;
        let backend = Arc::new(RaceBackend {
            next_pid: AtomicU32::new(8100),
            terminated: Mutex::new(Vec::new()),
            on_spawn: Mutex::new(None),
        });
        let reg = Arc::new(ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend.clone(),
        ));
        let reg_hook = Arc::clone(&reg);
        *backend.on_spawn.lock().unwrap() = Some(Box::new(move || {
            reg_hook.shutdown_all();
        }));

        let err = reg
            .ensure_resident(ResidentRole::GpuiHost, None, None, true, 1000)
            .unwrap_err();
        assert_eq!(err, "registry is shutting down");
        assert_eq!(*backend.terminated.lock().unwrap(), vec![8100]);
        assert_eq!(reg.resident_pid(ResidentRole::GpuiHost), None);

        // 2. shutdown_all 后再次 ensure_resident 直接短路失败，不再调用 spawn
        let err2 = reg
            .ensure_resident(ResidentRole::OverlayHost, None, None, true, 1100)
            .unwrap_err();
        assert_eq!(err2, "registry is shutting down");
        assert_eq!(backend.next_pid.load(Ordering::Relaxed), 8101);
    }

    #[test]
    fn win32_backend_terminate_pid_waits_for_kernel_process_exit() {
        let cmd_path = PathBuf::from(r"C:\Windows\System32\cmd.exe");
        if !cmd_path.is_file() {
            return;
        }
        let backend = Win32ManagedProcessBackend::new();
        let req = ManagedSpawnRequest {
            semantics: ChildSemanticsClass::EphemeralWorker,
            executable: cmd_path,
            args: vec![
                "/c".to_string(),
                "ping".to_string(),
                "-n".to_string(),
                "10".to_string(),
                "127.0.0.1".to_string(),
            ],
            env_vars: Vec::new(),
            require_medium_il_demotion: false,
            attach_job_object: true,
            grant_foreground_to_child: false,
        };
        let out = backend.spawn(&req).unwrap();
        assert!(backend.is_pid_alive(out.pid));
        assert!(backend.terminate_pid(out.pid));
        assert!(!backend.is_pid_alive(out.pid));
        assert!(
            !backend
                .tracked_handles
                .lock()
                .unwrap()
                .contains_key(&out.pid)
        );
    }

    #[test]
    fn terminate_hung_resident_kills_old_pid_clears_pipe_preserves_cooldown_and_respawns() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kHungRec_{}", std::process::id());
        ns.allow_scm_service = false;
        let backend = Arc::new(MockManagedBackend::new(false));
        let reg = ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend.clone(),
        );

        let bridge = Arc::new(MessageBridge::new());
        let pid1 = reg
            .ensure_resident(ResidentRole::GpuiHost, Some(Arc::clone(&bridge)), None, true, 1_000)
            .unwrap();
        assert_eq!(reg.resident_pid(ResidentRole::GpuiHost), Some(pid1));
        assert!(
            reg.inner
                .lock()
                .unwrap()
                .resident_pipes
                .contains_key(&ResidentRole::GpuiHost)
        );

        // 1. expected_pid 不匹配时绝不误杀也绝不清空当前活跃槽位
        assert!(!reg.terminate_hung_resident(ResidentRole::GpuiHost, pid1 + 77));
        assert_eq!(reg.resident_pid(ResidentRole::GpuiHost), Some(pid1));
        assert!(backend.terminated.lock().unwrap().is_empty());

        // 2. 度过 3000ms 启动宽限期后评估假死回收记录 15s 冷却戳，再真实终结旧 PID 并释放旧管道
        let reclaim_pid = reg
            .evaluate_resident_hung_recovery(ResidentRole::GpuiHost, 10_000)
            .expect("should allow hung recovery after startup grace");
        assert_eq!(reclaim_pid, pid1);
        assert!(reg.terminate_hung_resident(ResidentRole::GpuiHost, reclaim_pid));
        assert_eq!(reg.resident_pid(ResidentRole::GpuiHost), None);
        assert_eq!(*backend.terminated.lock().unwrap(), vec![pid1]);
        assert!(
            !reg.inner
                .lock()
                .unwrap()
                .resident_pipes
                .contains_key(&ResidentRole::GpuiHost)
        );

        // 3. 紧接着调用 ensure_resident 必须真实拉起新实例 pid2 != pid1（绝不能返回已假死的 pid1）
        let pid2 = reg
            .ensure_resident(ResidentRole::GpuiHost, Some(Arc::clone(&bridge)), None, false, 12_000)
            .unwrap();
        assert_ne!(pid2, pid1);
        assert_eq!(reg.resident_pid(ResidentRole::GpuiHost), Some(pid2));

        // 4. last_recovery_ms 冷却戳必须被保留：距离 10_000ms 未满 15_000ms 时节流拦截，满 15_000ms 后才放行
        assert_eq!(
            reg.evaluate_resident_hung_recovery(ResidentRole::GpuiHost, 16_000),
            None
        );
        assert_eq!(
            reg.evaluate_resident_hung_recovery(ResidentRole::GpuiHost, 25_000),
            Some(pid2)
        );

        // 5. terminate_hung_resident 绝不标记 manually_stopped_residents（OverlayHost 重建后仍保持自愈语义）
        let ov_pid = reg
            .ensure_resident(ResidentRole::OverlayHost, Some(Arc::clone(&bridge)), None, true, 26_000)
            .unwrap();
        assert!(reg.terminate_hung_resident(ResidentRole::OverlayHost, ov_pid));
        let ov_pid2 = reg
            .ensure_resident(ResidentRole::OverlayHost, Some(bridge), None, true, 26_500)
            .unwrap();
        assert_ne!(ov_pid2, ov_pid);
        assert_eq!(
            reg.on_resident_unexpected_exit(ResidentRole::OverlayHost, true, 27_000),
            ResidentExitAction::ImmediateRebuildRequired {
                role: ResidentRole::OverlayHost
            }
        );

        reg.shutdown_all();
    }

    #[test]
    fn ensure_search_service_async_enforces_demand_start_and_caches_pid() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSearchAsync_{}", std::process::id());
        ns.allow_scm_service = false;
        let backend = Arc::new(MockManagedBackend::new(false));
        let reg = Arc::new(ManagedChildRegistry::with_backend(
            ns,
            PathBuf::from(r"C:\bin"),
            PathBuf::from(r"C:\data"),
            backend,
        ));
        reg.set_force_portable_search_service(true);

        // 非显式触发必须被 DEMAND_START 同步拦截且不派生线程
        assert!(
            reg.ensure_search_service_async(SearchLifecycleTrigger::AppStartup, 1_000)
                .is_err()
        );
        assert!(reg.resident_pid(ResidentRole::SearchService).is_none());

        // 显式触发异步唤醒后缓存真实 PID
        reg.ensure_search_service_async(SearchLifecycleTrigger::ExplicitUserQuery, 2_000)
            .expect("explicit query must wake search service asynchronously");
        for _ in 0..50 {
            if reg.resident_pid(ResidentRole::SearchService).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let pid = reg
            .resident_pid(ResidentRole::SearchService)
            .expect("search service pid must be cached");
        assert!(pid >= 5000);
        reg.shutdown_all();
    }
}

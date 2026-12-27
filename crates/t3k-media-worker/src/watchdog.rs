//! 域 4 隔离进程安全边界：SessionID+UserSID 隔离命名管道、Fail-Closed SDDL、
//! Win32 Job Object (`KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION`)、SHM 共享帧区与
//! `ParentProcessWatchdog` 父进程死亡看门狗。

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use t3k_capture_record::RecProbeStatusSlot;
use t3k_capture_record::constants::REC_PROBE_STATUS_SLOT_BYTES;
use t3k_isolation::{
    RuntimeNamespace, SessionIdentity, build_current_user_pipe_sddl, compact_sid_tag,
    probe_current_session_identity,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE,
    LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_SHARE_NONE,
    FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, FILE_MAP_WRITE,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcess, OpenEventW, OpenProcess,
    PROCESS_SYNCHRONIZE, SetEvent, SYNCHRONIZATION_SYNCHRONIZE, TerminateProcess,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
    FOS_NODEREFERENCELINKS, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
    IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::PCWSTR;

/// 默认管道内核缓冲区大小（256 KiB）。
pub const WORKER_PIPE_BUFFER_BYTES: u32 = 256 * 1024;
/// 父进程死亡后优雅收尾最大宽限毫秒数，超时即强制自净退场，绝不留僵尸进程。
pub const WATCHDOG_GRACE_MS: u32 = 400;

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 生成进程内单调唯一隔离对象后缀（含 PID 与原子序号）。
pub fn next_unique_worker_suffix() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let pid = std::process::id();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("p{pid}_{seq}")
}

/// 基于 `t3k-isolation` 构造 SessionID + UserSID 隔离命名管道名及 Fail-Closed SDDL。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedWorkerEndpoints {
    pub pipe_name: String,
    pub shm_name: String,
    pub cancel_event_name: String,
    pub sddl: String,
}

impl IsolatedWorkerEndpoints {
    pub fn for_session(
        ns: &RuntimeNamespace,
        identity: &SessionIdentity,
        channel_tag: &str,
        suffix: &str,
    ) -> Self {
        let base_pipe = ns.scoped_pipe_name(channel_tag, identity.session_id, &identity.user_sid);
        let sid_tag = compact_sid_tag(&identity.user_sid);
        let sddl = build_current_user_pipe_sddl(&identity.user_sid, true);
        Self {
            pipe_name: format!("{base_pipe}_{suffix}"),
            shm_name: format!(
                r"Local\{}_{}_shm_s{}_u{}_{}",
                ns.prefix, channel_tag, identity.session_id, sid_tag, suffix
            ),
            cancel_event_name: format!(
                r"Local\{}_{}_cancel_s{}_u{}_{}",
                ns.prefix, channel_tag, identity.session_id, sid_tag, suffix
            ),
            sddl,
        }
    }

    pub fn for_current_session(
        ns: &RuntimeNamespace,
        channel_tag: &str,
    ) -> Result<Self, String> {
        let identity = probe_current_session_identity()?;
        let suffix = next_unique_worker_suffix();
        Ok(Self::for_session(ns, &identity, channel_tag, &suffix))
    }
}

// ── RAII Win32 句柄与安全描述符 ───────────────────────────────────────────────

#[derive(Debug)]
struct OwnedHandle(HANDLE);

// SAFETY: Windows 内核对象句柄（管道/事件/作业/映射）可在线程间安全转移所有权。
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn from_raw(h: HANDLE) -> Option<Self> {
        if h == INVALID_HANDLE_VALUE || h.0.is_null() {
            None
        } else {
            Some(Self(h))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.0.is_null() {
            // SAFETY: 句柄归当前 OwnedHandle 独占。
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = HANDLE(std::ptr::null_mut());
        }
    }
}

struct OwnedSecurityDescriptor {
    raw: PSECURITY_DESCRIPTOR,
}

impl OwnedSecurityDescriptor {
    fn from_sddl(sddl: &str) -> Result<Self, String> {
        let wide = to_wide_null(sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: wide 为合法以 NUL 结尾的 SDDL 字符串。
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .is_ok();
        if !ok || sd.0.is_null() {
            return Err(format!("invalid SDDL security descriptor: {sddl}"));
        }
        Ok(Self { raw: sd })
    }

    fn as_security_attributes(&mut self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.raw.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.raw.0.is_null() {
            // SAFETY: sd 由 ConvertStringSecurityDescriptorToSecurityDescriptorW 经 LocalAlloc 分配。
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.raw.0)));
            }
            self.raw.0 = std::ptr::null_mut();
        }
    }
}

// ── Win32 Job Object (KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION) ─────────

/// 隔离 Worker Win32 Job Object 守卫。
///
/// 强制同时开启：
/// - `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`：宿主退出/崩溃关闭 Job 句柄时 OS 内核毫秒级清场所有子进程；
/// - `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION`：子进程发生未处理异常时直接静默终结，绝不弹 WER 挂起框。
pub struct WorkerJobObject {
    handle: OwnedHandle,
    limit_flags: u32,
}

impl WorkerJobObject {
    pub const REQUIRED_LIMIT_FLAGS: u32 =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.0 | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION.0;

    pub fn create() -> Result<Self, String> {
        // SAFETY: 创建匿名 Job Object 句柄。
        let raw = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|e| format!("CreateJobObjectW failed: {e}"))?;
        let handle = OwnedHandle::from_raw(raw)
            .ok_or_else(|| "CreateJobObjectW returned invalid handle".to_string())?;

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;

        // SAFETY: info 尺寸与 JobObjectExtendedLimitInformation 严格一致。
        unsafe {
            SetInformationJobObject(
                handle.raw(),
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|e| format!("SetInformationJobObject failed: {e}"))?;

        Ok(Self {
            handle,
            limit_flags: Self::REQUIRED_LIMIT_FLAGS,
        })
    }

    pub const fn limit_flags(&self) -> u32 {
        self.limit_flags
    }

    /// 将指定子进程句柄纳入本 Job Object 管控。
    pub fn assign_process(&self, process_handle: HANDLE) -> Result<(), String> {
        // SAFETY: self.handle 与 process_handle 均为有效 Win32 句柄。
        unsafe { AssignProcessToJobObject(self.handle.raw(), process_handle) }
            .map_err(|e| format!("AssignProcessToJobObject failed: {e}"))
    }
}

// ── ParentProcessWatchdog (父进程异常退场毫秒级自净看门狗) ─────────────────────

/// 看门狗检测到父进程退出后的退场策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogExitPolicy {
    /// 生产默认策略：先触发回调，若在 `grace_ms` 内未能自主退场则强制结束自身进程，绝不留僵尸。
    TerminateAfterGrace { grace_ms: u32 },
    /// 测试策略：仅触发回调与置位标志，不终结宿主测试进程。
    CallbackOnly,
}

/// 父进程死亡内核看门狗。
pub struct ParentProcessWatchdog {
    stop_event: Option<OwnedHandle>,
    parent_died: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ParentProcessWatchdog {
    /// 启动对 `parent_pid` 的内核 `SYNCHRONIZE` 监视（`parent_pid == 0` 时为空操作）。
    pub fn start(
        parent_pid: u32,
        policy: WatchdogExitPolicy,
        on_parent_died: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let parent_died = Arc::new(AtomicBool::new(false));
        if parent_pid == 0 {
            return Self {
                stop_event: None,
                parent_died,
                thread: None,
            };
        }

        // SAFETY: 仅申请 SYNCHRONIZE 最小权限监听父进程内核对象信号。
        let Ok(raw_parent) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) })
        else {
            // 若父进程已提前消失，立即置位死亡标志并触发回调
            parent_died.store(true, Ordering::SeqCst);
            if let Some(cb) = on_parent_died {
                cb();
            }
            if let WatchdogExitPolicy::TerminateAfterGrace { .. } = policy {
                unsafe {
                    let _ = TerminateProcess(GetCurrentProcess(), 0);
                }
            }
            return Self {
                stop_event: None,
                parent_died,
                thread: None,
            };
        };
        let Some(parent_handle) = OwnedHandle::from_raw(raw_parent) else {
            return Self {
                stop_event: None,
                parent_died,
                thread: None,
            };
        };

        let Ok(raw_stop) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
            return Self {
                stop_event: None,
                parent_died,
                thread: None,
            };
        };
        let Some(stop_event) = OwnedHandle::from_raw(raw_stop) else {
            return Self {
                stop_event: None,
                parent_died,
                thread: None,
            };
        };

        // 监视线程复制原始句柄值，析构前 `stop()` 会先发信号并 join 线程，保证绝不悬空
        let stop_raw_usize = stop_event.raw().0 as usize;
        let died_flag = Arc::clone(&parent_died);

        let handle = thread::spawn(move || {
            let stop_h = HANDLE(stop_raw_usize as *mut std::ffi::c_void);
            let wait_handles = [stop_h, parent_handle.raw()];
            // SAFETY: wait_handles 中 stop_h 生命周期长于线程，parent_handle 归本线程独占。
            let res = unsafe { WaitForMultipleObjects(&wait_handles, false, u32::MAX) };
            if res.0 == WAIT_OBJECT_0.0 + 1 {
                died_flag.store(true, Ordering::SeqCst);
                if let Some(cb) = on_parent_died {
                    cb();
                }
                if let WatchdogExitPolicy::TerminateAfterGrace { grace_ms } = policy {
                    let wait = unsafe { WaitForSingleObject(stop_h, grace_ms) };
                    if wait == WAIT_TIMEOUT {
                        // SAFETY: 超过宽限仍未退场则强制自净，严禁滞留僵尸进程。
                        unsafe {
                            let _ = TerminateProcess(GetCurrentProcess(), 0);
                        }
                    }
                }
            }
        });

        Self {
            stop_event: Some(stop_event),
            parent_died,
            thread: Some(handle),
        }
    }

    pub fn has_parent_died(&self) -> bool {
        self.parent_died.load(Ordering::Acquire)
    }

    pub fn stop(&mut self) {
        if let Some(ev) = &self.stop_event {
            // SAFETY: 通知看门狗线程立即唤醒退出。
            unsafe {
                let _ = SetEvent(ev.raw());
            }
        }
        if let Some(jh) = self.thread.take() {
            let _ = jh.join();
        }
        self.stop_event.take();
    }
}

impl Drop for ParentProcessWatchdog {
    fn drop(&mut self) {
        self.stop();
    }
}

// ── 隔离命名管道服务端/客户端 ─────────────────────────────────────────────────

/// 基于 Fail-Closed SDDL + `PIPE_REJECT_REMOTE_CLIENTS` 的全双工命名管道流。
pub struct IsolatedPipeStream {
    handle: OwnedHandle,
    is_server: bool,
}

impl IsolatedPipeStream {
    /// 创建带 Fail-Closed SDDL 的隔离命名管道服务端。
    pub fn create_server(pipe_name: &str, sddl: &str) -> Result<Self, String> {
        let wide = to_wide_null(pipe_name);
        let mut sd = OwnedSecurityDescriptor::from_sddl(sddl)?;
        let sa = sd.as_security_attributes();
        let open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE;
        let pipe_mode =
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        // SAFETY: 参数全部合法，强制拒绝远程客户端并绑定当前用户 SDDL。
        let raw = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                open_mode,
                pipe_mode,
                1,
                WORKER_PIPE_BUFFER_BYTES,
                WORKER_PIPE_BUFFER_BYTES,
                0,
                Some(&sa),
            )
        };
        let handle = OwnedHandle::from_raw(raw)
            .ok_or_else(|| format!("CreateNamedPipeW failed for {pipe_name}"))?;
        Ok(Self {
            handle,
            is_server: true,
        })
    }

    /// 阻塞等待客户端接入。
    pub fn accept(&self) -> Result<(), String> {
        // SAFETY: 有效服务端命名管道句柄。
        match unsafe { ConnectNamedPipe(self.handle.raw(), None) } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(()),
            Err(e) => Err(format!("ConnectNamedPipe failed: {e}")),
        }
    }

    /// 客户端带退避重试连接隔离命名管道。
    pub fn connect_client(pipe_name: &str, timeout: Duration) -> Result<Self, String> {
        let wide = to_wide_null(pipe_name);
        let deadline = Instant::now() + timeout;
        loop {
            // SAFETY: 尝试打开服务端已创建的本地命名管道。
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            };
            if let Ok(raw) = res
                && let Some(handle) = OwnedHandle::from_raw(raw)
            {
                return Ok(Self {
                    handle,
                    is_server: false,
                });
            }
            if Instant::now() >= deadline {
                return Err(format!("timed out connecting to pipe {pipe_name}"));
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                unsafe {
                    let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 50);
                }
            } else if err == ERROR_FILE_NOT_FOUND {
                thread::sleep(Duration::from_millis(10));
            } else {
                return Err(format!(
                    "CreateFileW failed for pipe {pipe_name}: win32_err={}",
                    err.0
                ));
            }
        }
    }

    pub fn flush_buffers(&self) {
        // SAFETY: 有效管道句柄刷盘。
        unsafe {
            let _ = FlushFileBuffers(self.handle.raw());
        }
    }
}

impl Read for IsolatedPipeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut read_bytes: u32 = 0;
        // SAFETY: buf 合法可写，长度受限。
        unsafe { ReadFile(self.handle.raw(), Some(buf), Some(&mut read_bytes), None) }
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(read_bytes as usize)
    }
}

impl Write for IsolatedPipeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut written: u32 = 0;
        // SAFETY: buf 合法可读。
        unsafe { WriteFile(self.handle.raw(), Some(buf), Some(&mut written), None) }
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(written as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_buffers();
        Ok(())
    }
}

impl Drop for IsolatedPipeStream {
    fn drop(&mut self) {
        if self.is_server {
            // SAFETY: 服务端析构前主动断开管道通知对端 EOF。
            unsafe {
                let _ = DisconnectNamedPipe(self.handle.raw());
            }
        }
    }
}

// ── 共享内存帧缓冲 + 尾部 48B RecProbeStatusSlot ───────────────────────────────

/// 跨进程共享内存区域（前部为单帧像素槽，尾部 48 字节固定为 `RecProbeStatusSlot`）。
pub struct SharedFrameRegion {
    _mapping: OwnedHandle,
    view_addr: MEMORY_MAPPED_VIEW_ADDRESS,
    frame_slot_bytes: usize,
    total_bytes: usize,
    writable: bool,
}

// SAFETY: 映射视图所有权独占，仅允许显式借用访问。
unsafe impl Send for SharedFrameRegion {}

impl SharedFrameRegion {
    /// 宿主侧创建带 Fail-Closed SDDL 的匿名页文件共享内存（`frame_slot_bytes + 48B`）。
    pub fn create(
        shm_name: &str,
        sddl: &str,
        frame_slot_bytes: usize,
    ) -> Result<Self, String> {
        let total_bytes = frame_slot_bytes
            .checked_add(REC_PROBE_STATUS_SLOT_BYTES)
            .ok_or_else(|| "shm total size overflow".to_string())?;
        let wide = to_wide_null(shm_name);
        let mut sd = OwnedSecurityDescriptor::from_sddl(sddl)?;
        let sa = sd.as_security_attributes();
        let size_high = ((total_bytes as u64) >> 32) as u32;
        let size_low = ((total_bytes as u64) & 0xFFFF_FFFF) as u32;

        // SAFETY: 创建受 SDDL 保护的 Local\ 共享内存段。
        let raw_map = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&sa),
                PAGE_READWRITE,
                size_high,
                size_low,
                PCWSTR(wide.as_ptr()),
            )
        }
        .map_err(|e| format!("CreateFileMappingW failed for {shm_name}: {e}"))?;
        let mapping = OwnedHandle::from_raw(raw_map)
            .ok_or_else(|| "CreateFileMappingW returned invalid handle".to_string())?;

        // SAFETY: 映射完整 total_bytes 区域。
        let view_addr = unsafe { MapViewOfFile(mapping.raw(), FILE_MAP_ALL_ACCESS, 0, 0, total_bytes) };
        if view_addr.Value.is_null() {
            return Err(format!("MapViewOfFile failed for {shm_name}"));
        }

        // 初始清零尾部 48B 探测槽
        let mut region = Self {
            _mapping: mapping,
            view_addr,
            frame_slot_bytes,
            total_bytes,
            writable: true,
        };
        region.clear_probe_codec();
        Ok(region)
    }

    /// Worker 侧打开已存在的共享内存（可读写，允许读像素槽并写尾部 `RecProbeStatusSlot`）。
    pub fn open_read_write(shm_name: &str, frame_slot_bytes: usize) -> Result<Self, String> {
        Self::open_internal(shm_name, frame_slot_bytes, true)
    }

    /// 仅只读打开共享内存。
    pub fn open_read_only(shm_name: &str, frame_slot_bytes: usize) -> Result<Self, String> {
        Self::open_internal(shm_name, frame_slot_bytes, false)
    }

    fn open_internal(
        shm_name: &str,
        frame_slot_bytes: usize,
        writable: bool,
    ) -> Result<Self, String> {
        let total_bytes = frame_slot_bytes
            .checked_add(REC_PROBE_STATUS_SLOT_BYTES)
            .ok_or_else(|| "shm total size overflow".to_string())?;
        let wide = to_wide_null(shm_name);
        let access = if writable {
            FILE_MAP_WRITE.0 | FILE_MAP_READ.0
        } else {
            FILE_MAP_READ.0
        };
        // SAFETY: 打开同会话共享内存对象。
        let raw_map = unsafe { OpenFileMappingW(access, false, PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("OpenFileMappingW failed for {shm_name}: {e}"))?;
        let mapping = OwnedHandle::from_raw(raw_map)
            .ok_or_else(|| "OpenFileMappingW returned invalid handle".to_string())?;
        let map_flags = if writable {
            FILE_MAP_ALL_ACCESS
        } else {
            FILE_MAP_READ
        };
        let view_addr = unsafe { MapViewOfFile(mapping.raw(), map_flags, 0, 0, total_bytes) };
        if view_addr.Value.is_null() {
            return Err(format!("MapViewOfFile failed for {shm_name}"));
        }
        Ok(Self {
            _mapping: mapping,
            view_addr,
            frame_slot_bytes,
            total_bytes,
            writable,
        })
    }

    pub const fn frame_slot_bytes(&self) -> usize {
        self.frame_slot_bytes
    }

    pub const fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn full_slice(&self) -> &[u8] {
        // SAFETY: view_addr 映射长度恒为 total_bytes。
        unsafe { std::slice::from_raw_parts(self.view_addr.Value.cast::<u8>(), self.total_bytes) }
    }

    pub fn full_slice_mut(&mut self) -> Option<&mut [u8]> {
        if !self.writable {
            return None;
        }
        // SAFETY: writable == true 且当前独占可变借用。
        Some(unsafe {
            std::slice::from_raw_parts_mut(self.view_addr.Value.cast::<u8>(), self.total_bytes)
        })
    }

    pub fn frame_slot(&self) -> &[u8] {
        &self.full_slice()[..self.frame_slot_bytes]
    }

    pub fn frame_slot_mut(&mut self) -> Option<&mut [u8]> {
        let len = self.frame_slot_bytes;
        self.full_slice_mut().map(|s| &mut s[..len])
    }

    pub fn write_probe_codec(&mut self, codec_name: &str) -> bool {
        let Some(full) = self.full_slice_mut() else {
            return false;
        };
        RecProbeStatusSlot::write_into_shm_tail(full, codec_name)
    }

    pub fn clear_probe_codec(&mut self) -> bool {
        self.write_probe_codec("")
    }

    pub fn read_probe_slot(&self) -> RecProbeStatusSlot {
        RecProbeStatusSlot::read_from_shm_tail(self.full_slice()).unwrap_or_default()
    }
}

impl Drop for SharedFrameRegion {
    fn drop(&mut self) {
        if !self.view_addr.Value.is_null() {
            // SAFETY: 与 MapViewOfFile 配对释放映射视图。
            unsafe {
                let _ = UnmapViewOfFile(self.view_addr);
            }
            self.view_addr.Value = std::ptr::null_mut();
        }
    }
}

// ── 跨进程命名取消事件 (--cancel-event) ───────────────────────────────────────

/// 跨进程手动重置命名取消事件（支撑 `--worker=studio-export` 毫秒级取消）。
pub struct NamedCancelEvent {
    handle: OwnedHandle,
}

impl NamedCancelEvent {
    pub fn create(event_name: &str, sddl: &str) -> Result<Self, String> {
        let wide = to_wide_null(event_name);
        let mut sd = OwnedSecurityDescriptor::from_sddl(sddl)?;
        let sa = sd.as_security_attributes();
        // SAFETY: 创建手动重置命名事件并绑定当前用户 SDDL。
        let raw = unsafe { CreateEventW(Some(&sa), true, false, PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("CreateEventW failed for {event_name}: {e}"))?;
        let handle = OwnedHandle::from_raw(raw)
            .ok_or_else(|| "CreateEventW returned invalid handle".to_string())?;
        Ok(Self { handle })
    }

    pub fn open_for_wait(event_name: &str) -> Result<Self, String> {
        let wide = to_wide_null(event_name);
        // SAFETY: 仅申请 SYNCHRONIZE 等待权限。
        let raw = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("OpenEventW failed for {event_name}: {e}"))?;
        let handle = OwnedHandle::from_raw(raw)
            .ok_or_else(|| "OpenEventW returned invalid handle".to_string())?;
        Ok(Self { handle })
    }

    pub fn open_for_signal(event_name: &str) -> Result<Self, String> {
        let wide = to_wide_null(event_name);
        let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("OpenEventW(modify) failed for {event_name}: {e}"))?;
        let handle = OwnedHandle::from_raw(raw)
            .ok_or_else(|| "OpenEventW returned invalid handle".to_string())?;
        Ok(Self { handle })
    }

    /// 立即触发取消信号。
    pub fn signal(&self) -> Result<(), String> {
        // SAFETY: 有效事件句柄。
        unsafe { SetEvent(self.handle.raw()) }.map_err(|e| format!("SetEvent failed: {e}"))
    }

    /// 非阻塞或带超时检查事件是否已被置位。
    pub fn is_signaled(&self, wait_ms: u32) -> bool {
        // SAFETY: 有效事件句柄。
        let res = unsafe { WaitForSingleObject(self.handle.raw(), wait_ms) };
        res == WAIT_OBJECT_0
    }
}

// ── 隔离 Win32 STA COM Shell 对话框桥接（仅运行在 P4 Worker 内）───────────────

/// RAII STA COM 作用域守卫。
pub(crate) struct StaComGuard {
    should_uninit: bool,
}

impl StaComGuard {
    pub(crate) fn init() -> Result<Self, String> {
        // SAFETY: 在当前线程初始化 STA COM，防止多线程套间污染。
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(format!("CoInitializeEx(STA) failed: {hr:?}"))
        }
    }
}

impl Drop for StaComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: 与 CoInitializeEx 成功配对。
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Win32FileDialogParams {
    pub is_save: bool,
    pub pick_folder: bool,
    pub allow_multi_select: bool,
    pub dereference_links: bool,
    pub dont_add_to_recent: bool,
    pub owner_hwnd: u64,
    pub title: Option<String>,
    pub initial_directory: Option<String>,
    pub default_file_name: Option<String>,
    pub default_extension: Option<String>,
    pub filters: Vec<(String, String)>,
    pub initial_filter_index: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Win32FileDialogOutcome {
    pub accepted: bool,
    pub cancelled: bool,
    pub selected_filter_index: u32,
    pub selected_paths: Vec<String>,
}

fn read_shell_item_fs_path(item: &IShellItem) -> Option<String> {
    // SAFETY: GetDisplayName 返回 CoTaskMemAlloc 分配的宽字符串，必须配对 CoTaskMemFree。
    let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH).ok()? };
    if raw.is_null() {
        return None;
    }
    let text = unsafe { raw.to_string().ok() };
    unsafe {
        CoTaskMemFree(Some(raw.0.cast()));
    }
    text.filter(|s| !s.is_empty())
}

fn configure_file_dialog_common(
    dialog: &IFileDialog,
    params: &Win32FileDialogParams,
    wide_filters: &mut Vec<(Vec<u16>, Vec<u16>)>,
) -> Result<(), String> {
    let mut opts = unsafe { dialog.GetOptions() }
        .map_err(|e| format!("IFileDialog::GetOptions failed: {e}"))?;
    opts |= FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR;
    if params.pick_folder {
        opts |= FOS_PICKFOLDERS;
    }
    if params.allow_multi_select && !params.is_save && !params.pick_folder {
        opts |= FOS_ALLOWMULTISELECT;
    }
    if !params.dereference_links {
        opts |= FOS_NODEREFERENCELINKS;
    }
    if params.dont_add_to_recent {
        opts |= FOS_DONTADDTORECENT;
    }
    unsafe { dialog.SetOptions(opts) }
        .map_err(|e| format!("IFileDialog::SetOptions failed: {e}"))?;

    if let Some(title) = params.title.as_deref().filter(|s| !s.is_empty()) {
        let w = to_wide_null(title);
        unsafe { dialog.SetTitle(PCWSTR(w.as_ptr())) }
            .map_err(|e| format!("IFileDialog::SetTitle failed: {e}"))?;
    }

    if let Some(name) = params.default_file_name.as_deref().filter(|s| !s.is_empty()) {
        let w = to_wide_null(name);
        unsafe { dialog.SetFileName(PCWSTR(w.as_ptr())) }
            .map_err(|e| format!("IFileDialog::SetFileName failed: {e}"))?;
    }

    if let Some(ext) = params.default_extension.as_deref().filter(|s| !s.is_empty()) {
        let clean_ext = ext.trim_start_matches('.');
        let w = to_wide_null(clean_ext);
        unsafe { dialog.SetDefaultExtension(PCWSTR(w.as_ptr())) }
            .map_err(|e| format!("IFileDialog::SetDefaultExtension failed: {e}"))?;
    }

    if let Some(dir) = params.initial_directory.as_deref().filter(|s| !s.is_empty()) {
        let w = to_wide_null(dir);
        if let Ok(folder_item) =
            unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) }
        {
            unsafe {
                let _ = dialog.SetFolder(&folder_item);
                let _ = dialog.SetDefaultFolder(&folder_item);
            }
        }
    }

    if !params.filters.is_empty() && !params.pick_folder {
        wide_filters.clear();
        wide_filters.reserve(params.filters.len());
        for (label, pat) in &params.filters {
            wide_filters.push((to_wide_null(label), to_wide_null(pat)));
        }
        let specs: Vec<COMDLG_FILTERSPEC> = wide_filters
            .iter()
            .map(|(l, p)| COMDLG_FILTERSPEC {
                pszName: PCWSTR(l.as_ptr()),
                pszSpec: PCWSTR(p.as_ptr()),
            })
            .collect();
        unsafe { dialog.SetFileTypes(&specs) }
            .map_err(|e| format!("IFileDialog::SetFileTypes failed: {e}"))?;
        let idx = params.initial_filter_index.max(1).min(specs.len() as u32);
        unsafe {
            let _ = dialog.SetFileTypeIndex(idx);
        }
    }

    Ok(())
}

/// 在已隔离 Worker 进程内执行真实 Win32 `IFileOpenDialog` / `IFileSaveDialog`。
pub(crate) fn run_win32_file_dialog(
    params: &Win32FileDialogParams,
) -> Result<Win32FileDialogOutcome, String> {
    let _com = StaComGuard::init()?;
    let owner = HWND(params.owner_hwnd as *mut core::ffi::c_void);
    let cancelled_hr = ERROR_CANCELLED.to_hresult();
    let mut wide_filters = Vec::new();

    if params.is_save {
        let dlg: IFileSaveDialog =
            unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(FileSaveDialog) failed: {e}"))?;
        let base: IFileDialog = windows::core::Interface::cast(&dlg)
            .map_err(|e| format!("cast IFileSaveDialog -> IFileDialog failed: {e}"))?;
        configure_file_dialog_common(&base, params, &mut wide_filters)?;

        match unsafe { base.Show(Some(owner)) } {
            Ok(()) => {}
            Err(e) if e.code() == cancelled_hr => {
                return Ok(Win32FileDialogOutcome {
                    accepted: false,
                    cancelled: true,
                    selected_filter_index: params.initial_filter_index.max(1),
                    selected_paths: Vec::new(),
                });
            }
            Err(e) => return Err(format!("IFileSaveDialog::Show failed: {e}")),
        }

        let item = unsafe { base.GetResult() }
            .map_err(|e| format!("IFileSaveDialog::GetResult failed: {e}"))?;
        let path = read_shell_item_fs_path(&item)
            .ok_or_else(|| "IFileSaveDialog returned non-filesystem item".to_string())?;
        let filter_idx = unsafe { base.GetFileTypeIndex().unwrap_or(1) };
        return Ok(Win32FileDialogOutcome {
            accepted: true,
            cancelled: false,
            selected_filter_index: filter_idx,
            selected_paths: vec![path],
        });
    }

    let dlg: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CoCreateInstance(FileOpenDialog) failed: {e}"))?;
    let base: IFileDialog = windows::core::Interface::cast(&dlg)
        .map_err(|e| format!("cast IFileOpenDialog -> IFileDialog failed: {e}"))?;
    configure_file_dialog_common(&base, params, &mut wide_filters)?;

    match unsafe { base.Show(Some(owner)) } {
        Ok(()) => {}
        Err(e) if e.code() == cancelled_hr => {
            return Ok(Win32FileDialogOutcome {
                accepted: false,
                cancelled: true,
                selected_filter_index: params.initial_filter_index.max(1),
                selected_paths: Vec::new(),
            });
        }
        Err(e) => return Err(format!("IFileOpenDialog::Show failed: {e}")),
    }

    let filter_idx = unsafe { base.GetFileTypeIndex().unwrap_or(1) };
    let mut selected_paths = Vec::new();
    if params.allow_multi_select && !params.pick_folder {
        let arr = unsafe { dlg.GetResults() }
            .map_err(|e| format!("IFileOpenDialog::GetResults failed: {e}"))?;
        let count = unsafe { arr.GetCount() }
            .map_err(|e| format!("IShellItemArray::GetCount failed: {e}"))?;
        for idx in 0..count {
            if let Ok(item) = unsafe { arr.GetItemAt(idx) }
                && let Some(p) = read_shell_item_fs_path(&item)
            {
                selected_paths.push(p);
            }
        }
    } else {
        let item = unsafe { base.GetResult() }
            .map_err(|e| format!("IFileOpenDialog::GetResult failed: {e}"))?;
        if let Some(p) = read_shell_item_fs_path(&item) {
            selected_paths.push(p);
        }
    }

    Ok(Win32FileDialogOutcome {
        accepted: !selected_paths.is_empty(),
        cancelled: selected_paths.is_empty(),
        selected_filter_index: filter_idx,
        selected_paths,
    })
}

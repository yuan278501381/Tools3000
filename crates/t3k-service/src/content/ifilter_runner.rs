//! `#540` 进程外短命隔离 COM IFilter 运行器（`Tools3000_Service.exe --ifilter-worker`）。
//!
//! 架构红线：
//! 1. **主服务进程硬禁止加载 `query.dll`**：`is_inside_ifilter_worker_process()` 在主进程恒为 `false`；
//! 2. **Job Object 沙箱**：`KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION | 256MiB` + `UILIMIT_ALL`；
//! 3. **最小句柄继承**：`PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 仅白名单传递 `stdin`/`stdout`/只读目标文件句柄；
//! 4. **降权令牌**：优先客户端模拟令牌转为 `CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)`，LocalSystem 绝不放开路径回退；
//! 5. **40B `T3IF` 请求帧 / 16B `T3OK` 响应帧**：100% 字节对齐既有协议；
//! 6. **毒丸熔断 + OLE2 纯内存优雅降级**：超时或异常崩溃立即登记 `SlowFileCircuitBreaker`。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED,
    GetLastError, GlobalFree, HANDLE, HANDLE_FLAG_INHERIT, HGLOBAL, STILL_ACTIVE,
    SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::Security::{
    CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx, SECURITY_ATTRIBUTES,
    SecurityImpersonation, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY,
    TokenPrimary,
};
use windows::Win32::Storage::FileSystem::{FILE_BEGIN, ReadFile, SetFilePointerEx, WriteFile};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_UILIMIT,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Pipes::{CreatePipe, PeekNamedPipe};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessAsUserW,
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, ExitProcess,
    GetCurrentProcess, GetCurrentThread, GetExitCodeProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken, OpenThreadToken,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, ResumeThread, STARTF_USESHOWWINDOW,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{Interface, PCSTR, PCWSTR, PWSTR};

use crate::cli::CLI_FLAG_IFILTER_WORKER;
use crate::content::policy::SlowFileCircuitBreaker;
use crate::ipc::auth::{ScopedRevertToSelfGuard, is_current_process_local_system};
use crate::win_utils::{OwnedHandle, monotonic_tick_ms, to_wide_null};

pub const DEFAULT_IFILTER_WORKER_TIMEOUT_MS: u32 = 900;
pub const MIN_IFILTER_WORKER_TIMEOUT_MS: u32 = 150;
pub const MAX_IFILTER_WORKER_TIMEOUT_MS: u32 = 3_000;
pub const IFILTER_WORKER_MEMORY_LIMIT_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_IFILTER_WORKER_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_IFILTER_WORKER_CONCURRENCY: usize = 2;
pub const MAX_REQUEST_PATH_UTF8_BYTES: usize = 65_536;
pub const MAX_REQUEST_EXT_UTF8_BYTES: usize = 64;
pub const IFILTER_WORKER_POLL_SLICE_MS: u32 = 15;
pub const IFILTER_WORKER_EXIT_GRACE_MS: u32 = 50;
pub const IFILTER_WORKER_TERMINATE_WAIT_MS: u32 = 200;

pub const IFILTER_PROTOCOL_MAGIC_REQ: u32 = 0x5433_4946; // "T3IF"
pub const IFILTER_PROTOCOL_MAGIC_RESP: u32 = 0x5433_4F4B; // "T3OK"
pub const IFILTER_PROTOCOL_VERSION: u32 = 1;

pub const IFILTER_FLAG_ALLOW_PATH_FALLBACK: u32 = 1 << 0;

pub const IFILTER_STATUS_OK: u32 = 0;
pub const IFILTER_STATUS_NO_TEXT: u32 = 1;
pub const IFILTER_STATUS_ERROR: u32 = 2;

pub const IFILTER_TIMEOUT_EXIT_CODE: u32 = 0xE000_3001;
pub const IFILTER_CANCEL_EXIT_CODE: u32 = 0xE000_3002;

/// 40 字节 `T3IF` Worker 请求头（严格与 C++ `#pragma pack(1) IFilterWorkerRequestHeader` 同构）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IFilterWorkerRequestHeader {
    pub magic: u32,
    pub version: u32,
    pub inherited_file_handle_value: u64,
    pub file_size_bytes: u64,
    pub timeout_ms: u32,
    pub flags: u32,
    pub path_utf8_bytes: u32,
    pub ext_utf8_bytes: u32,
}

impl IFilterWorkerRequestHeader {
    pub const WIRE_BYTES: usize = 40;

    pub fn to_le_bytes(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..4].copy_from_slice(&self.magic.to_le_bytes());
        b[4..8].copy_from_slice(&self.version.to_le_bytes());
        b[8..16].copy_from_slice(&self.inherited_file_handle_value.to_le_bytes());
        b[16..24].copy_from_slice(&self.file_size_bytes.to_le_bytes());
        b[24..28].copy_from_slice(&self.timeout_ms.to_le_bytes());
        b[28..32].copy_from_slice(&self.flags.to_le_bytes());
        b[32..36].copy_from_slice(&self.path_utf8_bytes.to_le_bytes());
        b[36..40].copy_from_slice(&self.ext_utf8_bytes.to_le_bytes());
        b
    }

    pub fn from_le_bytes(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            magic: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            version: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            inherited_file_handle_value: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            file_size_bytes: u64::from_le_bytes(b[16..24].try_into().unwrap()),
            timeout_ms: u32::from_le_bytes(b[24..28].try_into().unwrap()),
            flags: u32::from_le_bytes(b[28..32].try_into().unwrap()),
            path_utf8_bytes: u32::from_le_bytes(b[32..36].try_into().unwrap()),
            ext_utf8_bytes: u32::from_le_bytes(b[36..40].try_into().unwrap()),
        }
    }
}

/// 16 字节 `T3OK` Worker 响应头（严格与 C++ `IFilterWorkerResponseHeader` 同构）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IFilterWorkerResponseHeader {
    pub magic: u32,
    pub version: u32,
    pub status: u32,
    pub text_utf8_bytes: u32,
}

impl IFilterWorkerResponseHeader {
    pub const WIRE_BYTES: usize = 16;

    pub fn to_le_bytes(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..4].copy_from_slice(&self.magic.to_le_bytes());
        b[4..8].copy_from_slice(&self.version.to_le_bytes());
        b[8..12].copy_from_slice(&self.status.to_le_bytes());
        b[12..16].copy_from_slice(&self.text_utf8_bytes.to_le_bytes());
        b
    }

    pub fn from_le_bytes(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            magic: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            version: u32::from_le_bytes(b[4..8].try_into().unwrap()),
            status: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            text_utf8_bytes: u32::from_le_bytes(b[12..16].try_into().unwrap()),
        }
    }
}

/// 完整请求帧编码（40B 头 + UTF-8 path + UTF-8 ext）。
pub fn encode_worker_request_frame(
    inherited_handle: u64,
    file_size_bytes: u64,
    timeout_ms: u32,
    allow_path_fallback: bool,
    path_utf8: &str,
    ext_utf8: &str,
) -> Vec<u8> {
    let p_bytes = &path_utf8.as_bytes()[..path_utf8.len().min(MAX_REQUEST_PATH_UTF8_BYTES)];
    let e_bytes = &ext_utf8.as_bytes()[..ext_utf8.len().min(MAX_REQUEST_EXT_UTF8_BYTES)];
    let hdr = IFilterWorkerRequestHeader {
        magic: IFILTER_PROTOCOL_MAGIC_REQ,
        version: IFILTER_PROTOCOL_VERSION,
        inherited_file_handle_value: inherited_handle,
        file_size_bytes,
        timeout_ms,
        flags: if allow_path_fallback {
            IFILTER_FLAG_ALLOW_PATH_FALLBACK
        } else {
            0
        },
        path_utf8_bytes: p_bytes.len() as u32,
        ext_utf8_bytes: e_bytes.len() as u32,
    };
    let mut out = Vec::with_capacity(40 + p_bytes.len() + e_bytes.len());
    out.extend_from_slice(&hdr.to_le_bytes());
    out.extend_from_slice(p_bytes);
    out.extend_from_slice(e_bytes);
    out
}

/// 完整响应帧编码（16B 头 + UTF-8 提取文本）。
pub fn encode_worker_response_frame(status: u32, text_utf8: &str) -> Vec<u8> {
    let mut bytes = text_utf8.as_bytes();
    if bytes.len() > MAX_IFILTER_WORKER_RESPONSE_BYTES {
        let mut cut = MAX_IFILTER_WORKER_RESPONSE_BYTES;
        while cut > 0 && !text_utf8.is_char_boundary(cut) {
            cut -= 1;
        }
        bytes = &bytes[..cut];
    }
    let hdr = IFilterWorkerResponseHeader {
        magic: IFILTER_PROTOCOL_MAGIC_RESP,
        version: IFILTER_PROTOCOL_VERSION,
        status,
        text_utf8_bytes: bytes.len() as u32,
    };
    let mut out = Vec::with_capacity(16 + bytes.len());
    out.extend_from_slice(&hdr.to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

/// 解析 16B `T3OK` 响应帧。
pub fn parse_worker_response_frame(raw: &[u8]) -> Option<(u32, String)> {
    if raw.len() < IFilterWorkerResponseHeader::WIRE_BYTES {
        return None;
    }
    let hdr_bytes: [u8; 16] = raw[0..16].try_into().ok()?;
    let hdr = IFilterWorkerResponseHeader::from_le_bytes(&hdr_bytes);
    if hdr.magic != IFILTER_PROTOCOL_MAGIC_RESP || hdr.version != IFILTER_PROTOCOL_VERSION {
        return None;
    }
    let text_len = hdr.text_utf8_bytes as usize;
    if text_len > MAX_IFILTER_WORKER_RESPONSE_BYTES || raw.len() < 16 + text_len {
        return None;
    }
    let text = if hdr.status == IFILTER_STATUS_OK && text_len > 0 {
        String::from_utf8_lossy(&raw[16..16 + text_len]).into_owned()
    } else {
        String::new()
    };
    Some((hdr.status, text))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutOfProcessIFilterOutcome {
    ExtractedOk,
    NoText,
    Cancelled,
    TimedOut,
    WorkerCrashed,
    WorkerUnavailable,
    IoOrProtocolError,
}

#[derive(Debug, Clone)]
pub struct OutOfProcessIFilterResult {
    pub outcome: OutOfProcessIFilterOutcome,
    pub exit_code: u32,
    pub elapsed_ms: u64,
    pub circuit_breaker_tripped: bool,
    pub extracted_text: String,
}

impl Default for OutOfProcessIFilterResult {
    fn default() -> Self {
        Self {
            outcome: OutOfProcessIFilterOutcome::NoText,
            exit_code: 0,
            elapsed_ms: 0,
            circuit_breaker_tripped: false,
            extracted_text: String::new(),
        }
    }
}

static INSIDE_IFILTER_WORKER: AtomicBool = AtomicBool::new(false);

/// 主服务进程恒返回 `false`；仅 `--ifilter-worker` 短命子进程返回 `true`。
pub fn is_inside_ifilter_worker_process() -> bool {
    INSIDE_IFILTER_WORKER.load(Ordering::Acquire)
}

pub const fn is_abnormal_worker_exit_code(exit_code: u32) -> bool {
    exit_code != 0 && exit_code != STILL_ACTIVE.0 as u32
}

struct WorkerGate {
    active: Mutex<usize>,
    cv: Condvar,
}

static WORKER_GATE: std::sync::OnceLock<WorkerGate> = std::sync::OnceLock::new();

fn worker_gate() -> &'static WorkerGate {
    WORKER_GATE.get_or_init(|| WorkerGate {
        active: Mutex::new(0),
        cv: Condvar::new(),
    })
}

struct WorkerGateLease;
impl Drop for WorkerGateLease {
    fn drop(&mut self) {
        let g = worker_gate();
        let mut active = g.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active > 0 {
            *active -= 1;
        }
        g.cv.notify_one();
    }
}

fn acquire_worker_slot<F>(is_cancelled: &F, deadline_tick: u64) -> Option<WorkerGateLease>
where
    F: Fn() -> bool,
{
    let g = worker_gate();
    let mut active = g.active.lock().unwrap_or_else(|e| e.into_inner());
    while *active >= MAX_IFILTER_WORKER_CONCURRENCY {
        if is_cancelled() {
            return None;
        }
        let now = monotonic_tick_ms();
        if now >= deadline_tick {
            return None;
        }
        let slice = (deadline_tick - now).min(IFILTER_WORKER_POLL_SLICE_MS as u64);
        let (guard, _) = g
            .cv
            .wait_timeout(active, Duration::from_millis(slice))
            .unwrap_or_else(|e| e.into_inner());
        active = guard;
    }
    *active += 1;
    Some(WorkerGateLease)
}

fn resolve_worker_exe_path() -> Option<PathBuf> {
    let self_exe = std::env::current_exe().ok()?;
    if self_exe
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Tools3000_Service.exe"))
    {
        return Some(self_exe);
    }
    let sibling = self_exe.parent()?.join("Tools3000_Service.exe");
    if sibling.is_file() {
        Some(sibling)
    } else {
        None
    }
}

/// 返回 `--ifilter-worker` 必须启用的 Win32 Job Object 安全限制掩码（含 256MiB 内存上限）。
pub const fn ifilter_sandbox_required_job_flags() -> u32 {
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.0
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION.0
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY.0
}

/// 校验 `--ifilter-worker` Job Object 的 256MiB 内存配额与崩溃自毁标志已真实生效。
pub fn verify_job_sandbox_limits(job_handle: HANDLE) -> Result<usize, String> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let mut ret_len = 0u32;
    unsafe {
        QueryInformationJobObject(
            Some(job_handle),
            JobObjectExtendedLimitInformation,
            (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            Some(&mut ret_len),
        )
    }
    .map_err(|e| format!("QueryInformationJobObject failed: {e}"))?;

    let flags = info.BasicLimitInformation.LimitFlags.0;
    let required = ifilter_sandbox_required_job_flags();
    if (flags & required) != required {
        return Err(format!(
            "Job Object flags 0x{flags:08X} missing required 0x{required:08X}"
        ));
    }
    if info.ProcessMemoryLimit != IFILTER_WORKER_MEMORY_LIMIT_BYTES {
        return Err(format!(
            "Job Object memory limit {} != expected {}",
            info.ProcessMemoryLimit, IFILTER_WORKER_MEMORY_LIMIT_BYTES
        ));
    }
    Ok(info.ProcessMemoryLimit)
}

/// 创建并校验 `--ifilter-worker` 256MiB + UILIMIT_ALL Win32 Job Object 沙箱。
pub fn create_sandboxed_ifilter_job() -> Option<OwnedHandle> {
    // SAFETY: 匿名 Job Object 创建与配额配置均使用有效栈结构体。
    let h_job = unsafe { CreateJobObjectW(None, PCWSTR::null()).ok()? };
    let owned = OwnedHandle::new(h_job)?;

    let mut ext = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    ext.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    ext.ProcessMemoryLimit = IFILTER_WORKER_MEMORY_LIMIT_BYTES;

    let set_ok = unsafe {
        SetInformationJobObject(
            owned.raw(),
            JobObjectExtendedLimitInformation,
            (&ext as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set_ok.is_err() {
        return None;
    }

    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT(0x0000_01FF),
    };
    unsafe {
        SetInformationJobObject(
            owned.raw(),
            JobObjectBasicUIRestrictions,
            (&ui as *const JOBOBJECT_BASIC_UI_RESTRICTIONS).cast(),
            std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
        )
        .ok()?;
    }
    Some(owned)
}

fn create_sandboxed_job() -> Option<OwnedHandle> {
    create_sandboxed_ifilter_job()
}

fn write_all_win_handle(h: HANDLE, data: &[u8]) -> bool {
    let mut off = 0usize;
    while off < data.len() {
        let chunk = (data.len() - off).min(65_536);
        let mut written = 0u32;
        let ok = unsafe { WriteFile(h, Some(&data[off..off + chunk]), Some(&mut written), None) };
        if ok.is_err() || written == 0 {
            return false;
        }
        off += written as usize;
    }
    true
}

fn drain_pipe_nonblocking(h: HANDLE, out: &mut Vec<u8>, max_bytes: usize, overflowed: &mut bool) {
    let mut chunk = [0u8; 16_384];
    loop {
        let mut avail = 0u32;
        let peek_ok = unsafe { PeekNamedPipe(h, None, 0, None, Some(&mut avail), None) };
        if peek_ok.is_err() || avail == 0 {
            break;
        }
        let want = (avail as usize).min(chunk.len());
        let mut got = 0u32;
        let read_ok = unsafe { ReadFile(h, Some(&mut chunk[..want]), Some(&mut got), None) };
        if read_ok.is_err() || got == 0 {
            break;
        }
        let n = got as usize;
        if out.len() + n <= max_bytes {
            out.extend_from_slice(&chunk[..n]);
        } else {
            *overflowed = true;
        }
    }
}

/// 在独立短命沙箱子进程（Job Object + 句柄白名单 + 降权令牌）中执行 COM IFilter 提取。
#[allow(clippy::too_many_arguments)]
pub fn run_out_of_process_ifilter_extraction<F>(
    pinned_read_file: HANDLE,
    file_hint_path: &str,
    lower_ext: &str,
    file_size: u64,
    last_write_time: u64,
    breaker: &SlowFileCircuitBreaker,
    is_cancelled: F,
    timeout_ms: u32,
) -> OutOfProcessIFilterResult
where
    F: Fn() -> bool,
{
    let mut result = OutOfProcessIFilterResult::default();
    let start = Instant::now();

    if is_cancelled() {
        result.outcome = OutOfProcessIFilterOutcome::Cancelled;
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return result;
    }

    let clamped_timeout = timeout_ms.clamp(MIN_IFILTER_WORKER_TIMEOUT_MS, MAX_IFILTER_WORKER_TIMEOUT_MS);
    let hard_deadline = monotonic_tick_ms().saturating_add(clamped_timeout as u64);

    let Some(worker_exe) = resolve_worker_exe_path() else {
        result.outcome = OutOfProcessIFilterOutcome::WorkerUnavailable;
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return result;
    };

    let Some(_slot) = acquire_worker_slot(&is_cancelled, hard_deadline) else {
        result.outcome = if is_cancelled() {
            OutOfProcessIFilterOutcome::Cancelled
        } else {
            OutOfProcessIFilterOutcome::TimedOut
        };
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return result;
    };

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: core::ptr::null_mut(),
        bInheritHandle: true.into(),
    };

    let mut raw_in_r = HANDLE::default();
    let mut raw_in_w = HANDLE::default();
    let mut raw_out_r = HANDLE::default();
    let mut raw_out_w = HANDLE::default();

    unsafe {
        if CreatePipe(&mut raw_in_r, &mut raw_in_w, Some(&sa), 0).is_err()
            || CreatePipe(&mut raw_out_r, &mut raw_out_w, Some(&sa), 0).is_err()
        {
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
        let _ = SetHandleInformation(raw_in_w, HANDLE_FLAG_INHERIT.0, Default::default());
        let _ = SetHandleInformation(raw_out_r, HANDLE_FLAG_INHERIT.0, Default::default());
    }

    let stdin_read = OwnedHandle::new(raw_in_r);
    let stdin_write = OwnedHandle::new(raw_in_w);
    let stdout_read = OwnedHandle::new(raw_out_r);
    let stdout_write = OwnedHandle::new(raw_out_w);

    let (Some(stdin_read), Some(stdin_write), Some(stdout_read), Some(stdout_write)) =
        (stdin_read, stdin_write, stdout_read, stdout_write)
    else {
        result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return result;
    };

    let mut child_file: Option<OwnedHandle> = None;
    if !pinned_read_file.is_invalid() && !pinned_read_file.0.is_null() {
        let mut dup = HANDLE::default();
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                pinned_read_file,
                GetCurrentProcess(),
                &mut dup,
                0,
                true,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok.is_ok() {
            child_file = OwnedHandle::new(dup);
        }
    }

    let Some(job) = create_sandboxed_job() else {
        result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return result;
    };

    let mut inherit_list = vec![stdin_read.raw(), stdout_write.raw()];
    if let Some(ref cf) = child_file {
        inherit_list.push(cf.raw());
    }

    let Some((child_proc, child_thread, allow_path_fallback)) =
        spawn_isolated_worker(&worker_exe, stdin_read.raw(), stdout_write.raw(), &mut inherit_list)
    else {
        result.outcome = OutOfProcessIFilterOutcome::WorkerUnavailable;
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        return result;
    };

    unsafe {
        if AssignProcessToJobObject(job.raw(), child_proc.raw()).is_err() {
            let _ = TerminateProcess(child_proc.raw(), IFILTER_TIMEOUT_EXIT_CODE);
            let _ = WaitForSingleObject(child_proc.raw(), IFILTER_WORKER_TERMINATE_WAIT_MS);
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
            result.elapsed_ms = start.elapsed().as_millis() as u64;
            return result;
        }
    }

    let inherited_val = child_file
        .as_ref()
        .map(|h| h.raw().0 as usize as u64)
        .unwrap_or(0);

    unsafe {
        let _ = ResumeThread(child_thread.raw());
    }
    drop(child_thread);
    drop(stdin_read);
    drop(stdout_write);
    drop(child_file);

    let req_frame = encode_worker_request_frame(
        inherited_val,
        file_size,
        clamped_timeout,
        allow_path_fallback,
        file_hint_path,
        lower_ext,
    );
    let _ = write_all_win_handle(stdin_write.raw(), &req_frame);
    drop(stdin_write);

    let mut response_bytes = Vec::with_capacity(4096);
    let mut overflowed = false;
    let mut cancelled = false;
    let mut timed_out = false;
    let max_resp = IFilterWorkerResponseHeader::WIRE_BYTES + MAX_IFILTER_WORKER_RESPONSE_BYTES;

    loop {
        drain_pipe_nonblocking(stdout_read.raw(), &mut response_bytes, max_resp, &mut overflowed);
        let mut avail = 0u32;
        let peek_ok = unsafe { PeekNamedPipe(stdout_read.raw(), None, 0, None, Some(&mut avail), None) };
        if peek_ok.is_err() {
            let err = unsafe { GetLastError() };
            if err == ERROR_BROKEN_PIPE || err == ERROR_PIPE_NOT_CONNECTED {
                break;
            }
            break;
        }
        if avail > 0 {
            continue;
        }
        if is_cancelled() {
            cancelled = true;
            break;
        }
        if monotonic_tick_ms() >= hard_deadline {
            timed_out = true;
            break;
        }
        let w = unsafe { WaitForSingleObject(child_proc.raw(), IFILTER_WORKER_POLL_SLICE_MS) };
        if w == WAIT_OBJECT_0 {
            drain_pipe_nonblocking(stdout_read.raw(), &mut response_bytes, max_resp, &mut overflowed);
            break;
        }
    }

    if cancelled || timed_out {
        let code = if cancelled {
            IFILTER_CANCEL_EXIT_CODE
        } else {
            IFILTER_TIMEOUT_EXIT_CODE
        };
        unsafe {
            let _ = TerminateJobObject(job.raw(), code);
            let _ = WaitForSingleObject(child_proc.raw(), IFILTER_WORKER_TERMINATE_WAIT_MS);
        }
        result.exit_code = code;
        result.elapsed_ms = start.elapsed().as_millis() as u64;
        result.outcome = if cancelled {
            OutOfProcessIFilterOutcome::Cancelled
        } else {
            breaker.record_slow_file(
                file_hint_path,
                file_size,
                last_write_time,
                result.elapsed_ms,
                monotonic_tick_ms(),
            );
            result.circuit_breaker_tripped = true;
            OutOfProcessIFilterOutcome::TimedOut
        };
        return result;
    }

    unsafe {
        if WaitForSingleObject(child_proc.raw(), IFILTER_WORKER_EXIT_GRACE_MS) != WAIT_OBJECT_0 {
            let _ = TerminateJobObject(job.raw(), 0);
            let _ = WaitForSingleObject(child_proc.raw(), IFILTER_WORKER_TERMINATE_WAIT_MS);
        }
        let mut raw_exit = 0u32;
        if GetExitCodeProcess(child_proc.raw(), &mut raw_exit).is_ok() {
            result.exit_code = raw_exit;
        }
    }
    result.elapsed_ms = start.elapsed().as_millis() as u64;

    if !overflowed
        && let Some((status, text)) = parse_worker_response_frame(&response_bytes)
        && status == IFILTER_STATUS_OK
        && !text.is_empty()
    {
        result.extracted_text = text;
        result.outcome = OutOfProcessIFilterOutcome::ExtractedOk;
        return result;
    }

    if is_abnormal_worker_exit_code(result.exit_code) {
        result.outcome = OutOfProcessIFilterOutcome::WorkerCrashed;
        breaker.record_slow_file(
            file_hint_path,
            file_size,
            last_write_time,
            result.elapsed_ms,
            monotonic_tick_ms(),
        );
        result.circuit_breaker_tripped = true;
        return result;
    }

    result.outcome = OutOfProcessIFilterOutcome::NoText;
    result
}

fn spawn_isolated_worker(
    worker_exe: &Path,
    stdin_read: HANDLE,
    stdout_write: HANDLE,
    inherit_handles: &mut [HANDLE],
) -> Option<(OwnedHandle, OwnedHandle, bool)> {
    let mut attr_size: usize = 0;
    unsafe {
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut attr_size);
    }
    if attr_size == 0 {
        return None;
    }
    let mut attr_storage = vec![0u64; attr_size.div_ceil(8)];
    let attr_list = LPPROC_THREAD_ATTRIBUTE_LIST(attr_storage.as_mut_ptr().cast());
    unsafe {
        InitializeProcThreadAttributeList(Some(attr_list), 1, None, &mut attr_size).ok()?;
    }

    struct AttrListGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
    impl Drop for AttrListGuard {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.0);
            }
        }
    }
    let _attr_guard = AttrListGuard(attr_list);

    unsafe {
        UpdateProcThreadAttribute(
            attr_list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(inherit_handles.as_mut_ptr().cast()),
            std::mem::size_of_val(inherit_handles),
            None,
            None,
        )
        .ok()?;
    }

    let mut si_ex = STARTUPINFOEXW::default();
    si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    si_ex.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si_ex.StartupInfo.wShowWindow = SW_HIDE.0 as u16;
    si_ex.StartupInfo.hStdInput = stdin_read;
    si_ex.StartupInfo.hStdOutput = stdout_write;
    si_ex.lpAttributeList = attr_list;

    let exe_str = worker_exe.to_string_lossy().into_owned();
    let wide_exe = to_wide_null(&exe_str);
    let cmd_str = format!("\"{exe_str}\" {CLI_FLAG_IFILTER_WORKER}");
    let work_dir = worker_exe
        .parent()
        .map(|p| to_wide_null(&p.to_string_lossy()));

    let invoke = |token: Option<HANDLE>, breakaway: bool| -> Option<(OwnedHandle, OwnedHandle)> {
        let mut flags = CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT;
        if breakaway {
            flags |= CREATE_BREAKAWAY_FROM_JOB;
        }
        let mut wide_cmd = to_wide_null(&cmd_str);
        let mut pi = PROCESS_INFORMATION::default();
        let wd_ptr = work_dir
            .as_ref()
            .map(|w| PCWSTR(w.as_ptr()))
            .unwrap_or(PCWSTR::null());

        let ok = unsafe {
            if let Some(tok) = token {
                CreateProcessAsUserW(
                    Some(tok),
                    PCWSTR(wide_exe.as_ptr()),
                    Some(PWSTR(wide_cmd.as_mut_ptr())),
                    None,
                    None,
                    true,
                    flags,
                    None,
                    wd_ptr,
                    &si_ex.StartupInfo,
                    &mut pi,
                )
            } else {
                CreateProcessW(
                    PCWSTR(wide_exe.as_ptr()),
                    Some(PWSTR(wide_cmd.as_mut_ptr())),
                    None,
                    None,
                    true,
                    flags,
                    None,
                    wd_ptr,
                    &si_ex.StartupInfo,
                    &mut pi,
                )
            }
        };
        if ok.is_err() {
            return None;
        }
        Some((OwnedHandle::new(pi.hProcess)?, OwnedHandle::new(pi.hThread)?))
    };

    let try_launch = |tok: Option<HANDLE>| invoke(tok, true).or_else(|| invoke(tok, false));

    let open_thread_restricted = || -> Option<(OwnedHandle, OwnedHandle)> {
        let mut raw_thread_tok = HANDLE::default();
        if unsafe {
            OpenThreadToken(
                GetCurrentThread(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_IMPERSONATE,
                true,
                &mut raw_thread_tok,
            )
            .is_err()
        } {
            return None;
        }
        let thread_tok = OwnedHandle::new(raw_thread_tok)?;
        let mut raw_primary = HANDLE::default();
        if unsafe {
            DuplicateTokenEx(
                thread_tok.raw(),
                windows::Win32::Security::TOKEN_ACCESS_MASK(0x0200_0000), // MAXIMUM_ALLOWED
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut raw_primary,
            )
            .is_err()
        } {
            return None;
        }
        let primary = OwnedHandle::new(raw_primary)?;
        let mut raw_restricted = HANDLE::default();
        unsafe {
            CreateRestrictedToken(
                primary.raw(),
                DISABLE_MAX_PRIVILEGE,
                None,
                None,
                None,
                &mut raw_restricted,
            )
            .ok()?;
        }
        let restricted = OwnedHandle::new(raw_restricted)?;
        Some((thread_tok, restricted))
    };

    let open_process_restricted = || -> Option<OwnedHandle> {
        let mut raw_proc_tok = HANDLE::default();
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
                &mut raw_proc_tok,
            )
            .is_err()
        } {
            return None;
        }
        let proc_tok = OwnedHandle::new(raw_proc_tok)?;
        let mut raw_restricted = HANDLE::default();
        unsafe {
            CreateRestrictedToken(
                proc_tok.raw(),
                DISABLE_MAX_PRIVILEGE,
                None,
                None,
                None,
                &mut raw_restricted,
            )
            .ok()?;
        }
        OwnedHandle::new(raw_restricted)
    };

    launch_worker_with_policy(
        is_current_process_local_system(),
        open_thread_restricted,
        open_process_restricted,
        try_launch,
    )
}

fn launch_worker_with_policy<FOpenThread, FOpenProcessRestricted, FLaunch>(
    is_local_system: bool,
    open_thread_restricted: FOpenThread,
    open_process_restricted: FOpenProcessRestricted,
    mut try_launch: FLaunch,
) -> Option<(OwnedHandle, OwnedHandle, bool)>
where
    FOpenThread: FnOnce() -> Option<(OwnedHandle, OwnedHandle)>,
    FOpenProcessRestricted: FnOnce() -> Option<OwnedHandle>,
    FLaunch: FnMut(Option<HANDLE>) -> Option<(OwnedHandle, OwnedHandle)>,
{
    // 路径 1：优先使用当前客户端模拟令牌转换为降权受限主令牌启动 Worker（绝不回退未降权主令牌）
    if let Some((thread_tok, restricted)) = open_thread_restricted() {
        let _revert = ScopedRevertToSelfGuard::new(thread_tok.raw());
        if let Some((hp, ht)) = try_launch(Some(restricted.raw())) {
            return Some((hp, ht, true));
        }
    }

    // 路径 2：LocalSystem 安全边界必须使用降权受限令牌启动且关闭路径回退；
    // 若获取或拉起降权令牌失败，强制 Fail-Closed 拒绝派生（严禁回退完整 NT AUTHORITY\SYSTEM）。
    if is_local_system {
        if let Some(restricted) = open_process_restricted()
            && let Some((hp, ht)) = try_launch(Some(restricted.raw()))
        {
            return Some((hp, ht, false));
        }
        return None;
    }

    // 路径 3：非 SYSTEM 同用户便携模式
    try_launch(None).map(|(hp, ht)| (hp, ht, true))
}

/// 纯内存 OLE2 二进制文本提取优雅降级（当 Worker 不可用或系统未安装 IFilter 时扫描 UTF-16LE / ASCII 可读串）。
pub fn extract_ole2_binary_text_fallback(data: &[u8], max_chars: usize) -> String {
    if data.is_empty() || max_chars == 0 {
        return String::new();
    }
    let scan_len = data.len().min(4 * 1024 * 1024);
    let mut out = String::new();

    // 扫描连续 UTF-16LE 可读片段（至少 4 个字符，覆盖 Word/WPS/PPT/Excel BIFF8 文本流）
    let mut i = 0usize;
    let mut utf16_run: Vec<u16> = Vec::with_capacity(64);
    while i + 1 < scan_len && out.len() < max_chars {
        let unit = u16::from_le_bytes([data[i], data[i + 1]]);
        let printable = (0x0020..=0x007E).contains(&unit)
            || (0x4E00..=0x9FFF).contains(&unit)
            || (0x3000..=0x303F).contains(&unit)
            || (0xFF00..=0xFFEF).contains(&unit)
            || unit == 0x0009;
        if printable {
            utf16_run.push(unit);
            i += 2;
        } else {
            if utf16_run.len() >= 4 {
                let s = String::from_utf16_lossy(&utf16_run);
                let trimmed = s.trim();
                if trimmed.len() >= 4 {
                    out.push_str(trimmed);
                    out.push('\n');
                }
            }
            utf16_run.clear();
            i += 2;
        }
    }
    if utf16_run.len() >= 4 && out.len() < max_chars {
        let s = String::from_utf16_lossy(&utf16_run);
        let trimmed = s.trim();
        if trimmed.len() >= 4 {
            out.push_str(trimmed);
            out.push('\n');
        }
    }
    out
}

/// `Tools3000_Service.exe --ifilter-worker` 极简短命子进程入口：
/// 绝不初始化日志/锁/SCM/MFT/管道；禁用崩溃弹窗 -> 读 stdin 40B `T3IF` 帧 ->
/// STA COM 提取（含 OLE2 优雅降级）-> 写 stdout 16B `T3OK` 响应帧 -> `ExitProcess(0)`。
pub fn run_ifilter_worker_entry() -> ! {
    // 禁用系统崩溃/WerFault 弹窗，保障毒丸 COM IFilter 秒死不挂起
    unsafe {
        let _ = SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
    INSIDE_IFILTER_WORKER.store(true, Ordering::Release);

    let code = run_worker_body();
    INSIDE_IFILTER_WORKER.store(false, Ordering::Release);
    unsafe {
        ExitProcess(code);
    }
}

fn run_worker_body() -> u32 {
    let mut stdin = std::io::stdin().lock();
    let mut hdr_buf = [0u8; IFilterWorkerRequestHeader::WIRE_BYTES];
    if stdin.read_exact(&mut hdr_buf).is_err() {
        return 2;
    }
    let req = IFilterWorkerRequestHeader::from_le_bytes(&hdr_buf);
    if req.magic != IFILTER_PROTOCOL_MAGIC_REQ
        || req.version != IFILTER_PROTOCOL_VERSION
        || (req.path_utf8_bytes as usize) > MAX_REQUEST_PATH_UTF8_BYTES
        || (req.ext_utf8_bytes as usize) > MAX_REQUEST_EXT_UTF8_BYTES
    {
        return 2;
    }

    let mut path_buf = vec![0u8; req.path_utf8_bytes as usize];
    if !path_buf.is_empty() && stdin.read_exact(&mut path_buf).is_err() {
        return 2;
    }
    let mut ext_buf = vec![0u8; req.ext_utf8_bytes as usize];
    if !ext_buf.is_empty() && stdin.read_exact(&mut ext_buf).is_err() {
        return 2;
    }

    let path_str = String::from_utf8_lossy(&path_buf).into_owned();
    let inherited_handle = HANDLE(req.inherited_file_handle_value as usize as *mut core::ffi::c_void);
    let owned_file = OwnedHandle::new(inherited_handle);

    // STA COM 单次初始化（仅在 Worker 子进程内动态探测 query.dll，主服务进程绝不加载）
    let co_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok() };

    let effective_timeout_ms = if req.timeout_ms > 0 {
        req.timeout_ms
            .clamp(MIN_IFILTER_WORKER_TIMEOUT_MS, MAX_IFILTER_WORKER_TIMEOUT_MS)
    } else {
        DEFAULT_IFILTER_WORKER_TIMEOUT_MS
    };
    let deadline_tick = monotonic_tick_ms().saturating_add(effective_timeout_ms as u64);

    // 预先通过已继承的只读文件句柄读取内存流载荷（上限 64MiB，避免重开文件系统路径，
    // 同步服务于 BindIFilterFromStream 主路径及 OLE2 二进制降级兜底）
    const MAX_IFILTER_STREAM_BYTES: usize = 64 * 1024 * 1024;
    let mut raw_bytes: Vec<u8> = Vec::new();
    if let Some(ref file_h) = owned_file {
        unsafe {
            let _ = SetFilePointerEx(file_h.raw(), 0, None, FILE_BEGIN);
        }
        let target_limit = if req.file_size_bytes > 0 {
            req.file_size_bytes.min(MAX_IFILTER_STREAM_BYTES as u64) as usize
        } else {
            8 * 1024 * 1024
        };
        raw_bytes.reserve(target_limit.min(1024 * 1024));
        let mut buf = [0u8; 65_536];
        while raw_bytes.len() < target_limit && monotonic_tick_ms() < deadline_tick {
            let mut got = 0u32;
            let ok = unsafe { ReadFile(file_h.raw(), Some(&mut buf), Some(&mut got), None) };
            if ok.is_err() || got == 0 {
                break;
            }
            let take = (got as usize).min(target_limit - raw_bytes.len());
            raw_bytes.extend_from_slice(&buf[..take]);
        }
    }

    let mut extracted_text = String::new();
    let allow_path = (req.flags & IFILTER_FLAG_ALLOW_PATH_FALLBACK) != 0;

    // 路径 1（主路径）：优先基于继承句柄读取的内存流 (CreateStreamOnHGlobal) 调 BindIFilterFromStream，
    // 不依赖文件系统路径权限（LocalSystem 降权受限令牌且 allow_path_fallback=false 场景仍可用）。
    if !raw_bytes.is_empty()
        && monotonic_tick_ms() < deadline_tick
        && let Some(stream_text) =
            try_bind_ifilter_from_stream_in_worker_only(&raw_bytes, deadline_tick)
    {
        extracted_text = stream_text;
    }

    // 路径 2（回退路径）：BindIFilterFromStream 失败且 allow_path_fallback 允许时回退 LoadIFilter
    if extracted_text.is_empty()
        && allow_path
        && !path_str.is_empty()
        && monotonic_tick_ms() < deadline_tick
        && let Some(com_text) = try_load_ifilter_in_worker_only(&path_str, deadline_tick)
    {
        extracted_text = com_text;
    }

    // 路径 3（优雅降级）：COM IFilter 无结果时，复用继承句柄字节执行纯内存 OLE2 扫描兜底
    if extracted_text.is_empty() && !raw_bytes.is_empty() {
        extracted_text = extract_ole2_binary_text_fallback(&raw_bytes, 1_048_576);
    }

    drop(owned_file);

    let status = if extracted_text.is_empty() {
        IFILTER_STATUS_NO_TEXT
    } else {
        IFILTER_STATUS_OK
    };
    let resp_frame = encode_worker_response_frame(status, &extracted_text);
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(&resp_frame);
    let _ = stdout.flush();

    if co_ok {
        unsafe {
            CoUninitialize();
        }
    }
    0
}

fn load_query_dll_in_worker_only() -> Option<windows::Win32::Foundation::HMODULE> {
    if !is_inside_ifilter_worker_process() {
        return None;
    }
    let dll_name = to_wide_null("query.dll");
    unsafe { LoadLibraryExW(PCWSTR(dll_name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok() }
}

/// 统一排空已绑定的 `IFilter` COM 接口正文（对照 `WindowsIFilterExtractor.cpp::drainInitializedIFilter`）。
fn drain_ifilter_text(
    filter: &windows::Win32::Storage::IndexServer::IFilter,
    deadline_tick: u64,
) -> Option<String> {
    use windows::Win32::Storage::IndexServer::{
        CHUNK_NO_BREAK, CHUNK_TEXT, FILTER_E_EMBEDDING_UNAVAILABLE, FILTER_E_END_OF_CHUNKS,
        FILTER_E_LINK_UNAVAILABLE, FILTER_S_LAST_TEXT, IFILTER_INIT_APPLY_INDEX_ATTRIBUTES,
        IFILTER_INIT_CANON_HYPHENS, IFILTER_INIT_CANON_PARAGRAPHS, IFILTER_INIT_CANON_SPACES,
        IFILTER_INIT_HARD_LINE_BREAKS, STAT_CHUNK,
    };

    const MAX_IFILTER_EXTRACTED_BYTES: usize = 15 * 1024 * 1024;

    let init_flags = (IFILTER_INIT_CANON_PARAGRAPHS.0
        | IFILTER_INIT_HARD_LINE_BREAKS.0
        | IFILTER_INIT_CANON_HYPHENS.0
        | IFILTER_INIT_CANON_SPACES.0
        | IFILTER_INIT_APPLY_INDEX_ATTRIBUTES.0) as u32;

    let mut out_flags = 0u32;
    let init_hr = unsafe { filter.Init(init_flags, &[], &mut out_flags) };
    if init_hr < 0 {
        return None;
    }

    let mut extracted = String::new();
    let mut text_buf = vec![0u16; 16_384];
    for _ in 0..262_144u32 {
        if monotonic_tick_ms() >= deadline_tick || extracted.len() >= MAX_IFILTER_EXTRACTED_BYTES {
            break;
        }
        let mut stat = STAT_CHUNK::default();
        let chunk_hr = unsafe { filter.GetChunk(&mut stat) };
        if chunk_hr == FILTER_E_END_OF_CHUNKS.0 {
            break;
        }
        if chunk_hr == FILTER_E_EMBEDDING_UNAVAILABLE.0 || chunk_hr == FILTER_E_LINK_UNAVAILABLE.0
        {
            continue;
        }
        if chunk_hr < 0 {
            break;
        }
        if (stat.flags.0 & CHUNK_TEXT.0) == 0 {
            continue;
        }
        if stat.breakType != CHUNK_NO_BREAK && !extracted.is_empty() && !extracted.ends_with('\n')
        {
            extracted.push('\n');
        }

        for _ in 0..65_536u32 {
            if monotonic_tick_ms() >= deadline_tick
                || extracted.len() >= MAX_IFILTER_EXTRACTED_BYTES
            {
                break;
            }
            let mut count = text_buf.len() as u32;
            let text_hr = unsafe { filter.GetText(&mut count, PWSTR(text_buf.as_mut_ptr())) };
            if text_hr < 0 || count == 0 {
                break;
            }
            let n = (count as usize).min(text_buf.len());
            let chunk_str = String::from_utf16_lossy(&text_buf[..n]);
            for ch in chunk_str.chars() {
                if extracted.len() >= MAX_IFILTER_EXTRACTED_BYTES {
                    break;
                }
                if ch == '\0' {
                    continue;
                }
                if ch == '\r' {
                    if !extracted.ends_with('\n') {
                        extracted.push('\n');
                    }
                } else {
                    extracted.push(ch);
                }
            }
            if text_hr == FILTER_S_LAST_TEXT.0 {
                break;
            }
        }
    }

    if extracted.chars().any(|c| c > ' ' && c != '\u{FFFD}') {
        Some(extracted)
    } else {
        None
    }
}

/// 仅在 `--ifilter-worker` 子进程内基于内存字节创建 `IStream` (`CreateStreamOnHGlobal`)
/// 并调用 `query.dll::BindIFilterFromStream`（主进程硬阻断）。
fn try_bind_ifilter_from_stream_in_worker_only(
    raw_bytes: &[u8],
    deadline_tick: u64,
) -> Option<String> {
    if !is_inside_ifilter_worker_process() || raw_bytes.is_empty() {
        return None;
    }
    use windows::Win32::Storage::IndexServer::IFilter;
    use windows::core::HRESULT;

    type PfnBindIFilterFromStream = unsafe extern "system" fn(
        p_stm: *mut core::ffi::c_void,
        punk_outer: *mut core::ffi::c_void,
        pp_iunk: *mut *mut core::ffi::c_void,
    ) -> HRESULT;

    let hmod = load_query_dll_in_worker_only()?;
    let sym = unsafe { GetProcAddress(hmod, PCSTR(c"BindIFilterFromStream".as_ptr().cast())) }?;
    // SAFETY: BindIFilterFromStream 签名由 Windows SDK filter.h 永久保证。
    let bind_fn: PfnBindIFilterFromStream = unsafe { core::mem::transmute(sym) };

    let hglobal: HGLOBAL = unsafe { GlobalAlloc(GMEM_MOVEABLE, raw_bytes.len()).ok()? };
    let lock_ptr = unsafe { GlobalLock(hglobal) };
    if lock_ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return None;
    }
    // SAFETY: GlobalAlloc 成功分配了 raw_bytes.len() 字节且 GlobalLock 返回有效写指针。
    unsafe {
        core::ptr::copy_nonoverlapping(raw_bytes.as_ptr(), lock_ptr.cast::<u8>(), raw_bytes.len());
        let _ = GlobalUnlock(hglobal);
    }

    // fDeleteOnRelease = true：创建成功后由 COM IStream 接管 HGLOBAL 生命周期自动释放
    let stream = match unsafe { CreateStreamOnHGlobal(hglobal, true) } {
        Ok(s) => s,
        Err(_) => {
            let _ = unsafe { GlobalFree(Some(hglobal)) };
            return None;
        }
    };

    let mut raw_unk: *mut core::ffi::c_void = core::ptr::null_mut();
    let hr = unsafe {
        bind_fn(
            Interface::as_raw(&stream),
            core::ptr::null_mut(),
            &mut raw_unk,
        )
    };
    if hr.is_err() || raw_unk.is_null() {
        return None;
    }

    // SAFETY: BindIFilterFromStream 成功返回拥有 1 次引用计数的 IFilter COM 接口指针；
    // filter 晚于 stream 声明，Drop 时先释放 filter 再释放 stream。
    let filter: IFilter = unsafe { <IFilter as Interface>::from_raw(raw_unk) };
    drain_ifilter_text(&filter, deadline_tick)
}

/// 仅在 `--ifilter-worker` 子进程内动态加载 `query.dll` 并调用 `LoadIFilter`（主进程硬阻断）。
fn try_load_ifilter_in_worker_only(file_path: &str, deadline_tick: u64) -> Option<String> {
    if !is_inside_ifilter_worker_process() {
        return None;
    }
    use windows::Win32::Storage::IndexServer::IFilter;
    use windows::core::HRESULT;

    type PfnLoadIFilter = unsafe extern "system" fn(
        pwcs_path: PCWSTR,
        punk_outer: *mut core::ffi::c_void,
        pp_iunk: *mut *mut core::ffi::c_void,
    ) -> HRESULT;

    let hmod = load_query_dll_in_worker_only()?;
    let sym = unsafe { GetProcAddress(hmod, PCSTR(c"LoadIFilter".as_ptr().cast())) }?;
    // SAFETY: LoadIFilter 签名由 Windows SDK filter.h 永久保证。
    let load_fn: PfnLoadIFilter = unsafe { core::mem::transmute(sym) };

    let wide_path = to_wide_null(file_path);
    let mut raw_unk: *mut core::ffi::c_void = core::ptr::null_mut();
    let hr = unsafe { load_fn(PCWSTR(wide_path.as_ptr()), core::ptr::null_mut(), &mut raw_unk) };
    if hr.is_err() || raw_unk.is_null() {
        return None;
    }

    // SAFETY: LoadIFilter 成功返回拥有 1 次引用计数的 IFilter COM 接口指针。
    let filter: IFilter = unsafe { <IFilter as Interface>::from_raw(raw_unk) };
    drain_ifilter_text(&filter, deadline_tick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::CreateEventW;

    fn make_dummy_handle() -> OwnedHandle {
        let h = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.unwrap();
        OwnedHandle::new(h).unwrap()
    }

    #[test]
    fn local_system_boundary_is_fail_closed_when_demoted_token_unavailable() {
        let mut unrestricted_called = false;
        let launched = launch_worker_with_policy(
            true,
            || None,
            || None,
            |tok| {
                if tok.is_none() {
                    unrestricted_called = true;
                }
                Some((make_dummy_handle(), make_dummy_handle()))
            },
        );
        assert!(launched.is_none());
        assert!(
            !unrestricted_called,
            "LocalSystem boundary must never fall back to unrestricted CreateProcessW"
        );
    }

    #[test]
    fn local_system_boundary_is_fail_closed_when_restricted_launch_fails() {
        let mut unrestricted_called = false;
        let mut restricted_called = false;
        let launched = launch_worker_with_policy(
            true,
            || None,
            || Some(make_dummy_handle()),
            |tok| {
                if tok.is_none() {
                    unrestricted_called = true;
                    Some((make_dummy_handle(), make_dummy_handle()))
                } else {
                    restricted_called = true;
                    None
                }
            },
        );
        assert!(launched.is_none());
        assert!(restricted_called);
        assert!(
            !unrestricted_called,
            "LocalSystem boundary must refuse fallback to SYSTEM CreateProcessW when CreateProcessAsUserW fails"
        );
    }

    #[test]
    fn non_system_portable_mode_allows_same_user_create_process() {
        let mut called_without_token = false;
        let launched = launch_worker_with_policy(
            false,
            || None,
            || None,
            |tok| {
                assert!(tok.is_none());
                called_without_token = true;
                Some((make_dummy_handle(), make_dummy_handle()))
            },
        );
        let (_, _, allow_path_fallback) = launched.expect("portable mode should launch");
        assert!(called_without_token);
        assert!(allow_path_fallback);
    }

    #[test]
    fn query_dll_cannot_be_loaded_outside_ifilter_worker() {
        assert!(!is_inside_ifilter_worker_process());
        assert!(load_query_dll_in_worker_only().is_none());
    }
}

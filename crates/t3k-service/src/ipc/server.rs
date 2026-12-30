//! 真实 Win32 命名管道多线程 keep-alive 服务端与同步客户端（`PIPE_REJECT_REMOTE_CLIENTS` + Medium-IL SDDL）。
//!
//! 严格遵循内核鉴权与 keep-alive 连接复用铁律（对齐 `main:src/service/main.cpp:3752-3838`）：
//! 1. `CreateNamedPipeW(PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED)` + `ConnectNamedPipe` 接受连接；
//! 2. **先执行首帧 `ReadFile` 读满客户端请求**，再执行 `authenticate_pipe_client_after_first_read` 内核态鉴权；
//! 3. 鉴权通过后在单连接 `while` 循环内持续服务多帧请求（复用已鉴权 `PipeClientAuthSession`，0 重复鉴权），
//!    空闲超 60s 或对端关闭或服务停机时优雅退出并 `DisconnectNamedPipe`。

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;

use serde_json::Value;
use windows::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_SEM_TIMEOUT, GENERIC_READ,
    GENERIC_WRITE, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE,
    FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    WaitNamedPipeW,
};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::core::PCWSTR;

use crate::ipc::auth::{PipeClientAuthSession, authenticate_pipe_client_after_first_read};
use crate::ipc::dispatch::{ServiceRuntimeState, dispatch_pipe_request_bytes};
use crate::ipc::protocol::{
    MAX_FRAME_BYTES, MAX_REQUEST_BYTES, make_kernel_service_pipe_sddl, make_user_pipe_sddl,
    read_pipe_frame, read_pipe_frame_overlapped, write_pipe_frame, write_pipe_frame_overlapped,
};
use crate::lifecycle::runtime_support::log_warn;
use crate::win_utils::{OwnedHandle, OwnedLocalMem, to_wide_null};

const PIPE_BUFFER_BYTES: u32 = 65_536;
const PIPE_DEFAULT_TIMEOUT_MS: u32 = 5_000;
/// keep-alive 复用连接等待下一帧空闲超时（60s，对齐 `main`）。
const PIPE_KEEPALIVE_IDLE_TIMEOUT_MS: u32 = 60_000;
/// 单帧请求体读超时（10s）。
const PIPE_BODY_READ_TIMEOUT_MS: u32 = 10_000;
/// 单帧响应写超时（30s）。
const PIPE_WRITE_TIMEOUT_MS: u32 = 30_000;
/// `ConnectNamedPipe` 轮询检查停机信号的步长（毫秒）。
const PIPE_ACCEPT_POLL_MS: u32 = 150;

/// 命名管道端点启动配置。
#[derive(Debug, Clone)]
pub struct PipeListenerConfig {
    pub pipe_name: String,
    pub expected_client_sid: Option<String>,
    pub use_kernel_service_sddl: bool,
    pub worker_count: usize,
}

/// 托管中的命名管道服务句柄（停机时唤醒全部阻塞 `ConnectNamedPipe` 线程并安全 join）。
pub struct NamedPipeServerHandle {
    pipe_name: String,
    state: Arc<ServiceRuntimeState>,
    workers: Vec<JoinHandle<()>>,
}

impl NamedPipeServerHandle {
    /// 启动指定 worker 数量的真实 Win32 命名管道服务端。
    pub fn start(
        state: Arc<ServiceRuntimeState>,
        config: PipeListenerConfig,
    ) -> Result<Self, String> {
        let count = config.worker_count.max(1);
        let mut workers = Vec::with_capacity(count);
        for idx in 0..count {
            let st = Arc::clone(&state);
            let cfg = config.clone();
            let handle = std::thread::Builder::new()
                .name(format!("t3k-pipe-{idx}"))
                .spawn(move || run_pipe_worker_loop(&st, &cfg))
                .map_err(|e| format!("spawn pipe worker {idx} failed: {e}"))?;
            workers.push(handle);
        }
        Ok(Self {
            pipe_name: config.pipe_name,
            state,
            workers,
        })
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    /// 优雅停机：关闭运行标志并向所有等待中的命名管道实例发起空连接唤醒，最后全部安全 join。
    pub fn shutdown_and_join(self) {
        self.state.request_shutdown();
        for _ in 0..self.workers.len().saturating_add(2) {
            poke_pipe_for_shutdown(&self.pipe_name);
        }
        for w in self.workers {
            let _ = w.join();
        }
    }
}

fn build_pipe_security_descriptor(
    use_kernel_sddl: bool,
    expected_client_sid: Option<&str>,
) -> Option<OwnedLocalMem> {
    let sddl = if use_kernel_sddl {
        make_kernel_service_pipe_sddl().to_string()
    } else if let Some(sid) = expected_client_sid {
        make_user_pipe_sddl(sid).unwrap_or_else(|| {
            t3k_isolation::constants::FALLBACK_PIPE_SDDL.to_string()
        })
    } else {
        t3k_isolation::constants::FALLBACK_PIPE_SDDL.to_string()
    };

    let wide = to_wide_null(&sddl);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    };
    if ok.is_ok() && !sd.0.is_null() {
        Some(OwnedLocalMem(sd.0))
    } else {
        None
    }
}

fn create_pipe_instance(config: &PipeListenerConfig) -> Option<OwnedHandle> {
    let wide_name = to_wide_null(&config.pipe_name);
    // 严格 Fail-Closed：若 SDDL 安全描述符构造失败，绝不以空 sa_ptr (默认 DACL) 发布命名管道！
    let sd_owner = build_pipe_security_descriptor(
        config.use_kernel_service_sddl,
        config.expected_client_sid.as_deref(),
    )?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd_owner.0,
        bInheritHandle: false.into(),
    };

    // 强制附加 PIPE_REJECT_REMOTE_CLIENTS 与 FILE_FLAG_OVERLAPPED，
    // 在内核层拒绝 SMB 远程管道连接并支持 keep-alive 空闲超时与停机即时唤醒。
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: wide_name 以 NUL 结尾，sa 在调用期间有效。
    let raw = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide_name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            mode,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            PIPE_DEFAULT_TIMEOUT_MS,
            Some(&sa),
        )
    };
    OwnedHandle::new(raw)
}

fn accept_pipe_connection_interruptible(
    state: &ServiceRuntimeState,
    pipe: HANDLE,
    event: HANDLE,
) -> bool {
    unsafe {
        let _ = ResetEvent(event);
    }
    let mut ov = OVERLAPPED {
        hEvent: event,
        ..Default::default()
    };
    let immediate = unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) };
    if immediate.is_ok() {
        return true;
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_PIPE_CONNECTED {
        return true;
    }
    if err != ERROR_IO_PENDING {
        return false;
    }

    while state.is_running.load(Ordering::Acquire) {
        let wait = unsafe { WaitForSingleObject(event, PIPE_ACCEPT_POLL_MS) };
        if wait == WAIT_OBJECT_0 {
            let mut dummy = 0u32;
            return unsafe { GetOverlappedResult(pipe, &ov, &mut dummy, false) }.is_ok();
        }
    }

    unsafe {
        let _ = CancelIoEx(pipe, Some(&ov));
        let mut dummy = 0u32;
        let _ = GetOverlappedResult(pipe, &ov, &mut dummy, true);
    }
    false
}

/// 可随时响应停机信号的 keep-alive 帧头等待读取（挂起单次 OVERLAPPED ReadFile 并按 150ms 步长检查停机标志）。
fn read_header_interruptible(
    state: &ServiceRuntimeState,
    pipe: HANDLE,
    event: HANDLE,
    header: &mut [u8; 4],
    idle_timeout_ms: u32,
) -> Result<(), String> {
    let mut offset = 0usize;
    let mut waited_ms = 0u32;
    while offset < header.len() {
        if !state.is_running.load(Ordering::Acquire) {
            return Err("service stopping".to_string());
        }
        unsafe {
            let _ = ResetEvent(event);
        }
        let mut ov = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let mut got = 0u32;
        // 严格遵守 Win32 FILE_FLAG_OVERLAPPED 规范：lpNumberOfBytesRead 置 None，统一经 GetOverlappedResult 权威读取字节数
        let res = unsafe {
            windows::Win32::Storage::FileSystem::ReadFile(
                pipe,
                Some(&mut header[offset..]),
                None,
                Some(&mut ov),
            )
        };
        if res.is_ok() {
            if unsafe { GetOverlappedResult(pipe, &ov, &mut got, false) }.is_err() {
                return Err("pipe header overlapped result failed".to_string());
            }
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                loop {
                    if !state.is_running.load(Ordering::Acquire) || waited_ms >= idle_timeout_ms {
                        unsafe {
                            let _ = CancelIoEx(pipe, Some(&ov));
                            let mut dummy = 0u32;
                            let _ = GetOverlappedResult(pipe, &ov, &mut dummy, true);
                        }
                        return Err("pipe keep-alive idle timeout or shutdown".to_string());
                    }
                    let slice_ms = PIPE_ACCEPT_POLL_MS.min(idle_timeout_ms - waited_ms);
                    let wait = unsafe { WaitForSingleObject(event, slice_ms) };
                    if wait == WAIT_OBJECT_0 {
                        if unsafe { GetOverlappedResult(pipe, &ov, &mut got, false) }.is_err() {
                            return Err("pipe keep-alive client disconnected".to_string());
                        }
                        break;
                    }
                    waited_ms = waited_ms.saturating_add(slice_ms);
                }
            } else {
                return Err(format!("pipe header read error (win32={})", err.0));
            }
        }
        if got == 0 {
            return Err("pipe header EOF".to_string());
        }
        offset += got as usize;
    }
    Ok(())
}

fn read_keepalive_request_frame(
    state: &ServiceRuntimeState,
    pipe: HANDLE,
    event: HANDLE,
) -> Result<Vec<u8>, String> {
    let mut header = [0u8; 4];
    read_header_interruptible(state, pipe, event, &mut header, PIPE_KEEPALIVE_IDLE_TIMEOUT_MS)?;
    let len = crate::ipc::protocol::decode_frame_header(header, MAX_REQUEST_BYTES)?;
    let mut payload = vec![0u8; len];
    crate::ipc::protocol::read_exact_pipe_overlapped(
        pipe,
        event,
        &mut payload,
        PIPE_BODY_READ_TIMEOUT_MS,
    )?;
    Ok(payload)
}

fn run_pipe_worker_loop(state: &Arc<ServiceRuntimeState>, config: &PipeListenerConfig) {
    let Ok(raw_ev) = (unsafe { CreateEventW(None, true, false, None) }) else {
        log_warn("CreateEventW failed for pipe worker overlapped IO");
        return;
    };
    let Some(event) = OwnedHandle::new(raw_ev) else {
        return;
    };

    while state.is_running.load(Ordering::Acquire) {
        let Some(pipe) = create_pipe_instance(config) else {
            log_warn(&format!("CreateNamedPipeW failed for {}", config.pipe_name));
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        };

        let connected = accept_pipe_connection_interruptible(state, pipe.raw(), event.raw());
        if !connected || !state.is_running.load(Ordering::Acquire) {
            unsafe {
                let _ = DisconnectNamedPipe(pipe.raw());
            }
            continue;
        }

        handle_keepalive_pipe_connection(
            state,
            pipe.raw(),
            event.raw(),
            config.expected_client_sid.as_deref(),
        );

        unsafe {
            let _ = CancelIoEx(pipe.raw(), None);
            let _ = FlushFileBuffers(pipe.raw());
            let _ = DisconnectNamedPipe(pipe.raw());
        }
    }
}

fn handle_keepalive_pipe_connection(
    state: &Arc<ServiceRuntimeState>,
    pipe: HANDLE,
    event: HANDLE,
    expected_client_sid: Option<&str>,
) {
    let mut cached_auth: Option<PipeClientAuthSession> = None;

    // 对齐 main:src/service/main.cpp:3752-3838：
    // 单条命名管道连接循环服务多帧请求，仅首帧读满后执行内核鉴权并缓存复用整个连接周期。
    while state.is_running.load(Ordering::Acquire) {
        let Ok(req_bytes) = read_keepalive_request_frame(state, pipe, event) else {
            break;
        };

        let auth = match cached_auth.as_ref() {
            Some(existing) => existing,
            None => {
                // 铁律 1 & 2：首帧 ReadFile 完成后执行内核模拟鉴权并验证有效 client_sid
                let evaluated =
                    authenticate_pipe_client_after_first_read(pipe, expected_client_sid);
                if !evaluated.authorized || evaluated.client_sid.trim().is_empty() {
                    let denied = br#"{"success":false,"results":[],"error":"access denied"}"#;
                    let _ = write_pipe_frame_overlapped(
                        pipe,
                        event,
                        denied,
                        MAX_FRAME_BYTES,
                        2_000,
                    );
                    break;
                }
                cached_auth.insert(evaluated)
            }
        };

        let resp_bytes = dispatch_pipe_request_bytes(state, &req_bytes, auth);
        if write_pipe_frame_overlapped(
            pipe,
            event,
            &resp_bytes,
            MAX_FRAME_BYTES,
            PIPE_WRITE_TIMEOUT_MS,
        )
        .is_err()
        {
            break;
        }
    }
}

/// 保持兼容保留的只读单帧工具导出（避免未使用警告）。
#[allow(dead_code)]
fn _compat_sync_overlapped_probe(pipe: HANDLE, event: HANDLE) -> Result<Vec<u8>, String> {
    read_pipe_frame_overlapped(
        pipe,
        event,
        MAX_REQUEST_BYTES,
        PIPE_KEEPALIVE_IDLE_TIMEOUT_MS,
        PIPE_BODY_READ_TIMEOUT_MS,
    )
}

fn poke_pipe_for_shutdown(pipe_name: &str) {
    let wide = to_wide_null(pipe_name);
    unsafe {
        if let Ok(h) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) {
            let _ = OwnedHandle::new(h);
        }
    }
}

/// 同步命名管道 JSON 客户端（与 `tools3000-cli` / `SearchPlugin.cpp` 帧协议 100% 同构，亦供自回环 E2E 测试）。
pub fn exchange_pipe_json(pipe_name: &str, request: &Value) -> Result<Value, String> {
    let payload = serde_json::to_vec(request).map_err(|e| format!("encode request failed: {e}"))?;
    let wide = to_wide_null(pipe_name);

    let mut owned_pipe: Option<OwnedHandle> = None;
    for attempt in 0..10 {
        let res = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        if let Ok(h) = res
            && let Some(oh) = OwnedHandle::new(h)
        {
            owned_pipe = Some(oh);
            break;
        }
        let err = unsafe { GetLastError() };
        if (err == ERROR_PIPE_BUSY || err == ERROR_SEM_TIMEOUT) && attempt < 9 {
            unsafe {
                let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 300);
            }
            continue;
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            continue;
        }
        return Err(format!("CreateFileW({pipe_name}) failed (win32={})", err.0));
    }

    let pipe = owned_pipe.ok_or_else(|| format!("unable to connect to {pipe_name}"))?;
    write_pipe_frame(pipe.raw(), &payload, MAX_REQUEST_BYTES)?;
    let resp_bytes = read_pipe_frame(pipe.raw(), MAX_FRAME_BYTES)?;
    serde_json::from_slice(&resp_bytes).map_err(|e| format!("decode JSON response failed: {e}"))
}

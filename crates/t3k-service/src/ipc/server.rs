//! 真实 Win32 命名管道多线程服务端与同步客户端（`PIPE_REJECT_REMOTE_CLIENTS` + Medium-IL SDDL）。
//!
//! 严格遵循内核鉴权时序铁律：
//! 1. `ConnectNamedPipe` 接受客户端连接；
//! 2. **先执行首帧 `ReadFile` 读满客户端请求**；
//! 3. 随后执行 `authenticate_pipe_client_after_first_read` 内核态模拟鉴权；
//! 4. 校验通过后路由分发 25 Action / 搜索查询，回写 4B 分帧 UTF-8 JSON 并 `FlushFileBuffers` + `DisconnectNamedPipe`。

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;

use serde_json::Value;
use windows::Win32::Foundation::{
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_SEM_TIMEOUT, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::core::PCWSTR;

use crate::ipc::auth::authenticate_pipe_client_after_first_read;
use crate::ipc::dispatch::{ServiceRuntimeState, dispatch_pipe_request_bytes};
use crate::ipc::protocol::{
    MAX_FRAME_BYTES, MAX_REQUEST_BYTES, make_kernel_service_pipe_sddl, make_user_pipe_sddl,
    read_pipe_frame, write_pipe_frame,
};
use crate::lifecycle::runtime_support::log_warn;
use crate::win_utils::{OwnedHandle, OwnedLocalMem, to_wide_null};

const PIPE_BUFFER_BYTES: u32 = 65_536;
const PIPE_DEFAULT_TIMEOUT_MS: u32 = 5_000;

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

    // 强制附加 PIPE_REJECT_REMOTE_CLIENTS，在内核层拒绝一切 SMB 远程管道连接
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: wide_name 以 NUL 结尾，sa 在调用期间有效。
    let raw = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide_name.as_ptr()),
            PIPE_ACCESS_DUPLEX,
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

fn run_pipe_worker_loop(state: &Arc<ServiceRuntimeState>, config: &PipeListenerConfig) {
    while state.is_running.load(Ordering::Acquire) {
        let Some(pipe) = create_pipe_instance(config) else {
            log_warn(&format!("CreateNamedPipeW failed for {}", config.pipe_name));
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        };

        let connected = unsafe {
            match ConnectNamedPipe(pipe.raw(), None) {
                Ok(()) => true,
                Err(_) => GetLastError() == ERROR_PIPE_CONNECTED,
            }
        };
        if !connected || !state.is_running.load(Ordering::Acquire) {
            unsafe {
                let _ = DisconnectNamedPipe(pipe.raw());
            }
            continue;
        }

        handle_single_pipe_connection(state, pipe.raw(), config.expected_client_sid.as_deref());

        unsafe {
            let _ = FlushFileBuffers(pipe.raw());
            let _ = DisconnectNamedPipe(pipe.raw());
        }
    }
}

fn handle_single_pipe_connection(
    state: &Arc<ServiceRuntimeState>,
    pipe: HANDLE,
    expected_client_sid: Option<&str>,
) {
    // 铁律 1：先完成首帧 ReadFile，确保客户端已写入数据后再执行 ImpersonateNamedPipeClient
    let Ok(req_bytes) = read_pipe_frame(pipe, MAX_REQUEST_BYTES) else {
        return;
    };

    // 铁律 2：内核态模拟鉴权客户端身份（必须具有有效 client_sid 以确保多用户分桶隔离）
    let auth = authenticate_pipe_client_after_first_read(pipe, expected_client_sid);
    if !auth.authorized || auth.client_sid.trim().is_empty() {
        let denied = br#"{"success":false,"results":[],"error":"access denied"}"#;
        let _ = write_pipe_frame(pipe, denied, MAX_FRAME_BYTES);
        return;
    }

    let resp_bytes = dispatch_pipe_request_bytes(state, &req_bytes, &auth);
    let _ = write_pipe_frame(pipe, &resp_bytes, MAX_FRAME_BYTES);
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

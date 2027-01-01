//! 1:1 对齐 `src/ui_shared/ipc_client/src/pipe_transport.rs` 的 OVERLAPPED 双单向 Named Pipe 宿主、
//! 多客户端并发 CLI 控制管道 (`PIPE_UNLIMITED_INSTANCES`) 与跨平台 `ControlTransport` 抽象骨架。
//!
//! 关键契约：
//! 1. `_c2h` (P1 出站 `PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED`)
//!    与 `_h2c` (P1 入站 `PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED`)
//!    各自独立 `OVERLAPPED` 事件、`ManualResetEvent`、`WaitForMultipleObjects([io_evt, stop_evt])` 与 `CancelIoEx` 优雅停机；
//! 2. 绑定 `t3k_isolation::build_current_user_pipe_sddl` Fail-Closed SDDL + `PIPE_REJECT_REMOTE_CLIENTS`；
//! 3. Reader / Writer 独立线程绝不阻塞调用方，Reader 仅解包投递至 `MessageBridge::dispatch_async` 工作池；
//! 4. CLI 控制端管道 `\\.\pipe\<ns>_cli_s<sid>_u<tag>` 支持 `PIPE_UNLIMITED_INSTANCES` 多客户端并发。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;
use t3k_isolation::{
    RuntimeNamespace, SessionIdentity, build_current_user_pipe_sddl,
    probe_current_session_identity,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
    HLOCAL, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND, ReadFile,
    WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects,
};
use windows::core::PCWSTR;

use crate::bridge::MessageBridge;
use crate::constants::{PIPE_IO_CHUNK_BYTES, PIPE_KERNEL_BUFFER_BYTES};
use crate::envelope::HostEnvelope;
use crate::framing::{FrameLimit, FramingError, decode_frame_header, encode_frame};
use crate::pipe_server::DuplexPipeNames;

/// 跨平台控制面传输抽象（Windows 为命名管道，非 Windows 为 UDS 抽象骨架）。
pub trait ControlTransport: Send + Sync {
    fn endpoint_name(&self) -> &str;
    fn is_host_online(&self) -> bool;
    fn request_raw(&self, request_bytes: &[u8], limit: FrameLimit) -> Result<Vec<u8>, FramingError>;
}

/// CLI 多客户端并发命名管道端点信息：`\\.\pipe\<ns>_cli_s<sid>_u<tag>`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliControlPipeNames {
    pub pipe_name: String,
    pub sddl: String,
}

impl CliControlPipeNames {
    pub fn for_session(
        ns: &RuntimeNamespace,
        identity: &SessionIdentity,
        medium_il: bool,
    ) -> Self {
        let pipe_name = ns.scoped_pipe_name("cli", identity.session_id, &identity.user_sid);
        let sddl = build_current_user_pipe_sddl(&identity.user_sid, medium_il);
        Self { pipe_name, sddl }
    }

    pub fn for_current_session(ns: &RuntimeNamespace, medium_il: bool) -> Result<Self, String> {
        let identity = probe_current_session_identity()?;
        Ok(Self::for_session(ns, &identity, medium_il))
    }
}

/// 出站优先级（`cmd` / `shutdown` / `pong` 等控制帧优先于常规 `event` / `rpc_resp`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboundPriority {
    ControlHigh,
    Normal,
}

const MAX_OUTBOUND_QUEUE_FRAMES: usize = 1024;
/// CLI 控制管道服务端最大并发客户端连接数上限（防慢连接句柄/线程耗尽）。
pub const MAX_CLI_PIPE_CLIENTS: usize = 16;
/// CLI 控制管道服务端单帧读取超时（毫秒，防慢loris半帧占用工作槽位）。
pub const CLI_PIPE_READ_TIMEOUT_MS: u32 = 15_000;

struct OwnedHandle(HANDLE);
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    #[inline]
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = INVALID_HANDLE_VALUE;
        }
    }
}

/// Win32 手动重置事件 (`ManualResetEvent`)。
pub struct ManualResetEvent(OwnedHandle);

impl ManualResetEvent {
    pub fn new(initial_state: bool) -> Result<Self, String> {
        let h = unsafe { CreateEventW(None, true, initial_state, None) }
            .map_err(|e| format!("CreateEventW failed: {e}"))?;
        if h.is_invalid() || h.0.is_null() {
            return Err("CreateEventW returned invalid handle".to_string());
        }
        Ok(Self(OwnedHandle(h)))
    }

    #[inline]
    pub fn raw(&self) -> HANDLE {
        self.0.raw()
    }

    #[inline]
    pub fn set(&self) {
        unsafe {
            let _ = SetEvent(self.0.raw());
        }
    }

    #[inline]
    pub fn reset(&self) {
        unsafe {
            let _ = ResetEvent(self.0.raw());
        }
    }
}

struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

impl OwnedSecurityDescriptor {
    fn from_sddl(sddl: &str) -> Result<Self, String> {
        let wide = to_wide_null(sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok()
        };
        if !ok || sd.0.is_null() {
            return Err(format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {sddl}"));
        }
        Ok(Self(sd))
    }

    fn as_sa(&mut self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.0)));
            }
            self.0.0 = std::ptr::null_mut();
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn create_overlapped_pipe(
    pipe_name: &str,
    sddl: &str,
    open_mode: FILE_FLAGS_AND_ATTRIBUTES,
    max_instances: u32,
) -> Result<OwnedHandle, String> {
    let wide = to_wide_null(pipe_name);
    let mut sd = OwnedSecurityDescriptor::from_sddl(sddl)?;
    let sa = sd.as_sa();
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide.as_ptr()),
            open_mode | FILE_FLAG_OVERLAPPED,
            pipe_mode,
            max_instances,
            PIPE_KERNEL_BUFFER_BYTES,
            PIPE_KERNEL_BUFFER_BYTES,
            0,
            Some(&sa),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.0.is_null() {
        return Err(format!("CreateNamedPipeW (OVERLAPPED) failed for {pipe_name}"));
    }
    Ok(OwnedHandle(handle))
}

fn wait_overlapped_io(
    pipe: HANDLE,
    ov: &mut OVERLAPPED,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
) -> Result<u32, FramingError> {
    wait_overlapped_io_timeout(pipe, ov, io_evt, stop_evt, INFINITE)
}

fn wait_overlapped_io_timeout(
    pipe: HANDLE,
    ov: &mut OVERLAPPED,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
    timeout_ms: u32,
) -> Result<u32, FramingError> {
    let handles = [io_evt.raw(), stop_evt.raw()];
    let wait_res = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
    if wait_res.0 == WAIT_OBJECT_0.0 {
        let mut transferred: u32 = 0;
        let ok = unsafe { GetOverlappedResult(pipe, ov, &mut transferred, false).is_ok() };
        if ok {
            Ok(transferred)
        } else {
            Err(FramingError::PipeClosed)
        }
    } else {
        unsafe {
            let _ = CancelIoEx(pipe, Some(ov));
        }
        let mut dummy: u32 = 0;
        unsafe {
            let _ = GetOverlappedResult(pipe, ov, &mut dummy, true);
        }
        Err(FramingError::PipeClosed)
    }
}

fn connect_overlapped(
    pipe: HANDLE,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
) -> Result<(), FramingError> {
    io_evt.reset();
    let mut ov = OVERLAPPED {
        hEvent: io_evt.raw(),
        ..Default::default()
    };
    let res = unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) };
    match res {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(()),
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            let _ = wait_overlapped_io(pipe, &mut ov, io_evt, stop_evt)?;
            Ok(())
        }
        Err(_) => Err(FramingError::PipeClosed),
    }
}

fn write_exact_overlapped(
    pipe: HANDLE,
    mut data: &[u8],
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
) -> Result<(), FramingError> {
    while !data.is_empty() {
        let chunk = data.len().min(PIPE_IO_CHUNK_BYTES);
        io_evt.reset();
        let mut ov = OVERLAPPED {
            hEvent: io_evt.raw(),
            ..Default::default()
        };
        let mut written: u32 = 0;
        let ok = unsafe { WriteFile(pipe, Some(&data[..chunk]), Some(&mut written), Some(&mut ov)) };
        let bytes_done = match ok {
            Ok(()) => written,
            Err(_) => {
                let gle = unsafe { GetLastError() };
                if gle == ERROR_IO_PENDING {
                    wait_overlapped_io(pipe, &mut ov, io_evt, stop_evt)?
                } else {
                    return Err(FramingError::PipeClosed);
                }
            }
        };
        if bytes_done == 0 {
            return Err(FramingError::PipeClosed);
        }
        data = &data[bytes_done as usize..];
    }
    Ok(())
}

fn read_exact_overlapped_until(
    pipe: HANDLE,
    mut buf: &mut [u8],
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
    deadline: Option<Instant>,
) -> Result<(), FramingError> {
    while !buf.is_empty() {
        let timeout_ms = match deadline {
            Some(dl) => {
                let rem = dl.saturating_duration_since(Instant::now()).as_millis();
                if rem == 0 {
                    return Err(FramingError::Io(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "CLI pipe frame read timed out",
                    )));
                }
                rem.min(u32::MAX as u128) as u32
            }
            None => INFINITE,
        };
        let chunk = buf.len().min(PIPE_IO_CHUNK_BYTES);
        io_evt.reset();
        let mut ov = OVERLAPPED {
            hEvent: io_evt.raw(),
            ..Default::default()
        };
        let mut read_n: u32 = 0;
        let ok = unsafe { ReadFile(pipe, Some(&mut buf[..chunk]), Some(&mut read_n), Some(&mut ov)) };
        let bytes_done = match ok {
            Ok(()) => read_n,
            Err(_) => {
                let gle = unsafe { GetLastError() };
                if gle == ERROR_IO_PENDING {
                    wait_overlapped_io_timeout(pipe, &mut ov, io_evt, stop_evt, timeout_ms)?
                } else {
                    return Err(FramingError::PipeClosed);
                }
            }
        };
        if bytes_done == 0 {
            return Err(FramingError::PipeClosed);
        }
        buf = &mut buf[bytes_done as usize..];
    }
    Ok(())
}

fn read_frame_overlapped(
    pipe: HANDLE,
    limit: FrameLimit,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
) -> Result<Vec<u8>, FramingError> {
    read_frame_overlapped_inner(pipe, limit, io_evt, stop_evt, None)
}

fn read_frame_overlapped_with_timeout(
    pipe: HANDLE,
    limit: FrameLimit,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
    timeout_ms: u32,
) -> Result<Vec<u8>, FramingError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
    read_frame_overlapped_inner(pipe, limit, io_evt, stop_evt, Some(deadline))
}

fn read_frame_overlapped_inner(
    pipe: HANDLE,
    limit: FrameLimit,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
    deadline: Option<Instant>,
) -> Result<Vec<u8>, FramingError> {
    let mut header = [0u8; 4];
    read_exact_overlapped_until(pipe, &mut header, io_evt, stop_evt, deadline)?;
    let len = decode_frame_header(header, limit)? as usize;

    let mut body = Vec::with_capacity(len.min(PIPE_IO_CHUNK_BYTES));
    let mut remaining = len;
    let mut chunk_buf = vec![0u8; remaining.min(PIPE_IO_CHUNK_BYTES)];
    while remaining > 0 {
        let want = remaining.min(chunk_buf.len());
        read_exact_overlapped_until(
            pipe,
            &mut chunk_buf[..want],
            io_evt,
            stop_evt,
            deadline,
        )?;
        body.extend_from_slice(&chunk_buf[..want]);
        remaining -= want;
    }
    Ok(body)
}

fn write_frame_overlapped(
    pipe: HANDLE,
    payload: &[u8],
    limit: FrameLimit,
    io_evt: &ManualResetEvent,
    stop_evt: &ManualResetEvent,
) -> Result<(), FramingError> {
    let wire = encode_frame(payload, limit)?;
    write_exact_overlapped(pipe, &wire, io_evt, stop_evt)
}

struct PriorityOutboundQueue {
    high: VecDeque<Vec<u8>>,
    normal: VecDeque<Vec<u8>>,
    closed: bool,
}

impl PriorityOutboundQueue {
    fn new() -> Self {
        Self {
            high: VecDeque::new(),
            normal: VecDeque::new(),
            closed: false,
        }
    }

    fn total_len(&self) -> usize {
        self.high.len() + self.normal.len()
    }

    fn push(&mut self, prio: OutboundPriority, frame: Vec<u8>) -> bool {
        if self.closed {
            return false;
        }
        if self.total_len() >= MAX_OUTBOUND_QUEUE_FRAMES {
            // 有界保护：高优可挤掉最旧普通事件，普通帧满载拒绝防止 OOM
            if prio == OutboundPriority::ControlHigh && !self.normal.is_empty() {
                self.normal.pop_front();
            } else {
                return false;
            }
        }
        match prio {
            OutboundPriority::ControlHigh => self.high.push_back(frame),
            OutboundPriority::Normal => self.normal.push_back(frame),
        }
        true
    }

    fn pop(&mut self) -> Option<Vec<u8>> {
        self.high.pop_front().or_else(|| self.normal.pop_front())
    }
}

/// 将 `MessageBridge` 返回的 `RpcResponse` 转为与原版 `NativeUiHostClient.cpp` 1:1 一致的下行 `rpc_resp.payload`：
/// - 成功时直接解包裸 `data`（避免 `Tools3000_GpuiHost.exe` 全站回调在顶层找不到业务字段）；
/// - 失败时封装 `{ "ok": false, "success": false, "error": ... }`。
pub fn unwrap_rpc_response_payload(rpc_resp: &t3k_extension_sdk::RpcResponse) -> Value {
    if rpc_resp.ok {
        rpc_resp
            .data
            .clone()
            .unwrap_or_else(|| serde_json::json!({ "ok": true, "success": true }))
    } else {
        serde_json::json!({
            "ok": false,
            "success": false,
            "error": rpc_resp.error,
        })
    }
}

pub type InboundHostCallback = Arc<dyn Fn(&HostEnvelope) + Send + Sync + 'static>;
pub type InboundHostRpcInterceptor = Arc<dyn Fn(&HostEnvelope) -> bool + Send + Sync + 'static>;

/// 1:1 对齐 `src/ui_shared/ipc_client/src/pipe_transport.rs` 的双单向 `OVERLAPPED` 宿主会话。
pub struct DuplexPipeHostSession {
    names: DuplexPipeNames,
    running: Arc<AtomicBool>,
    stop_event: Arc<ManualResetEvent>,
    write_wake_event: Arc<ManualResetEvent>,
    outbound: Arc<Mutex<PriorityOutboundQueue>>,
    frame_limit: FrameLimit,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
    reader_thread: Mutex<Option<JoinHandle<()>>>,
}

impl DuplexPipeHostSession {
    /// 启动 P1 双单向 OVERLAPPED 宿主会话：
    /// - `<prefix>_c2h`: `PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED`
    /// - `<prefix>_h2c`: `PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED`
    /// - Writer/Reader 双线程各自独立 `OVERLAPPED` 事件，停机 `CancelIoEx` 毫秒中止；
    /// - Reader 永不阻塞，所有 `rpc` 一律经 `MessageBridge::dispatch_async` 异步工作池分发。
    pub fn start(
        names: DuplexPipeNames,
        bridge: Arc<MessageBridge>,
        frame_limit: FrameLimit,
        on_inbound: Option<InboundHostCallback>,
    ) -> Result<Self, String> {
        Self::start_with_interceptor(names, bridge, frame_limit, on_inbound, None)
    }

    pub fn start_with_interceptor(
        names: DuplexPipeNames,
        bridge: Arc<MessageBridge>,
        frame_limit: FrameLimit,
        on_inbound: Option<InboundHostCallback>,
        rpc_interceptor: Option<InboundHostRpcInterceptor>,
    ) -> Result<Self, String> {
        let c2h = create_overlapped_pipe(
            &names.c2h_pipe,
            &names.sddl,
            PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            1,
        )?;
        let h2c = create_overlapped_pipe(
            &names.h2c_pipe,
            &names.sddl,
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            1,
        )?;

        let stop_event = Arc::new(ManualResetEvent::new(false)?);
        let write_wake_event = Arc::new(ManualResetEvent::new(false)?);
        let c2h_io_event = ManualResetEvent::new(false)?;
        let h2c_io_event = ManualResetEvent::new(false)?;

        let running = Arc::new(AtomicBool::new(true));
        let outbound = Arc::new(Mutex::new(PriorityOutboundQueue::new()));

        // Writer 线程：管理 `_c2h` 连接 + 优先级出站队列消费
        let w_running = Arc::clone(&running);
        let w_stop = Arc::clone(&stop_event);
        let w_wake = Arc::clone(&write_wake_event);
        let w_queue = Arc::clone(&outbound);
        let writer_thread = thread::Builder::new()
            .name("t3k-host-pipe-writer".to_string())
            .spawn(move || {
                let pipe = c2h;
                let io_evt = c2h_io_event;
                if connect_overlapped(pipe.raw(), &io_evt, &w_stop).is_err() {
                    w_running.store(false, Ordering::Release);
                    w_stop.set();
                    return;
                }

                let wait_handles = [w_wake.raw(), w_stop.raw()];
                while w_running.load(Ordering::Acquire) {
                    let next_frame = {
                        let mut q = w_queue.lock().unwrap_or_else(|p| p.into_inner());
                        let popped = q.pop();
                        if popped.is_none() {
                            w_wake.reset();
                        }
                        popped
                    };
                    if let Some(frame_bytes) = next_frame {
                        if write_exact_overlapped(pipe.raw(), &frame_bytes, &io_evt, &w_stop).is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    let w = unsafe { WaitForMultipleObjects(&wait_handles, false, INFINITE) };
                    if w.0 != WAIT_OBJECT_0.0 {
                        break;
                    }
                }

                w_running.store(false, Ordering::Release);
                unsafe {
                    let _ = DisconnectNamedPipe(pipe.raw());
                }
            })
            .map_err(|e| format!("failed to spawn duplex writer thread: {e}"))?;

        // Reader 线程：管理 `_h2c` 连接 + 解包并异步投递 `MessageBridge`
        let r_running = Arc::clone(&running);
        let r_stop = Arc::clone(&stop_event);
        let r_wake = Arc::clone(&write_wake_event);
        let r_queue = Arc::clone(&outbound);
        let reader_thread = thread::Builder::new()
            .name("t3k-host-pipe-reader".to_string())
            .spawn(move || {
                let pipe = h2c;
                let io_evt = h2c_io_event;
                if connect_overlapped(pipe.raw(), &io_evt, &r_stop).is_err() {
                    r_running.store(false, Ordering::Release);
                    r_stop.set();
                    return;
                }

                while r_running.load(Ordering::Acquire) {
                    let bytes = match read_frame_overlapped(pipe.raw(), frame_limit, &io_evt, &r_stop)
                    {
                        Ok(b) => b,
                        Err(_) => break,
                    };
                    let Ok(text) = String::from_utf8(bytes) else {
                        break;
                    };
                    let Ok(env) = serde_json::from_str::<HostEnvelope>(&text) else {
                        continue;
                    };
                    if env.kind == "shutdown" {
                        break;
                    }
                    if let Some(ref cb) = on_inbound {
                        let _ = catch_unwind(AssertUnwindSafe(|| cb(&env)));
                    }

                    match env.kind.as_str() {
                        "ping" => {
                            let pong = HostEnvelope::pong(env.id);
                            if let Ok(raw) = serde_json::to_vec(&pong)
                                && let Ok(wire) = encode_frame(&raw, frame_limit)
                            {
                                let mut q = r_queue.lock().unwrap_or_else(|p| p.into_inner());
                                if q.push(OutboundPriority::ControlHigh, wire) {
                                    r_wake.set();
                                }
                            }
                        }
                        "rpc" => {
                            if rpc_interceptor.as_ref().is_some_and(|f| f(&env)) {
                                continue;
                            }
                            // 绝不在 Reader 线程同步阻塞处理 RPC：全部走异步工作池
                            let trace_id = env
                                .trace_id
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .or_else(|| {
                                    env.payload
                                        .get("traceId")
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                })
                                .unwrap_or_else(|| t3k_logging::TraceId::generate().as_str().to_string());

                            let req = t3k_extension_sdk::RpcRequest {
                                method: env.method.clone(),
                                trace_id,
                                payload: env.payload.clone(),
                            };
                            let env_id = env.id;
                            let env_target = env.target.clone();
                            let env_method = env.method.clone();
                            let q_cb = Arc::clone(&r_queue);
                            let wake_cb = Arc::clone(&r_wake);

                            bridge.dispatch_async(
                                req,
                                Box::new(move |rpc_resp| {
                                    let resp_val = unwrap_rpc_response_payload(&rpc_resp);
                                    let resp_env = HostEnvelope::rpc_resp(
                                        env_id,
                                        env_target,
                                        env_method,
                                        resp_val,
                                    )
                                    .with_trace_id(rpc_resp.trace_id);
                                    if let Ok(raw) = serde_json::to_vec(&resp_env)
                                        && let Ok(wire) = encode_frame(&raw, frame_limit)
                                    {
                                        let mut q = q_cb.lock().unwrap_or_else(|p| p.into_inner());
                                        if q.push(OutboundPriority::Normal, wire) {
                                            wake_cb.set();
                                        }
                                    }
                                }),
                            );
                        }
                        _ => {}
                    }
                }

                r_running.store(false, Ordering::Release);
                r_stop.set();
                r_wake.set();
                unsafe {
                    let _ = DisconnectNamedPipe(pipe.raw());
                }
            })
            .map_err(|e| format!("failed to spawn duplex reader thread: {e}"))?;

        Ok(Self {
            names,
            running,
            stop_event,
            write_wake_event,
            outbound,
            frame_limit,
            writer_thread: Mutex::new(Some(writer_thread)),
            reader_thread: Mutex::new(Some(reader_thread)),
        })
    }

    pub fn names(&self) -> &DuplexPipeNames {
        &self.names
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// 非阻塞入队发送信封（控制指令自动入高优先级队列）。
    pub fn send_envelope(
        &self,
        env: &HostEnvelope,
        priority: OutboundPriority,
    ) -> Result<(), FramingError> {
        let raw = serde_json::to_vec(env)
            .map_err(|e| FramingError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
        let wire = encode_frame(&raw, self.frame_limit)?;
        let mut q = self.outbound.lock().unwrap_or_else(|p| p.into_inner());
        if q.push(priority, wire) {
            self.write_wake_event.set();
            Ok(())
        } else {
            Err(FramingError::PipeClosed)
        }
    }

    /// 优雅停机：触发 `stop_event` 并由 `CancelIoEx` 毫秒中止所有悬停 I/O，等待双线程退出。
    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
        {
            let mut q = self.outbound.lock().unwrap_or_else(|p| p.into_inner());
            q.closed = true;
        }
        self.stop_event.set();
        self.write_wake_event.set();

        if let Some(h) = self
            .reader_thread
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = h.join();
        }
        if let Some(h) = self
            .writer_thread
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = h.join();
        }
    }
}

impl Drop for DuplexPipeHostSession {
    fn drop(&mut self) {
        self.stop();
    }
}

pub type CliRequestHandler = Arc<dyn Fn(&[u8]) -> Vec<u8> + Send + Sync + 'static>;

struct ActiveClientGuard(Arc<AtomicUsize>);

impl ActiveClientGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let mut cur = counter.load(Ordering::Acquire);
        loop {
            if cur >= limit {
                return None;
            }
            match counter.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(Arc::clone(counter))),
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 多客户端并发 CLI 控制管道服务端 (`\\.\pipe\<ns>_cli_s<sid>_u<tag>`，`PIPE_UNLIMITED_INSTANCES` + OVERLAPPED)。
pub struct CliControlPipeServer {
    names: CliControlPipeNames,
    running: Arc<AtomicBool>,
    stop_event: Arc<ManualResetEvent>,
    active_clients: Arc<AtomicUsize>,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
}

impl CliControlPipeServer {
    pub fn start(
        names: CliControlPipeNames,
        frame_limit: FrameLimit,
        handler: CliRequestHandler,
    ) -> Result<Self, String> {
        Self::start_with_limits(
            names,
            frame_limit,
            handler,
            MAX_CLI_PIPE_CLIENTS,
            CLI_PIPE_READ_TIMEOUT_MS,
        )
    }

    pub fn start_with_limits(
        names: CliControlPipeNames,
        frame_limit: FrameLimit,
        handler: CliRequestHandler,
        max_clients: usize,
        read_timeout_ms: u32,
    ) -> Result<Self, String> {
        let max_clients = max_clients.max(1);
        let read_timeout_ms = read_timeout_ms.max(10);

        // 先创建首个实例以保证立即可连接（Fail-Closed SDDL + FILE_FLAG_FIRST_PIPE_INSTANCE 防抢注 + PIPE_UNLIMITED_INSTANCES）
        let first_pipe = create_overlapped_pipe(
            &names.pipe_name,
            &names.sddl,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_UNLIMITED_INSTANCES,
        )?;

        let running = Arc::new(AtomicBool::new(true));
        let stop_event = Arc::new(ManualResetEvent::new(false)?);
        let active_clients = Arc::new(AtomicUsize::new(0));
        let pipe_name = names.pipe_name.clone();
        let sddl = names.sddl.clone();

        let r_flag = Arc::clone(&running);
        let stop_c = Arc::clone(&stop_event);
        let active_c = Arc::clone(&active_clients);
        let accept_thread = thread::Builder::new()
            .name("t3k-cli-pipe-accept".to_string())
            .spawn(move || {
                let mut cur_pipe = Some(first_pipe);
                // 预创建下一实例保持内核管道对象始终存在，杜绝高并发下瞬态 ERROR_FILE_NOT_FOUND
                let mut spare_pipe = create_overlapped_pipe(
                    &pipe_name,
                    &sddl,
                    PIPE_ACCESS_DUPLEX,
                    PIPE_UNLIMITED_INSTANCES,
                )
                .ok();
                let mut client_workers: Vec<JoinHandle<()>> = Vec::new();
                while r_flag.load(Ordering::Acquire) {
                    let Some(pipe) = cur_pipe.take() else {
                        break;
                    };
                    let Ok(io_evt) = ManualResetEvent::new(false) else {
                        break;
                    };
                    if connect_overlapped(pipe.raw(), &io_evt, &stop_c).is_err() {
                        break;
                    }
                    cur_pipe = spare_pipe.take().or_else(|| {
                        create_overlapped_pipe(
                            &pipe_name,
                            &sddl,
                            PIPE_ACCESS_DUPLEX,
                            PIPE_UNLIMITED_INSTANCES,
                        )
                        .ok()
                    });
                    if spare_pipe.is_none() {
                        spare_pipe = create_overlapped_pipe(
                            &pipe_name,
                            &sddl,
                            PIPE_ACCESS_DUPLEX,
                            PIPE_UNLIMITED_INSTANCES,
                        )
                        .ok();
                    }
                    client_workers.retain(|j| !j.is_finished());

                    let Some(client_guard) =
                        ActiveClientGuard::try_acquire(&active_c, max_clients)
                    else {
                        // 超出有界并发连接上限，立即拒绝断开该连接防线程/句柄耗尽
                        unsafe {
                            let _ = DisconnectNamedPipe(pipe.raw());
                        }
                        drop(pipe);
                        continue;
                    };

                    // 立即在独立线程服务该客户端，同时主循环立刻监听备用实例服务并发 CLI 客户端
                    let h_cb = Arc::clone(&handler);
                    let stop_cli = Arc::clone(&stop_c);
                    let r_cli = Arc::clone(&r_flag);
                    if let Ok(wh) = thread::Builder::new()
                        .name("t3k-cli-pipe-conn".to_string())
                        .spawn(move || {
                            let _active_guard = client_guard;
                            let Ok(c_io_evt) = ManualResetEvent::new(false) else {
                                unsafe {
                                    let _ = DisconnectNamedPipe(pipe.raw());
                                }
                                return;
                            };
                            while r_cli.load(Ordering::Acquire) {
                                let req = match read_frame_overlapped_with_timeout(
                                    pipe.raw(),
                                    frame_limit,
                                    &c_io_evt,
                                    &stop_cli,
                                    read_timeout_ms,
                                ) {
                                    Ok(b) => b,
                                    Err(_) => break,
                                };
                                let resp = match catch_unwind(AssertUnwindSafe(|| h_cb(&req))) {
                                    Ok(r) => r,
                                    Err(_) => {
                                        br#"{"ok":false,"errorCode":"E_TRANSPORT_IO"}"#.to_vec()
                                    }
                                };
                                if write_frame_overlapped(
                                    pipe.raw(),
                                    &resp,
                                    frame_limit,
                                    &c_io_evt,
                                    &stop_cli,
                                )
                                .is_err()
                                {
                                    break;
                                }
                            }
                            unsafe {
                                let _ = DisconnectNamedPipe(pipe.raw());
                            }
                        })
                    {
                        client_workers.push(wh);
                    }
                }
                for wh in client_workers {
                    let _ = wh.join();
                }
            })
            .map_err(|e| format!("failed to spawn CLI pipe accept thread: {e}"))?;

        Ok(Self {
            names,
            running,
            stop_event,
            active_clients,
            accept_thread: Mutex::new(Some(accept_thread)),
        })
    }

    pub fn active_client_count(&self) -> usize {
        self.active_clients.load(Ordering::Acquire)
    }

    pub fn names(&self) -> &CliControlPipeNames {
        &self.names
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
        self.stop_event.set();
        if let Some(h) = self
            .accept_thread
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = h.join();
        }
    }
}

impl Drop for CliControlPipeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Windows CLI 控制管道客户端 (`ControlTransport` 实现)。
pub struct Win32CliPipeTransport {
    pipe_name: String,
}

impl Win32CliPipeTransport {
    pub fn new(pipe_name: impl Into<String>) -> Self {
        Self {
            pipe_name: pipe_name.into(),
        }
    }
}

impl ControlTransport for Win32CliPipeTransport {
    fn endpoint_name(&self) -> &str {
        &self.pipe_name
    }

    fn is_host_online(&self) -> bool {
        let wide = to_wide_null(&self.pipe_name);
        // WaitNamedPipeW(0) 仅探测管道是否存在而不消耗服务端的监听实例句柄
        if unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), 1).as_bool() } {
            return true;
        }
        let gle = unsafe { GetLastError() };
        gle == ERROR_PIPE_BUSY
    }

    fn request_raw(&self, request_bytes: &[u8], limit: FrameLimit) -> Result<Vec<u8>, FramingError> {
        let wide = to_wide_null(&self.pipe_name);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
        let handle = loop {
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            };
            if let Ok(h) = res
                && h != INVALID_HANDLE_VALUE
                && !h.0.is_null()
            {
                break h;
            }
            if std::time::Instant::now() >= deadline {
                return Err(FramingError::PipeClosed);
            }
            let _ = unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), 50) };
            thread::sleep(std::time::Duration::from_millis(5));
        };
        let owned = OwnedHandle(handle);
        crate::framing::write_frame_handle(owned.raw(), request_bytes, limit)?;
        crate::framing::read_frame_handle(owned.raw(), limit)
    }
}

/// 非 Windows 平台 Unix Domain Socket `ControlTransport` 抽象骨架。
#[cfg(not(windows))]
pub mod unix_uds_skeleton {
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};

    use super::ControlTransport;
    use crate::framing::{FrameLimit, FramingError, read_frame, write_frame};

    pub struct UnixSocketControlTransport {
        socket_path: PathBuf,
        endpoint: String,
    }

    impl UnixSocketControlTransport {
        pub fn new(socket_path: impl AsRef<Path>) -> Self {
            let p = socket_path.as_ref().to_path_buf();
            let endpoint = p.to_string_lossy().to_string();
            Self {
                socket_path: p,
                endpoint,
            }
        }
    }

    impl ControlTransport for UnixSocketControlTransport {
        fn endpoint_name(&self) -> &str {
            &self.endpoint
        }

        fn is_host_online(&self) -> bool {
            UnixStream::connect(&self.socket_path).is_ok()
        }

        fn request_raw(
            &self,
            request_bytes: &[u8],
            limit: FrameLimit,
        ) -> Result<Vec<u8>, FramingError> {
            let mut stream = UnixStream::connect(&self.socket_path)?;
            write_frame(&mut stream, request_bytes, limit)?;
            read_frame(&mut stream, limit)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipe_server::DuplexPipeClient;
    use serde_json::json;
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, Instant};

    static HOST_SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn overlapped_duplex_host_handles_async_rpc_priority_cmd_and_cancel_io_shutdown() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        let seq = HOST_SEQ.fetch_add(1, Ordering::AcqRel);
        let channel = format!("ut_ov_duplex_{}_{}", std::process::id(), seq);
        let names = DuplexPipeNames::for_current_session(&ns, &channel, true).unwrap();

        let bridge = Arc::new(MessageBridge::new());
        bridge
            .register_async_fn("host", "slow.add", |req| {
                let a = req.payload["a"].as_i64().unwrap_or(0);
                let b = req.payload["b"].as_i64().unwrap_or(0);
                Ok(json!({ "sum": a + b, "trace": req.trace_id }))
            })
            .unwrap();

        let session = DuplexPipeHostSession::start(
            names.clone(),
            Arc::clone(&bridge),
            FrameLimit::Ui32MiB,
            None,
        )
        .expect("OVERLAPPED duplex host must start");

        let client = DuplexPipeClient::connect(&names, Duration::from_secs(3))
            .expect("sync client must connect to OVERLAPPED host");

        // 1. Ping -> Pong (ControlHigh)
        client.send(&HostEnvelope::ping(11), FrameLimit::Ui32MiB).unwrap();
        let pong = client.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(pong.kind, "pong");
        assert_eq!(pong.id, 11);

        // 2. 异步 RPC + 顶层 traceId 透传 + 裸 result 解包（对齐 NativeUiHostClient.cpp 协议）
        client
            .send(
                &HostEnvelope::rpc(22, "settings", "slow.add", json!({ "a": 13, "b": 29 }))
                    .with_trace_id("tr-ov-22"),
                FrameLimit::Ui32MiB,
            )
            .unwrap();
        let resp = client.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(resp.kind, "rpc_resp");
        assert_eq!(resp.id, 22);
        assert_eq!(resp.trace_id.as_deref(), Some("tr-ov-22"));
        assert_eq!(resp.payload["sum"], 42);
        assert_eq!(resp.payload["trace"], "tr-ov-22");
        assert!(resp.payload.get("data").is_none());

        // 2b. 错误 RPC 必须携带 ok=false/success=false 与结构化 error 对象
        client
            .send(
                &HostEnvelope::rpc(23, "settings", "nonexistent.method", json!({})),
                FrameLimit::Ui32MiB,
            )
            .unwrap();
        let err_resp = client.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(err_resp.kind, "rpc_resp");
        assert_eq!(err_resp.id, 23);
        assert_eq!(err_resp.payload["ok"], false);
        assert_eq!(err_resp.payload["success"], false);
        assert!(err_resp.payload["error"].is_object());

        // 3. 优先级出站帧（Normal 先入队，ControlHigh 后入队优先出站）
        session
            .send_envelope(
                &HostEnvelope::event("*", "evt:normal", json!({})),
                OutboundPriority::Normal,
            )
            .unwrap();
        session
            .send_envelope(
                &HostEnvelope::cmd("*", "cmd:urgent", json!({})),
                OutboundPriority::ControlHigh,
            )
            .unwrap();
        // 注意 Writer 可能在两次入队之间已经先取走第 1 帧，仅断言两条均可无损收到
        let f1 = client.recv(FrameLimit::Ui32MiB).unwrap();
        let f2 = client.recv(FrameLimit::Ui32MiB).unwrap();
        let methods = [f1.method.as_str(), f2.method.as_str()];
        assert!(methods.contains(&"evt:normal") && methods.contains(&"cmd:urgent"));

        // 3b. rpc_interceptor 拦截的自定义 RPC 绝不再回退 MessageBridge 发送重复 UNKNOWN_METHOD 回包
        let seq2 = HOST_SEQ.fetch_add(1, Ordering::AcqRel);
        let ns2 = RuntimeNamespace::from_lookup(|_| None);
        let names2 = DuplexPipeNames::for_current_session(&ns2, &format!("duplex_int_{seq2}"), true).unwrap();
        let bridge2 = Arc::new(MessageBridge::new());
        let saw_intercept = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_c = Arc::clone(&saw_intercept);
        let sess2 = DuplexPipeHostSession::start_with_interceptor(
            names2.clone(),
            bridge2,
            FrameLimit::Ui32MiB,
            None,
            Some(Arc::new(move |env| {
                if env.method == "overlay.delegateWorker" {
                    saw_c.store(true, Ordering::Release);
                    true
                } else {
                    false
                }
            })),
        )
        .unwrap();
        let cli2 = DuplexPipeClient::connect(&names2, Duration::from_secs(3)).unwrap();
        cli2.send(
            &HostEnvelope::rpc(77, "host", "overlay.delegateWorker", json!({})),
            FrameLimit::Ui32MiB,
        )
        .unwrap();
        // 再发一条普通 ping，若先收到 pong 即可证明前面的 rpc 未产出重复 UNKNOWN_METHOD rpc_resp
        cli2.send(&HostEnvelope::ping(78), FrameLimit::Ui32MiB).unwrap();
        let first = cli2.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(first.kind, "pong");
        assert_eq!(first.id, 78);
        assert!(saw_intercept.load(Ordering::Acquire));
        sess2.stop();

        // 4. 在 Reader 悬停等待 ReadFile 期间调用 stop()，验证 CancelIoEx 毫秒停机不阻塞
        let t0 = Instant::now();
        session.stop();
        assert!(t0.elapsed() < Duration::from_millis(500));
        assert!(!session.is_running());
    }

    #[test]
    fn cli_multi_instance_control_pipe_serves_concurrent_clients() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        let id = probe_current_session_identity().unwrap();
        let seq = HOST_SEQ.fetch_add(1, Ordering::AcqRel);
        let mut names = CliControlPipeNames::for_session(&ns, &id, true);
        names.pipe_name = format!("{}_{}", names.pipe_name, seq);

        let srv = CliControlPipeServer::start(
            names.clone(),
            FrameLimit::Request1MiB,
            Arc::new(|req| {
                let text = String::from_utf8_lossy(req);
                format!("ack:{text}").into_bytes()
            }),
        )
        .unwrap();

        let transport = Win32CliPipeTransport::new(names.pipe_name.clone());
        assert!(transport.is_host_online());

        // 并发启动 4 个 CLI 客户端同时请求控制通道
        let mut joins = Vec::new();
        for i in 0..4 {
            let p = names.pipe_name.clone();
            joins.push(thread::spawn(move || {
                let t = Win32CliPipeTransport::new(p);
                let out = t
                    .request_raw(format!("req-{i}").as_bytes(), FrameLimit::Request1MiB)
                    .unwrap();
                assert_eq!(out, format!("ack:req-{i}").into_bytes());
            }));
        }
        for j in joins {
            j.join().unwrap();
        }
        srv.stop();
    }

    #[test]
    fn cli_control_pipe_server_first_instance_rejects_duplicate_squatter() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        let id = probe_current_session_identity().unwrap();
        let seq = HOST_SEQ.fetch_add(1, Ordering::AcqRel);
        let mut names = CliControlPipeNames::for_session(&ns, &id, true);
        names.pipe_name = format!("{}_first_inst_{}", names.pipe_name, seq);

        let srv = CliControlPipeServer::start(
            names.clone(),
            FrameLimit::Request1MiB,
            Arc::new(|req| req.to_vec()),
        )
        .expect("first CLI control pipe server must start");

        let dup = CliControlPipeServer::start(
            names,
            FrameLimit::Request1MiB,
            Arc::new(|req| req.to_vec()),
        );
        assert!(dup.is_err(), "duplicate CliControlPipeServer must fail closed");

        srv.stop();
    }

    #[test]
    fn cli_control_pipe_server_enforces_client_cap_and_read_timeout() {
        assert_eq!(MAX_CLI_PIPE_CLIENTS, 16);

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let id = probe_current_session_identity().unwrap();
        let seq = HOST_SEQ.fetch_add(1, Ordering::AcqRel);
        let mut names = CliControlPipeNames::for_session(&ns, &id, true);
        names.pipe_name = format!("{}_cap_timeout_{}", names.pipe_name, seq);

        // 上限 2 个并发连接 + 300ms 读取超时，验证慢连接不永久占用工作线程
        let srv = CliControlPipeServer::start_with_limits(
            names.clone(),
            FrameLimit::Request1MiB,
            Arc::new(|req| req.to_vec()),
            2,
            300,
        )
        .unwrap();

        let open_raw_client = |pipe_name: &str| -> OwnedHandle {
            let wide = to_wide_null(pipe_name);
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let res = unsafe {
                    CreateFileW(
                        PCWSTR(wide.as_ptr()),
                        FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        None,
                    )
                };
                if let Ok(h) = res
                    && h != INVALID_HANDLE_VALUE
                    && !h.0.is_null()
                {
                    return OwnedHandle(h);
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out opening raw client pipe"
                );
                let _ = unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), 50) };
                thread::sleep(Duration::from_millis(5));
            }
        };

        // 占用全部 2 个名额且故意不发送数据（模拟慢连接）
        let c1 = open_raw_client(&names.pipe_name);
        let c2 = open_raw_client(&names.pipe_name);

        // 等服务端接收并进入 worker 计数
        let wait_start = Instant::now();
        while srv.active_client_count() < 2 && wait_start.elapsed() < Duration::from_millis(500) {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(srv.active_client_count(), 2);

        // 第 3 个客户端连入在上限内立即被拒，绝不突破上限
        let c3 = open_raw_client(&names.pipe_name);
        let mut probe_buf = [0u8; 4];
        let mut got = 0u32;
        let r3 = unsafe { ReadFile(c3.raw(), Some(&mut probe_buf), Some(&mut got), None) };
        assert!(r3.is_err() || got == 0);
        assert!(srv.active_client_count() <= 2);
        drop(c3);

        // 等待超过 300ms 读超时，慢连接 c1/c2 必须被自动断开回收槽位
        let drain_start = Instant::now();
        while srv.active_client_count() > 0 && drain_start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(srv.active_client_count(), 0);
        drop(c1);
        drop(c2);

        // 回收槽位后新正常客户端可立即请求成功
        let transport = Win32CliPipeTransport::new(names.pipe_name.clone());
        let resp = transport
            .request_raw(b"after-timeout", FrameLimit::Request1MiB)
            .unwrap();
        assert_eq!(resp, b"after-timeout");

        srv.stop();
    }
}

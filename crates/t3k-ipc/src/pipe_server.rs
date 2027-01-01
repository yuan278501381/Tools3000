//! 基于 `t3k-isolation`（SessionID + UserSID + Fail-Closed Medium-IL SDDL）的双单向
//! Named Pipe 全双工服务端 (`DuplexPipeServer`) 与回环客户端 (`DuplexPipeClient`)。
//!
//! 信道拓扑（与 `src/ui_shared/ipc_client/src/pipe_transport.rs` 100% 一致）：
//! - `{prefix}_c2h`：服务端只写 (`PIPE_ACCESS_OUTBOUND`) -> 客户端只读 (`FILE_GENERIC_READ`)；
//! - `{prefix}_h2c`：服务端只读 (`PIPE_ACCESS_INBOUND`) <- 客户端只写 (`FILE_GENERIC_WRITE`)；
//! - 帧格式：4 字节小端 `u32` 长度前缀 + UTF-8 JSON `HostEnvelope`。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use t3k_isolation::{
    RuntimeNamespace, SessionIdentity, build_current_user_pipe_sddl,
    probe_current_session_identity,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
    PIPE_ACCESS_OUTBOUND,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::core::PCWSTR;

use crate::bridge::MessageBridge;
use crate::constants::PIPE_KERNEL_BUFFER_BYTES;
use crate::envelope::HostEnvelope;
use crate::framing::{FrameLimit, FramingError, read_frame_handle, write_frame_handle};

/// 双单向命名管道端点对名称（由 `t3k-isolation` 按 `RuntimeNamespace + SessionID + UserSID` 派生）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplexPipeNames {
    pub prefix: String,
    pub c2h_pipe: String,
    pub h2c_pipe: String,
    pub sddl: String,
}

impl DuplexPipeNames {
    /// 使用 `t3k-isolation` 为当前会话与用户生成物理隔离管道对名称及 Fail-Closed Medium-IL SDDL。
    pub fn for_session(
        ns: &RuntimeNamespace,
        channel: &str,
        identity: &SessionIdentity,
        medium_il: bool,
    ) -> Self {
        let prefix = ns.scoped_pipe_name(channel, identity.session_id, &identity.user_sid);
        let sddl = build_current_user_pipe_sddl(&identity.user_sid, medium_il);
        Self {
            c2h_pipe: format!("{prefix}_c2h"),
            h2c_pipe: format!("{prefix}_h2c"),
            prefix,
            sddl,
        }
    }

    /// 便捷入口：自动探测当前 Windows 会话与用户 SID。
    pub fn for_current_session(
        ns: &RuntimeNamespace,
        channel: &str,
        medium_il: bool,
    ) -> Result<Self, String> {
        let identity = probe_current_session_identity()?;
        Ok(Self::for_session(ns, channel, &identity, medium_il))
    }
}

struct OwnedPipeHandle(HANDLE);
unsafe impl Send for OwnedPipeHandle {}
unsafe impl Sync for OwnedPipeHandle {}

impl OwnedPipeHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedPipeHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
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
            return Err(format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed for SDDL: {sddl}"));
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
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.raw.0)));
            }
            self.raw.0 = std::ptr::null_mut();
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn create_secure_unidirectional_pipe(
    pipe_name: &str,
    sddl: &str,
    open_mode: FILE_FLAGS_AND_ATTRIBUTES,
) -> Result<OwnedPipeHandle, String> {
    let wide = to_wide_null(pipe_name);
    let mut sd = OwnedSecurityDescriptor::from_sddl(sddl)?;
    let sa = sd.as_security_attributes();
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide.as_ptr()),
            open_mode,
            pipe_mode,
            1,
            PIPE_KERNEL_BUFFER_BYTES,
            PIPE_KERNEL_BUFFER_BYTES,
            0,
            Some(&sa),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.0.is_null() {
        return Err(format!("CreateNamedPipeW failed for {pipe_name}"));
    }
    Ok(OwnedPipeHandle(handle))
}

fn connect_named_pipe_checked(handle: HANDLE) -> Result<(), String> {
    let res = unsafe { ConnectNamedPipe(handle, None) };
    match res {
        Ok(()) => Ok(()),
        Err(err) if err.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(()),
        Err(err) => Err(format!("ConnectNamedPipe failed: {err}")),
    }
}

/// 全双工双单向 Named Pipe 服务端。
pub struct DuplexPipeServer {
    names: DuplexPipeNames,
    running: Arc<AtomicBool>,
    c2h_handle: Arc<Mutex<Option<OwnedPipeHandle>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl DuplexPipeServer {
    /// 创建并启动双单向隔离 Named Pipe 服务端（安全 SDDL + 拒绝远端 SMB 客户端），
    /// 连接建立后自动将收到的 `rpc` / `ping` 信封交由 `MessageBridge` 路由并回传。
    pub fn start(
        names: DuplexPipeNames,
        bridge: Arc<MessageBridge>,
        frame_limit: FrameLimit,
    ) -> Result<Self, String> {
        let c2h = create_secure_unidirectional_pipe(
            &names.c2h_pipe,
            &names.sddl,
            PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
        )?;
        let h2c = create_secure_unidirectional_pipe(
            &names.h2c_pipe,
            &names.sddl,
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
        )?;

        let running = Arc::new(AtomicBool::new(true));
        let c2h_slot = Arc::new(Mutex::new(Some(c2h)));

        let running_bg = Arc::clone(&running);
        let c2h_bg = Arc::clone(&c2h_slot);
        let worker = thread::Builder::new()
            .name("t3k-ipc-pipe-server".to_string())
            .spawn(move || {
                // 等待客户端同时连接 c2h（只读）与 h2c（只写）
                let c2h_raw = {
                    let guard = c2h_bg.lock().unwrap_or_else(|p| p.into_inner());
                    guard.as_ref().map(OwnedPipeHandle::raw)
                };
                let Some(c2h_raw) = c2h_raw else {
                    return;
                };
                if connect_named_pipe_checked(c2h_raw).is_err() {
                    running_bg.store(false, Ordering::Release);
                    return;
                }
                if connect_named_pipe_checked(h2c.raw()).is_err() {
                    running_bg.store(false, Ordering::Release);
                    return;
                }

                // 服务端读循环：从 h2c 读取客户端上行帧，交由 MessageBridge 路由并经 c2h 写回
                while running_bg.load(Ordering::Acquire) {
                    let bytes = match read_frame_handle(h2c.raw(), frame_limit) {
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
                    if let Some(resp_env) = bridge.handle_envelope(&env)
                        && let Ok(resp_json) = serde_json::to_string(&resp_env)
                    {
                        let guard = c2h_bg.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(ref writer) = *guard
                            && write_frame_handle(writer.raw(), resp_json.as_bytes(), frame_limit)
                                .is_err()
                        {
                            break;
                        }
                    }
                }

                running_bg.store(false, Ordering::Release);
                unsafe {
                    let _ = DisconnectNamedPipe(h2c.raw());
                }
                if let Ok(guard) = c2h_bg.lock()
                    && let Some(ref writer) = *guard
                {
                    unsafe {
                        let _ = DisconnectNamedPipe(writer.raw());
                    }
                }
            })
            .map_err(|e| format!("failed to spawn pipe server thread: {e}"))?;

        Ok(Self {
            names,
            running,
            c2h_handle: c2h_slot,
            worker: Mutex::new(Some(worker)),
        })
    }

    pub fn names(&self) -> &DuplexPipeNames {
        &self.names
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// 服务端主动向已连接客户端推送单向事件或指令信封（如 `theme:changed` / `shutdown`）。
    pub fn send_envelope(
        &self,
        env: &HostEnvelope,
        frame_limit: FrameLimit,
    ) -> Result<(), FramingError> {
        let json_str = serde_json::to_string(env)
            .map_err(|e| FramingError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
        let guard = self.c2h_handle.lock().unwrap_or_else(|p| p.into_inner());
        let Some(ref writer) = *guard else {
            return Err(FramingError::PipeClosed);
        };
        write_frame_handle(writer.raw(), json_str.as_bytes(), frame_limit)
    }

    /// 请求停止并等待服务端工作线程退出。
    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
        let _ = self.send_envelope(&HostEnvelope::shutdown(), FrameLimit::Request1MiB);
        if let Some(handle) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = handle.join();
        }
        let mut slot = self.c2h_handle.lock().unwrap_or_else(|p| p.into_inner());
        *slot = None;
    }
}

impl Drop for DuplexPipeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 与 `DuplexPipeServer` 配对的全双工同步/测试客户端。
pub struct DuplexPipeClient {
    c2h_reader: OwnedPipeHandle,
    h2c_writer: OwnedPipeHandle,
}

impl DuplexPipeClient {
    fn open_with_retry(pipe_name: &str, access: u32, timeout: Duration) -> Result<OwnedPipeHandle, String> {
        let wide = to_wide_null(pipe_name);
        let start = Instant::now();
        loop {
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    access,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            };
            if let Ok(handle) = res
                && handle != INVALID_HANDLE_VALUE
                && !handle.0.is_null()
            {
                return Ok(OwnedPipeHandle(handle));
            }
            if start.elapsed() >= timeout {
                return Err(format!("timed out connecting to pipe: {pipe_name}"));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// 连接双单向命名管道服务端。
    pub fn connect(names: &DuplexPipeNames, timeout: Duration) -> Result<Self, String> {
        let c2h_reader = Self::open_with_retry(&names.c2h_pipe, FILE_GENERIC_READ.0, timeout)?;
        let h2c_writer = Self::open_with_retry(&names.h2c_pipe, FILE_GENERIC_WRITE.0, timeout)?;
        Ok(Self {
            c2h_reader,
            h2c_writer,
        })
    }

    /// 发送一条信封到服务端。
    pub fn send(
        &self,
        env: &HostEnvelope,
        frame_limit: FrameLimit,
    ) -> Result<(), FramingError> {
        let raw = serde_json::to_string(env)
            .map_err(|e| FramingError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
        write_frame_handle(self.h2c_writer.raw(), raw.as_bytes(), frame_limit)
    }

    /// 从服务端读取下一条下行信封。
    pub fn recv(&self, frame_limit: FrameLimit) -> Result<HostEnvelope, FramingError> {
        let bytes = read_frame_handle(self.c2h_reader.raw(), frame_limit)?;
        let text = String::from_utf8(bytes).map_err(FramingError::InvalidUtf8)?;
        serde_json::from_str::<HostEnvelope>(&text)
            .map_err(|e| FramingError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicU64;

    static PIPE_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn loopback_duplex_named_pipe_roundtrip_with_isolation_sddl_and_message_bridge() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        let seq = PIPE_TEST_SEQ.fetch_add(1, Ordering::AcqRel);
        let pid = std::process::id();
        let channel = format!("ut_duplex_{pid}_{seq}");
        let names = DuplexPipeNames::for_current_session(&ns, &channel, true)
            .expect("must derive scoped pipe names and Medium-IL SDDL");
        assert!(names.c2h_pipe.ends_with("_c2h"));
        assert!(names.h2c_pipe.ends_with("_h2c"));
        assert!(names.sddl.contains("S:(ML;;NW;;;ME)"));

        let bridge = Arc::new(MessageBridge::new());
        bridge
            .register_fn("ipc_test", "math.mul", |req| {
                let a = req.payload["a"].as_i64().unwrap_or(0);
                let b = req.payload["b"].as_i64().unwrap_or(0);
                Ok(json!({ "product": a * b, "echoTrace": req.trace_id }))
            })
            .unwrap();

        let server = DuplexPipeServer::start(
            names.clone(),
            Arc::clone(&bridge),
            FrameLimit::Ui32MiB,
        )
        .expect("server must start");

        let client = DuplexPipeClient::connect(&names, Duration::from_secs(3))
            .expect("client must connect to local isolated duplex pipe");

        // 1. Hello 握手
        client
            .send(&HostEnvelope::hello(json!({ "engine": "gpui" })), FrameLimit::Ui32MiB)
            .unwrap();

        // 2. Ping -> Pong 往返
        client
            .send(&HostEnvelope::ping(101), FrameLimit::Ui32MiB)
            .unwrap();
        let pong = client.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(pong.kind, "pong");
        assert_eq!(pong.id, 101);

        // 3. RPC -> MessageBridge 路由 -> rpc_resp 往返 + TraceID 透传
        client
            .send(
                &HostEnvelope::rpc(
                    202,
                    "settings",
                    "math.mul",
                    json!({ "a": 6, "b": 7, "traceId": "tr-pipe-loopback" }),
                ),
                FrameLimit::Ui32MiB,
            )
            .unwrap();
        let resp = client.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(resp.kind, "rpc_resp");
        assert_eq!(resp.id, 202);
        assert_eq!(resp.method, "math.mul");
        assert_eq!(resp.payload["ok"], true);
        assert_eq!(resp.payload["traceId"], "tr-pipe-loopback");
        assert_eq!(resp.payload["data"]["product"], 42);
        assert_eq!(resp.payload["data"]["echoTrace"], "tr-pipe-loopback");

        // 4. 服务端主动推送事件 -> 客户端接收
        server
            .send_envelope(
                &HostEnvelope::event("*", "appearance:changed", json!({ "dark": true })),
                FrameLimit::Ui32MiB,
            )
            .unwrap();
        let evt = client.recv(FrameLimit::Ui32MiB).unwrap();
        assert_eq!(evt.kind, "event");
        assert_eq!(evt.method, "appearance:changed");
        assert_eq!(evt.payload["dark"], true);

        // 5. 优雅关闭
        client
            .send(&HostEnvelope::shutdown(), FrameLimit::Ui32MiB)
            .unwrap();
        server.stop();
        assert!(!server.is_running());
    }

    #[test]
    fn duplex_pipe_server_first_instance_rejects_duplicate_squatter() {
        let ns = RuntimeNamespace::from_lookup(|_| None);
        let seq = PIPE_TEST_SEQ.fetch_add(1, Ordering::AcqRel);
        let pid = std::process::id();
        let channel = format!("ut_duplex_first_inst_{pid}_{seq}");
        let names = DuplexPipeNames::for_current_session(&ns, &channel, true)
            .expect("must derive scoped pipe names");

        let bridge = Arc::new(MessageBridge::new());
        let first = DuplexPipeServer::start(names.clone(), Arc::clone(&bridge), FrameLimit::Ui32MiB)
            .expect("first server instance must start");

        // 同名管道二次创建必须因 FILE_FLAG_FIRST_PIPE_INSTANCE 失败关闭
        let dup = DuplexPipeServer::start(names.clone(), Arc::clone(&bridge), FrameLimit::Ui32MiB);
        assert!(dup.is_err(), "duplicate DuplexPipeServer must fail closed");

        // 连接首个实例并优雅停机（DuplexPipeServer 为同步阻塞 ConnectNamedPipe）
        let client = DuplexPipeClient::connect(&names, Duration::from_secs(3))
            .expect("client must connect to first server");
        client
            .send(&HostEnvelope::shutdown(), FrameLimit::Ui32MiB)
            .unwrap();
        first.stop();
    }
}

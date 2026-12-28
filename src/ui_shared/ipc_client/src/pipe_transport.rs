// ─────────────────────────────────────────────────────────────────────────────
// pipe_transport.rs — 跨引擎共享双单向 Named Pipe 全双工传输层 + 父进程看门狗
//
// 职责：
//   - 与 C++ NativeUiHostClient 建立长度前缀 (u32 LE) + UTF-8 JSON 全双工信道；
//   - 统一被 Slint 宿主 (Tools3000_UiHost.exe)、GPUI 宿主 (Tools3000_GpuiHost.exe)
//     以及未来任意隔离 UI 进程共享，彻底消除多引擎间重复手写 Win32 管道代码。
// ─────────────────────────────────────────────────────────────────────────────

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, OpenProcess, PROCESS_SYNCHRONIZE, SetThreadPriority,
    THREAD_PRIORITY_ABOVE_NORMAL, WaitForSingleObject,
};

use crate::envelope::{dispatch_inbound_json, set_outbound_sender};

const MAX_IPC_FRAME_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HostPipeArgs {
    pub c2h_pipe: String,
    pub h2c_pipe: String,
    pub parent_pid: u32,
}

/// 解析由 C++ NativeUiHostClient 传入的标准命令行参数：
///   - 主线标准格式：`--pipe <pipePrefix> --parent-pid <pid>`（自动展开为 `<prefix>_c2h` 与 `<prefix>_h2c`）
///   - 兼容显式双管格式：`--c2h <pipe> --h2c <pipe> --parent-pid <pid>`
pub fn parse_host_pipe_args<I, S>(args: I) -> Option<HostPipeArgs>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let list: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut pipe_prefix = String::new();
    let mut c2h = String::new();
    let mut h2c = String::new();
    let mut parent_pid: u32 = 0;

    let mut i = 0;
    while i < list.len() {
        match list[i].as_str() {
            "--pipe" if i + 1 < list.len() => {
                pipe_prefix = list[i + 1].clone();
                i += 2;
            }
            "--c2h" if i + 1 < list.len() => {
                c2h = list[i + 1].clone();
                i += 2;
            }
            "--h2c" if i + 1 < list.len() => {
                h2c = list[i + 1].clone();
                i += 2;
            }
            "--parent-pid" if i + 1 < list.len() => {
                parent_pid = list[i + 1].parse::<u32>().unwrap_or(0);
                i += 2;
            }
            _ => i += 1,
        }
    }

    if !pipe_prefix.is_empty() {
        if c2h.is_empty() {
            c2h = format!("{pipe_prefix}_c2h");
        }
        if h2c.is_empty() {
            h2c = format!("{pipe_prefix}_h2c");
        }
    }

    if c2h.is_empty() || h2c.is_empty() {
        return None;
    }
    Some(HostPipeArgs {
        c2h_pipe: c2h,
        h2c_pipe: h2c,
        parent_pid,
    })
}

struct PipeHandle(HANDLE);
unsafe impl Send for PipeHandle {}
unsafe impl Sync for PipeHandle {}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn connect_pipe_with_retry(pipe_name: &str, access: u32, timeout_ms: u64) -> Result<PipeHandle, String> {
    let wide = to_wide_null(pipe_name);
    let start = std::time::Instant::now();
    loop {
        let h = unsafe {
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
        if let Ok(handle) = h
            && handle != INVALID_HANDLE_VALUE
            && !handle.0.is_null()
        {
            return Ok(PipeHandle(handle));
        }
        if start.elapsed() >= Duration::from_millis(timeout_ms) {
            return Err(format!("timed out connecting pipe: {pipe_name}"));
        }
        thread::sleep(Duration::from_millis(15));
    }
}

fn write_exact(handle: HANDLE, mut data: &[u8]) -> bool {
    while !data.is_empty() {
        let chunk = data.len().min(1 << 20);
        let mut written: u32 = 0;
        let ok = unsafe { WriteFile(handle, Some(&data[..chunk]), Some(&mut written), None).is_ok() };
        if !ok || written == 0 {
            return false;
        }
        data = &data[written as usize..];
    }
    true
}

fn read_exact(handle: HANDLE, mut buf: &mut [u8]) -> bool {
    while !buf.is_empty() {
        let chunk = buf.len().min(1 << 20);
        let mut read: u32 = 0;
        let ok = unsafe { ReadFile(handle, Some(&mut buf[..chunk]), Some(&mut read), None).is_ok() };
        if !ok || read == 0 {
            return false;
        }
        buf = &mut buf[read as usize..];
    }
    true
}

pub fn encode_ipc_frame(json_text: &str) -> Vec<u8> {
    let bytes = json_text.as_bytes();
    let len = bytes.len() as u32;
    let mut out = Vec::with_capacity(4 + bytes.len());
    let _ = out.write_all(&len.to_le_bytes());
    let _ = out.write_all(bytes);
    out
}

pub fn decode_ipc_frame<R: Read>(reader: &mut R) -> std::io::Result<String> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid IPC frame length",
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    String::from_utf8(payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

pub struct PipeSessionHandle {
    running: Arc<AtomicBool>,
}

impl PipeSessionHandle {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
        set_outbound_sender(None);
    }
}

/// 启动与主进程 C++ NativeUiHostClient 的全双工会话，自动发送 `hello` 握手包并监听父进程退出
pub fn start_duplex_pipe_session(
    args: HostPipeArgs,
    hello_payload: Value,
    on_shutdown: Arc<dyn Fn() + Send + Sync + 'static>,
) -> Result<PipeSessionHandle, String> {
    let c2h = connect_pipe_with_retry(&args.c2h_pipe, FILE_GENERIC_READ.0, 4000)?;
    let h2c = connect_pipe_with_retry(&args.h2c_pipe, FILE_GENERIC_WRITE.0, 4000)?;

    let running = Arc::new(AtomicBool::new(true));
    let (tx, rx) = mpsc::channel::<String>();

    let tx_sender = tx.clone();
    set_outbound_sender(Some(Arc::new(move |msg: &str| {
        let _ = tx_sender.send(msg.to_string());
    })));

    // 写线程：串行发送 u32 LE 长度前缀 + UTF-8 JSON 帧
    let running_w = running.clone();
    let on_shutdown_w = on_shutdown.clone();
    thread::Builder::new()
        .name("t3k-ipc-writer".to_string())
        .spawn(move || {
            let pipe = h2c;
            while running_w.load(Ordering::Acquire) {
                match rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(frame_json) => {
                        let wire = encode_ipc_frame(&frame_json);
                        if !write_exact(pipe.0, &wire) {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            running_w.store(false, Ordering::Release);
            on_shutdown_w();
        })
        .map_err(|e| format!("failed to spawn writer thread: {e}"))?;

    // 读线程：持续消费下行指令/RPC 响应，遇到 shutdown 或断管自动回调退出
    let running_r = running.clone();
    let on_shutdown_r = on_shutdown.clone();
    thread::Builder::new()
        .name("t3k-ipc-reader".to_string())
        .spawn(move || {
            // 提升管道下行接收线程优先级，确保高 CPU 满载下手势控制帧与实时点流第一时间送达
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            }
            let pipe = c2h;
            let mut len_buf = [0u8; 4];
            while running_r.load(Ordering::Acquire) {
                if !read_exact(pipe.0, &mut len_buf) {
                    break;
                }
                let len = u32::from_le_bytes(len_buf) as usize;
                if len == 0 || len > MAX_IPC_FRAME_BYTES {
                    break;
                }
                let mut body = vec![0u8; len];
                if !read_exact(pipe.0, &mut body) {
                    break;
                }
                if let Ok(text) = String::from_utf8(body) {
                    let is_shutdown = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v.get("kind").and_then(Value::as_str).map(|k| k == "shutdown"))
                        .unwrap_or(false);
                    if is_shutdown {
                        break;
                    }
                    dispatch_inbound_json(&text);
                }
            }
            running_r.store(false, Ordering::Release);
            on_shutdown_r();
        })
        .map_err(|e| format!("failed to spawn reader thread: {e}"))?;

    // 父进程 PID 看门狗：主进程异常崩溃时立即优雅退出，绝不留孤儿 UI 进程
    if args.parent_pid != 0 {
        let running_p = running.clone();
        let on_shutdown_p = on_shutdown.clone();
        let parent_pid = args.parent_pid;
        thread::Builder::new()
            .name("t3k-parent-watchdog".to_string())
            .spawn(move || unsafe {
                if let Ok(proc_h) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid)
                    && !proc_h.is_invalid()
                    && !proc_h.0.is_null()
                {
                    let w = WaitForSingleObject(proc_h, windows::Win32::System::Threading::INFINITE);
                    let _ = CloseHandle(proc_h);
                    if w == WAIT_OBJECT_0 && running_p.swap(false, Ordering::AcqRel) {
                        on_shutdown_p();
                    }
                }
            })
            .ok();
    }

    // 立即发送 hello 握手帧完成双向认证
    let hello = json!({
        "kind": "hello",
        "id": 0,
        "target": "host",
        "method": "ready",
        "payload": hello_payload,
    });
    let _ = tx.send(hello.to_string());

    Ok(PipeSessionHandle { running })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parse_host_pipe_args_handles_standard_flags() {
        let parsed = parse_host_pipe_args([
            "Tools3000_GpuiHost.exe",
            "--c2h",
            r"\\.\pipe\Tools3000_GpuiHost_c2h_1",
            "--h2c",
            r"\\.\pipe\Tools3000_GpuiHost_h2c_1",
            "--parent-pid",
            "4242",
        ])
        .expect("should parse");
        assert_eq!(parsed.c2h_pipe, r"\\.\pipe\Tools3000_GpuiHost_c2h_1");
        assert_eq!(parsed.h2c_pipe, r"\\.\pipe\Tools3000_GpuiHost_h2c_1");
        assert_eq!(parsed.parent_pid, 4242);
    }

    #[test]
    fn parse_host_pipe_args_handles_cpp_pipe_prefix_flag() {
        let parsed = parse_host_pipe_args([
            "Tools3000_GpuiHost.exe",
            "--pipe",
            r"\\.\pipe\Tools3000_GpuiHost_26352_1",
            "--parent-pid",
            "26352",
            "--app-dir",
            r"C:\repo\Tools3000\build\bin\Release",
        ])
        .expect("must parse C++ --pipe prefix");
        assert_eq!(parsed.c2h_pipe, r"\\.\pipe\Tools3000_GpuiHost_26352_1_c2h");
        assert_eq!(parsed.h2c_pipe, r"\\.\pipe\Tools3000_GpuiHost_26352_1_h2c");
        assert_eq!(parsed.parent_pid, 26352);
    }

    #[test]
    fn ipc_frame_roundtrip_preserves_utf8_payload() {
        let src = r#"{"kind":"cmd","target":"search","method":"show","payload":{"query":"测试中文"}}"#;
        let wire = encode_ipc_frame(src);
        let mut cursor = Cursor::new(wire);
        let decoded = decode_ipc_frame(&mut cursor).expect("decode");
        assert_eq!(decoded, src);
    }
}

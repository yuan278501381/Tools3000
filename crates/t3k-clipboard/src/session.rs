//! 全进程互斥 `ScopedClipboardSession`。
//!
//! 架构安全红线：
//! - Win32 `OpenClipboard(nullptr)` 在同进程多线程并发调用时会互相抢占并提前 `CloseClipboard()`，
//!   导致另一线程持有的 `GlobalLock` 指针发生 Use-After-Free (`0xC0000005`)；
//! - `ScopedClipboardSession` 通过进程级互斥原语 + OS 剪贴板句柄 RAII 一体化封装，
//!   在 `Drop` 与 `close()` 中物理保证 **先 `CloseClipboard()` 再释放进程互斥锁**；
//! - 失败重试退避睡眠期间先释放进程互斥锁，避免阻塞同进程其它读取线程。

use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::constants::DEFAULT_CLIPBOARD_RETRY_DELAY_MS;

/// 进程级可限时排他互斥锁（支持阻塞、0ms 非阻塞试探与有界超时）。
pub struct ProcessClipboardLock {
    state: Mutex<bool>,
    cv: Condvar,
}

impl Default for ProcessClipboardLock {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessClipboardLock {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    /// 获取进程级全局唯一剪贴板锁单例。
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<ProcessClipboardLock> = OnceLock::new();
        GLOBAL.get_or_init(Self::new)
    }

    /// 申请锁：
    /// - `timeout = None`：阻塞等待直至获取；
    /// - `timeout = Some(Duration::ZERO)`：0ms 非阻塞试探（供 UI 主线程零阻塞防抖回调使用）；
    /// - `timeout = Some(d)`：最多等待 `d`。
    pub fn try_acquire(&self, timeout: Option<Duration>) -> Option<ProcessClipboardGuard<'_>> {
        let mut locked = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if !*locked {
            *locked = true;
            return Some(ProcessClipboardGuard { lock: self });
        }
        match timeout {
            Some(d) if d.is_zero() => None,
            None => {
                while *locked {
                    locked = self.cv.wait(locked).unwrap_or_else(|p| p.into_inner());
                }
                *locked = true;
                Some(ProcessClipboardGuard { lock: self })
            }
            Some(limit) => {
                let deadline = Instant::now() + limit;
                while *locked {
                    let now = Instant::now();
                    if now >= deadline {
                        return None;
                    }
                    let (next, _) = self
                        .cv
                        .wait_timeout(locked, deadline - now)
                        .unwrap_or_else(|p| p.into_inner());
                    locked = next;
                }
                *locked = true;
                Some(ProcessClipboardGuard { lock: self })
            }
        }
    }

    fn release(&self) {
        let mut locked = self.state.lock().unwrap_or_else(|p| p.into_inner());
        *locked = false;
        self.cv.notify_one();
    }
}

/// 进程剪贴板锁 RAII 守卫。
pub struct ProcessClipboardGuard<'a> {
    lock: &'a ProcessClipboardLock,
}

impl Drop for ProcessClipboardGuard<'_> {
    fn drop(&mut self) {
        self.lock.release();
    }
}

/// OS 级剪贴板开关抽象（依赖倒置接口，支持生产 Win32 实现与确定性析构时序测试桩）。
pub trait ClipboardOsOps: Send + Sync {
    fn open_clipboard(&self, owner_hwnd: usize) -> Result<(), u32>;
    fn close_clipboard(&self);
    fn on_lock_acquired(&self) {}
    fn on_lock_releasing(&self) {}
}

/// 生产环境 Win32 `OpenClipboard` / `CloseClipboard` 实现（基于 `windows 0.101.0`）。
#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32ClipboardOsOps;

#[cfg(windows)]
impl ClipboardOsOps for Win32ClipboardOsOps {
    fn open_clipboard(&self, owner_hwnd: usize) -> Result<(), u32> {
        use windows::Win32::Foundation::{GetLastError, HWND};
        use windows::Win32::System::DataExchange::OpenClipboard;

        let hwnd = if owner_hwnd == 0 {
            None
        } else {
            Some(HWND(owner_hwnd as *mut core::ffi::c_void))
        };
        // SAFETY: 标准 Win32 OpenClipboard 调用，已由进程级互斥锁序列化保护。
        unsafe {
            if OpenClipboard(hwnd).is_ok() {
                Ok(())
            } else {
                Err(GetLastError().0)
            }
        }
    }

    fn close_clipboard(&self) {
        use windows::Win32::System::DataExchange::CloseClipboard;
        // SAFETY: 仅在 open_clipboard 成功且进程锁仍持有期间成对调用一次。
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// 全进程互斥 + Win32 `OpenClipboard`/`CloseClipboard` 一体化 RAII 会话。
///
/// 物理铁律：析构顺序严格先执行 `CloseClipboard()`，再释放进程内互斥锁！
pub struct ScopedClipboardSession<'a, O: ClipboardOsOps> {
    lock: &'a ProcessClipboardLock,
    ops: O,
    os_opened: bool,
    last_error: u32,
    proc_guard: Option<ProcessClipboardGuard<'a>>,
}

#[cfg(windows)]
impl ScopedClipboardSession<'static, Win32ClipboardOsOps> {
    /// 创建绑定全局进程互斥锁与 Win32 剪贴板 API 的生产会话。
    pub fn new_win32() -> Self {
        Self::with_lock_and_ops(ProcessClipboardLock::global(), Win32ClipboardOsOps)
    }
}

impl<'a, O: ClipboardOsOps> ScopedClipboardSession<'a, O> {
    pub fn with_lock_and_ops(lock: &'a ProcessClipboardLock, ops: O) -> Self {
        Self {
            lock,
            ops,
            os_opened: false,
            last_error: 0,
            proc_guard: None,
        }
    }

    #[inline]
    pub fn is_open(&self) -> bool {
        self.os_opened && self.proc_guard.is_some()
    }

    #[inline]
    pub fn last_error(&self) -> u32 {
        self.last_error
    }

    /// 显式打开剪贴板会话（支持非阻塞与有界重试；重试退避期间绝不占用进程锁）。
    pub fn open(
        &mut self,
        owner_hwnd: usize,
        max_attempts: u32,
        retry_delay_ms: u64,
        process_lock_timeout: Option<Duration>,
    ) -> bool {
        self.close();
        let attempts = max_attempts.max(1);
        let delay = if retry_delay_ms == 0 {
            DEFAULT_CLIPBOARD_RETRY_DELAY_MS
        } else {
            retry_delay_ms
        };

        for attempt in 0..attempts {
            if let Some(guard) = self.lock.try_acquire(process_lock_timeout) {
                self.ops.on_lock_acquired();
                match self.ops.open_clipboard(owner_hwnd) {
                    Ok(()) => {
                        self.proc_guard = Some(guard);
                        self.os_opened = true;
                        self.last_error = 0;
                        return true;
                    }
                    Err(err) => {
                        self.last_error = err;
                        self.ops.on_lock_releasing();
                        // 在退避睡眠前立即释放进程锁，严防阻塞同进程其他线程
                        drop(guard);
                    }
                }
            } else {
                // 进程锁被同进程其他线程占用（如 0ms 非阻塞试探）
                self.last_error = 5; // ERROR_ACCESS_DENIED 等价占用码
            }

            if attempt + 1 < attempts && retry_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
        }
        false
    }

    /// 显式关闭会话：物理保证先 `CloseClipboard()` 再释放进程互斥锁。
    pub fn close(&mut self) {
        if self.os_opened {
            self.ops.close_clipboard();
            self.os_opened = false;
        }
        if let Some(guard) = self.proc_guard.take() {
            self.ops.on_lock_releasing();
            drop(guard);
        }
    }
}

impl<O: ClipboardOsOps> Drop for ScopedClipboardSession<'_, O> {
    fn drop(&mut self) {
        self.close();
    }
}

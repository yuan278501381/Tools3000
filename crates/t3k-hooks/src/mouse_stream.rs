//! 高性能通用鼠标流核心基础设施 (`MouseStreamCore` + `MouseStreamThrottle`)。
//!
//! 特性：
//! 1. 内置 2048 槽无锁缓存行对齐 `SpscRingBuffer`，1000Hz–8000Hz 鼠标钩子热路径零堆分配、零 `trimWorkingSet`；
//! 2. 基于 `QueryPerformanceCounter` 的单调微秒节流唤醒（默认 120Hz / 8000us），彻底消除 `GetTickCount` 15.625ms 锯齿量化；
//! 3. 活跃订阅者引用计数 (`acquire_subscriber` / `release_subscriber` / `ScopedSubscriber`)，无监听时 `<1ns` 早退。

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::SetEvent;

use crate::constants::{
    MOUSE_STREAM_DEFAULT_THROTTLE_MS, MOUSE_STREAM_FLAG_MOVE, SPSC_DEFAULT_CAPACITY,
};
use crate::spsc::SpscRingBuffer;

/// 鼠标流采样数据点（POD 可安全按值存入无锁环形队列）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MouseStreamPoint {
    pub x: i32,
    pub y: i32,
    pub timestamp_ms: u32,
    pub flags: u8,
}

/// 120Hz / 8ms 鼠标流节流唤醒器（支持 QPC 微秒级单调时钟与毫秒 Tick 双入口）。
pub struct MouseStreamThrottle {
    last_wake_tick: AtomicU32,
    last_wake_us: AtomicI64,
}

impl Default for MouseStreamThrottle {
    fn default() -> Self {
        Self::new()
    }
}

impl MouseStreamThrottle {
    pub const fn new() -> Self {
        Self {
            last_wake_tick: AtomicU32::new(0),
            last_wake_us: AtomicI64::new(0),
        }
    }

    /// 读取 Win32 `QueryPerformanceCounter` 单调微秒高精度时钟。
    #[inline]
    pub fn monotonic_micros() -> i64 {
        static QPC_FREQ: OnceLock<i64> = OnceLock::new();
        let freq = *QPC_FREQ.get_or_init(|| {
            let mut f = 0i64;
            let _ = unsafe { QueryPerformanceFrequency(&mut f) };
            if f > 0 { f } else { 10_000_000 }
        });
        let mut now = 0i64;
        let _ = unsafe { QueryPerformanceCounter(&mut now) };
        let sec = now / freq;
        let rem = now % freq;
        sec.saturating_mul(1_000_000)
            .saturating_add(rem.saturating_mul(1_000_000) / freq)
    }

    /// 基于 QPC 微秒单调时钟评估是否应唤醒消费线程；满足间隔时原子刷新时间戳。
    #[inline]
    pub fn should_wake_qpc_us(&self, now_us: i64, min_interval_us: i64) -> bool {
        let last = self.last_wake_us.load(Ordering::Relaxed);
        if last == 0 || now_us.saturating_sub(last) >= min_interval_us {
            self.last_wake_us.store(now_us, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// 基于毫秒 Tick 评估是否应唤醒消费线程（回绕安全）。
    #[inline]
    pub fn should_wake_tick_ms(&self, now_tick: u32, min_interval_ms: u32) -> bool {
        let last = self.last_wake_tick.load(Ordering::Relaxed);
        if last == 0 || now_tick.wrapping_sub(last) >= min_interval_ms {
            self.last_wake_tick.store(now_tick, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// 仅检查是否满足毫秒节流间隔，不修改内部状态。
    #[inline]
    pub fn can_wake_tick_ms(&self, now_tick: u32, min_interval_ms: u32) -> bool {
        let last = self.last_wake_tick.load(Ordering::Relaxed);
        last == 0 || now_tick.wrapping_sub(last) >= min_interval_ms
    }

    /// 复位最后唤醒时间戳（空闲转活跃首帧调用，保证 0ms 即刻唤醒）。
    #[inline]
    pub fn reset(&self) {
        self.last_wake_tick.store(0, Ordering::Relaxed);
        self.last_wake_us.store(0, Ordering::Relaxed);
    }

    #[inline]
    pub fn last_wake_tick(&self) -> u32 {
        self.last_wake_tick.load(Ordering::Relaxed)
    }
}

pub type MouseWakeCallback = Arc<dyn Fn() + Send + Sync + 'static>;

/// 通用鼠标流核心基础设施（2048 槽 SPSC + 120Hz QPC 节流 + 订阅者引用计数）。
pub struct MouseStreamCore {
    queue: Box<SpscRingBuffer<MouseStreamPoint, SPSC_DEFAULT_CAPACITY>>,
    throttle: MouseStreamThrottle,
    throttle_interval_ms: AtomicU32,
    active: AtomicBool,
    explicit_active: AtomicBool,
    subscriber_count: AtomicU32,
    wake_event: AtomicIsize,
    wake_callback: Mutex<Option<MouseWakeCallback>>,
    has_wake_callback: AtomicBool,
}

impl Default for MouseStreamCore {
    fn default() -> Self {
        Self::new()
    }
}

impl MouseStreamCore {
    pub fn new() -> Self {
        Self {
            queue: SpscRingBuffer::new_boxed(),
            throttle: MouseStreamThrottle::new(),
            throttle_interval_ms: AtomicU32::new(MOUSE_STREAM_DEFAULT_THROTTLE_MS),
            active: AtomicBool::new(false),
            explicit_active: AtomicBool::new(false),
            subscriber_count: AtomicU32::new(0),
            wake_event: AtomicIsize::new(0),
            wake_callback: Mutex::new(None),
            has_wake_callback: AtomicBool::new(false),
        }
    }

    fn refresh_active_state(&self) {
        let should_be_active = self.explicit_active.load(Ordering::Acquire)
            || self.subscriber_count.load(Ordering::Acquire) > 0;
        let prev = self.active.swap(should_be_active, Ordering::AcqRel);
        if prev && !should_be_active {
            self.queue.clear();
            self.throttle.reset();
        }
    }

    #[inline]
    pub fn set_active(&self, active: bool) {
        self.explicit_active.store(active, Ordering::Release);
        self.refresh_active_state();
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn acquire_subscriber(&self) {
        self.subscriber_count.fetch_add(1, Ordering::AcqRel);
        self.refresh_active_state();
    }

    #[inline]
    pub fn release_subscriber(&self) {
        let mut cur = self.subscriber_count.load(Ordering::Relaxed);
        while cur > 0 {
            match self.subscriber_count.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
        self.refresh_active_state();
    }

    #[inline]
    pub fn subscriber_count(&self) -> u32 {
        self.subscriber_count.load(Ordering::Acquire)
    }

    /// 绑定底层内核事件句柄（`SetEvent` wait-free 唤醒，0 锁 0 闭包分配）。
    pub fn set_wake_event(&self, raw_handle: isize) {
        self.wake_event.store(raw_handle, Ordering::Release);
    }

    /// 设置节流唤醒回调。
    pub fn set_wake_callback(&self, cb: Option<MouseWakeCallback>) {
        let has = cb.is_some();
        let mut slot = match self.wake_callback.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *slot = cb;
        self.has_wake_callback.store(has, Ordering::Release);
    }

    #[inline]
    pub fn set_throttle_interval_ms(&self, interval_ms: u32) {
        self.throttle_interval_ms
            .store(interval_ms, Ordering::Relaxed);
    }

    #[inline]
    pub fn throttle_interval_ms(&self) -> u32 {
        self.throttle_interval_ms.load(Ordering::Relaxed)
    }

    /// 生产者热路径：推入高频鼠标移动坐标（非活跃时 `<1ns` 早退）。
    #[inline]
    pub fn push_raw_move(&self, x: i32, y: i32) {
        if !self.active.load(Ordering::Relaxed) {
            return;
        }
        let pt = MouseStreamPoint {
            x,
            y,
            timestamp_ms: unsafe { GetTickCount() },
            flags: MOUSE_STREAM_FLAG_MOVE,
        };
        self.push_point(pt);
    }

    /// 生产者热路径：推入采样点并执行 120Hz QPC 节流唤醒。
    #[inline]
    pub fn push_point(&self, pt: MouseStreamPoint) {
        self.push_point_at_qpc_us(pt, MouseStreamThrottle::monotonic_micros());
    }

    /// 带显式微秒时间戳的推入入口（支持确定性离线单测验证 120Hz QPC 节流）。
    #[inline]
    pub fn push_point_at_qpc_us(&self, pt: MouseStreamPoint, now_us: i64) {
        if !self.active.load(Ordering::Relaxed) {
            return;
        }
        self.queue.push(pt);

        let interval_ms = self.throttle_interval_ms.load(Ordering::Relaxed);
        let wake_now = interval_ms == 0
            || self
                .throttle
                .should_wake_qpc_us(now_us, i64::from(interval_ms) * 1_000);
        if wake_now {
            let raw_evt = self.wake_event.load(Ordering::Acquire);
            if raw_evt != 0 {
                unsafe {
                    let _ = SetEvent(HANDLE(raw_evt as *mut core::ffi::c_void));
                }
            }
            if self.has_wake_callback.load(Ordering::Acquire) {
                let cb_opt = self.wake_callback.lock().ok().and_then(|g| g.clone());
                if let Some(cb) = cb_opt {
                    cb();
                }
            }
        }
    }

    /// 批量排空最多 `max_count` 条事件到 `out`。
    pub fn drain_batch(&self, out: &mut Vec<MouseStreamPoint>, max_count: usize) -> usize {
        self.queue.drain_with(max_count, |pt| out.push(pt))
    }

    /// 通过访问者回调批量排空。
    pub fn drain_with<F>(&self, max_count: usize, visitor: F) -> usize
    where
        F: FnMut(MouseStreamPoint),
    {
        self.queue.drain_with(max_count, visitor)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    #[inline]
    pub fn pending_count(&self) -> usize {
        self.queue.len()
    }

    #[inline]
    pub fn clear(&self) {
        self.queue.clear();
    }

    #[inline]
    pub fn reset_throttle(&self) {
        self.throttle.reset();
    }
}

/// RAII 订阅者作用域守卫。
pub struct ScopedMouseSubscriber<'a> {
    core: &'a MouseStreamCore,
}

impl<'a> ScopedMouseSubscriber<'a> {
    pub fn new(core: &'a MouseStreamCore) -> Self {
        core.acquire_subscriber();
        Self { core }
    }
}

impl Drop for ScopedMouseSubscriber<'_> {
    fn drop(&mut self) {
        self.core.release_subscriber();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn qpc_throttle_coalesces_1000hz_moves_to_120hz() {
        let stream = MouseStreamCore::new();
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = Arc::clone(&wakes);
        stream.set_wake_callback(Some(Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::AcqRel);
        })));

        // 未激活时不入队、不唤醒
        stream.push_point_at_qpc_us(MouseStreamPoint { x: 1, y: 1, ..Default::default() }, 1_000);
        assert!(stream.is_empty());
        assert_eq!(wakes.load(Ordering::Acquire), 0);

        {
            let _sub = ScopedMouseSubscriber::new(&stream);
            assert!(stream.is_active());
            assert_eq!(stream.subscriber_count(), 1);

            // 模拟 1000Hz (每 1000us 一帧) 连续推入 25 帧 (0..25ms)，8000us 节流仅应唤醒 4 次 (1ms, 9ms, 17ms, 25ms)
            for i in 0..25i32 {
                let ts_us = 1_000 + i64::from(i) * 1_000;
                stream.push_point_at_qpc_us(
                    MouseStreamPoint {
                        x: i * 10,
                        y: i * 5,
                        timestamp_ms: i as u32,
                        flags: MOUSE_STREAM_FLAG_MOVE,
                    },
                    ts_us,
                );
            }
            assert_eq!(stream.pending_count(), 25);
            assert_eq!(wakes.load(Ordering::Acquire), 4);

            let mut drained = Vec::new();
            let n = stream.drain_batch(&mut drained, 128);
            assert_eq!(n, 25);
            assert_eq!(drained[0].x, 0);
            assert_eq!(drained[24].x, 240);
        }

        // 订阅者退出后自动停用并清空残留
        assert!(!stream.is_active());
        assert!(stream.is_empty());
    }

    #[test]
    fn monotonic_qpc_micros_never_goes_backwards() {
        let t1 = MouseStreamThrottle::monotonic_micros();
        let t2 = MouseStreamThrottle::monotonic_micros();
        assert!(t1 > 0);
        assert!(t2 >= t1);
    }
}

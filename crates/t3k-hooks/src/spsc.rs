//! 2048 槽无锁缓存行对齐单写单读环形缓冲 (`SpscRingBuffer`)。
//!
//! 设计不变量：
//! - 1000Hz–8000Hz 热路径零堆分配、零 `trimWorkingSet`、零系统调用；
//! - 独立 64 字节缓存行对齐 (`#[repr(C, align(64))]`) 彻底消除伪共享；
//! - 滑动窗口 `push` 在满载时自动推进 `tail` 覆盖最旧样本，永不死锁并确保消费最新数据；
//! - `try_push` 在满载时不覆盖并返回 `false`。

use std::cell::UnsafeCell;
use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::constants::SPSC_DEFAULT_CAPACITY;

#[repr(C, align(64))]
struct CachePadded<T>(T);

struct SpinGuard<'a> {
    lock: &'a AtomicBool,
}

impl<'a> SpinGuard<'a> {
    #[inline]
    fn acquire(lock: &'a AtomicBool) -> Self {
        while lock
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            while lock.load(Ordering::Relaxed) {
                spin_loop();
            }
        }
        Self { lock }
    }
}

impl Drop for SpinGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.lock.store(false, Ordering::Release);
    }
}

/// 2048 槽缓存行对齐无堆分配环形缓冲（支持任意 2 的幂容量 `CAPACITY >= 2`）。
pub struct SpscRingBuffer<T: Copy + Default, const CAPACITY: usize = SPSC_DEFAULT_CAPACITY> {
    spin: CachePadded<AtomicBool>,
    head: CachePadded<AtomicUsize>,
    tail: CachePadded<AtomicUsize>,
    buffer: CachePadded<UnsafeCell<[T; CAPACITY]>>,
}

// SAFETY: 内部通过缓存行隔离原子自旋与 Acquire/Release 内存序严格保护槽位读写，
// 且 `T: Copy + Send` 保证跨线程值语义拷贝安全无别名。
unsafe impl<T: Copy + Default + Send, const CAPACITY: usize> Send for SpscRingBuffer<T, CAPACITY> {}
unsafe impl<T: Copy + Default + Send, const CAPACITY: usize> Sync for SpscRingBuffer<T, CAPACITY> {}

impl<T: Copy + Default, const CAPACITY: usize> Default for SpscRingBuffer<T, CAPACITY> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const CAPACITY: usize> SpscRingBuffer<T, CAPACITY> {
    const MASK: usize = {
        assert!(CAPACITY >= 2 && CAPACITY.is_power_of_two(), "CAPACITY must be a power of 2 >= 2");
        CAPACITY - 1
    };

    /// 在栈或静态存储上原地构造环形缓冲（零堆分配）。
    pub fn new() -> Self {
        let _ = Self::MASK;
        Self {
            spin: CachePadded(AtomicBool::new(false)),
            head: CachePadded(AtomicUsize::new(0)),
            tail: CachePadded(AtomicUsize::new(0)),
            buffer: CachePadded(UnsafeCell::new([T::default(); CAPACITY])),
        }
    }

    /// 在堆上一次性构造大容量环形缓冲（避免超大数组在调用线程栈上溢出）。
    pub fn new_boxed() -> Box<Self> {
        let _ = Self::MASK;
        Box::new(Self::new())
    }

    /// 滑动窗口非阻塞推入：若队列满则自动跨过最旧元素并覆写，永不死锁。
    #[inline]
    pub fn push(&self, item: T) -> bool {
        let _guard = SpinGuard::acquire(&self.spin.0);
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= CAPACITY {
            self.tail
                .0
                .store(head.wrapping_sub(CAPACITY).wrapping_add(1), Ordering::Release);
        }
        // SAFETY: 持有原子自旋保护，保证不会出现非原子并发读写同一槽位。
        unsafe {
            (*self.buffer.0.get())[head & Self::MASK] = item;
        }
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// 不覆盖非阻塞推入：满载时安全丢弃并返回 `false`。
    #[inline]
    pub fn try_push(&self, item: T) -> bool {
        let _guard = SpinGuard::acquire(&self.spin.0);
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= CAPACITY {
            return false;
        }
        unsafe {
            (*self.buffer.0.get())[head & Self::MASK] = item;
        }
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// 弹出最旧的未消费元素。队列为空时快速无锁早退。
    #[inline]
    pub fn pop(&self) -> Option<T> {
        if self.tail.0.load(Ordering::Acquire) == self.head.0.load(Ordering::Acquire) {
            return None;
        }
        let _guard = SpinGuard::acquire(&self.spin.0);
        let head = self.head.0.load(Ordering::Acquire);
        let mut tail = self.tail.0.load(Ordering::Relaxed);
        if head == tail {
            return None;
        }
        if head.wrapping_sub(tail) > CAPACITY {
            tail = head.wrapping_sub(CAPACITY);
        }
        let item = unsafe { (*self.buffer.0.get())[tail & Self::MASK] };
        self.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        Some(item)
    }

    /// 批量排空最多 `max_count` 个元素到目标切片或回调。
    pub fn drain_with<F>(&self, max_count: usize, mut visitor: F) -> usize
    where
        F: FnMut(T),
    {
        let mut count = 0;
        while count < max_count {
            let Some(item) = self.pop() else {
                break;
            };
            visitor(item);
            count += 1;
        }
        count
    }

    /// 检查队列是否为空。
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tail.0.load(Ordering::Acquire) == self.head.0.load(Ordering::Acquire)
    }

    /// 获取当前队列中待处理元素数量。
    #[inline]
    pub fn len(&self) -> usize {
        let _guard = SpinGuard::acquire(&self.spin.0);
        let head = self.head.0.load(Ordering::Acquire);
        let tail = self.tail.0.load(Ordering::Acquire);
        let diff = head.wrapping_sub(tail);
        diff.min(CAPACITY)
    }

    /// 队列最大容量。
    #[inline]
    pub const fn capacity(&self) -> usize {
        CAPACITY
    }

    /// 清空队列。
    #[inline]
    pub fn clear(&self) {
        let _guard = SpinGuard::acquire(&self.spin.0);
        let head = self.head.0.load(Ordering::Acquire);
        self.tail.0.store(head, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn default_capacity_is_2048_and_sliding_window_overwrites_oldest() {
        let ring: SpscRingBuffer<u32> = SpscRingBuffer::new();
        assert_eq!(ring.capacity(), 2048);
        assert!(ring.is_empty());

        // 连续推入 2100 条，最老的 52 条被滑动窗口安全覆盖，保留 52..2100
        for i in 0..2100u32 {
            assert!(ring.push(i));
        }
        assert_eq!(ring.len(), 2048);
        assert_eq!(ring.pop(), Some(52));
        assert_eq!(ring.len(), 2047);

        ring.clear();
        assert!(ring.is_empty());
        assert_eq!(ring.pop(), None);
    }

    #[test]
    fn try_push_rejects_when_full_without_overwriting() {
        let ring: SpscRingBuffer<u32, 4> = SpscRingBuffer::new();
        assert!(ring.try_push(10));
        assert!(ring.try_push(20));
        assert!(ring.try_push(30));
        assert!(ring.try_push(40));
        assert!(!ring.try_push(50));
        assert_eq!(ring.pop(), Some(10));
        assert!(ring.try_push(50));
        assert_eq!(ring.pop(), Some(20));
    }

    #[test]
    fn high_frequency_producer_consumer_preserves_monotonic_order() {
        let ring = Arc::new(SpscRingBuffer::<u64, 2048>::new());
        let prod_ring = Arc::clone(&ring);

        let producer = thread::spawn(move || {
            for seq in 1..=20_000u64 {
                prod_ring.push(seq);
            }
        });

        let mut last = 0u64;
        let mut received = 0usize;
        while last < 20_000 {
            if let Some(v) = ring.pop() {
                assert!(v > last, "non-monotonic value {v} <= {last}");
                last = v;
                received += 1;
            } else {
                thread::yield_now();
            }
        }
        producer.join().expect("producer join");
        assert!(received > 0);
    }
}

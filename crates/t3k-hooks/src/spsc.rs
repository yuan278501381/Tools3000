//! 2048 槽严格 Wait-Free 缓存行对齐单写单读环形缓冲 (`SpscRingBuffer`)。
//!
//! 设计不变量：
//! - 1000Hz–8000Hz 热路径严格 Wait-Free（零锁、零自旋、零堆分配、零 `trimWorkingSet`、零系统调用）；
//! - 独立 64 字节缓存行对齐 (`#[repr(C, align(64))]`) 彻底消除 `head`/`tail`/数据槽伪共享；
//! - 单生产者独占推进 `head`、单消费者独占推进 `tail`；
//! - 满载时采用 drop-newest 策略不覆盖未消费样本并返回 `false`，`try_push` 与 `push` 语义完全一致。

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::constants::SPSC_DEFAULT_CAPACITY;

#[repr(C, align(64))]
struct CachePadded<T>(T);

/// 2048 槽缓存行对齐无堆分配严格 Wait-Free SPSC 环形缓冲（支持任意 2 的幂容量 `CAPACITY >= 2`）。
pub struct SpscRingBuffer<T: Copy + Default, const CAPACITY: usize = SPSC_DEFAULT_CAPACITY> {
    head: CachePadded<AtomicUsize>,
    tail: CachePadded<AtomicUsize>,
    buffer: CachePadded<UnsafeCell<[T; CAPACITY]>>,
}

// SAFETY: 严格单生产者仅写 `head` 与 `buffer[head & MASK]`、单消费者仅写 `tail` 与读 `buffer[tail & MASK]`，
// 经独立缓存行隔离与 Acquire/Release 内存序建立严格 happens-before；`T: Copy + Send` 保证跨线程值拷贝无别名。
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

    /// 严格 Wait-Free 非阻塞推入（drop-newest）：满载时安全丢弃新样本并返回 `false`。
    #[inline]
    pub fn push(&self, item: T) -> bool {
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= CAPACITY {
            return false;
        }
        // SAFETY: 仅单生产者写 `head & MASK` 槽位，且 `head - tail < CAPACITY` 保证消费者尚未到达该槽位；
        // 随后 `Release` 发布 `head + 1` 使消费者经 `Acquire` 读取可见完整写入。
        unsafe {
            (*self.buffer.0.get())[head & Self::MASK] = item;
        }
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// 不覆盖非阻塞推入：满载时安全丢弃并返回 `false`。
    #[inline]
    pub fn try_push(&self, item: T) -> bool {
        self.push(item)
    }

    /// 严格 Wait-Free 弹出最旧的未消费元素。队列为空时返回 `None`。
    #[inline]
    pub fn pop(&self) -> Option<T> {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let head = self.head.0.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: 仅单消费者读 `tail & MASK` 槽位，且 `head` 的 `Acquire` 保证生产者写入已完成；
        // 随后 `Release` 发布 `tail + 1` 才允许生产者复用该槽位。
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
        let head = self.head.0.load(Ordering::Acquire);
        let tail = self.tail.0.load(Ordering::Acquire);
        head.wrapping_sub(tail).min(CAPACITY)
    }

    /// 队列最大容量。
    #[inline]
    pub const fn capacity(&self) -> usize {
        CAPACITY
    }

    /// 清空队列（消费者侧推进 `tail` 至当前已发布 `head`）。
    #[inline]
    pub fn clear(&self) {
        let head = self.head.0.load(Ordering::Acquire);
        self.tail.0.store(head, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    #[test]
    fn default_capacity_is_2048_and_full_ring_drops_newest_wait_free() {
        let ring: SpscRingBuffer<u32> = SpscRingBuffer::new();
        assert_eq!(ring.capacity(), 2048);
        assert!(ring.is_empty());

        // 连续推入 2048 条全部成功，第 2048..2100 条触发 drop-newest 返回 false
        for i in 0..2048u32 {
            assert!(ring.push(i));
        }
        for i in 2048..2100u32 {
            assert!(!ring.push(i));
        }
        assert_eq!(ring.len(), 2048);
        assert_eq!(ring.pop(), Some(0));
        assert_eq!(ring.len(), 2047);
        assert!(ring.push(9999));
        assert_eq!(ring.len(), 2048);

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
        let done = Arc::new(AtomicBool::new(false));
        let prod_done = Arc::clone(&done);

        let producer = thread::spawn(move || {
            for seq in 1..=20_000u64 {
                let _ = prod_ring.push(seq);
            }
            prod_done.store(true, Ordering::Release);
        });

        let mut last = 0u64;
        let mut received = 0usize;
        loop {
            if let Some(v) = ring.pop() {
                assert!(v > last, "non-monotonic value {v} <= {last}");
                last = v;
                received += 1;
            } else if done.load(Ordering::Acquire) && ring.is_empty() {
                break;
            } else {
                thread::yield_now();
            }
        }
        producer.join().expect("producer join");
        assert!(received > 0);
    }

    #[test]
    fn high_frequency_spsc_with_backpressure_delivers_every_item_in_order() {
        let ring = Arc::new(SpscRingBuffer::<u64, 256>::new());
        let prod_ring = Arc::clone(&ring);

        let producer = thread::spawn(move || {
            for seq in 1..=20_000u64 {
                while !prod_ring.push(seq) {
                    thread::yield_now();
                }
            }
        });

        let mut expected = 1u64;
        while expected <= 20_000 {
            if let Some(v) = ring.pop() {
                assert_eq!(v, expected);
                expected += 1;
            } else {
                thread::yield_now();
            }
        }
        producer.join().expect("producer join");
        assert!(ring.is_empty());
    }
}

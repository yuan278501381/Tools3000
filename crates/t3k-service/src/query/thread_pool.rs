//! 常驻无锁派发分片查询线程池（1:1 对齐 `main:src/service/QueryThreadPool.h`）。
//!
//! 消除每次击键创建/销毁 OS 线程的开销；通过 caller-helps 工作窃取支持任意嵌套 `parallel_for` 绝不死锁。

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};

/// 最大常驻查询线程数（对齐 `main`：钳制在 `[1, 16]`）。
pub const MAX_QUERY_POOL_THREADS: usize = 16;

struct JobBatch {
    count: usize,
    next_index: AtomicUsize,
    remaining: AtomicUsize,
    /// SAFETY: 仅在 `parallel_for` 栈帧存活期间由工作线程调用，调用方阻塞等待 `remaining == 0` 后才离开栈帧。
    fn_ptr: usize,
    invoke: unsafe fn(usize, usize),
    done_mutex: Mutex<()>,
    done_cv: Condvar,
}

struct PoolQueue {
    batches: VecDeque<Arc<JobBatch>>,
    stopping: bool,
}

/// 常驻分片查询线程池。
pub struct QueryThreadPool {
    queue: Arc<(Mutex<PoolQueue>, Condvar)>,
    worker_count: usize,
    _workers: Mutex<Vec<JoinHandle<()>>>,
}

impl QueryThreadPool {
    /// 获取进程级全局常驻查询线程池单例。
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<QueryThreadPool> = OnceLock::new();
        INSTANCE.get_or_init(Self::new)
    }

    fn new() -> Self {
        let hw = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let worker_count = hw.clamp(2, MAX_QUERY_POOL_THREADS);
        // 留出调用者自身参与窃取，额外起 `worker_count - 1` 条常驻后台工作线程
        let bg_count = worker_count.saturating_sub(1);
        let queue = Arc::new((
            Mutex::new(PoolQueue {
                batches: VecDeque::new(),
                stopping: false,
            }),
            Condvar::new(),
        ));

        let mut workers = Vec::with_capacity(bg_count);
        for idx in 0..bg_count {
            let q = Arc::clone(&queue);
            if let Ok(h) = thread::Builder::new()
                .name(format!("t3k-qpool-{idx}"))
                .spawn(move || Self::worker_loop(q))
            {
                workers.push(h);
            }
        }

        Self {
            queue,
            worker_count,
            _workers: Mutex::new(workers),
        }
    }

    #[inline]
    pub fn worker_count(&self) -> usize {
        self.worker_count
    }

    /// 跨常驻线程池与调用线程并行执行 `task_fn(0..task_count)`，全部完成后返回。
    pub fn parallel_for<F>(&self, task_count: usize, task_fn: F)
    where
        F: Fn(usize) + Sync,
    {
        if task_count == 0 {
            return;
        }
        if task_count == 1 {
            task_fn(0);
            return;
        }

        unsafe fn trampoline<F: Fn(usize) + Sync>(ptr: usize, idx: usize) {
            let f = unsafe { &*(ptr as *const F) };
            let _ = catch_unwind(AssertUnwindSafe(|| f(idx)));
        }

        let batch = Arc::new(JobBatch {
            count: task_count,
            next_index: AtomicUsize::new(0),
            remaining: AtomicUsize::new(task_count),
            fn_ptr: (&task_fn as *const F) as usize,
            invoke: trampoline::<F>,
            done_mutex: Mutex::new(()),
            done_cv: Condvar::new(),
        });

        {
            let (lock, cv) = &*self.queue;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            g.batches.push_back(Arc::clone(&batch));
            cv.notify_all();
        }

        // 调用者线程主动参与窃取执行（防嵌套 parallel_for 死锁并充分利用当前核）
        loop {
            let idx = batch.next_index.fetch_add(1, Ordering::Relaxed);
            if idx >= batch.count {
                break;
            }
            unsafe {
                (batch.invoke)(batch.fn_ptr, idx);
            }
            Self::finish_one_item(&batch);
        }

        // 等待剩余在途分片全部完成后才允许销毁栈上的 `task_fn` 引用
        let mut done_g = batch.done_mutex.lock().unwrap_or_else(|e| e.into_inner());
        while batch.remaining.load(Ordering::Acquire) > 0 {
            done_g = batch
                .done_cv
                .wait(done_g)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    fn finish_one_item(batch: &Arc<JobBatch>) {
        if batch.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _g = batch.done_mutex.lock().unwrap_or_else(|e| e.into_inner());
            batch.done_cv.notify_all();
        }
    }

    fn worker_loop(queue: Arc<(Mutex<PoolQueue>, Condvar)>) {
        let (lock, cv) = &*queue;
        loop {
            let picked: Option<(Arc<JobBatch>, usize)> = {
                let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    // 清理已分发完的队头批次
                    while let Some(front) = g.batches.front() {
                        if front.next_index.load(Ordering::Relaxed) >= front.count {
                            g.batches.pop_front();
                        } else {
                            break;
                        }
                    }
                    if let Some(front) = g.batches.front() {
                        let idx = front.next_index.fetch_add(1, Ordering::Relaxed);
                        if idx < front.count {
                            break Some((Arc::clone(front), idx));
                        }
                        g.batches.pop_front();
                        continue;
                    }
                    if g.stopping {
                        return;
                    }
                    g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            };

            if let Some((batch, idx)) = picked {
                unsafe {
                    (batch.invoke)(batch.fn_ptr, idx);
                }
                Self::finish_one_item(&batch);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_thread_pool_runs_all_tasks_and_supports_nested_calls() {
        let pool = QueryThreadPool::global();
        let sum = AtomicUsize::new(0);
        pool.parallel_for(32, |i| {
            // 嵌套 parallel_for 绝不死锁
            let inner = AtomicUsize::new(0);
            pool.parallel_for(4, |j| {
                inner.fetch_add(i * 4 + j, Ordering::Relaxed);
            });
            sum.fetch_add(inner.load(Ordering::Relaxed), Ordering::Relaxed);
        });
        let expected: usize = (0..128).sum();
        assert_eq!(sum.load(Ordering::Acquire), expected);
    }
}

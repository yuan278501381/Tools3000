//! 线程安全强类型进程内事件总线 (`EventBus`)。
//!
//! 严格对齐原 C++ `src/core/events/EventBus.h/.cpp` 关键防回退契约：
//! 1. 强类型 `TypeId` 路由，支持任意 `'static + Send + Sync` 事件结构体；
//! 2. 持快照无锁派发（派发回调期间绝不持有总线全局锁，彻底杜绝回调重入 `publish` / `subscribe` / `unsubscribe` 死锁）；
//! 3. 退订安全：`unsubscribe` 异步标记停收、`unsubscribe_and_wait` 带 2000ms 排空屏障（识别同线程自退订绝不自等死锁，超时置位 `has_quarantined_subscriptions`）；
//! 4. Panic 隔离：每个订阅回调经 `std::panic::catch_unwind` 隔离，单个异常处理器绝不中断其他订阅者。

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

use t3k_logging::t3k_warn;

use crate::constants::EVENT_BUS_RETIRE_WAIT_TIMEOUT_MS;

/// 全局唯一订阅 ID。
pub type SubscriptionId = u64;

type ErasedHandler = Arc<dyn Fn(&dyn Any) + Send + Sync>;

struct SubState {
    accepting: bool,
    active_calls: usize,
    active_threads: Vec<ThreadId>,
    handler: Option<ErasedHandler>,
    clear_handler_on_idle: bool,
}

struct SubscriptionEntry {
    id: SubscriptionId,
    state: Mutex<SubState>,
    idle_cv: Condvar,
}

/// 线程安全强类型事件总线。
pub struct EventBus {
    inner: Mutex<BusMaps>,
    next_id: AtomicU64,
    has_quarantined: AtomicBool,
}

#[derive(Default)]
struct BusMaps {
    subscribers: HashMap<TypeId, Vec<Arc<SubscriptionEntry>>>,
    id_to_type: HashMap<SubscriptionId, TypeId>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    /// 创建一个新的隔离事件总线实例。
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(BusMaps::default()),
            next_id: AtomicU64::new(1),
            has_quarantined: AtomicBool::new(false),
        }
    }

    /// 订阅指定强类型事件 `E`，返回用于取消订阅的 `SubscriptionId`。
    pub fn subscribe<E, F>(&self, handler: F) -> SubscriptionId
    where
        E: Any + Send + Sync + 'static,
        F: Fn(&E) + Send + Sync + 'static,
    {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let erased: ErasedHandler = Arc::new(move |any_ev: &dyn Any| {
            if let Some(ev) = any_ev.downcast_ref::<E>() {
                let res = catch_unwind(AssertUnwindSafe(|| handler(ev)));
                if res.is_err() {
                    t3k_warn!("EventBus: 事件处理器发生 panic，已安全隔离, sub_id={id}");
                }
            }
        });

        let entry = Arc::new(SubscriptionEntry {
            id,
            state: Mutex::new(SubState {
                accepting: true,
                active_calls: 0,
                active_threads: Vec::new(),
                handler: Some(erased),
                clear_handler_on_idle: false,
            }),
            idle_cv: Condvar::new(),
        });

        let type_id = TypeId::of::<E>();
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.subscribers.entry(type_id).or_default().push(entry);
        guard.id_to_type.insert(id, type_id);
        id
    }

    /// 订阅并返回一个离开作用域时自动安全退订的 RAII 守卫。
    pub fn subscribe_scoped<E, F>(self: &Arc<Self>, handler: F) -> ScopedSubscription
    where
        E: Any + Send + Sync + 'static,
        F: Fn(&E) + Send + Sync + 'static,
    {
        let id = self.subscribe(handler);
        ScopedSubscription {
            bus: Arc::clone(self),
            id,
        }
    }

    /// 异步取消订阅（立即停止接收新事件，在途回调退出后自动释放闭包）。
    pub fn unsubscribe(&self, id: SubscriptionId) {
        if let Some(entry) = self.detach(id) {
            let _ = self.retire(&entry, false, Duration::ZERO);
        }
    }

    /// 同步取消订阅并等待在途回调排空（默认 2000ms 超时；同线程自退订绝不死锁）。
    pub fn unsubscribe_and_wait(&self, id: SubscriptionId) -> bool {
        self.unsubscribe_and_wait_timeout(
            id,
            Duration::from_millis(EVENT_BUS_RETIRE_WAIT_TIMEOUT_MS),
        )
    }

    /// 带自定义超时的同步取消订阅与排空屏障。
    pub fn unsubscribe_and_wait_timeout(&self, id: SubscriptionId, timeout: Duration) -> bool {
        match self.detach(id) {
            Some(entry) => self.retire(&entry, true, timeout),
            None => true,
        }
    }

    /// 是否存在超时未排空的隔离订阅。
    pub fn has_quarantined_subscriptions(&self) -> bool {
        self.has_quarantined.load(Ordering::Acquire)
    }

    /// 同步发布事件：仅拷贝订阅者强引用快照，释放总线全局锁后再依次派发。
    pub fn publish<E>(&self, event: &E)
    where
        E: Any + Send + Sync + 'static,
    {
        let snapshot = {
            let guard = match self.inner.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard
                .subscribers
                .get(&TypeId::of::<E>())
                .cloned()
                .unwrap_or_default()
        };

        if snapshot.is_empty() {
            return;
        }

        let current_tid = std::thread::current().id();
        for entry in snapshot {
            let maybe_handler = {
                let mut st = match entry.state.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if st.accepting {
                    let cloned = st.handler.clone();
                    if cloned.is_some() {
                        st.active_calls += 1;
                        st.active_threads.push(current_tid);
                    }
                    cloned
                } else {
                    None
                }
            };

            let Some(handler) = maybe_handler else {
                continue;
            };

            struct ActiveCallGuard<'a> {
                entry: &'a SubscriptionEntry,
                tid: ThreadId,
            }
            impl Drop for ActiveCallGuard<'_> {
                fn drop(&mut self) {
                    let deferred_drop: Option<ErasedHandler>;
                    {
                        let mut st = match self.entry.state.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        if let Some(pos) = st.active_threads.iter().position(|t| *t == self.tid) {
                            st.active_threads.remove(pos);
                        }
                        st.active_calls = st.active_calls.saturating_sub(1);
                        if st.active_calls == 0 {
                            deferred_drop = if !st.accepting && st.clear_handler_on_idle {
                                st.clear_handler_on_idle = false;
                                st.handler.take()
                            } else {
                                None
                            };
                            self.entry.idle_cv.notify_all();
                        } else {
                            deferred_drop = None;
                        }
                    }
                    drop(deferred_drop);
                }
            }

            let _active_guard = ActiveCallGuard {
                entry: &entry,
                tid: current_tid,
            };
            handler(event as &dyn Any);
        }
    }

    /// 返回某事件类型当前活跃订阅者数量。
    pub fn subscriber_count<E: Any + 'static>(&self) -> usize {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .subscribers
            .get(&TypeId::of::<E>())
            .map_or(0, Vec::len)
    }

    /// 清空全部订阅并等待排空（在释放全局锁后再逐个排空与销毁闭包，防回调析构重入死锁）。
    pub fn clear_all(&self) -> bool {
        let removed: Vec<Arc<SubscriptionEntry>> = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.id_to_type.clear();
            guard
                .subscribers
                .drain()
                .flat_map(|(_, list)| list)
                .collect()
        };

        let mut all_drained = true;
        let timeout = Duration::from_millis(EVENT_BUS_RETIRE_WAIT_TIMEOUT_MS);
        for entry in removed {
            if !self.retire(&entry, true, timeout) {
                all_drained = false;
            }
        }
        if !all_drained {
            self.has_quarantined.store(true, Ordering::Release);
        }
        all_drained
    }

    fn detach(&self, id: SubscriptionId) -> Option<Arc<SubscriptionEntry>> {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let type_id = guard.id_to_type.remove(&id)?;
        let list = guard.subscribers.get_mut(&type_id)?;
        let pos = list.iter().position(|e| e.id == id)?;
        let entry = list.remove(pos);
        if list.is_empty() {
            guard.subscribers.remove(&type_id);
        }
        Some(entry)
    }

    fn retire(&self, entry: &SubscriptionEntry, wait: bool, timeout: Duration) -> bool {
        let current_tid = std::thread::current().id();
        let released: Option<ErasedHandler>;
        let drained: bool;

        {
            let mut st = match entry.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            st.accepting = false;
            let self_calls = st
                .active_threads
                .iter()
                .filter(|t| **t == current_tid)
                .count();

            if wait {
                let (mut st, _) = entry
                    .idle_cv
                    .wait_timeout_while(st, timeout, |s| s.active_calls > self_calls)
                    .unwrap_or_else(|e| e.into_inner());
                if st.active_calls > self_calls {
                    self.has_quarantined.store(true, Ordering::Release);
                    t3k_warn!(
                        "EventBus: 取消订阅超时，可能存在未完成的在途调用, id={}",
                        entry.id
                    );
                    return false;
                }
                if st.active_calls == 0 {
                    released = st.handler.take();
                    st.clear_handler_on_idle = false;
                    drained = true;
                } else {
                    // 同线程回调内部自退订：不自等死锁，交由最外层 publish 退出后安全释放
                    st.clear_handler_on_idle = true;
                    released = None;
                    drained = false;
                }
            } else if st.active_calls == 0 {
                released = st.handler.take();
                st.clear_handler_on_idle = false;
                drained = true;
            } else {
                st.clear_handler_on_idle = true;
                released = None;
                drained = false;
            }
        }

        drop(released);
        drained
    }
}

/// RAII 订阅守卫：离开作用域时自动同步退订并等待排空。
pub struct ScopedSubscription {
    bus: Arc<EventBus>,
    id: SubscriptionId,
}

impl ScopedSubscription {
    #[inline]
    pub const fn id(&self) -> SubscriptionId {
        self.id
    }
}

impl Drop for ScopedSubscription {
    fn drop(&mut self) {
        if self.id != 0 {
            let id = self.id;
            self.id = 0;
            self.bus.unsubscribe_and_wait(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Debug, Clone)]
    struct PingEvent(u32);

    #[test]
    fn snapshot_dispatch_prevents_deadlock_on_self_unsubscribe_and_isolates_panic() {
        let bus = Arc::new(EventBus::new());
        let received = Arc::new(AtomicUsize::new(0));

        // 订阅者 1：故意 panic，不得中断后续订阅者
        let _s1 = bus.subscribe::<PingEvent, _>(|_| {
            panic!("intentional test panic inside event handler");
        });

        // 订阅者 2：在回调内部自退订自身（测试绝不死锁）
        let self_id_holder = Arc::new(AtomicU64::new(0));
        let bus_c = Arc::clone(&bus);
        let holder_c = Arc::clone(&self_id_holder);
        let recv_c = Arc::clone(&received);
        let id2 = bus.subscribe::<PingEvent, _>(move |ev| {
            recv_c.fetch_add(ev.0 as usize, Ordering::SeqCst);
            let my_id = holder_c.load(Ordering::Acquire);
            if my_id != 0 {
                bus_c.unsubscribe(my_id);
            }
        });
        self_id_holder.store(id2, Ordering::Release);

        // 订阅者 3：正常累加
        let recv_c3 = Arc::clone(&received);
        let _s3 = bus.subscribe_scoped::<PingEvent, _>(move |ev| {
            recv_c3.fetch_add((ev.0 * 10) as usize, Ordering::SeqCst);
        });

        bus.publish(&PingEvent(3));
        // 订阅者 2 加 3，订阅者 3 加 30，共 33；订阅者 2 已自退订
        assert_eq!(received.load(Ordering::SeqCst), 33);
        assert_eq!(bus.subscriber_count::<PingEvent>(), 2);

        bus.publish(&PingEvent(2));
        // 本次仅订阅者 3 收到 +20 -> 53
        assert_eq!(received.load(Ordering::SeqCst), 53);

        assert!(bus.clear_all());
        assert_eq!(bus.subscriber_count::<PingEvent>(), 0);
    }

    #[test]
    fn unsubscribe_and_wait_drains_concurrent_in_flight_handler() {
        let bus = Arc::new(EventBus::new());
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let finished = Arc::new(AtomicBool::new(false));

        let e_c = Arc::clone(&entered);
        let r_c = Arc::clone(&release);
        let f_c = Arc::clone(&finished);

        let sub_id = bus.subscribe::<PingEvent, _>(move |_| {
            {
                let mut g = e_c.0.lock().unwrap();
                *g = true;
                e_c.1.notify_all();
            }
            let mut g = r_c.0.lock().unwrap();
            while !*g {
                g = r_c.1.wait(g).unwrap();
            }
            f_c.store(true, Ordering::Release);
        });

        let bus_pub = Arc::clone(&bus);
        let pub_thread = std::thread::spawn(move || {
            bus_pub.publish(&PingEvent(1));
        });

        // 等待回调已进入执行态
        {
            let mut g = entered.0.lock().unwrap();
            while !*g {
                g = entered.1.wait(g).unwrap();
            }
        }

        // 20ms 后释放回调，验证 unsubscribe_and_wait 严格等待其执行完毕
        let rel_c = Arc::clone(&release);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let mut g = rel_c.0.lock().unwrap();
            *g = true;
            rel_c.1.notify_all();
        });

        assert!(bus.unsubscribe_and_wait(sub_id));
        assert!(finished.load(Ordering::Acquire));
        pub_thread.join().unwrap();
    }
}

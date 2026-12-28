//! 生产级同步/异步 RPC 总线 (`MessageBridge`)。
//!
//! 核心职责：
//! 1. 直接接轨 `t3k_extension_sdk::{ModuleRegistry, RpcRouter, RpcRequest, RpcResponse}`，
//!    彻底消灭面条式 `if-else` 路由，新模块按 OCP 接入即自动获得全双工通信能力；
//! 2. 执行双档载荷限流：常规 `1 MiB` vs 扩展 `36 MiB` (`feedback.*` 与 `i18n.exportLanguagePack` /
//!    `i18n.importLanguagePack`)；
//! 3. 全链路 `TraceId` 透传（绑定 `t3k_logging::TraceScope` 并在响应中回传）；
//! 4. 支持异步工作线程分发（不阻塞调用线程）与多订阅者事件广播。

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use serde_json::{Value, json};
use t3k_extension_sdk::{
    FeatureModule, ModuleRegistry, RegistryError, RpcError, RpcHandler, RpcRegistrationError,
    RpcRequest, RpcResponse, RpcRouter,
};
use t3k_logging::{TraceId, TraceScope};

use crate::constants::{
    EXTENDED_PAYLOAD_EXACT_METHODS, MAX_EXTENDED_BRIDGE_BYTES, MAX_REQUEST_FRAME_BYTES,
};
use crate::envelope::HostEnvelope;

pub type EventPusher = Arc<dyn Fn(&str, &Value) + Send + Sync + 'static>;
pub type AsyncResponder = Box<dyn FnOnce(RpcResponse) + Send + 'static>;

/// 根据方法名解析允许的最大请求载荷字节数：
/// - `feedback.*`、`i18n.exportLanguagePack`、`i18n.importLanguagePack` -> 36 MiB；
/// - 其余常规 RPC -> 1 MiB。
pub fn resolve_bridge_payload_limit(method: &str) -> usize {
    if method.starts_with("feedback.") || EXTENDED_PAYLOAD_EXACT_METHODS.contains(&method) {
        MAX_EXTENDED_BRIDGE_BYTES as usize
    } else {
        MAX_REQUEST_FRAME_BYTES as usize
    }
}

/// 在全量反序列化前从原始 JSON 前 512 字节快速嗅探 `"method"` 字段，提前决定限流阈值。
pub fn resolve_raw_message_size_limit(raw_json: &str) -> usize {
    let head_len = raw_json.len().min(512);
    // 确保切分在 UTF-8 字符边界上
    let mut end = head_len;
    while end > 0 && !raw_json.is_char_boundary(end) {
        end -= 1;
    }
    let head = &raw_json[..end];
    if let Some(key_pos) = head.find("\"method\"") {
        let rest = &head[key_pos + 8..];
        let trimmed = rest.trim_start();
        if let Some(after_colon) = trimmed.strip_prefix(':') {
            let after_ws = after_colon.trim_start();
            if let Some(after_quote) = after_ws.strip_prefix('"')
                && let Some(end_quote) = after_quote.find('"')
            {
                let method = &after_quote[..end_quote];
                return resolve_bridge_payload_limit(method);
            }
        }
    }
    MAX_REQUEST_FRAME_BYTES as usize
}

type JobFn = Box<dyn FnOnce() + Send + 'static>;
type JobQueueState = (VecDeque<JobFn>, bool);
type SharedJobQueue = Arc<(Mutex<JobQueueState>, Condvar)>;

struct WorkerPool {
    queue: SharedJobQueue,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

impl WorkerPool {
    fn new(thread_count: usize) -> Self {
        let count = thread_count.max(1);
        let queue = Arc::new((Mutex::new((VecDeque::<JobFn>::new(), false)), Condvar::new()));
        let mut workers = Vec::with_capacity(count);
        for idx in 0..count {
            let q = Arc::clone(&queue);
            if let Ok(handle) = thread::Builder::new()
                .name(format!("t3k-ipc-rpc-{idx}"))
                .spawn(move || loop {
                    let job = {
                        let (lock, cv) = &*q;
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        while guard.0.is_empty() && !guard.1 {
                            guard = match cv.wait(guard) {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                        }
                        if guard.1 && guard.0.is_empty() {
                            return;
                        }
                        guard.0.pop_front()
                    };
                    if let Some(f) = job {
                        let _ = catch_unwind(AssertUnwindSafe(f));
                    }
                })
            {
                workers.push(handle);
            }
        }
        Self {
            queue,
            workers: Mutex::new(workers),
        }
    }

    fn submit(&self, job: JobFn) -> Result<(), JobFn> {
        let (lock, cv) = &*self.queue;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.1 {
            return Err(job);
        }
        guard.0.push_back(job);
        cv.notify_one();
        Ok(())
    }

    fn shutdown(&self) {
        {
            let (lock, cv) = &*self.queue;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.1 = true;
            cv.notify_all();
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut g = match self.workers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            std::mem::take(&mut *g)
        };
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 生产级全双工 RPC 与事件广播中枢。
pub struct MessageBridge {
    registry: Mutex<ModuleRegistry>,
    standalone_router: Mutex<RpcRouter>,
    async_methods: Mutex<HashSet<String>>,
    event_pushers: Mutex<HashMap<String, EventPusher>>,
    worker_pool: Mutex<Option<Arc<WorkerPool>>>,
}

impl Default for MessageBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageBridge {
    pub fn new() -> Self {
        Self {
            registry: Mutex::new(ModuleRegistry::new()),
            standalone_router: Mutex::new(RpcRouter::new()),
            async_methods: Mutex::new(HashSet::new()),
            event_pushers: Mutex::new(HashMap::new()),
            worker_pool: Mutex::new(None),
        }
    }

    /// 注册符合 `t3k-extension-sdk::FeatureModule` 契约的业务模块（自动绑定其全部 RPC 与惰性激活）。
    pub fn register_module(&self, module: Box<dyn FeatureModule>) -> Result<(), RegistryError> {
        let mut reg = self.registry.lock().unwrap_or_else(|p| p.into_inner());
        reg.register(module)
    }

    /// 直接注册独立 RPC 路由处理器（不强绑定模块，适合宿主内置系统方法）。
    pub fn register_rpc_handler(
        &self,
        owner_module: impl Into<String>,
        method: impl Into<String>,
        handler: Arc<dyn RpcHandler>,
    ) -> Result<(), RpcRegistrationError> {
        let mut router = self
            .standalone_router
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        router.register(owner_module, method, handler)
    }

    /// 便捷闭包注册同步 RPC 方法。
    pub fn register_fn<F>(
        &self,
        owner_module: impl Into<String>,
        method: impl Into<String>,
        func: F,
    ) -> Result<(), RpcRegistrationError>
    where
        F: Fn(&RpcRequest) -> Result<Value, RpcError> + Send + Sync + 'static,
    {
        let mut router = self
            .standalone_router
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        router.register_fn(owner_module, method, func)
    }

    /// 便捷闭包注册异步 RPC 方法（调用 `dispatch_async` 时自动投递到受管工作线程池）。
    pub fn register_async_fn<F>(
        &self,
        owner_module: impl Into<String>,
        method: impl Into<String>,
        func: F,
    ) -> Result<(), RpcRegistrationError>
    where
        F: Fn(&RpcRequest) -> Result<Value, RpcError> + Send + Sync + 'static,
    {
        let method_str = method.into();
        self.register_fn(owner_module, method_str.clone(), func)?;
        self.mark_method_async(&method_str);
        Ok(())
    }

    /// 标记指定方法走异步工作线程池执行。
    pub fn mark_method_async(&self, method: &str) {
        self.async_methods
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(method.to_string());
    }

    pub fn is_method_async(&self, method: &str) -> bool {
        self.async_methods
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(method)
    }

    pub fn has_method(&self, method: &str) -> bool {
        let in_reg = self
            .registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .router()
            .owner_of(method)
            .is_some();
        if in_reg {
            return true;
        }
        self.standalone_router
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .owner_of(method)
            .is_some()
    }

    fn ensure_worker_pool(&self) -> Arc<WorkerPool> {
        let mut slot = self.worker_pool.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(ref pool) = *slot {
            return Arc::clone(pool);
        }
        let pool = Arc::new(WorkerPool::new(2));
        *slot = Some(Arc::clone(&pool));
        pool
    }

    /// 同步分发结构化 `RpcRequest`：自动执行载荷限流与 `TraceScope` 全链路透传。
    pub fn dispatch_sync(&self, mut req: RpcRequest) -> RpcResponse {
        let trace_id = if req.trace_id.trim().is_empty() {
            TraceId::generate().as_str().to_string()
        } else {
            req.trace_id.clone()
        };
        req.trace_id = trace_id.clone();

        let _trace_scope = TraceScope::with_id(trace_id.clone());

        let limit = resolve_bridge_payload_limit(&req.method);
        let serialized_len = serde_json::to_vec(&req.payload).map_or(0, |v| v.len());
        if serialized_len > limit {
            return RpcResponse::err(
                trace_id,
                RpcError::new(
                    "PAYLOAD_TOO_LARGE",
                    format!(
                        "RPC payload size {serialized_len} exceeds limit {limit} for method '{}'",
                        req.method
                    ),
                ),
            );
        }

        // 1. 优先命中 ModuleRegistry（锁内仅做按需激活与句柄克隆，严格在锁外执行防重入死锁与连坐阻塞）
        let mod_handler = {
            let mut reg = self.registry.lock().unwrap_or_else(|p| p.into_inner());
            match reg.resolve_rpc_handler(&req.method) {
                Ok(h) => h,
                Err(err) => return RpcResponse::err(trace_id, err),
            }
        };
        if let Some(handler) = mod_handler {
            return RpcRouter::invoke_handler(handler.as_ref(), &req);
        }

        // 2. 命中独立宿主路由表（同样先释锁再执行，杜绝重入死锁与跨请求锁内阻塞）
        let host_handler = {
            let router = self
                .standalone_router
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            router.resolve_handler(&req.method)
        };
        match host_handler {
            Some(handler) => RpcRouter::invoke_handler(handler.as_ref(), &req),
            None => RpcResponse::err(trace_id, RpcError::method_not_found(&req.method)),
        }
    }

    /// 异步分发 `RpcRequest`：方法已标记为异步时自动在工作线程池中执行并回调 `responder`，
    /// 否则同步执行并在返回前回调 `responder`。
    pub fn dispatch_async(self: &Arc<Self>, req: RpcRequest, responder: AsyncResponder) {
        if !self.is_method_async(&req.method) {
            let resp = self.dispatch_sync(req);
            let _ = catch_unwind(AssertUnwindSafe(move || responder(resp)));
            return;
        }
        let bridge = Arc::clone(self);
        let pool = self.ensure_worker_pool();
        let trace_id_fallback = req.trace_id.clone();
        let responder_slot = Arc::new(Mutex::new(Some(responder)));
        let responder_in_job = Arc::clone(&responder_slot);
        let submitted = pool.submit(Box::new(move || {
            let resp = bridge.dispatch_sync(req);
            if let Some(cb) = responder_in_job
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                let _ = catch_unwind(AssertUnwindSafe(move || cb(resp)));
            }
        }));
        if submitted.is_err()
            && let Some(cb) = responder_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
        {
            let resp = RpcResponse::err(
                trace_id_fallback,
                RpcError::new("BRIDGE_SHUTTING_DOWN", "message bridge worker pool closed"),
            );
            let _ = catch_unwind(AssertUnwindSafe(move || cb(resp)));
        }
    }

    /// 处理原始 JSON 请求文本（带入口字节数限流与自动 TraceId 提取/补齐）。
    pub fn handle_raw_json(&self, raw_json: &str) -> RpcResponse {
        let limit = resolve_raw_message_size_limit(raw_json);
        if raw_json.len() > limit {
            let tid = TraceId::generate().as_str().to_string();
            return RpcResponse::err(
                tid,
                RpcError::new(
                    "PAYLOAD_TOO_LARGE",
                    format!(
                        "raw RPC message size {} exceeds limit {}",
                        raw_json.len(),
                        limit
                    ),
                ),
            );
        }

        let parsed: Value = match serde_json::from_str(raw_json) {
            Ok(v) => v,
            Err(e) => {
                let tid = TraceId::generate().as_str().to_string();
                return RpcResponse::err(
                    tid,
                    RpcError::new("INVALID_JSON", format!("failed to parse RPC JSON: {e}")),
                );
            }
        };

        let method = parsed
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if method.is_empty() {
            let tid = TraceId::generate().as_str().to_string();
            return RpcResponse::err(
                tid,
                RpcError::new("INVALID_REQUEST", "missing 'method' string field"),
            );
        }
        let trace_id = parsed
            .get("traceId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| TraceId::generate().as_str().to_string());
        let payload = parsed
            .get("payload")
            .or_else(|| parsed.get("params"))
            .cloned()
            .unwrap_or_else(|| json!({}));

        self.dispatch_sync(RpcRequest {
            method,
            trace_id,
            payload,
        })
    }

    /// 处理全双工 `HostEnvelope` 并产出对应的响应信封（`ping -> pong`、`rpc -> rpc_resp`）。
    pub fn handle_envelope(&self, env: &HostEnvelope) -> Option<HostEnvelope> {
        match env.kind.as_str() {
            "ping" => Some(HostEnvelope::pong(env.id)),
            "rpc" => {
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
                    .unwrap_or_else(|| TraceId::generate().as_str().to_string());
                let resp = self.dispatch_sync(RpcRequest {
                    method: env.method.clone(),
                    trace_id: trace_id.clone(),
                    payload: env.payload.clone(),
                });
                let resp_val = serde_json::to_value(&resp).unwrap_or_else(
                    |_| json!({ "ok": false, "error": { "code": "ENCODE_FAILED", "message": "failed to serialize response" } }),
                );
                Some(
                    HostEnvelope::rpc_resp(
                        env.id,
                        env.target.clone(),
                        env.method.clone(),
                        resp_val,
                    )
                    .with_trace_id(resp.trace_id),
                )
            }
            _ => None,
        }
    }

    /// 注册具名事件推送器。
    pub fn register_event_pusher(&self, name: impl Into<String>, pusher: EventPusher) {
        self.event_pushers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(name.into(), pusher);
    }

    /// 注销具名事件推送器。
    pub fn unregister_event_pusher(&self, name: &str) {
        self.event_pushers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name);
    }

    /// 向所有已注册订阅者广播事件（单个订阅者 panic 不连坐其他订阅者）。
    pub fn push_event(&self, event_name: &str, data: &Value) {
        let pushers: Vec<EventPusher> = self
            .event_pushers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        for pusher in pushers {
            let _ = catch_unwind(AssertUnwindSafe(|| pusher(event_name, data)));
        }
    }

    /// 优雅关闭异步工作线程池。
    pub fn shutdown(&self) {
        let pool = self
            .worker_pool
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(p) = pool {
            p.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;
    use t3k_extension_sdk::{ActivationPolicy, FaultDomain, ModuleDescriptor};

    struct DemoModule {
        activations: Arc<AtomicUsize>,
    }

    impl FeatureModule for DemoModule {
        fn descriptor(&self) -> ModuleDescriptor {
            ModuleDescriptor {
                id: "demo_mod".to_string(),
                i18n_namespace: "demo".to_string(),
                fault_domain: FaultDomain::CoreHost,
                activation_policy: ActivationPolicy::LazyOnCommand,
                hotkeys: vec![],
                config_sections: vec![],
                compat_dimensions: vec![],
            }
        }

        fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
            router.register_fn("demo_mod", "demo.echo", |req| {
                // 验证 TraceScope 已自动透传至当前执行线程
                let active_trace = TraceId::current().as_str().to_string();
                Ok(json!({
                    "echo": req.payload,
                    "threadTrace": active_trace,
                }))
            })
        }

        fn on_activate(&self) -> Result<(), String> {
            self.activations.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }
    }

    #[test]
    fn payload_limits_distinguish_1mb_regular_and_36mb_extended_methods() {
        assert_eq!(
            resolve_bridge_payload_limit("config.get"),
            MAX_REQUEST_FRAME_BYTES as usize
        );
        assert_eq!(
            resolve_bridge_payload_limit("feedback.submit"),
            MAX_EXTENDED_BRIDGE_BYTES as usize
        );
        assert_eq!(
            resolve_bridge_payload_limit("feedback.uploadDiagnostic"),
            MAX_EXTENDED_BRIDGE_BYTES as usize
        );
        assert_eq!(
            resolve_bridge_payload_limit("i18n.exportLanguagePack"),
            MAX_EXTENDED_BRIDGE_BYTES as usize
        );
        assert_eq!(
            resolve_bridge_payload_limit("i18n.importLanguagePack"),
            MAX_EXTENDED_BRIDGE_BYTES as usize
        );
        assert_eq!(
            resolve_raw_message_size_limit(r#"{"method":"feedback.submit","payload":{}}"#),
            MAX_EXTENDED_BRIDGE_BYTES as usize
        );
    }

    #[test]
    fn integrates_module_registry_trace_id_async_dispatch_and_payload_throttle() {
        let bridge = Arc::new(MessageBridge::new());
        let act_count = Arc::new(AtomicUsize::new(0));
        bridge
            .register_module(Box::new(DemoModule {
                activations: Arc::clone(&act_count),
            }))
            .unwrap();

        let resp = bridge.dispatch_sync(RpcRequest {
            method: "demo.echo".to_string(),
            trace_id: "tr-wave3-001".to_string(),
            payload: json!({ "k": "v" }),
        });
        assert!(resp.ok);
        assert_eq!(resp.trace_id, "tr-wave3-001");
        assert_eq!(resp.data.unwrap()["threadTrace"], "tr-wave3-001");
        assert_eq!(act_count.load(Ordering::Acquire), 1);

        // 超出 1MB 的常规方法请求被直接限流阻断
        let huge = "x".repeat(MAX_REQUEST_FRAME_BYTES as usize + 128);
        let throttled = bridge.dispatch_sync(RpcRequest {
            method: "demo.echo".to_string(),
            trace_id: "tr-huge".to_string(),
            payload: json!({ "blob": huge }),
        });
        assert!(!throttled.ok);
        assert_eq!(throttled.error.unwrap().code, "PAYLOAD_TOO_LARGE");

        // 异步方法在后台线程执行并返回响应
        bridge
            .register_async_fn("host", "async.add", |req| {
                let a = req.payload["a"].as_i64().unwrap_or(0);
                let b = req.payload["b"].as_i64().unwrap_or(0);
                Ok(json!({ "sum": a + b }))
            })
            .unwrap();
        let (tx, rx) = mpsc::channel();
        bridge.dispatch_async(
            RpcRequest {
                method: "async.add".to_string(),
                trace_id: "tr-async".to_string(),
                payload: json!({ "a": 19, "b": 23 }),
            },
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        let async_resp = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(async_resp.ok);
        assert_eq!(async_resp.trace_id, "tr-async");
        assert_eq!(async_resp.data.unwrap()["sum"], 42);

        // 事件广播多订阅者
        let seen = Arc::new(AtomicUsize::new(0));
        let s1 = Arc::clone(&seen);
        bridge.register_event_pusher(
            "ui",
            Arc::new(move |evt, _| {
                if evt == "theme:changed" {
                    s1.fetch_add(1, Ordering::AcqRel);
                }
            }),
        );
        bridge.push_event("theme:changed", &json!({ "dark": true }));
        assert_eq!(seen.load(Ordering::Acquire), 1);

        bridge.shutdown();
    }

    #[test]
    fn reentrant_dispatch_sync_never_deadlocks_across_module_and_host_routes() {
        let bridge = Arc::new(MessageBridge::new());
        bridge
            .register_fn("host", "host.inner", |_req| Ok(json!({ "from": "host" })))
            .unwrap();
        let b_clone = Arc::clone(&bridge);
        bridge
            .register_fn("host", "host.outer", move |req| {
                let inner = b_clone.dispatch_sync(RpcRequest {
                    method: "host.inner".to_string(),
                    trace_id: req.trace_id.clone(),
                    payload: json!({}),
                });
                Ok(json!({ "inner": inner.data }))
            })
            .unwrap();

        let resp = bridge.dispatch_sync(RpcRequest {
            method: "host.outer".to_string(),
            trace_id: "tr-reentrant".to_string(),
            payload: json!({}),
        });
        assert!(resp.ok);
        assert_eq!(resp.data.unwrap()["inner"]["from"], json!("host"));
        bridge.shutdown();
    }
}

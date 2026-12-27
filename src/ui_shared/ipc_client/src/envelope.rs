// ─────────────────────────────────────────────────────────────────────────────
// host_bridge.rs — Tools3000_NativeUi.dll <-> Tools3000_UiHost.exe <-> Tools3000.exe
// 全双工非阻塞统一信封总线 (OCP 多态分发 + 异步 RPC 响应关联 + 崩溃隔离)
// ─────────────────────────────────────────────────────────────────────────────

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(windows)]
use windows::Win32::System::Threading::GetCurrentProcessId;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId, ASFW_ANY,
};

/// 判断该 RPC 是否可能由 C++ 宿主或其短命子进程弹出系统文件对话框或独立原生窗口，
/// 需要在发送前将当前活跃 UI 进程的 Windows 前台激活权合法移交给宿主进程链。
pub fn should_handoff_foreground_for_rpc(method: &str) -> bool {
    if matches!(
        method,
        "tray.action"
            | "windowManager.execAction"
            | "windowManager.previewBorderStyle"
            | "feedback.submit"
    ) {
        return true;
    }
    let Some((_, action)) = method.split_once('.') else {
        return false;
    };
    const PREFIXES: &[&str] = &[
        "browse",
        "pick",
        "export",
        "import",
        "open",
        "show",
        "start",
        "launch",
        "capture",
        "execute",
        "run",
        "saveHistoryItemAs",
        "print",
        "restart",
    ];
    PREFIXES.iter().any(|p| action.starts_with(p))
}

/// 当且仅当前台焦点位于当前 UI 进程内时，调用 Windows 官方 `AllowSetForegroundWindow(ASFW_ANY)`，
/// 合法将本次用户点击产生的 Foreground Quota 移交给主进程 `Tools3000.exe` 及它派生的文件对话框 / 工具子进程。
#[cfg(windows)]
fn handoff_foreground_if_own_process_active(method: &str) {
    if !should_handoff_foreground_for_rpc(method) {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return;
        }
        let mut fg_pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == GetCurrentProcessId() {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }
}

#[cfg(not(windows))]
fn handoff_foreground_if_own_process_active(_method: &str) {}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEnvelope {
    pub kind: String, // "hello" | "ping" | "pong" | "cmd" | "rpc" | "rpc_resp" | "event" | "shutdown"
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

pub type OutboundSendFn = Arc<dyn Fn(&str) + Send + Sync + 'static>;
pub type RpcResponseFn = Box<dyn FnOnce(Value) + Send + 'static>;
pub type TargetHandlerFn = Arc<dyn Fn(HostEnvelope) + Send + Sync + 'static>;

static NEXT_RPC_ID: AtomicU64 = AtomicU64::new(1);

fn outbound_slot() -> &'static Mutex<Option<OutboundSendFn>> {
    static SLOT: OnceLock<Mutex<Option<OutboundSendFn>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn pending_rpcs() -> &'static Mutex<HashMap<u64, RpcResponseFn>> {
    static MAP: OnceLock<Mutex<HashMap<u64, RpcResponseFn>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn target_handlers() -> &'static Mutex<HashMap<String, TargetHandlerFn>> {
    static MAP: OnceLock<Mutex<HashMap<String, TargetHandlerFn>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 绑定上行发帧通道（由 Tools3000_UiHost.exe 或测试注入）
pub fn set_outbound_sender(sender: Option<OutboundSendFn>) {
    if let Ok(mut g) = outbound_slot().lock() {
        *g = sender;
    }
}

/// 按 target 注册模块分发器（如 "tray" / "search" / "settings" / "super_panel"）
pub fn register_target_handler(target: impl Into<String>, handler: TargetHandlerFn) {
    if let Ok(mut g) = target_handlers().lock() {
        g.insert(target.into(), handler);
    }
}

/// 发送原始信封给宿主进程（全双工非阻塞，写队列异步推送）
pub fn send_envelope(env: &HostEnvelope) -> bool {
    let Ok(json_str) = serde_json::to_string(env) else {
        return false;
    };
    let sender = outbound_slot().lock().ok().and_then(|g| g.clone());
    let Some(tx) = sender else {
        return false;
    };
    catch_unwind(AssertUnwindSafe(|| tx(&json_str))).is_ok()
}

/// 向主进程发出单向事件通知
pub fn emit_event(target: &str, method: &str, payload: Value) -> bool {
    send_envelope(&HostEnvelope {
        kind: "event".to_string(),
        id: 0,
        target: target.to_string(),
        method: method.to_string(),
        payload,
        trace_id: None,
    })
}

/// 向主进程 MessageBridge 发起全异步 RPC 请求（返回请求 ID；响应到达时自动回调）
pub fn call_rpc<F>(target: &str, method: &str, payload: Value, on_response: F) -> u64
where
    F: FnOnce(Value) + Send + 'static,
{
    handoff_foreground_if_own_process_active(method);
    let id = NEXT_RPC_ID.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut map) = pending_rpcs().lock() {
        map.insert(id, Box::new(on_response));
    }
    let sent = send_envelope(&HostEnvelope {
        kind: "rpc".to_string(),
        id,
        target: target.to_string(),
        method: method.to_string(),
        payload,
        trace_id: None,
    });
    if !sent {
        if let Ok(mut map) = pending_rpcs().lock()
            && let Some(cb) = map.remove(&id)
        {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                cb(serde_json::json!({"ok": false, "error": "host_bridge_disconnected"}));
            }));
        }
        return 0;
    }
    id
}

/// 发起无需回包的 fire-and-forget RPC
pub fn call_rpc_fire_and_forget(target: &str, method: &str, payload: Value) -> u64 {
    handoff_foreground_if_own_process_active(method);
    let id = NEXT_RPC_ID.fetch_add(1, Ordering::AcqRel);
    if send_envelope(&HostEnvelope {
        kind: "rpc".to_string(),
        id,
        target: target.to_string(),
        method: method.to_string(),
        payload,
        trace_id: None,
    }) {
        id
    } else {
        0
    }
}

/// 清空全部未完成 RPC（在宿主断开或关闭时防止闭包泄漏）
pub fn cancel_all_pending_rpcs() {
    let drained: Vec<RpcResponseFn> = pending_rpcs()
        .lock()
        .map(|mut m| m.drain().map(|(_, cb)| cb).collect())
        .unwrap_or_default();
    for cb in drained {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            cb(serde_json::json!({"ok": false, "error": "host_bridge_closed"}));
        }));
    }
}

/// 处理来自主进程的一条下行 JSON 信封
pub fn dispatch_inbound_json(raw_json: &str) -> bool {
    let Ok(env) = serde_json::from_str::<HostEnvelope>(raw_json) else {
        return false;
    };
    dispatch_inbound_envelope(env)
}

pub fn dispatch_inbound_envelope(env: HostEnvelope) -> bool {
    match env.kind.as_str() {
        "ping" => {
            send_envelope(&HostEnvelope {
                kind: "pong".to_string(),
                id: env.id,
                target: "host".to_string(),
                method: "pong".to_string(),
                payload: serde_json::json!({"ok": true}),
                trace_id: env.trace_id,
            });
            true
        }
        "rpc_resp" => {
            let cb_opt = pending_rpcs().lock().ok().and_then(|mut m| m.remove(&env.id));
            if let Some(cb) = cb_opt {
                let _ = catch_unwind(AssertUnwindSafe(|| cb(env.payload)));
                return true;
            }
            false
        }
        "cmd" | "event" | "rpc" => {
            if env.target == "*" || env.target == "broadcast" {
                let handlers: Vec<TargetHandlerFn> = target_handlers()
                    .lock()
                    .map(|m| {
                        // 同一共享处理器 Arc 可能同时注册到多个 target，按底层数据指针地址去重，
                        // 根治通配广播被重复投递 N 次的广播风暴。
                        let mut seen = HashSet::with_capacity(m.len());
                        let mut deduped = Vec::with_capacity(m.len());
                        for h in m.values() {
                            let addr = Arc::as_ptr(h) as *const () as usize;
                            if seen.insert(addr) {
                                deduped.push(Arc::clone(h));
                            }
                        }
                        deduped
                    })
                    .unwrap_or_default();
                for h in handlers {
                    let cloned = env.clone();
                    let _ = catch_unwind(AssertUnwindSafe(|| h(cloned)));
                }
                return true;
            }
            let handler = target_handlers()
                .lock()
                .ok()
                .and_then(|m| m.get(&env.target).cloned());
            if let Some(h) = handler {
                let _ = catch_unwind(AssertUnwindSafe(|| h(env)));
                return true;
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    struct GlobalIpcTestGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl GlobalIpcTestGuard {
        fn acquire() -> Self {
            static TEST_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();
            let lock = TEST_MUTEX
                .get_or_init(|| Mutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            set_outbound_sender(None);
            cancel_all_pending_rpcs();
            Self { _lock: lock }
        }
    }

    impl Drop for GlobalIpcTestGuard {
        fn drop(&mut self) {
            set_outbound_sender(None);
            cancel_all_pending_rpcs();
        }
    }

    #[test]
    fn rpc_roundtrip_and_target_dispatch_work_without_blocking() {
        let _guard = GlobalIpcTestGuard::acquire();
        let captured = Arc::new(Mutex::new(Vec::<HostEnvelope>::new()));
        let cap_clone = captured.clone();
        set_outbound_sender(Some(Arc::new(move |raw| {
            if let Ok(env) = serde_json::from_str::<HostEnvelope>(raw) {
                cap_clone.lock().unwrap().push(env);
            }
        })));

        let got_resp = Arc::new(AtomicBool::new(false));
        let got_resp_clone = got_resp.clone();
        let req_id = call_rpc(
            "tray",
            "tray.getStatus",
            serde_json::json!({}),
            move |val| {
                if val["ok"] == true {
                    got_resp_clone.store(true, Ordering::Release);
                }
            },
        );
        assert!(req_id > 0);
        let sent = captured.lock().unwrap().pop().expect("rpc frame emitted");
        assert_eq!(sent.kind, "rpc");
        assert_eq!(sent.id, req_id);
        assert_eq!(sent.method, "tray.getStatus");

        let resp_json = serde_json::json!({
            "kind": "rpc_resp",
            "id": req_id,
            "target": "tray",
            "method": "tray.getStatus",
            "payload": { "ok": true, "activeCount": 5 }
        })
        .to_string();
        assert!(dispatch_inbound_json(&resp_json));
        assert!(got_resp.load(Ordering::Acquire));

        let cmd_hit = Arc::new(AtomicBool::new(false));
        let cmd_hit_clone = cmd_hit.clone();
        register_target_handler(
            "unit_test_target",
            Arc::new(move |env| {
                if env.method == "show" {
                    cmd_hit_clone.store(true, Ordering::Release);
                }
            }),
        );
        assert!(dispatch_inbound_json(
            r#"{"kind":"cmd","id":0,"target":"unit_test_target","method":"show","payload":{}}"#
        ));
        assert!(cmd_hit.load(Ordering::Acquire));

        set_outbound_sender(None);
    }

    #[test]
    fn foreground_handoff_covers_all_dialog_and_window_rpcs() {
        assert!(should_handoff_foreground_for_rpc("system.browseFileLocksmithTarget"));
        assert!(should_handoff_foreground_for_rpc("system.openFileLocksmith"));
        assert!(should_handoff_foreground_for_rpc("backup.browseDirectory"));
        assert!(should_handoff_foreground_for_rpc("capture.browseDirectory"));
        assert!(should_handoff_foreground_for_rpc("capture.saveHistoryItemAs"));
        assert!(should_handoff_foreground_for_rpc("config.export"));
        assert!(should_handoff_foreground_for_rpc("config.import"));
        assert!(should_handoff_foreground_for_rpc("system.pickForegroundWindow"));
        assert!(should_handoff_foreground_for_rpc("feedback.pickImageFiles"));
        assert!(should_handoff_foreground_for_rpc("feedback.pickMediaFiles"));
        assert!(should_handoff_foreground_for_rpc("tray.action"));
        assert!(!should_handoff_foreground_for_rpc("search.getIndexGeneration"));
        assert!(!should_handoff_foreground_for_rpc("general.getSettings"));
        assert!(!should_handoff_foreground_for_rpc("capture.updateSettings"));
    }

    #[test]
    fn broadcast_deduplicates_shared_arc_and_keeps_distinct_handlers() {
        let _guard = GlobalIpcTestGuard::acquire();
        use std::sync::atomic::AtomicUsize;

        // 1. 同一共享 Arc 注册到 8 个 target，收到 "*" 与 "broadcast" 各仅精确触发 1 次
        let shared_hits = Arc::new(AtomicUsize::new(0));
        let shared_hits_cb = Arc::clone(&shared_hits);
        let shared_handler: TargetHandlerFn = Arc::new(move |env| {
            if env.method == "unit_test_shared_broadcast_evt" {
                shared_hits_cb.fetch_add(1, Ordering::AcqRel);
            }
        });
        for t in [
            "ut_dedup_settings",
            "ut_dedup_search",
            "ut_dedup_todo",
            "ut_dedup_tray",
            "ut_dedup_superpanel",
            "ut_dedup_quicklook",
            "ut_dedup_translator",
            "ut_dedup_star",
        ] {
            register_target_handler(t, Arc::clone(&shared_handler));
        }

        assert!(dispatch_inbound_envelope(HostEnvelope {
            kind: "event".to_string(),
            id: 0,
            target: "*".to_string(),
            method: "unit_test_shared_broadcast_evt".to_string(),
            payload: serde_json::json!({}),
            ..Default::default()
        }));
        assert_eq!(shared_hits.load(Ordering::Acquire), 1);

        assert!(dispatch_inbound_envelope(HostEnvelope {
            kind: "cmd".to_string(),
            id: 0,
            target: "broadcast".to_string(),
            method: "unit_test_shared_broadcast_evt".to_string(),
            payload: serde_json::json!({}),
            ..Default::default()
        }));
        assert_eq!(shared_hits.load(Ordering::Acquire), 2);

        // 2. 2 个不同 Arc 分别注册到 2 个 target，收到 "*" 时各自触发 1 次（合计 2 次）
        let distinct_a = Arc::new(AtomicUsize::new(0));
        let distinct_b = Arc::new(AtomicUsize::new(0));
        let da_cb = Arc::clone(&distinct_a);
        let db_cb = Arc::clone(&distinct_b);
        register_target_handler(
            "ut_distinct_target_a",
            Arc::new(move |env| {
                if env.method == "unit_test_distinct_broadcast_evt" {
                    da_cb.fetch_add(1, Ordering::AcqRel);
                }
            }),
        );
        register_target_handler(
            "ut_distinct_target_b",
            Arc::new(move |env| {
                if env.method == "unit_test_distinct_broadcast_evt" {
                    db_cb.fetch_add(1, Ordering::AcqRel);
                }
            }),
        );

        assert!(dispatch_inbound_envelope(HostEnvelope {
            kind: "event".to_string(),
            id: 0,
            target: "*".to_string(),
            method: "unit_test_distinct_broadcast_evt".to_string(),
            payload: serde_json::json!({}),
            ..Default::default()
        }));
        assert_eq!(distinct_a.load(Ordering::Acquire), 1);
        assert_eq!(distinct_b.load(Ordering::Acquire), 1);
    }

    #[test]
    fn trace_id_is_optional_backward_compatible_and_propagates_on_ping_pong() {
        let _guard = GlobalIpcTestGuard::acquire();
        let without_trace = HostEnvelope {
            kind: "rpc".to_string(),
            id: 9,
            target: "settings".to_string(),
            method: "config.get".to_string(),
            payload: serde_json::json!({}),
            trace_id: None,
        };
        let raw_without = serde_json::to_string(&without_trace).unwrap();
        assert!(!raw_without.contains("traceId"));
        let decoded_legacy: HostEnvelope =
            serde_json::from_str(r#"{"kind":"rpc","id":9,"target":"settings","method":"config.get","payload":{}}"#)
                .unwrap();
        assert_eq!(decoded_legacy.trace_id, None);

        let with_trace = HostEnvelope {
            trace_id: Some("tr-42".to_string()),
            ..without_trace
        };
        let raw_with = serde_json::to_string(&with_trace).unwrap();
        assert!(raw_with.contains(r#""traceId":"tr-42""#));
        let decoded_tr: HostEnvelope = serde_json::from_str(&raw_with).unwrap();
        assert_eq!(decoded_tr.trace_id.as_deref(), Some("tr-42"));

        let captured = Arc::new(Mutex::new(Vec::<HostEnvelope>::new()));
        let cap_clone = Arc::clone(&captured);
        set_outbound_sender(Some(Arc::new(move |raw| {
            if let Ok(env) = serde_json::from_str::<HostEnvelope>(raw) {
                cap_clone.lock().unwrap().push(env);
            }
        })));
        assert!(dispatch_inbound_json(
            r#"{"kind":"ping","id":77,"target":"host","method":"ping","payload":{},"traceId":"tr-ping-77"}"#
        ));
        let pong = captured.lock().unwrap().pop().expect("pong sent");
        assert_eq!(pong.kind, "pong");
        assert_eq!(pong.id, 77);
        assert_eq!(pong.trace_id.as_deref(), Some("tr-ping-77"));
        set_outbound_sender(None);
    }

    #[test]
    fn inbound_rpc_routes_to_target_handler_and_replies_with_matching_id() {
        let _guard = GlobalIpcTestGuard::acquire();
        let captured = Arc::new(Mutex::new(Vec::<HostEnvelope>::new()));
        let cap_clone = Arc::clone(&captured);
        set_outbound_sender(Some(Arc::new(move |raw| {
            if let Ok(env) = serde_json::from_str::<HostEnvelope>(raw) {
                cap_clone.lock().unwrap().push(env);
            }
        })));

        let called = Arc::new(AtomicUsize::new(0));
        let called_clone = Arc::clone(&called);
        register_target_handler(
            "unit_test_quicklook_rpc_target",
            Arc::new(move |env| {
                called_clone.fetch_add(1, Ordering::AcqRel);
                assert_eq!(env.kind, "rpc");
                assert_eq!(env.method, "quicklook.videoState");
                send_envelope(&HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: env.id,
                    target: env.target,
                    method: env.method,
                    payload: serde_json::json!({
                        "ok": true,
                        "result": { "playing": true, "positionMs": 1250 }
                    }),
                    trace_id: env.trace_id,
                });
            }),
        );

        let ok = dispatch_inbound_json(
            r#"{"kind":"rpc","id":404,"target":"unit_test_quicklook_rpc_target","method":"quicklook.videoState","payload":{},"traceId":"tr-rpc-404"}"#,
        );
        assert!(ok);
        assert_eq!(called.load(Ordering::Acquire), 1);

        let resp = captured.lock().unwrap().pop().expect("rpc_resp sent");
        assert_eq!(resp.kind, "rpc_resp");
        assert_eq!(resp.id, 404);
        assert_eq!(resp.target, "unit_test_quicklook_rpc_target");
        assert_eq!(resp.method, "quicklook.videoState");
        assert_eq!(resp.trace_id.as_deref(), Some("tr-rpc-404"));
        assert_eq!(resp.payload.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            resp.payload.get("result").and_then(|r| r.get("playing")).and_then(|v| v.as_bool()),
            Some(true)
        );
        set_outbound_sender(None);
    }
}

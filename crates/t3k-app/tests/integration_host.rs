//! `t3k-app` 端到端宿主集成测试：
//! 1. 验证组合根注册全量 14 业务模块与 10 组宿主核心 RPC 零冲突 + 全链路 `TraceId` 透传；
//! 2. 验证真实 Win32 隐藏消息窗创建、跨实例消息转发 (`WM_TOOLS3000_ACTIVATE` / `WM_TOOLS3000_QUIT`)
//!    与单实例 `Local\` 互斥锁命名空间物理隔离；
//! 3. 验证 `--probe-startup` 无副作用启动诊断与 PE 静态导入表 0 重型 DLL 硬门禁。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use t3k_app::{
    ForwardCommand, HostBootConfig, HostCliOptions, HostCompositionRoot, HostMessageContext,
    HostMessageWindow, SingleInstanceOutcome, StartupLaunchIntent,
    forward_command_to_running_instance, run_startup_probe, try_acquire_single_instance,
};
use t3k_extension_sdk::RpcRequest;
use t3k_isolation::RuntimeNamespace;

fn isolated_ns(tag: &str) -> RuntimeNamespace {
    use std::sync::atomic::AtomicU64;
    static INT_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = INT_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut ns = RuntimeNamespace::from_lookup(|_| None);
    ns.prefix = format!("T3kAppInt_{tag}_{}_{}_{}", std::process::id(), nanos, seq);
    ns.allow_scm_service = false;
    ns
}

#[test]
fn real_hidden_message_window_receives_scoped_activation_and_quit_forward() {
    let ns = isolated_ns("MsgWnd");
    let role = "Main";

    let guard = match try_acquire_single_instance(&ns, role).expect("acquire mutex") {
        SingleInstanceOutcome::Acquired(g) => g,
        SingleInstanceOutcome::AlreadyRunning { mutex_name } => {
            panic!("隔离命名空间不应冲突: {mutex_name}")
        }
    };
    assert!(guard.mutex_name().starts_with(r"Local\"));

    let data_dir = std::env::temp_dir().join(&ns.prefix);
    let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns.clone(), data_dir))
        .expect("bootstrap");

    let activate_hits = Arc::new(AtomicUsize::new(0));
    let activate_clone = Arc::clone(&activate_hits);

    let ctx = Arc::new(HostMessageContext {
        shutdown: root.shutdown(),
        capabilities: root.capabilities(),
        domain_sync: root.domain_sync(),
        hotkeys: root.hotkeys(),
        on_emergency_input_flush: None,
        on_soft_input_flush: None,
        on_cancel_transient_ui: None,
        on_power_suspended_changed: None,
        on_session_locked_changed: None,
        has_active_input_state: None,
        on_activate_intent: Some(Arc::new(move |intent| {
            if intent == StartupLaunchIntent::Clipboard {
                activate_clone.fetch_add(1, Ordering::SeqCst);
            }
        })),
        on_fast_shutdown_detach: None,
        on_fast_shutdown_flush: None,
        fast_shutdown_terminate_override: None,
    });

    let msg_wnd = HostMessageWindow::create(&ns, role, ctx).expect("create hidden host window");
    assert!(!msg_wnd.hwnd().0.is_null());

    // 真实跨窗口 SendMessageTimeoutW 转发激活指令与退出指令
    let forwarded_clip = forward_command_to_running_instance(
        &ns,
        role,
        ForwardCommand::Activate(StartupLaunchIntent::Clipboard),
    );
    assert!(forwarded_clip);
    assert_eq!(activate_hits.load(Ordering::SeqCst), 1);

    let forwarded_quit = forward_command_to_running_instance(&ns, role, ForwardCommand::Quit);
    assert!(forwarded_quit);
    assert!(root.shutdown().is_manual_quit_requested());

    drop(msg_wnd);
    drop(guard);
}

#[test]
fn end_to_end_rpc_dispatch_and_probe_startup_report_contract() {
    let cli = HostCliOptions::parse_args(&[
        "--probe-startup",
        "--namespace",
        "Tools3000RustIntegrationProbe",
    ])
    .expect("parse cli");
    assert!(cli.probe_startup);

    let ns = cli.build_runtime_namespace(
        RuntimeNamespace::from_lookup(|_| None),
        std::path::Path::new("."),
    );
    assert_eq!(ns.prefix, "Tools3000RustIntegrationProbe");
    assert!(!ns.allow_scm_service);

    let data_dir = std::env::temp_dir().join(&ns.prefix);
    let report = run_startup_probe(ns.clone(), "Main", data_dir.clone()).expect("run probe");
    assert!(report.ok);
    assert_eq!(report.module_count, 20);
    assert_eq!(report.active_domains, 0);
    assert!(report.heavy_dll_audit.zero_heavy_dll_passed);
    assert!(report.heavy_dll_audit.forbidden_static_violations.is_empty());
    assert!(report.heavy_dll_audit.forbidden_loaded_violations.is_empty());

    // 验证配置写入/读取、热键暂停/恢复、语言热切以及未知方法标准错误码
    let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, data_dir))
        .expect("bootstrap root");

    let set_resp = root.dispatch_rpc(RpcRequest {
        method: "config.set".to_string(),
        trace_id: "e2e-cfg-1".to_string(),
        payload: json!({ "pointer": "/general/language", "value": "ar-SA" }),
    });
    assert!(set_resp.ok);

    let lang_resp = root.dispatch_rpc(RpcRequest {
        method: "i18n.setLanguage".to_string(),
        trace_id: "e2e-i18n-1".to_string(),
        payload: json!({ "language": "ar-SA" }),
    });
    assert!(lang_resp.ok);
    let lang_data = lang_resp.data.unwrap();
    assert_eq!(lang_data["language"], "ar-SA");
    assert_eq!(lang_data["rtl"], true);

    let pause_resp = root.dispatch_rpc(RpcRequest {
        method: "hotkey.setPaused".to_string(),
        trace_id: "e2e-hk-1".to_string(),
        payload: json!({ "paused": true }),
    });
    assert!(pause_resp.ok);
    assert_eq!(pause_resp.data.unwrap()["paused"], true);

    let missing_resp = root.dispatch_rpc(RpcRequest {
        method: "nonexistent.route".to_string(),
        trace_id: "e2e-404".to_string(),
        payload: json!({}),
    });
    assert!(!missing_resp.ok);
    assert_eq!(missing_resp.trace_id, "e2e-404");
    assert_eq!(missing_resp.error.unwrap().code, "METHOD_NOT_FOUND");
}

#[test]
fn probe_mode_clipboard_dir_is_unique_across_repeated_roots_and_cleans_on_drop() {
    let mut ns = RuntimeNamespace::from_lookup(|_| None);
    ns.prefix = format!("T3kAppInt_RepeatPin_{}", std::process::id());
    ns.allow_scm_service = false;
    let data_dir = std::env::temp_dir().join(&ns.prefix);

    // 刻意复用同一 ns.prefix + data_dir 连续启动两次 probe root，模拟 Windows PID 复用场景
    let clip_dir_1 = {
        let root1 = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(
            ns.clone(),
            data_dir.clone(),
        ))
        .expect("bootstrap root1");
        let coord1 = root1.coordinator();
        let dir1 = coord1.clipboard_mgr().data_dir().to_path_buf();
        let id1 = coord1
            .clipboard_mgr()
            .ingest_text("shared-clip-item", "", None, None);
        assert!(id1 > 0);
        let resp = root1.dispatch_rpc(RpcRequest {
            method: "clipboard.togglePin".to_string(),
            trace_id: "rp-1".to_string(),
            payload: json!({ "id": id1 }),
        });
        assert!(resp.ok);
        assert_eq!(
            coord1.clipboard_mgr().get_item_json(id1).unwrap()["pinned"],
            json!(true)
        );
        dir1
    };

    let root2 = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, data_dir))
        .expect("bootstrap root2");
    let coord2 = root2.coordinator();
    let clip_dir_2 = coord2.clipboard_mgr().data_dir().to_path_buf();
    assert_ne!(clip_dir_1, clip_dir_2);
    let id2 = coord2
        .clipboard_mgr()
        .ingest_text("shared-clip-item", "", None, None);
    assert!(id2 > 0);
    let resp2 = root2.dispatch_rpc(RpcRequest {
        method: "clipboard.togglePin".to_string(),
        trace_id: "rp-2".to_string(),
        payload: json!({ "id": id2 }),
    });
    assert!(resp2.ok);
    assert_eq!(
        coord2.clipboard_mgr().get_item_json(id2).unwrap()["pinned"],
        json!(true)
    );
    assert!(
        !clip_dir_1.exists(),
        "probe 临时剪贴板目录未随 Coordinator 释放清理: {}",
        clip_dir_1.display()
    );
}

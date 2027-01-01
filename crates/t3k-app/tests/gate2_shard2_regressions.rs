use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;
use t3k_app::{HostBootConfig, HostCompositionRoot, ResidentRole};
use t3k_extension_sdk::RpcRequest;
use t3k_isolation::RuntimeNamespace;

fn unique_probe_root(tag: &str) -> (HostCompositionRoot, std::path::PathBuf) {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut ns = RuntimeNamespace::from_lookup(|_| None);
    ns.prefix = format!("T3kGate2S2_{tag}_{}_{}_{}", std::process::id(), nanos, seq);
    ns.allow_scm_service = false;
    let data_dir = std::env::temp_dir().join(&ns.prefix);
    let _ = std::fs::remove_dir_all(&data_dir);
    let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, data_dir.clone()))
        .expect("bootstrap probe root");
    (root, data_dir)
}

#[test]
fn history_clear_leaves_t3k_clipboard_entries_and_dlp_anchors_untouched() {
    let (root, data_dir) = unique_probe_root("ClipIso");
    let coord = root.coordinator();
    let cfg = root.config();

    let _ = cfg.set_value("/clipboard/dlp/ttlSeconds", json!(900));
    let _ = cfg.set_value("/clipboard/lastRelX", json!(0.42));
    let _ = cfg.set_value("/clipboard/fixedRelY", json!(0.31));

    let clip_id = coord
        .clipboard_mgr()
        .ingest_text("clipboard-entry-must-survive", "notepad.exe", None, None);
    assert!(clip_id > 0);

    let mem_path = root.supervisor().data_dir().join("capture_memory_history.json");
    std::fs::create_dir_all(mem_path.parent().unwrap()).unwrap();
    std::fs::write(
        &mem_path,
        serde_json::to_string(&json!([
            { "id": 501, "filePath": "C:\\temp\\s1.png", "starred": false, "base64": "AAA" },
            { "id": 502, "filePath": "C:\\temp\\s2.png", "starred": true, "base64": "BBB" }
        ]))
        .unwrap(),
    )
    .unwrap();

    let clr = root.dispatch_rpc(RpcRequest {
        method: "history.clear".to_string(),
        trace_id: "g2-s2-clr".to_string(),
        payload: json!({ "keepStarred": false }),
    });
    assert!(clr.ok, "history.clear failed: {:?}", clr.error);
    assert_eq!(clr.data.as_ref().unwrap()["total"], json!(0));

    let hist_after = root.dispatch_rpc(RpcRequest {
        method: "history.getAll".to_string(),
        trace_id: "g2-s2-hga".to_string(),
        payload: json!({}),
    });
    assert!(hist_after.ok);
    assert_eq!(hist_after.data.as_ref().unwrap()["total"], json!(0));

    let clip_after = root.dispatch_rpc(RpcRequest {
        method: "clipboard.queryItems".to_string(),
        trace_id: "g2-s2-cq".to_string(),
        payload: json!({ "limit": 20 }),
    });
    assert!(clip_after.ok, "clipboard.queryItems failed: {:?}", clip_after.error);
    let items = clip_after.data.as_ref().unwrap()["items"]
        .as_array()
        .expect("items array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], json!(clip_id));

    let _ = cfg.merge_patch(&json!({ "clipboard": { "windowWidthDip": 880 } }), "/clipboard");
    assert_eq!(cfg.get_value("/clipboard/dlp/ttlSeconds"), Some(json!(900)));
    assert_eq!(cfg.get_value("/clipboard/lastRelX"), Some(json!(0.42)));
    assert_eq!(cfg.get_value("/clipboard/fixedRelY"), Some(json!(0.31)));

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn search_cold_start_rpcs_never_wake_service_and_persist_26_plus_fields() {
    let (root, data_dir) = unique_probe_root("SearchDemand");

    let st0 = root.dispatch_rpc(RpcRequest {
        method: "search.getServiceStatus".to_string(),
        trace_id: "g2-s2-st0".to_string(),
        payload: json!({}),
    });
    assert!(st0.ok, "{:?}", st0.error);
    assert_eq!(st0.data.as_ref().unwrap()["running"], json!(false));
    assert!(
        root.coordinator()
            .registry()
            .resident_pid(ResidentRole::SearchService)
            .is_none()
    );

    let excl = root.dispatch_rpc(RpcRequest {
        method: "search.setIndexExcludeDrives".to_string(),
        trace_id: "g2-s2-excl".to_string(),
        payload: json!({ "indexExcludeDrives": ["z:", "y:"] }),
    });
    assert!(excl.ok, "{:?}", excl.error);
    assert_eq!(excl.data.as_ref().unwrap()["syncedToService"], json!(false));

    let save = root.dispatch_rpc(RpcRequest {
        method: "search.saveSettings".to_string(),
        trace_id: "g2-s2-save".to_string(),
        payload: json!({
            "enabled": true,
            "pinyinEnabled": true,
            "includeBookmarks": false,
            "enableAppsAndCommands": true,
            "rankingProfile": "balanced",
            "defaultCategory": "files",
            "maxResults": 4200,
            "disabledContentFormats": ["zip"],
            "customContentFormats": ["rs", "toml"],
            "contextMenuFolderSearch": true,
            "takeoverWinS": false,
            "previewShortcut": "Alt+P",
            "hideOnBlur": true,
            "hideOnOpen": true,
            "clearQueryOnShow": false,
            "autoBypassFullscreen": true,
            "autoScopeActiveFolder": true,
            "explorerTypeToSearch": true,
            "liveRefreshEnabled": true,
            "defaultSearchMode": "both",
            "matchPath": true,
            "caseSensitive": false,
            "iconStyle": "vector",
            "keepWindowResident": true,
            "memoryMode": "idle_trim",
            "idleTrimMinutes": 10,
            "idleStopMinutes": 45,
            "stopServiceOnExit": false,
            "externalApiEnabled": false
        }),
    });
    assert!(save.ok, "{:?}", save.error);

    let st1 = root.dispatch_rpc(RpcRequest {
        method: "search.getServiceStatus".to_string(),
        trace_id: "g2-s2-st1".to_string(),
        payload: json!({}),
    });
    assert!(st1.ok);
    let st1_data = st1.data.unwrap();
    assert_eq!(st1_data["running"], json!(false));
    assert_eq!(st1_data["pendingPolicySync"], json!(true));
    assert_eq!(st1_data["indexExcludeDrives"], json!(["Z:", "Y:"]));
    assert!(
        root.coordinator()
            .registry()
            .resident_pid(ResidentRole::SearchService)
            .is_none()
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

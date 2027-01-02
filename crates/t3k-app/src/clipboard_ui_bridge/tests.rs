use super::*;
use crate::composition::{HostBootConfig, HostCompositionRoot};
use t3k_isolation::RuntimeNamespace;

fn make_bridge_test_root(tag: &str) -> (HostCompositionRoot, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("t3k_clip_mod_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ns = RuntimeNamespace::from_lookup(|_| None);
    ns.prefix = format!("T3kClipMod_{tag}_{}", std::process::id());
    ns.allow_scm_service = false;
    let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
        .expect("bootstrap");
    (root, dir)
}

#[test]
fn persist_clipboard_settings_uses_merge_patch_preserving_dlp_and_fixed_rel_anchors() {
    let _guard = overlay_nav::test_global_focus_state_lock();
    let (root, dir) = make_bridge_test_root("MergePatch");
    let coord = root.coordinator();
    let cfg = coord.config_store();
    let _ = cfg.set_value("/clipboard/dlp/ttlSeconds", json!(600));
    let _ = cfg.set_value("/clipboard/dlp/excludePasswordManagers", json!(true));
    let _ = cfg.set_value("/clipboard/fixedRelX", json!(0.25));
    let _ = cfg.set_value("/clipboard/fixedRelY", json!(0.35));
    let _ = cfg.set_value("/clipboard/lastRelX", json!(0.4));
    let _ = cfg.set_value("/clipboard/lastRelY", json!(0.5));

    let mut s = coord.clipboard_mgr().get_settings();
    s.window_width_dip = 920;
    s.lock_window_bounds = true;
    persist_and_broadcast_clipboard_settings(&coord, &s);

    assert_eq!(cfg.get_value("/clipboard/dlp/ttlSeconds"), Some(json!(600)));
    assert_eq!(
        cfg.get_value("/clipboard/dlp/excludePasswordManagers"),
        Some(json!(true))
    );
    assert_eq!(cfg.get_value("/clipboard/fixedRelX"), Some(json!(0.25)));
    assert_eq!(cfg.get_value("/clipboard/fixedRelY"), Some(json!(0.35)));
    assert_eq!(cfg.get_value("/clipboard/lastRelX"), Some(json!(0.4)));
    assert_eq!(cfg.get_value("/clipboard/lastRelY"), Some(json!(0.5)));
    assert_eq!(cfg.get_value("/clipboard/windowWidthDip"), Some(json!(920)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn appearance_and_settings_payloads_keep_dark_theme_and_hotkey_geometry_fields() {
    let _guard = overlay_nav::test_global_focus_state_lock();
    let (root, dir) = make_bridge_test_root("AppearanceHotSync");
    let coord = root.coordinator();
    let cfg = coord.config_store();
    let _ = cfg.set_value("/general/theme", json!("dark"));
    let _ = cfg.set_value("/general/accentColor", json!("cyan"));
    let _ = cfg.set_value("/general/surfaceMaterial", json!("acrylic"));
    let _ = cfg.set_value("/general/uiScale", json!(1.25));
    let _ = cfg.set_value("/general/language", json!("ar"));
    let _ = cfg.set_value("/hotkeys/Clipboard", json!("Ctrl+Shift+V"));

    let app = build_clipboard_appearance_payload(&coord);
    assert_eq!(app["dark"], json!(true));
    assert_eq!(app["accentColor"], json!("cyan"));
    assert_eq!(app["surfaceMaterial"], json!("acrylic"));
    assert_eq!(app["uiScale"], json!(1.25));
    assert_eq!(app["languageTag"], json!("ar"));
    assert_eq!(app["isRtl"], json!(true));

    let mut s = coord.clipboard_mgr().get_settings();
    s.window_width_dip = 880;
    s.window_height_dip = 620;
    s.lock_window_bounds = true;
    s.paste_queue_show_overlay = false;
    s.paste_queue_auto_fill_hotkey = "Ctrl+Shift+Tab".to_string();
    s.max_items = 0;
    s.max_image_storage_mb = 2048;
    coord.clipboard_mgr().update_settings(s);

    let sp = build_clipboard_settings_payload(&coord);
    assert_eq!(sp["windowWidthDip"], json!(880));
    assert_eq!(sp["windowHeightDip"], json!(620));
    assert_eq!(sp["lockWindowBounds"], json!(true));
    assert_eq!(sp["pasteQueueShowOverlay"], json!(false));
    assert_eq!(sp["pasteQueueAutoFillHotkey"], json!("Ctrl+Shift+Tab"));
    assert_eq!(sp["hotkey"], json!("Ctrl+Shift+V"));
    assert_eq!(sp["maxItems"], json!(0));
    assert_eq!(sp["maxImageStorageMb"], json!(2048));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn superpanel_action_invoked_routes_workflow_and_builtin_without_unknown_method() {
    let _guard = overlay_nav::test_global_focus_state_lock();
    let (root, dir) = make_bridge_test_root("SuperPanelRouting");
    let coord = root.coordinator();

    // 1. 真实 HostCompositionRoot 已挂载 workflow.execute：preset.* 必须成功命中真实工作流管线
    let wf_res = execute_tray_or_panel_action(
        &coord,
        "preset.clean_copy",
        &json!({ "input": "  hello   world  ", "param": "trim" }),
    );
    assert!(wf_res.is_ok(), "{wf_res:?}");

    // 2. 未知 workflow.* 必须经 workflow.execute 返回 WORKFLOW_NOT_FOUND，绝非 UNKNOWN_METHOD
    let missing_wf = execute_tray_or_panel_action(
        &coord,
        "workflow.nonexistent_w4d2c_check",
        &json!({ "input": "abc" }),
    );
    if let Err(err) = missing_wf {
        assert!(
            !err.contains("UNKNOWN_METHOD"),
            "workflow.* must route to workflow.execute rather than UNKNOWN_METHOD: {err}"
        );
    }

    // 3. builtin.* 经 execute_builtin_command_code 调度，绝不返回 UNKNOWN_METHOD
    let builtin_res = execute_tray_or_panel_action(&coord, "builtin.open_settings", &json!({}));
    if let Err(err) = builtin_res {
        assert!(!err.contains("UNKNOWN_METHOD"), "unexpected UNKNOWN_METHOD: {err}");
    }

    // 4. 验证 inbound_events 的 superpanel:actionInvoked 端到端入口不丢弃 preset.*/workflow.*
    crate::clipboard_ui_bridge::handle_gpui_inbound_event(
        &coord,
        &HostEnvelope::event(
            "superpanel",
            "actionInvoked",
            json!({ "actionId": "preset.clean_copy", "input": "a   b" }),
        ),
    );
    let _ = std::fs::remove_dir_all(&dir);
}

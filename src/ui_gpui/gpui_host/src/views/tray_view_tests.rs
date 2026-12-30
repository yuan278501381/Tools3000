// ─────────────────────────────────────────────────────────────────────────────
// tray_view_tests.rs — 托盘菜单单元测试（拆出独立文件以保持 tray_view.rs 行数清爽）
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod cases {
    use super::super::*;

    #[test]
    fn tray_modules_cover_exact_14_registry_items_including_todo() {
        assert_eq!(TRAY_MODULES.len(), 14);
        assert!(TRAY_MODULES.iter().any(|m| m.id == "todo"));
        let grid_count = TRAY_MODULES.iter().filter(|m| !m.wide).count();
        let wide_count = TRAY_MODULES.iter().filter(|m| m.wide).count();
        assert_eq!(grid_count, 12);
        assert_eq!(wide_count, 2);
    }

    #[test]
    fn compact_shortcut_normalizes_verbose_names() {
        assert_eq!(
            format_compact_shortcut("Control+Shift+PrintScreen"),
            "Ctrl+Shift+PrtSc"
        );
        assert_eq!(format_compact_shortcut("Alt+Escape"), "Alt+Esc");
        assert_eq!(format_compact_shortcut("Ctrl+Alt+Bksp"), "Ctrl+Alt+Backspace");
        assert_eq!(format_compact_shortcut("  "), "");
    }

    #[test]
    fn update_banner_and_pin_group_parsers_handle_json_payloads() {
        let banner = parse_update_banner(&json!({
            "hasUpdate": true,
            "badgeVisible": true,
            "status": "downloading",
            "latestVersion": "v2.8.0",
            "progress": 64,
            "readyToInstall": false
        }))
        .expect("banner parsed");
        assert!(banner.badge_visible);
        assert_eq!(banner.progress, 64);

        let pins = parse_pin_group_state(&json!({
            "totalCount": 3,
            "ungroupedCount": 1,
            "activeFilter": 1,
            "allHidden": false,
            "nextAvailableGroupId": 2,
            "groups": [{
                "id": 1,
                "count": 2,
                "shortLabel": "设计稿",
                "customName": "设计稿",
                "customColorHex": "#10B981",
                "colorHex": "#10B981",
                "hasCustomization": true
            }]
        }));
        assert_eq!(pins.total_count, 3);
        assert_eq!(pins.groups.len(), 1);
        assert_eq!(pins.groups[0].color_hex, 0x10B981);
        assert_eq!(pins.groups[0].short_label, "设计稿");
        assert!(pins.groups[0].has_custom_meta());
        assert_eq!(pins.editable_catalog().len(), 6);
        assert_eq!(pins.resolved_presets().len(), 12);
    }

    #[test]
    fn tray_module_toggles_enforce_plugins_set_enabled_single_source_of_truth() {
        let src = include_str!("tray_view.rs");
        assert!(
            !src.contains("\"gesture.updateSettings\""),
            "tray gesture toggle must route through plugins.setEnabled SSOT, never gesture.updateSettings"
        );
        assert!(
            !src.contains("\"remote.updateSettings\""),
            "tray remote_boost toggle must route through plugins.setEnabled SSOT, never remote.updateSettings"
        );
        assert!(
            TRAY_MODULES.iter().any(|m| m.id == "search" && m.label == "搜索"),
            "tray search label must stay unified as 搜索"
        );
    }

    #[test]
    fn tray_snapshot_parser_unpacks_all_7_domains_and_falls_back_on_error() {
        let snap = json!({
            "success": true,
            "general": { "elevated": true, "theme": "dark", "accentColor": "emerald" },
            "plugins": [
                { "id": "capture", "enabled": true, "active": true },
                { "id": "search", "enabled": true, "active": true }
            ],
            "hotkeys": [
                { "name": "Toggle Search", "shortcut": "Alt+Space" },
                { "name": "Screenshot", "shortcut": "F1" }
            ],
            "updateState": { "hasUpdate": false, "badgeVisible": false },
            "gestureState": { "enabled": true, "paused": true },
            "pinGroups": { "totalCount": 2, "ungroupedCount": 2, "groups": [] },
            "remoteSettings": { "enabled": true, "emergencyShortcut": "Ctrl+Alt+F12" }
        });
        let patches = parse_tray_snapshot_patches(&snap).expect("valid snapshot");
        assert_eq!(patches.len(), 7);

        // 后端未实现 / 报错 -> 返回 None 触发平滑回退 7 路独立 RPC
        assert!(parse_tray_snapshot_patches(&json!({ "error": "unknown method" })).is_none());
        assert!(parse_tray_snapshot_patches(&json!({ "success": false })).is_none());
        assert!(parse_tray_snapshot_patches(&json!({})).is_none());
    }

    #[test]
    fn tray_shortcuts_default_and_hotkey_patch_cover_delayed_capture_and_pin_undo() {
        let dft = TrayShortcuts::default();
        assert_eq!(dft.pin_undo_close, "Shift+F3");
        assert_eq!(dft.translator, "Alt+Shift+T");
        assert_eq!(dft.screen_annotator, "Ctrl+Alt+D");
        assert!(dft.delayed_capture.is_empty());

        let patch = parse_hotkeys_patch(&json!([
            { "name": "Delayed Capture", "shortcut": "Ctrl+Shift+F1" },
            { "name": "Pin Undo Close", "shortcut": "Shift+F3" },
            { "name": "Open Translator", "shortcut": "Alt+Shift+T" },
            { "name": "Toggle Screen Annotator", "shortcut": "Ctrl+Alt+D" }
        ]))
        .expect("hotkeys patch parsed");
        match patch {
            TrayAsyncPatch::Hotkeys(map) => {
                assert_eq!(
                    map.get("Delayed Capture").map(String::as_str),
                    Some("Ctrl+Shift+F1")
                );
                assert_eq!(map.get("Pin Undo Close").map(String::as_str), Some("Shift+F3"));
                assert_eq!(
                    map.get("Open Translator").map(String::as_str),
                    Some("Alt+Shift+T")
                );
                assert_eq!(
                    map.get("Toggle Screen Annotator").map(String::as_str),
                    Some("Ctrl+Alt+D")
                );
            }
            _ => panic!("expected Hotkeys patch"),
        }
        let sa_patch = parse_screen_annotator_state_patch(&json!({ "enabled": false }))
            .expect("screenAnnotator patch parsed");
        assert!(matches!(
            sa_patch,
            TrayAsyncPatch::ScreenAnnotatorState { enabled: false }
        ));
        // 核验默认托盘高度已为「独立翻译窗 + 屏幕画图」行留足空间（绝不溢出截断）
        const {
            assert!(TRAY_DEFAULT_HEIGHT_DIP >= 684.0);
        }
    }

    #[test]
    fn tray_hot_toggle_keeps_restart_banner_hidden_unless_extension_needs_restart() {
        assert_eq!(
            parse_toggle_plugin_response(&json!({ "success": true, "restartRequired": false })),
            (true, false)
        );
        assert_eq!(
            parse_toggle_plugin_response(&json!({ "success": true, "restartRequired": true })),
            (true, true)
        );
        let hot_off = parse_plugins_patch(&json!([
            { "id": "gesture", "enabled": false, "active": false, "restartRequired": false },
            { "id": "capture", "enabled": true, "active": true, "restartRequired": false }
        ]))
        .expect("plugins patch");
        assert!(matches!(
            hot_off,
            TrayAsyncPatch::Plugins { ref active, pending_restart: Some(false) }
                if !active.contains("gesture") && active.contains("capture")
        ));
        let ext_pending = parse_plugins_patch(&json!([
            { "id": "gesture", "enabled": false, "active": false, "restartRequired": false },
            { "id": "third_party_ext", "enabled": false, "active": false, "restartRequired": true }
        ]))
        .expect("plugins patch");
        assert!(matches!(
            ext_pending,
            TrayAsyncPatch::Plugins {
                pending_restart: Some(true),
                ..
            }
        ));
    }

    #[test]
    fn tray_default_height_matches_11_rows_and_guards_invisible_sync_race() {
        let empty_pins = TrayPinGroupState::default();
        // 默认配置关闭远控增强：共 11 个动作行（1 设置 + 6 截图/翻译 + 1 屏幕画图 + 1 搜索 + 1 剪贴板 + 1 待办）
        // 18 + 30 + 179 + (4 + 11*28.5 + 10*1.5 = 332.5) + 48 + 45 = 652.5 -> ceil = 653.0 DIP
        let win11_11_rows = compute_tray_desired_height_dip(
            true,
            true,
            true,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            &empty_pins,
        );
        assert_eq!(win11_11_rows, 653.0);

        // 开启远控增强后增加 1 行（28.5 + 1.5 = 30.0 DIP）-> 683.0 DIP
        let win11_12_rows = compute_tray_desired_height_dip(
            true,
            true,
            true,
            true,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            &empty_pins,
        );
        assert_eq!(win11_12_rows, 683.0);
        assert_eq!(win11_12_rows - win11_11_rows, 30.0);

        // Win10 保留 2px 软件边框 -> +2.0 DIP
        let win10_11_rows = compute_tray_desired_height_dip(
            false,
            true,
            true,
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            &empty_pins,
        );
        assert_eq!(win10_11_rows, 655.0);

        // 源码防回归守卫：默认 remote_boost_enabled=false、last_synced_height_dip=0.0、可见性门禁与失败复位
        let src = include_str!("tray_view.rs");
        assert!(src.contains("remote_boost_enabled: false,"));
        assert!(src.contains("last_synced_height_dip: 0.0,"));
        assert!(src.contains("if !is_own_window_visible(TRAY_WINDOW_TITLE)"));
        assert!(src.contains("if !resized {"));
    }
}

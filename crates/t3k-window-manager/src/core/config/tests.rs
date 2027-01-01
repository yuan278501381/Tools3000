    use super::*;

    #[test]
    fn default_config_disables_all_features_and_provides_six_fancyzones_templates() {
        let cfg = WindowKitConfig::default();
        assert!(!cfg.enabled);
        assert!(!cfg.features.any_enabled());
        assert!(!cfg.should_stay_resident());
        assert_eq!(cfg.snap_zones.layouts.len(), 6);
        assert_eq!(cfg.snap_zones.layouts[0].layout_type, ZoneLayoutType::None);
        assert_eq!(cfg.snap_zones.layouts[1].layout_type, ZoneLayoutType::Focus);
        assert_eq!(cfg.snap_zones.layouts[2].template_kind, Some(TemplateKind::Columns));
        assert_eq!(cfg.snap_zones.layouts[3].template_kind, Some(TemplateKind::Rows));
        assert_eq!(cfg.snap_zones.layouts[4].template_kind, Some(TemplateKind::Grid));
        assert_eq!((cfg.snap_zones.layouts[4].zone_count, cfg.snap_zones.layouts[4].rows, cfg.snap_zones.layouts[4].columns), (4, 2, 2));
        assert_eq!(cfg.snap_zones.layouts[5].template_kind, Some(TemplateKind::PriorityGrid));
    }

    #[test]
    fn template_zone_count_and_show_spacing_toggle_resolve_accurately() {
        let work = RectI::new(0, 0, 3000, 1800);

        // Columns 4 列：开间距 16px vs 关间距 0px
        let mut cols = ZoneLayout::from_template(TemplateKind::Columns, 4, true, 16);
        let z_spaced = cols.resolve(work, 8);
        assert_eq!(z_spaced.len(), 4);
        assert_eq!(z_spaced[0].rect.left, 16);
        assert_eq!(z_spaced[1].rect.left - z_spaced[0].rect.right, 16);

        cols.show_spacing = false;
        let z_flush = cols.resolve(work, 16);
        assert_eq!(z_flush.len(), 4);
        assert_eq!(z_flush[0].rect.left, 0);
        assert_eq!(z_flush[1].rect.left - z_flush[0].rect.right, 0);
        assert_eq!(z_flush[3].rect.right, 3000);

        // Focus 焦点模板 4 张层叠卡片 + 克隆为自定义画布
        let focus = ZoneLayout::from_template(TemplateKind::Focus, 4, true, 16);
        let fz = focus.resolve(work, 16);
        assert_eq!(fz.len(), 4);
        assert!(fz[1].rect.left > fz[0].rect.left && fz[1].rect.top > fz[0].rect.top);
        let custom_from_focus = focus.clone_as_custom("custom_1".to_string(), "Focus Copy".to_string());
        assert_eq!(custom_from_focus.layout_type, ZoneLayoutType::Canvas);
        assert_eq!(custom_from_focus.zones.len(), 4);

        // Priority Grid 5 格：中央大主栏 + 左右上下各 2 辅栏
        let pg = ZoneLayout::from_template(TemplateKind::PriorityGrid, 5, true, 12);
        let pgz = pg.resolve(work, 12);
        assert_eq!(pgz.len(), 5);
        assert!(pgz[1].rect.width() > pgz[0].rect.width());
    }

    #[test]
    fn four_tier_layout_resolution_respects_orientation_defaults() {
        let cfg = WindowKitConfig::default();
        // 默认配置中 PriorityGrid 是横屏默认，Rows 是竖屏默认
        let landscape_layout = cfg.layout_for_monitor_with_orientation(
            "UNBOUND-MON",
            None,
            Some(MonitorOrientation::Landscape),
        );
        assert_eq!(landscape_layout.id, "template_priority_grid");

        let portrait_layout = cfg.layout_for_monitor_with_orientation(
            "UNBOUND-MON",
            None,
            Some(MonitorOrientation::Portrait),
        );
        assert_eq!(portrait_layout.id, "template_rows");
    }

    #[test]
    fn imports_powertoys_grid_and_canvas_layouts() {
        let sample = r#"{
            "custom-layouts": [
                {
                    "uuid": "{AA11-BB22}",
                    "name": "Dev Priority",
                    "type": "grid",
                    "info": {
                        "rows": 2,
                        "columns": 2,
                        "rows-percentage": [5000, 5000],
                        "columns-percentage": [6500, 3500],
                        "cell-child-map": [[0, 1], [0, 2]],
                        "show-spacing": true,
                        "spacing": 12,
                        "sensitivity-radius": 24
                    }
                },
                {
                    "uuid": "{CC33-DD44}",
                    "name": "Floating Canvas",
                    "type": "canvas",
                    "info": {
                        "ref-width": 2000,
                        "ref-height": 1000,
                        "zones": [
                            { "X": 0, "Y": 0, "width": 1000, "height": 1000 },
                            { "X": 1000, "Y": 0, "width": 1000, "height": 500 },
                            { "X": 1000, "Y": 500, "width": 1000, "height": 500 }
                        ]
                    }
                }
            ]
        }"#;

        let layouts = import_powertoys_fancyzones_str(sample).expect("should convert PowerToys layouts");
        assert_eq!(layouts.len(), 2);
        assert_eq!(layouts[0].layout_type, ZoneLayoutType::Grid);
        assert_eq!(layouts[0].gap, Some(12));
        assert_eq!(layouts[0].highlight_distance, Some(24));
        assert_eq!(layouts[0].col_weights, vec![6500.0, 3500.0]);
        assert_eq!(layouts[0].cell_child_map, vec![vec![0, 1], vec![0, 2]]);

        assert_eq!(layouts[1].layout_type, ZoneLayoutType::Canvas);
        assert_eq!(layouts[1].zones.len(), 3);
        assert!((layouts[1].zones[0].width - 0.5).abs() < 1e-6);
        assert!((layouts[1].zones[2].y - 0.5).abs() < 1e-6);
    }

    #[test]
    fn parses_monitor_and_desktop_bindings() {
        let raw = r#"{
            "enabled": true,
            "features": { "snapZones": true },
            "snapZones": {
                "perVirtualDesktop": true,
                "activeLayoutId": "template_columns",
                "monitorBindings": [
                    { "monitorId": "MON-A", "layoutId": "template_priority_grid" },
                    { "monitorId": "MON-A", "desktopId": "desk-2", "layoutId": "template_grid" }
                ]
            }
        }"#;
        let cfg = WindowKitConfig::from_json_str(raw).expect("valid config");
        assert!(cfg.should_stay_resident());
        assert_eq!(cfg.layout_for_monitor("MON-A", Some("desk-2")).id, "template_grid");
        assert_eq!(cfg.layout_for_monitor("MON-A", Some("desk-1")).id, "template_priority_grid");
        assert_eq!(cfg.layout_for_monitor("MON-B", None).id, "template_columns");
    }

    #[test]
    fn all_six_builtin_presets_resolve_cleanly_and_roundtrip_json() {
        let presets = builtin_zone_presets();
        assert_eq!(presets.len(), 6);
        let work = RectI::new(0, 0, 2560, 1400);
        for preset in &presets {
            let zones = preset.resolve(work, 16);
            if preset.layout_type == ZoneLayoutType::None {
                assert!(zones.is_empty());
            } else {
                assert!(zones.len() >= 2, "preset {} must have >= 2 zones", preset.id);
                for z in &zones {
                    assert!(z.rect.is_valid());
                    assert!(z.rect.left >= work.left && z.rect.right <= work.right);
                    assert!(z.rect.top >= work.top && z.rect.bottom <= work.bottom);
                }
            }
            let rt = ZoneLayout::from_json(&preset.to_json()).expect("layout JSON roundtrip");
            assert_eq!(rt.id, preset.id);
            assert_eq!(rt.resolve(work, 16), zones);
        }
        assert_eq!(parse_hex_color("#3B82F6", [0.0, 0.0, 0.0])[0], 0x3B as f32 / 255.0);
        assert_eq!(parse_hex_color("invalid", [0.1, 0.2, 0.3]), [0.1, 0.2, 0.3]);
        assert!(resolve_color_or_accent("accent", "blue", [0.0, 0.0, 0.0])[2] > 0.9);
    }

    #[test]
    fn parses_host_controller_schema_v1_payload_and_v3_extensions() {
        let host_payload = r#"{
            "schemaVersion": 3,
            "enabled": true,
            "theme": "system",
            "accentColor": "purple",
            "fullscreenMuted": true,
            "remoteMuted": false,
            "features": {
                "zones": true,
                "altTab": true,
                "activeBorder": true,
                "multiMonitorUtils": true,
                "workspaces": true
            },
            "zones": {
                "triggerMode": "shift",
                "edgeThresholdPx": 16,
                "zoneGapPx": 10,
                "spanMultipleZones": true,
                "activeLayoutId": "builtin-priority-3",
                "activeLayoutByMonitor": { "MON-1": "builtin-priority-3" },
                "layouts": [
                    {
                        "id": "builtin-priority-3",
                        "name": "Priority Grid",
                        "type": "grid",
                        "gapPx": 10,
                        "hotkeyDigit": 2,
                        "zones": [
                            { "x": 0.0, "y": 0.0, "w": 0.25, "h": 1.0 },
                            { "x": 0.25, "y": 0.0, "w": 0.50, "h": 1.0 },
                            { "x": 0.75, "y": 0.0, "w": 0.25, "h": 1.0 }
                        ]
                    }
                ]
            },
            "quickSwitch": {
                "replaceAltTab": true,
                "sameAppEnabled": true,
                "sameAppHotkey": "Alt+`",
                "previewInDesktopPosition": true,
                "currentMonitorOnly": true,
                "showPreview": true,
                "pinyinSearch": true,
                "rememberBounds": true,
                "customWidthDip": 1120,
                "customHeightDip": 680,
                "listWidthRatio": 0.38
            },
            "workspaces": {
                "unrelatedAction": "minimize_to_tray",
                "items": [{
                    "id": "ws-dev",
                    "name": "Deep Coding",
                    "boundLayoutId": "template_priority_grid",
                    "moveExistingWindows": true,
                    "apps": [{
                        "exePath": "C:\\Code.exe",
                        "processName": "Code.exe",
                        "zoneIndices": [0, 1],
                        "runAsAdmin": true,
                        "alwaysOnTop": true,
                        "opacityPercent": 85
                    }]
                }]
            },
            "alwaysOnTop": { "showBorder": true, "borderThicknessPx": 3, "borderColor": "accent" },
            "activeBorder": { "thicknessPx": 2, "color": "accent", "cornerRadiusPx": 10 },
            "altDrag": { "enableMove": true, "enableResize": false, "excludedApps": ["blender.exe"] }
        }"#;

        let cfg = WindowKitConfig::from_json_str(host_payload).expect("schema v3 must parse");
        assert_eq!(cfg.schema_version, 3);
        assert!(cfg.features.snap_zones && cfg.features.quick_switch && cfg.features.workspaces);
        assert!(cfg.quick_switch.same_app_enabled);
        assert!(cfg.quick_switch.preview_in_desktop_position);
        assert_eq!(cfg.quick_switch.custom_width_dip, Some(1120.0));
        assert_eq!(cfg.find_layout_by_hotkey_digit(2).map(|l| l.id.as_str()), Some("builtin-priority-3"));
        assert_eq!(cfg.workspaces.unrelated_action, UnrelatedWindowAction::MinimizeToTray);
        assert_eq!(cfg.workspaces.items.len(), 1);
        assert_eq!(cfg.workspaces.items[0].apps[0].zone_indices, vec![0, 1]);
        assert!(cfg.workspaces.items[0].apps[0].run_as_admin);
        assert!(cfg.workspaces.items[0].apps[0].always_on_top);
        assert_eq!(cfg.workspaces.items[0].apps[0].opacity_percent, Some(85));
    }

    #[test]
    fn parses_per_virtual_desktop_composite_bindings_and_center_new_windows() {
        let raw = r#"{
            "schemaVersion": 2,
            "enabled": true,
            "features": { "snapZones": true, "multiMonitor": true },
            "snapZones": {
                "perVirtualDesktop": true,
                "activeLayoutId": "template_columns",
                "monitorBindings": {
                    "MON-1": "template_columns",
                    "MON-1@11111111-2222-3333-4444-555555555555": "template_grid",
                    "MON-1@aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee": "template_priority_grid"
                }
            },
            "multiMonitor": {
                "centerNewWindows": true,
                "enableTrayMinimize": true
            }
        }"#;
        let cfg = WindowKitConfig::from_json_str(raw).expect("v2 payload must parse");
        assert!(cfg.snap_zones.per_virtual_desktop);
        assert!(cfg.multi_monitor.center_new_windows);
        assert_eq!(
            cfg.layout_for_monitor("MON-1", Some("11111111-2222-3333-4444-555555555555")).id,
            "template_grid"
        );
        assert_eq!(
            cfg.layout_for_monitor("MON-1", Some("AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE")).id,
            "template_priority_grid"
        );
        // 未知虚拟桌面优雅回退至该显示器默认绑定
        assert_eq!(
            cfg.layout_for_monitor("MON-1", Some("99999999-9999-9999-9999-999999999999")).id,
            "template_columns"
        );
    }

    #[test]
    fn default_theme_follows_system_and_honors_explicit_light_dark() {
        let def = WindowKitConfig::default();
        assert_eq!(def.theme, "system");

        let light = WindowKitConfig::from_json_str(r##"{"theme":"light","accentColor":"#3b82f6"}"##)
            .expect("light config");
        assert!(!light.is_dark_theme());

        let dark = WindowKitConfig::from_json_str(r##"{"theme":"dark","accentColor":"#8b5cf6"}"##)
            .expect("dark config");
        assert!(dark.is_dark_theme());
    }

    #[test]
    fn parse_hex_color_rejects_six_byte_utf8_without_panic() {
        let fb = [0.1, 0.2, 0.3];
        // "红色" 在 UTF-8 中恰好 6 字节，必须安全回退 fallback 绝不触发 char-boundary panic
        assert_eq!(parse_hex_color("红色", fb), fb);
        assert_eq!(parse_hex_color("#红色", fb), fb);
        assert_eq!(parse_hex_color("中文", fb), fb);
        // 合法十六进制不受影响
        let ok = parse_hex_color("#3b82f6", fb);
        assert!((ok[0] - 59.0 / 255.0).abs() < 1e-5);
    }

    #[test]
    fn default_ui_lang_is_auto_and_explicit_languages_resolve_accurately() {
        let def = WindowKitConfig::default();
        assert_eq!(def.ui_lang, "auto");
        assert_eq!(def.resolved_language(), WindowKitLanguage::detect_system());

        let missing_lang = WindowKitConfig::from_json_str(r#"{"enabled":true}"#).expect("parse");
        assert_eq!(missing_lang.ui_lang, "auto");

        let ru = WindowKitConfig::from_json_str(r#"{"uiLang":"ru-RU"}"#).expect("parse ru");
        assert_eq!(ru.resolved_language(), WindowKitLanguage::RuRU);

        let ar = WindowKitConfig::from_json_str(r#"{"uiLang":"ar-SA"}"#).expect("parse ar");
        assert_eq!(ar.resolved_language(), WindowKitLanguage::ArSA);
        assert!(ar.resolved_language().is_rtl());

        let unknown = WindowKitConfig::from_json_str(r#"{"uiLang":"xx-YY"}"#).expect("parse xx");
        assert_eq!(unknown.resolved_language(), WindowKitLanguage::EnUS);
    }

    #[test]
    fn scroll_wheel_switch_layout_defaults_true_and_parses_explicit_override() {
        let def = WindowKitConfig::default();
        assert!(def.snap_zones.scroll_wheel_switch_layout);
        assert!(def.snap_zones.has_multiple_cyclable_layouts());

        let omitted = WindowKitConfig::from_json_str(r#"{"snapZones":{}}"#).expect("parse omitted");
        assert!(omitted.snap_zones.scroll_wheel_switch_layout);

        let disabled = WindowKitConfig::from_json_str(
            r#"{"snapZones":{"scrollWheelSwitchLayout":false}}"#,
        )
        .expect("parse disabled");
        assert!(!disabled.snap_zones.scroll_wheel_switch_layout);
    }

    #[test]
    fn persisted_custom_layouts_merge_with_restored_builtins_and_empty_layouts_resolve_safely() {
        // 内置模板不可删除：持久化自定义布局与默认 6 套内置模板合并保留
        let raw = r#"{
            "enabled": true,
            "features": { "snapZones": true },
            "snapZones": {
                "activeLayoutId": "custom_only",
                "layouts": [
                    {
                        "id": "custom_only", "name": "Only Custom", "type": "grid", "builtIn": false,
                        "rows": 1, "columns": 2,
                        "rowWeights": [100.0], "colWeights": [50.0, 50.0], "cellChildMap": [[0, 1]]
                    }
                ]
            }
        }"#;
        let cfg = WindowKitConfig::from_json_str(raw).expect("parse custom-only");
        assert_eq!(cfg.snap_zones.layouts.len(), 7);
        assert!(cfg.snap_zones.layouts.iter().any(|l| l.id == "template_columns"));
        assert!(cfg.snap_zones.layouts.iter().any(|l| l.id == "custom_only"));

        // 空 layouts 数组同样保留默认内置模板，并安全回退到有效布局
        let empty_raw = r#"{
            "enabled": true,
            "features": { "snapZones": true },
            "snapZones": { "activeLayoutId": "", "layouts": [] }
        }"#;
        let empty_cfg = WindowKitConfig::from_json_str(empty_raw).expect("parse empty layouts");
        assert_eq!(empty_cfg.snap_zones.layouts.len(), 6);
        let fallback = empty_cfg.layout_for_monitor("MON-X", None);
        assert!(fallback.layout_type != ZoneLayoutType::None);
        assert!(!fallback.resolve(RectI::new(0, 0, 1920, 1080), 16).is_empty());
    }

    #[test]
    fn wheel_switch_cycle_respects_per_layout_checkbox() {
        let mut cfg = WindowKitConfig::default();
        // 取消勾选 columns/grid：滚轮循环只遍历剩余 3 个非 none 已勾选布局
        for l in cfg.snap_zones.layouts.iter_mut() {
            if l.id == "template_columns" || l.id == "template_grid" {
                l.wheel_switch_enabled = false;
            }
        }
        let (_, total, next) = cycle_non_empty_layout(&cfg.snap_zones.layouts, "template_focus", 1).unwrap();
        assert_eq!((total, next.id.as_str()), (3, "template_rows"));
        // 复选框字段 JSON 往返保持
        let disabled = cfg.snap_zones.layouts.iter().find(|l| l.id == "template_grid").unwrap();
        assert!(!ZoneLayout::from_json(&disabled.to_json()).unwrap().wheel_switch_enabled);
        assert!(ZoneLayout::from_json(&next.to_json()).unwrap().wheel_switch_enabled);
    }

    #[test]
    fn cycle_non_empty_layout_skips_none_wraps_around_and_preserves_custom_order() {
        let mut cfg = WindowKitConfig::default();
        cfg.snap_zones.layouts.push(ZoneLayout::new_grid(
            "custom_dev_split".to_string(),
            "Dev Split".to_string(),
            false,
            1,
            2,
            vec![100.0],
            vec![60.0, 40.0],
            vec![vec![0, 1]],
            Some(12),
        ));
        // 默认 6 模板跳过 template_none 剩 5 个，再加 1 个自定义布局共 6 个，严格保持原序
        let (idx1, total1, lay1) =
            cycle_non_empty_layout(&cfg.snap_zones.layouts, "template_priority_grid", 1)
                .expect("should cycle forward to custom layout");
        assert_eq!(total1, 6);
        assert_eq!(idx1, 5);
        assert_eq!(lay1.id, "custom_dev_split");

        // 末尾 +1 首尾循环回到首个非 None 布局 (template_focus)
        let (idx2, total2, lay2) =
            cycle_non_empty_layout(&cfg.snap_zones.layouts, "custom_dev_split", 1)
                .expect("should wrap forward to first non-empty layout");
        assert_eq!(total2, 6);
        assert_eq!(idx2, 0);
        assert_eq!(lay2.id, "template_focus");

        // 首项 -1 首尾循环回到末尾自定义布局
        let (idx3, total3, lay3) =
            cycle_non_empty_layout(&cfg.snap_zones.layouts, "template_focus", -1)
                .expect("should wrap backward to last custom layout");
        assert_eq!(total3, 6);
        assert_eq!(idx3, 5);
        assert_eq!(lay3.id, "custom_dev_split");

        // delta == 0 不切换
        assert!(cycle_non_empty_layout(&cfg.snap_zones.layouts, "template_focus", 0).is_none());

        // 不足 2 个非空布局（哪怕包含 None 布局）绝不切换
        let only_one = vec![
            ZoneLayout::from_template(TemplateKind::None, 0, false, 0),
            ZoneLayout::from_template(TemplateKind::Columns, 2, true, 16),
        ];
        assert!(cycle_non_empty_layout(&only_one, "template_columns", 1).is_none());
        let mut single_cfg = WindowKitConfig::default();
        single_cfg.snap_zones.layouts = only_one;
        assert!(!single_cfg.snap_zones.has_multiple_cyclable_layouts());
    }

    #[test]
    fn config_loads_ui_scale_from_inline_and_sibling_config_json() {
        let cfg = WindowKitConfig::from_json_str(r#"{"general":{"uiScale":"135%"}}"#).unwrap();
        assert_eq!(cfg.ui_scale, "135");

        let dir = std::env::temp_dir().join(format!(
            "t3k_wk_cfg_uiscale_{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        let main_path = dir.join("config.json");
        let rt_path = dir.join("window_kit_runtime.json");
        fs::write(&main_path, r#"{"general":{"uiScale":"120"}}"#).unwrap();
        fs::write(&rt_path, r#"{"enabled":true}"#).unwrap();
        let loaded = WindowKitConfig::load_from_file(&rt_path).unwrap();
        assert_eq!(loaded.ui_scale, "120");
        let mon_4k = MonitorInfo {
            hmonitor: 0,
            id: "M1".to_string(),
            device_name: "D1".to_string(),
            friendly_name: "4K".to_string(),
            physical_rect: RectI::from_xywh(0, 0, 3840, 2160),
            work_rect: RectI::from_xywh(0, 0, 3840, 2112),
            dpi: 144,
            scale_percent: 150,
            is_primary: true,
        };
        assert!((loaded.effective_ui_scale(&mon_4k) - 1.80).abs() < 1e-5);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_layout_for_monitor_falls_back_between_pnp_edid_and_device_name() {
        let mut cfg = WindowKitConfig::default();
        cfg.snap_zones
            .bind_monitor_layout(r"\\.\DISPLAY2", "", "template_columns");
        let mon = MonitorInfo {
            hmonitor: 0,
            id: "DISPLAY#DEL4120#5&1234&0&UID4353".to_string(),
            device_name: r"\\.\DISPLAY2".to_string(),
            friendly_name: "Dell".to_string(),
            physical_rect: RectI::from_xywh(1920, 0, 1920, 1080),
            work_rect: RectI::from_xywh(1920, 0, 1920, 1040),
            dpi: 96,
            scale_percent: 100,
            is_primary: false,
        };
        assert_eq!(cfg.resolve_layout_for_monitor(&mon, None).id, "template_columns");
    }

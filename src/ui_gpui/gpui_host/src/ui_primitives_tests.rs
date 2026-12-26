use super::*;

#[test]
fn keycap_visual_maps_all_physical_keyboard_symbols_and_abbreviations() {
    assert_eq!(resolve_keycap_visual("Win"), KeycapVisual::Icon("key-win"));
    assert_eq!(resolve_keycap_visual("Super"), KeycapVisual::Icon("key-win"));
    assert_eq!(resolve_keycap_visual("MediaPrev"), KeycapVisual::Icon("skip-back"));
    assert_eq!(resolve_keycap_visual("MediaNext"), KeycapVisual::Icon("skip-forward"));
    assert_eq!(resolve_keycap_visual("PlayPause"), KeycapVisual::Icon("key-play-pause"));
    assert_eq!(resolve_keycap_visual("MediaStop"), KeycapVisual::Icon("key-stop"));
    assert_eq!(resolve_keycap_visual("VolumeMute"), KeycapVisual::Icon("volume-x"));
    assert_eq!(resolve_keycap_visual("VolumeDown"), KeycapVisual::Icon("volume-1"));
    assert_eq!(resolve_keycap_visual("VolumeUp"), KeycapVisual::Icon("volume-2"));
    assert_eq!(resolve_keycap_visual("Backspace"), KeycapVisual::Icon("key-backspace"));
    assert_eq!(resolve_keycap_visual("Bksp"), KeycapVisual::Icon("key-backspace"));
    assert_eq!(resolve_keycap_visual("Up"), KeycapVisual::Icon("arrow-up"));
    assert_eq!(resolve_keycap_visual("Down"), KeycapVisual::Icon("arrow-down"));
    assert_eq!(resolve_keycap_visual("Left"), KeycapVisual::Icon("arrow-left"));
    assert_eq!(resolve_keycap_visual("Right"), KeycapVisual::Icon("arrow-right"));
    assert_eq!(resolve_keycap_visual("Escape"), KeycapVisual::Text("Esc"));
    assert_eq!(resolve_keycap_visual("Delete"), KeycapVisual::Text("Del"));
    assert_eq!(resolve_keycap_visual("Insert"), KeycapVisual::Text("Ins"));
    assert_eq!(resolve_keycap_visual("PageUp"), KeycapVisual::Text("PgUp"));
    assert_eq!(resolve_keycap_visual("PageDown"), KeycapVisual::Text("PgDn"));
    assert_eq!(resolve_keycap_visual("PrintScreen"), KeycapVisual::Text("PrtSc"));
    assert_eq!(resolve_keycap_visual("Double"), KeycapVisual::Text("双击"));
    assert_eq!(resolve_keycap_visual("F1"), KeycapVisual::Verbatim);
    assert_eq!(format_display_keycap_combo("Ctrl+Shift+Escape"), "Ctrl + Shift + Esc");
    assert_eq!(format_display_keycap_combo("Ctrl+Alt+Bksp"), "Ctrl + Alt + ⌫");
    assert_eq!(format_display_keycap_combo("Alt+Left"), "Alt + ←");
}

#[test]
fn monitor_mockup_preserves_real_physical_aspect_ratios_across_displays() {
    let (w1, h1) = compute_monitor_mockup_size(3456, 2160, 480.0, 275.0);
    assert_eq!((w1, h1), (440.0, 275.0));
    assert_eq!(format_monitor_aspect_badge(3456, 2160), "16:10");

    let (w2, h2) = compute_monitor_mockup_size(2560, 1440, 480.0, 275.0);
    assert_eq!((w2, h2), (480.0, 270.0));
    assert_eq!(format_monitor_aspect_badge(2560, 1440), "16:9");

    let (w3, h3) = compute_monitor_mockup_size(3440, 1440, 500.0, 275.0);
    assert_eq!(w3, 500.0);
    assert!((205.0..=215.0).contains(&h3));
    assert_eq!(format_monitor_aspect_badge(3440, 1440), "21:9");

    let (w4, h4) = compute_monitor_mockup_size(1080, 1920, 480.0, 275.0);
    assert_eq!(h4, 275.0);
    assert!((150.0..=160.0).contains(&w4));
    assert_eq!(format_monitor_aspect_badge(1080, 1920), "9:16 竖屏");
}

#[test]
fn truncated_text_width_estimator_distinguishes_short_and_overflowing_cells() {
    assert!(!is_text_likely_truncated("main.rs", 120.0, 12.5));
    assert!(is_text_likely_truncated(
        "C:\\Users\\Developer\\Projects\\Tools3000\\src\\ui_gpui\\gpui_host\\src\\views\\search_table.rs",
        220.0,
        12.5
    ));
    assert!(is_text_likely_truncated("全局快速搜索与智能排序配置说明", 140.0, 13.0));
    assert!(!is_text_likely_truncated("全局搜索", 140.0, 13.0));
    assert!(!is_text_likely_truncated("   ", 20.0, 12.0));
}

#[test]
fn studio_alabaster_and_obsidian_palette_have_airy_card_shadows_and_layered_surfaces() {
    assert!(!card_shadows(false).is_empty());
    assert!(!card_shadows(true).is_empty());
    let solid_mat = crate::theme_bridge::find_material_spec_by_id("solid").material;
    let light = GpuiPalette::build_palette(false, "blue", solid_mat, false);
    let dark = GpuiPalette::build_palette(true, "blue", solid_mat, false);
    assert!(!light.dark && dark.dark);
    assert_ne!(light.window_bg, light.paper_bg);
    assert_ne!(dark.window_bg, dark.paper_bg);
    assert_eq!(light.accent_hex, 0x2563EB);
    assert_eq!(dark.accent_hex, 0x3B82F6);
    assert_eq!(format_display_keycap_combo("Alt+Space"), "Alt + Space");
    assert_eq!(format_display_keycap_combo("Win+Shift+~"), "Win + Shift + ~");
    assert_eq!(format_display_keycap_combo(" F1 "), "F1");
    assert_eq!(format_display_keycap_combo("  "), "");
    assert_eq!(split_hotkey_tokens("Alt+Shift+Space"), vec!["Alt", "Shift", "Space"]);
    assert_eq!(split_hotkey_tokens("Ctrl++"), vec!["Ctrl", "+"]);
    assert_eq!(split_hotkey_tokens("+"), vec!["+"]);
    assert_eq!(split_hotkey_tokens("  "), Vec::<&str>::new());
    assert!(!cached_mono_font_family().is_empty());
}

#[test]
fn closing_motto_rule_gradient_has_visible_peak_and_consistent_hue() {
    let mica_mat = crate::theme_bridge::find_material_spec_by_id("mica").material;
    for accent in ["blue", "amber", "emerald", "violet", "rose"] {
        for dark in [false, true] {
            let pal = GpuiPalette::build_palette(dark, accent, mica_mat, true);
            let peak = closing_motto_rule_peak_color(pal);
            assert!(
                peak.a >= 0.36 && peak.a <= 0.52,
                "accent={accent} dark={dark} alpha={}",
                peak.a
            );
            assert!(peak.s >= 0.14 && peak.s <= 0.52);
        }
    }
}

#[test]
fn material_preview_swatch_renders_all_registered_presets_without_panic() {
    for spec in crate::theme_bridge::MATERIAL_PRESETS {
        for dark in [false, true] {
            let pal = GpuiPalette::build_palette(dark, "blue", spec.material, true);
            let _std_swatch = material_preview_swatch(spec, dark, pal);
            let _mini_swatch = material_preview_swatch_sized(spec, dark, 18.0, 4.5, pal);
            let shadows = card_shadows_for_palette(pal);
            let has_inset_rim = shadows.iter().any(|s| s.inset);
            assert_eq!(
                has_inset_rim, pal.translucent_active,
                "glass specular inset rim must apply strictly to translucent materials: {} dark={}",
                spec.id, dark
            );
        }
    }
}

#[test]
fn app_icon_lru_cache_normalizes_process_names_and_enforces_128_bound() {
    const PNG_1X1_URI: &str =
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
    clear_app_icon_cache();

    assert!(decode_or_get_cached_app_icon("", PNG_1X1_URI).is_none());
    assert!(decode_or_get_cached_app_icon("k1", "").is_none());
    assert!(decode_or_get_cached_app_icon("k1", "data:image/png;base64,!!!").is_none());

    cache_process_icon_uri("C:\\Program Files\\VSCode\\Code.EXE", PNG_1X1_URI);
    let hit_a = get_cached_process_icon("code.exe").expect("cached lowercase match");
    let hit_b = get_cached_process_icon("  CODE.exe ").expect("cached trimmed uppercase match");
    assert!(Arc::ptr_eq(&hit_a, &hit_b));

    clear_app_icon_cache();
    for idx in 0..APP_ICON_CACHE_MAX_ENTRIES {
        let k = format!("slot-{idx}");
        assert!(decode_or_get_cached_app_icon(&k, PNG_1X1_URI).is_some());
    }
    assert!(decode_or_get_cached_app_icon("slot-0", PNG_1X1_URI).is_some());
    assert!(decode_or_get_cached_app_icon("slot-overflow", PNG_1X1_URI).is_some());
    {
        let guard = app_icon_cache().lock().unwrap();
        assert_eq!(guard.entries.len(), APP_ICON_CACHE_MAX_ENTRIES);
        assert!(guard.entries.contains_key("slot-0"));
        assert!(guard.entries.contains_key("slot-overflow"));
        assert!(!guard.entries.contains_key("slot-1"));
    }

    clear_app_icon_cache();
    assert!(get_cached_process_icon("code.exe").is_none());
}

#[test]
fn offline_model_manifest_parser_and_size_formatter_handle_real_backend_payload() {
    let raw = serde_json::json!({
        "targetDir": "C:\\Users\\Demo\\AppData\\Local\\Tools3000\\models\\ocr",
        "packs": [
            {
                "packId": "server_enhance",
                "packTitle": "PP-OCRv6 Server High-Precision",
                "targetDir": "C:\\Users\\Demo\\AppData\\Local\\Tools3000\\models\\ocr",
                "installed": false,
                "files": [
                    {
                        "fileName": "ch_PP-OCRv5_rec_server_infer.onnx",
                        "expectedBytes": 76_650_000_u64,
                        "minBytes": 50_000_000_u64,
                        "installed": false,
                        "urls": [
                            {
                                "label": "ModelScope CN",
                                "host": "modelscope.cn",
                                "url": "https://modelscope.cn/models/example/server.onnx"
                            },
                            {
                                "label": "HF-Mirror CN",
                                "host": "hf-mirror.com",
                                "url": "https://hf-mirror.com/example/server.onnx"
                            }
                        ]
                    }
                ]
            }
        ]
    });

    let pack = find_offline_pack_spec(&raw, "server_enhance").expect("server_enhance pack");
    assert_eq!(pack.files.len(), 1);
    assert_eq!(pack.files[0].file_name, "ch_PP-OCRv5_rec_server_infer.onnx");
    assert_eq!(pack.files[0].urls.len(), 2);
    assert_eq!(pack.files[0].urls[0].label, "ModelScope CN");
    assert_eq!(format_expected_model_size(76_650_000), "~73.1 MB");
    assert_eq!(format_expected_model_size(524_288), "~512 KB");
    assert_eq!(format_expected_model_size(0), "体积未知");

    let all_urls = collect_offline_pack_urls_text(&pack);
    assert!(all_urls.contains("ch_PP-OCRv5_rec_server_infer.onnx"));
    assert!(all_urls.contains("https://modelscope.cn/models/example/server.onnx"));
    assert!(all_urls.contains("https://hf-mirror.com/example/server.onnx"));
}

#[test]
fn microcrystal_button_metrics_and_shadow_stacks_meet_design_floors() {
    assert!(BTN_H_STANDARD >= 32.0, "standard button height must be >= 32px");
    assert!(BTN_H_COMPACT >= 28.0, "compact button height must be >= 28px");
    assert!(BTN_H_STANDARD > BTN_H_COMPACT);
    assert!(BTN_RADIUS_PX >= 8.0);
    assert!((BTN_SIZE_TOKEN_PX * 0.75 - 14.25).abs() < 0.01);
    assert!((BTN_SIZE_TOKEN_COMPACT_PX * 0.75 - 13.5).abs() < 0.01);
    assert!(BTN_ICON_GAP_STANDARD_PX >= 5.0 && BTN_ICON_GAP_STANDARD_PX < 7.0);
    assert!(BTN_ICON_GAP_COMPACT_PX >= 4.5 && BTN_ICON_GAP_COMPACT_PX <= BTN_ICON_GAP_STANDARD_PX);
    let prim_src = include_str!("ui_primitives.rs");
    assert!(prim_src.contains(".text_size(fpx(TYPE_BODY))"));
    assert!(prim_src.contains("gpui_kit::Styled::h(input, spx(height))"));
    assert!(prim_src.contains("gpui_kit::Styled::h_full(input)"));
    assert!(prim_src.contains("pub fn t3k_textarea("));
    assert!(prim_src.contains(".py(px(0.0))"));
    assert!(prim_src.contains(".line_height(gpui_kit::relative(1.25))"));
    assert!(prim_src.contains("resolved_text_size"));

    for dark in [false, true] {
        let surf = button_surface_shadows(dark);
        assert_eq!(surf.len(), 2);
        assert!(!surf[0].inset, "outer contact shadow must not be inset");
        assert!(surf[1].inset, "inner top highlight bevel must be inset");

        let prim = button_primary_shadows(dark, hsla(217.0 / 360.0, 0.85, 0.54, 1.0));
        assert_eq!(prim.len(), 3);
        assert!(!prim[0].inset);
        assert!(!prim[1].inset);
        assert!(prim[2].inset);

        let sem = button_semantic_shadows(dark);
        assert_eq!(sem.len(), 2);
        assert!(!sem[0].inset);
        assert!(sem[1].inset);
    }
}

#[test]
fn hotkey_exclusion_tooltip_formats_empty_short_and_truncated_lists() {
    assert!(HOTKEY_EXCLUSION_RAIL_WIDTH_PX >= 36.0);
    let empty = format_hotkey_exclusion_tooltip(&[]);
    assert!(!empty.is_empty());

    let one = format_hotkey_exclusion_tooltip(&["antigravity.exe".to_string()]);
    assert!(one.contains("1"));
    assert!(one.contains("antigravity.exe"));
    assert!(!one.contains("..."));

    let many = format_hotkey_exclusion_tooltip(&[
        "a.exe".to_string(),
        "b.exe".to_string(),
        "c.exe".to_string(),
        "d.exe".to_string(),
    ]);
    assert!(many.contains("4"));
    assert!(many.contains("a.exe, b.exe, c.exe ..."));
    assert!(!many.contains("d.exe"));
}

#[test]
fn resolve_keycap_visual_distinguishes_sided_modifiers() {
    assert_eq!(resolve_keycap_visual("LAlt"), KeycapVisual::Text("LAlt"));
    assert_eq!(resolve_keycap_visual("ralt"), KeycapVisual::Text("RAlt"));
    assert_eq!(resolve_keycap_visual("LCtrl"), KeycapVisual::Text("LCtrl"));
    assert_eq!(resolve_keycap_visual("RCtrl"), KeycapVisual::Text("RCtrl"));
    assert_eq!(resolve_keycap_visual("LShift"), KeycapVisual::Text("LShift"));
    assert_eq!(resolve_keycap_visual("RShift"), KeycapVisual::Text("RShift"));
    assert_eq!(resolve_keycap_visual("LWin"), KeycapVisual::Text("LWin"));
    assert_eq!(resolve_keycap_visual("RWin"), KeycapVisual::Text("RWin"));
    assert_eq!(resolve_keycap_visual("Win"), KeycapVisual::Icon("key-win"));
}

#[test]
fn collapsible_section_and_dependent_group_banner_primitives_build_cleanly() {
    let solid_mat = crate::theme_bridge::find_material_spec_by_id("solid").material;
    for dark in [false, true] {
        let pal = GpuiPalette::build_palette(dark, "blue", solid_mat, false);
        let _hdr_collapsed = collapsible_section_header(
            "test-hdr-c",
            "layers",
            "可折叠区块",
            Some(SharedString::from("点击展开详情")),
            Some(SharedString::from("10 项")),
            false,
            pal,
        );
        let _hdr_expanded = collapsible_section_header(
            "test-hdr-e",
            "layers",
            "可折叠区块",
            None,
            Some(SharedString::from("22 项")),
            true,
            pal,
        );
        let _card_collapsed = collapsible_section_card(
            "test-card-c",
            "sliders-horizontal",
            "高级参数",
            None,
            Some(SharedString::from("8 项")),
            false,
            pal,
            |_, _, _| {},
            None,
        );
        let _card_expanded = collapsible_section_card(
            "test-card-e",
            "sliders-horizontal",
            "高级参数",
            Some(SharedString::from("展开后可调整细节")),
            Some(SharedString::from("8 项")),
            true,
            pal,
            |_, _, _| {},
            Some(div().child("body").into_any_element()),
        );
        let _banner_plain = dependent_group_banner(
            "test-dep-plain",
            "需先启用屏幕触发角与贴边",
            None,
            true,
            pal,
            None,
        );
        let _banner_action = dependent_group_banner(
            "test-dep-act",
            "需先启用 Quick Switch 窗口速切",
            Some(SharedString::from("立即开启")),
            false,
            pal,
            Some(Rc::new(|_, _, _| {})),
        );
    }
}

#[test]
fn titlebar_safe_content_max_w_strictly_reserves_left_padding_and_native_window_controls() {
    assert_eq!(TITLEBAR_LEFT_PAD_PX, 12.0);
    assert_eq!(TITLEBAR_WIN_CONTROLS_W_PX, 102.0);

    for vp_w in [640.0_f32, 820.0, 1024.0, 1280.0, 1920.0] {
        let max_w = compute_titlebar_safe_content_max_w(vp_w);
        assert!(
            max_w >= 160.0,
            "vp_w={vp_w}: max_w={max_w} must stay above 160px floor"
        );
        assert!(
            TITLEBAR_LEFT_PAD_PX + max_w + TITLEBAR_WIN_CONTROLS_W_PX <= vp_w,
            "vp_w={vp_w}: 12 + {max_w} + 102 = {} exceeds viewport width",
            TITLEBAR_LEFT_PAD_PX + max_w + TITLEBAR_WIN_CONTROLS_W_PX
        );
        // 精确预留 2px 亚像素抗漂移余量
        assert_eq!(
            max_w,
            vp_w - TITLEBAR_LEFT_PAD_PX - TITLEBAR_WIN_CONTROLS_W_PX - 2.0
        );
    }

    // 极端窄窗保底不坍塌为 0 或负数
    assert_eq!(compute_titlebar_safe_content_max_w(200.0), 160.0);
    assert_eq!(compute_titlebar_safe_content_max_w(0.0), 160.0);
    let _row = titlebar_safe_content_row(px(1024.0));
}

// ─────────────────────────────────────────────────────────────────────────────
// theme_bridge_tests.rs — 主题桥接、光学分层与高对比度 WCAG 回归单测
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

#[test]
fn gemstone_accents_match_webview2_modern_palette_and_normalize_legacy_ids() {
    let blue = find_accent_spec("blue");
    assert_eq!(blue.swatch_hex, 0x3B82F6);
    assert_eq!(blue.hex, 0x2563EB);
    assert_eq!(blue.light_text_hex, 0x2563EB);
    assert_eq!(blue.dark_hex, 0x3B82F6);
    assert_eq!(blue.label_zh, "深海蓝");
    let mint = find_accent_spec("mint");
    assert_eq!(mint.swatch_hex, 0x10B981);
    assert_eq!(mint.hex, 0x059669);
    assert_eq!(normalize_accent_id("emerald"), "mint");
    assert_eq!(normalize_accent_id("rose"), "coral");
    assert_eq!(find_accent_spec("emerald").id, "mint");
    assert_eq!(find_accent_spec("rose").id, "coral");
}

#[test]
fn surface_materials_build_translucent_layers_on_win11_and_degrade_safely_on_win10() {
    let mica_win11 = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Mica, true);
    let mica_alt_win11 = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::MicaAlt, true);
    let acrylic_light = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Acrylic, true);
    assert!(mica_win11.translucent_active);
    assert!(mica_win11.window_bg.a < 0.20);
    assert!(mica_win11.surface_bg.a > 0.80);
    // 零重复叠涂铁律：半透材质下顶栏/侧栏/状态栏背景必须全透明，仅根容器涂唯一 1 层
    assert_eq!(mica_win11.titlebar_bg.a, 0.0);
    assert_eq!(mica_win11.sidebar_bg.a, 0.0);
    assert_eq!(mica_win11.status_bar_bg.a, 0.0);
    assert_eq!(acrylic_light.titlebar_bg.a, 0.0);
    assert_eq!(acrylic_light.sidebar_bg.a, 0.0);
    // 光学分层与通透阶梯铁律（Win11 DWM 自身已带系统级 Tint+Luminosity，GPUI 严禁三层厚涂糊死毛玻璃）：
    // - Mica / MicaAlt：外框低阻光（MicaAlt 更通透），且主画布 paper_bg 必须拉开 >= 20% 视觉档差，杜绝浅灰壁纸下两档雷同；
    // - Light Acrylic (DWMSBT_TRANSIENTWINDOW)：GPUI 层采用「冰霜护栏 window_bg (0.32~0.42) + 透光槽 paper_bg (0.14~0.24) + 霜面卡 surface_bg (0.60~0.72)」，
    //   复合底板阻光控制在 <= 0.52（兼顾纯黑背景下侧栏洁净冰霜感与真毛玻璃穿透流动），独立悬浮窗 floating_glass_bg 稳定在 0.44~0.56。
    assert!(mica_alt_win11.window_bg.a < mica_win11.window_bg.a);
    assert!(mica_win11.paper_bg.a - mica_alt_win11.paper_bg.a >= 0.20);
    assert!(mica_alt_win11.surface_bg.a < mica_win11.surface_bg.a);
    assert!(acrylic_light.window_bg.a >= 0.32 && acrylic_light.window_bg.a <= 0.42);
    assert!(acrylic_light.paper_bg.a >= 0.14 && acrylic_light.paper_bg.a <= 0.24);
    assert!(acrylic_light.surface_bg.a >= 0.60 && acrylic_light.surface_bg.a <= 0.72);
    assert!(acrylic_light.floating_glass_bg.a >= 0.44 && acrylic_light.floating_glass_bg.a <= 0.56);
    let acrylic_paper_effective_a =
        1.0 - (1.0 - acrylic_light.window_bg.a) * (1.0 - acrylic_light.paper_bg.a);
    let mica_paper_effective_a =
        1.0 - (1.0 - mica_win11.window_bg.a) * (1.0 - mica_win11.paper_bg.a);
    let mica_alt_paper_effective_a =
        1.0 - (1.0 - mica_alt_win11.window_bg.a) * (1.0 - mica_alt_win11.paper_bg.a);
    assert!(acrylic_paper_effective_a <= 0.52, "light acrylic paper too opaque: {acrylic_paper_effective_a}");
    assert!(acrylic_paper_effective_a < mica_paper_effective_a);
    assert!(mica_alt_paper_effective_a < mica_paper_effective_a);
    // 玻璃折射边框分层：亚克力与深层云母应具备更清晰的边界刻画
    assert!(acrylic_light.border_subtle.a > mica_win11.border_subtle.a);
    assert!(mica_alt_win11.border_subtle.a > mica_win11.border_subtle.a);
    // 同窗二/三级模态与浮卡零透字红线：100% 不透明物理隔绝主页面文字，同时 5 档材质色温各异、背幕随材质通透呼吸
    assert!((mica_win11.overlay_bg.a - 1.0).abs() < 0.001);
    assert!((mica_alt_win11.overlay_bg.a - 1.0).abs() < 0.001);
    assert!((acrylic_light.overlay_bg.a - 1.0).abs() < 0.001);
    assert!((acrylic_light.popover_bg.a - 1.0).abs() < 0.001);
    assert_ne!(acrylic_light.overlay_bg, mica_win11.overlay_bg);
    assert_ne!(mica_alt_win11.overlay_bg, mica_win11.overlay_bg);
    assert!(acrylic_light.modal_scrim.a < mica_win11.modal_scrim.a);

    let mica_win10 = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Mica, false);
    assert!(!mica_win10.translucent_active);
    assert!((mica_win10.window_bg.a - 1.0).abs() < 0.01);
    assert!((mica_win10.sidebar_bg.a - 1.0).abs() < 0.01);
    assert!((mica_win10.overlay_bg.a - 1.0).abs() < 0.01);
    assert!((mica_win10.popover_bg.a - 1.0).abs() < 0.01);
    assert_ne!(acrylic_light.overlay_bg, mica_win10.overlay_bg);

    let acrylic_dark = GpuiPalette::build_palette(true, "violet", SurfaceMaterial::Acrylic, true);
    let mica_dark = GpuiPalette::build_palette(true, "violet", SurfaceMaterial::Mica, true);
    let mica_alt_dark = GpuiPalette::build_palette(true, "violet", SurfaceMaterial::MicaAlt, true);
    assert!(acrylic_dark.translucent_active);
    // 深色亚克力光学分层红线：
    // Win11 DWMSBT_TRANSIENTWINDOW 深色自身带 ~60% 暗雾，GPUI 严禁叠加 >60% 死黑导致退化成纯净瓷纸；
    // 锁定 window_bg 0.28~0.38、paper_bg 0.14~0.24、surface_bg 0.50~0.62、floating_glass_bg 0.46~0.58，
    // 复合底板阻光 <= 0.52（彻底根治深色磨砂亚克力与纯净瓷纸肉眼难分），同时保留精致玻璃折射微亮边线！
    assert!(acrylic_dark.window_bg.a >= 0.28 && acrylic_dark.window_bg.a <= 0.38);
    assert!(acrylic_dark.paper_bg.a >= 0.14 && acrylic_dark.paper_bg.a <= 0.24);
    assert!(acrylic_dark.surface_bg.a >= 0.50 && acrylic_dark.surface_bg.a <= 0.62);
    assert!(acrylic_dark.floating_glass_bg.a >= 0.46 && acrylic_dark.floating_glass_bg.a <= 0.58);
    let acrylic_dark_paper_eff =
        1.0 - (1.0 - acrylic_dark.window_bg.a) * (1.0 - acrylic_dark.paper_bg.a);
    let mica_dark_paper_eff =
        1.0 - (1.0 - mica_dark.window_bg.a) * (1.0 - mica_dark.paper_bg.a);
    let mica_alt_dark_paper_eff =
        1.0 - (1.0 - mica_alt_dark.window_bg.a) * (1.0 - mica_alt_dark.paper_bg.a);
    assert!(acrylic_dark_paper_eff <= 0.52, "dark acrylic paper too opaque: {acrylic_dark_paper_eff}");
    assert!(acrylic_dark_paper_eff < mica_dark_paper_eff);
    assert!(mica_dark_paper_eff - mica_alt_dark_paper_eff >= 0.18);
    assert!(acrylic_dark.border_subtle.a > mica_dark.border_subtle.a);
    assert!(mica_alt_dark.border_subtle.a > mica_dark.border_subtle.a);
    assert!((acrylic_dark.overlay_bg.a - 1.0).abs() < 0.001);
    assert!((acrylic_dark.popover_bg.a - 1.0).abs() < 0.001);
    assert_ne!(acrylic_dark.overlay_bg, mica_dark.overlay_bg);

    let warm_light = GpuiPalette::build_palette(false, "amber", SurfaceMaterial::Warm, true);
    assert!(!warm_light.translucent_active);
    assert!((warm_light.window_bg.a - 1.0).abs() < 0.01);
    assert!((warm_light.overlay_bg.a - 1.0).abs() < 0.01);
    assert!((warm_light.popover_bg.a - 1.0).abs() < 0.01);
    assert_ne!(warm_light.window_bg, mica_win10.window_bg);
    assert_ne!(warm_light.overlay_bg, mica_win10.overlay_bg);
    assert_ne!(warm_light.popover_bg, mica_win10.popover_bg);
}

#[test]
fn backdrop_transition_order_eliminates_flash_on_all_material_switches() {
    // 首次初始化：先 DWM 后 Theme
    assert_eq!(
        resolve_backdrop_transition_order(None, false, DwmBackdropMode::Mica),
        BackdropTransitionOrder::SyncDwmBeforeTheme
    );
    // 半透明 -> 实底（云母/亚克力 -> 瓷纸/暖纸）：必须先呈递不透明帧，再延迟撤 DWM 防止黑闪
    assert_eq!(
        resolve_backdrop_transition_order(
            Some((false, DwmBackdropMode::Mica)),
            false,
            DwmBackdropMode::None
        ),
        BackdropTransitionOrder::DeferDwmAfterOpaqueFrame
    );
    assert_eq!(
        resolve_backdrop_transition_order(
            Some((true, DwmBackdropMode::Acrylic)),
            true,
            DwmBackdropMode::None
        ),
        BackdropTransitionOrder::DeferDwmAfterOpaqueFrame
    );
    // 实底 -> 半透明（瓷纸/暖纸 -> 云母/亚克力）：先开启 DWM（被实底遮挡不可见）再绘半透帧
    assert_eq!(
        resolve_backdrop_transition_order(
            Some((false, DwmBackdropMode::None)),
            false,
            DwmBackdropMode::Acrylic
        ),
        BackdropTransitionOrder::SyncDwmBeforeTheme
    );
    // 实底 <-> 实底（纯净瓷纸 <-> 护眼暖纸）或同材质换强调色：零 DWM 变更
    assert_eq!(
        resolve_backdrop_transition_order(
            Some((false, DwmBackdropMode::None)),
            false,
            DwmBackdropMode::None
        ),
        BackdropTransitionOrder::SkipDwm
    );
    assert_eq!(
        resolve_backdrop_transition_order(
            Some((false, DwmBackdropMode::Mica)),
            false,
            DwmBackdropMode::Mica
        ),
        BackdropTransitionOrder::SkipDwm
    );
}

#[test]
fn material_presets_ocp_registry_is_complete_unique_and_builds_all_palettes() {
    use std::collections::HashSet;

    assert!(!MATERIAL_PRESETS.is_empty());
    let mut seen_ids = HashSet::new();
    for spec in MATERIAL_PRESETS {
        assert!(!spec.id.trim().is_empty(), "material id must not be empty");
        assert!(seen_ids.insert(spec.id), "duplicate material id: {}", spec.id);
        assert!(!spec.label_zh.trim().is_empty(), "label_zh empty for {}", spec.id);
        assert!(!spec.label_en.trim().is_empty(), "label_en empty for {}", spec.id);
        assert!(!spec.short_tag_zh.trim().is_empty(), "short_tag_zh empty for {}", spec.id);
        assert!(!spec.short_tag_en.trim().is_empty(), "short_tag_en empty for {}", spec.id);
        assert!(!spec.desc_zh.trim().is_empty(), "desc_zh empty for {}", spec.id);
        assert!(!spec.desc_en.trim().is_empty(), "desc_en empty for {}", spec.id);

        assert_eq!(SurfaceMaterial::from_id(spec.id), spec.material);
        assert_eq!(spec.material.as_str(), spec.id);
        assert_eq!(find_material_spec(spec.material).id, spec.id);
        assert_eq!(find_material_spec_by_id(spec.id).id, spec.id);
        assert!(!spec.localized_label().is_empty());
        assert!(!spec.localized_short_tag().is_empty());
        assert!(!spec.localized_desc().is_empty());

        // 预览色板浅深双态完整性校验
        for sw in [spec.preview_swatch_spec.light, spec.preview_swatch_spec.dark] {
            assert!(sw.sidebar_alpha > 0, "sidebar_alpha must be > 0 for {}", spec.id);
            assert!(sw.card_alpha > 0, "card_alpha must be > 0 for {}", spec.id);
        }

        // 全部明暗 × Win11 DWM 能力组合均可无 panic 生成完整语义色板
        for dark in [false, true] {
            for supports_dwm in [false, true] {
                let pal = GpuiPalette::build_palette(dark, "blue", spec.material, supports_dwm);
                assert_eq!(pal.dark, dark);
                assert_eq!(pal.material, spec.material);
                assert!((pal.overlay_bg.a - 1.0).abs() < 0.001);
                assert!((pal.popover_bg.a - 1.0).abs() < 0.001);
                assert!(pal.tray_well_bg.a > 0.0);
                assert!(pal.tray_pill_bg.a > 0.0);
                assert!(pal.tray_pill_surface.a > 0.9);
                assert!(pal.tray_row_hover_bg.a > 0.0);
                assert!(pal.card_shadow_warm_tint.a > 0.0);
                assert!(pal.keycap_face_bg.a > 0.9);
                assert!(pal.keycap_slot_bg.a > 0.9);

                // 微晶实体按钮色板在全部 5 档材质 × 深浅双态下绝不透明发糊，边框清晰可见
                let btn = button_theme_surface_tokens(pal);
                if dark {
                    assert!(btn.bg.a >= 0.085, "dark button bg too faint for {}", spec.id);
                    assert!(btn.border.a >= 0.20, "dark button border too faint for {}", spec.id);
                } else {
                    assert!(btn.bg.a >= 0.92, "light button bg must stay crisp porcelain for {}", spec.id);
                    assert!(btn.border.a >= 0.16, "light button border too faint for {}", spec.id);
                }
                assert!(btn.primary_active.l <= pal.accent_hover.l);
            }
        }
    }
}

#[test]
fn config_json_ui_scale_parser_handles_auto_explicit_numeric_and_malformed_inputs() {
    assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":"125"}}"#), "125");
    assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":"115%"}}"#), "115");
    assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":1.1}}"#), "110");
    assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":"auto"}}"#), "auto");
    assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{}}"#), "auto");
    assert_eq!(parse_ui_scale_pref_from_config_json("not-json"), "auto");

    let auto_lbl = format_ui_scale_toast_label("auto", 1.12);
    assert!(auto_lbl.contains("112%"));
    let fixed_lbl = format_ui_scale_toast_label("125", 1.25);
    assert!(fixed_lbl.contains("125%"));
}

#[test]
fn opaque_materials_unlock_gpui_cleartype_while_translucent_materials_keep_mica_backdrop() {
    assert_eq!(
        desired_gpui_background_appearance_for_capability(SurfaceMaterial::Solid, true),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(
        desired_gpui_background_appearance_for_capability(SurfaceMaterial::Warm, true),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(
        desired_gpui_background_appearance_for_capability(SurfaceMaterial::Mica, true),
        WindowBackgroundAppearance::MicaBackdrop
    );
    assert_eq!(
        desired_gpui_background_appearance_for_capability(SurfaceMaterial::MicaAlt, true),
        WindowBackgroundAppearance::MicaAltBackdrop
    );
    assert_eq!(
        desired_gpui_background_appearance_for_capability(SurfaceMaterial::Acrylic, true),
        WindowBackgroundAppearance::MicaBackdrop
    );
    assert_eq!(
        desired_gpui_background_appearance_for_capability(SurfaceMaterial::Mica, false),
        WindowBackgroundAppearance::Opaque
    );
}

#[test]
fn zero_flash_gpui_background_guard_skips_redundant_writes_within_same_opacity_class() {
    let all = [
        SurfaceMaterial::Mica,
        SurfaceMaterial::MicaAlt,
        SurfaceMaterial::Acrylic,
        SurfaceMaterial::Solid,
        SurfaceMaterial::Warm,
    ];
    for from in all {
        for to in all {
            let cur = desired_gpui_background_appearance_for_capability(from, true);
            let next = desired_gpui_background_appearance_for_capability(to, true);
            let from_opaque = matches!(from, SurfaceMaterial::Solid | SurfaceMaterial::Warm);
            let to_opaque = matches!(to, SurfaceMaterial::Solid | SurfaceMaterial::Warm);
            assert_eq!(
                should_sync_gpui_background_appearance(cur, next),
                from_opaque != to_opaque,
                "unexpected GPUI background sync decision for {from:?} -> {to:?}"
            );
        }
    }
    assert_eq!(
        gpui_written_dwm_backdrop_mode(WindowBackgroundAppearance::MicaBackdrop),
        Some(DwmBackdropMode::Mica)
    );
    assert_eq!(
        gpui_written_dwm_backdrop_mode(WindowBackgroundAppearance::MicaAltBackdrop),
        Some(DwmBackdropMode::MicaAlt)
    );
    assert_eq!(
        gpui_written_dwm_backdrop_mode(WindowBackgroundAppearance::Opaque),
        None
    );
}

#[test]
fn fullscreen_backdrop_safety_guard_prevents_black_void_across_all_materials_and_modes() {
    assert!(resolve_effective_translucent_for_window(true, false));
    assert!(!resolve_effective_translucent_for_window(true, true));
    assert!(!resolve_effective_translucent_for_window(false, false));
    assert!(!resolve_effective_translucent_for_window(false, true));

    // 浅色/深色 × 全部 5 档材质在触发全屏边界安全保底 (fullscreen_or_full_monitor = true) 时：
    // 1. 根底板、顶栏、侧边栏、状态栏必须 100% 不透明 (alpha == 1.0)，绝不透出 DirectComposition (0,0,0,0) 纯黑；
    // 2. 浅色模式下底板亮度 (l > 0.85) 保持浅亮瓷纸/暖纸，深色模式下保持深邃暗底 (l < 0.15)，绝不串明暗！
    for spec in MATERIAL_PRESETS {
        let allow_fs = resolve_effective_translucent_for_window(true, true);
        let light_fs = GpuiPalette::build_palette(false, "blue", spec.material, allow_fs);
        assert!(!light_fs.translucent_active);
        assert!((light_fs.window_bg.a - 1.0).abs() < 0.001, "light fullscreen window_bg must be opaque for {}", spec.id);
        assert!((light_fs.titlebar_bg.a - 1.0).abs() < 0.001, "light fullscreen titlebar_bg must be opaque for {}", spec.id);
        assert!((light_fs.sidebar_bg.a - 1.0).abs() < 0.001, "light fullscreen sidebar_bg must be opaque for {}", spec.id);
        assert!((light_fs.status_bar_bg.a - 1.0).abs() < 0.001, "light fullscreen status_bar_bg must be opaque for {}", spec.id);
        assert!(light_fs.window_bg.l > 0.85, "light fullscreen window_bg must remain bright for {}", spec.id);

        let dark_fs = GpuiPalette::build_palette(true, "blue", spec.material, allow_fs);
        assert!(!dark_fs.translucent_active);
        assert!((dark_fs.window_bg.a - 1.0).abs() < 0.001, "dark fullscreen window_bg must be opaque for {}", spec.id);
        assert!((dark_fs.titlebar_bg.a - 1.0).abs() < 0.001, "dark fullscreen titlebar_bg must be opaque for {}", spec.id);
        assert!((dark_fs.sidebar_bg.a - 1.0).abs() < 0.001, "dark fullscreen sidebar_bg must be opaque for {}", spec.id);
        assert!((dark_fs.status_bar_bg.a - 1.0).abs() < 0.001, "dark fullscreen status_bar_bg must be opaque for {}", spec.id);
        assert!(dark_fs.window_bg.l < 0.15, "dark fullscreen window_bg must remain dark for {}", spec.id);
    }
}

#[test]
fn acrylic_layered_surfaces_keep_wcag_readability_under_extreme_backdrops() {
    fn hsla_to_srgb(c: Hsla) -> (f32, f32, f32) {
        let rgba = gpui_kit::Rgba::from(c);
        (rgba.r, rgba.g, rgba.b)
    }
    fn composite_over(bg: (f32, f32, f32), fg: Hsla) -> (f32, f32, f32) {
        let (fr, fg_c, fb) = hsla_to_srgb(fg);
        let a = fg.a.clamp(0.0, 1.0);
        (
            fr * a + bg.0 * (1.0 - a),
            fg_c * a + bg.1 * (1.0 - a),
            fb * a + bg.2 * (1.0 - a),
        )
    }
    fn rel_lum((r, g, b): (f32, f32, f32)) -> f32 {
        let lin = |ch: f32| {
            if ch <= 0.03928 {
                ch / 12.92
            } else {
                ((ch + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }
    fn contrast(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
        let la = rel_lum(a);
        let lb = rel_lum(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    // 模拟 Win11 DWMSBT_TRANSIENTWINDOW 在最极端背后窗口（浅色压纯黑终端 / 深色压纯白网页）下
    // 系统自带 Acrylic Tint+Luminosity 后的近似底层基色：
    // - 浅色压纯黑：系统 Light Acrylic 约 ~55% 雾化白（~#9498A0）
    // - 深色压纯白：系统 Dark Acrylic 约 ~60% 暗灰雾（~#5C606A）
    let light_acrylic = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Acrylic, true);
    let dwm_light_over_black = (0.58_f32, 0.595_f32, 0.625_f32);
    let light_chrome_bg = composite_over(dwm_light_over_black, light_acrylic.window_bg);
    let light_paper_bg = composite_over(light_chrome_bg, light_acrylic.paper_bg);
    let light_card_bg = composite_over(light_paper_bg, light_acrylic.surface_bg);
    let light_floating_bg = composite_over(dwm_light_over_black, light_acrylic.floating_glass_bg);

    assert!(
        contrast(hsla_to_srgb(light_acrylic.text_primary), light_chrome_bg) >= 7.0,
        "light acrylic sidebar/chrome primary text must stay WCAG AAA over black window"
    );
    assert!(
        contrast(hsla_to_srgb(light_acrylic.text_primary), light_paper_bg) >= 8.0,
        "light acrylic paper primary text must stay WCAG AAA over black window"
    );
    assert!(
        contrast(hsla_to_srgb(light_acrylic.text_secondary), light_paper_bg) >= 5.5,
        "light acrylic paper secondary text must stay well above WCAG AA"
    );
    assert!(
        contrast(hsla_to_srgb(light_acrylic.text_primary), light_card_bg) >= 10.0,
        "light acrylic card primary text must stay ultra-crisp"
    );
    assert!(
        contrast(hsla_to_srgb(light_acrylic.text_primary), light_floating_bg) >= 8.5,
        "light acrylic floating glass text must stay WCAG AAA"
    );

    let dark_acrylic = GpuiPalette::build_palette(true, "blue", SurfaceMaterial::Acrylic, true);
    let dwm_dark_over_white = (0.36_f32, 0.375_f32, 0.415_f32);
    let dark_chrome_bg = composite_over(dwm_dark_over_white, dark_acrylic.window_bg);
    let dark_paper_bg = composite_over(dark_chrome_bg, dark_acrylic.paper_bg);
    let dark_card_bg = composite_over(dark_paper_bg, dark_acrylic.surface_bg);
    let dark_floating_bg = composite_over(dwm_dark_over_white, dark_acrylic.floating_glass_bg);

    assert!(
        contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_chrome_bg) >= 7.0,
        "dark acrylic sidebar/chrome primary text must stay WCAG AAA over white window"
    );
    assert!(
        contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_paper_bg) >= 8.0,
        "dark acrylic paper primary text must stay WCAG AAA over white window"
    );
    assert!(
        contrast(hsla_to_srgb(dark_acrylic.text_secondary), dark_paper_bg) >= 5.5,
        "dark acrylic paper secondary text must stay well above WCAG AA"
    );
    assert!(
        contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_card_bg) >= 10.0,
        "dark acrylic card primary text must stay ultra-crisp"
    );
    assert!(
        contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_floating_bg) >= 8.5,
        "dark acrylic floating glass text must stay WCAG AAA"
    );
}

#[test]
fn high_contrast_palettes_enforce_opaque_surfaces_and_wcag_aaa_boundaries() {
    use tools3000_win32_shell::{
        resolve_runtime_capabilities, RawRuntimeEnv, RuntimeChaosOverrides,
    };

    fn hsla_to_srgb(c: Hsla) -> (f32, f32, f32) {
        let rgba = gpui_kit::Rgba::from(c);
        (rgba.r, rgba.g, rgba.b)
    }
    fn rel_lum((r, g, b): (f32, f32, f32)) -> f32 {
        let lin = |ch: f32| {
            if ch <= 0.03928 {
                ch / 12.92
            } else {
                ((ch + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let la = rel_lum(hsla_to_srgb(a));
        let lb = rel_lum(hsla_to_srgb(b));
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    // 1. 高对比度 / 透明关闭下，运行时材质裁决必须自动关闭 Win11 半透
    let rt_hc = resolve_runtime_capabilities(
        &RawRuntimeEnv::default(),
        &RuntimeChaosOverrides {
            simulate_high_contrast: true,
            ..Default::default()
        },
    );
    assert!(!resolve_supports_win11_backdrop_for_runtime(true, &rt_hc));

    let rt_trans_off = resolve_runtime_capabilities(
        &RawRuntimeEnv {
            transparency_enabled: false,
            ..Default::default()
        },
        &RuntimeChaosOverrides::default(),
    );
    assert!(!resolve_supports_win11_backdrop_for_runtime(true, &rt_trans_off));

    let rt_normal = resolve_runtime_capabilities(
        &RawRuntimeEnv::default(),
        &RuntimeChaosOverrides::default(),
    );
    assert!(resolve_supports_win11_backdrop_for_runtime(true, &rt_normal));

    // 2. 深/浅双色 × 全 5 档材质（含 Mica / MicaAlt / Acrylic）强制 100% 不透明实底 + WCAG AAA >= 7:1
    for dark in [false, true] {
        for spec in MATERIAL_PRESETS {
            let pal = GpuiPalette::build_palette_with_high_contrast(
                dark,
                "blue",
                spec.material,
                true,
                true,
            );
            assert!(
                !pal.translucent_active,
                "high contrast must force translucent_active=false for {}",
                spec.id
            );
            for (name, bg) in [
                ("window_bg", pal.window_bg),
                ("floating_glass_bg", pal.floating_glass_bg),
                ("titlebar_bg", pal.titlebar_bg),
                ("sidebar_bg", pal.sidebar_bg),
                ("paper_bg", pal.paper_bg),
                ("status_bar_bg", pal.status_bar_bg),
                ("surface_bg", pal.surface_bg),
                ("surface_elevated", pal.surface_elevated),
                ("overlay_bg", pal.overlay_bg),
                ("popover_bg", pal.popover_bg),
                ("input_bg", pal.input_bg),
            ] {
                assert!(
                    (bg.a - 1.0).abs() < 0.001,
                    "high contrast {name} must be 100% opaque for dark={dark}, material={}",
                    spec.id
                );
            }

            // 验证纯黑/纯白画布基准
            if dark {
                assert!(pal.window_bg.l < 0.01, "dark high contrast canvas must be pure black");
                assert!(pal.text_primary.l > 0.99, "dark high contrast primary text must be pure white");
            } else {
                assert!(pal.window_bg.l > 0.99, "light high contrast canvas must be pure white");
                assert!(pal.text_primary.l < 0.01, "light high contrast primary text must be pure black");
            }

            // 验证正文、次文、弱文、全部边框与强调色在主画布与卡片面上均突破 WCAG AAA (>= 7:1)
            for (fg_name, fg) in [
                ("text_primary", pal.text_primary),
                ("text_secondary", pal.text_secondary),
                ("text_muted", pal.text_muted),
                ("border_hairline", pal.border_hairline),
                ("border_subtle", pal.border_subtle),
                ("border_strong", pal.border_strong),
                ("divider", pal.divider),
                ("overlay_border", pal.overlay_border),
                ("accent", pal.accent),
                ("accent_text", pal.accent_text),
                ("success", pal.success),
                ("warning", pal.warning),
                ("danger", pal.danger),
            ] {
                assert!(
                    (fg.a - 1.0).abs() < 0.001,
                    "high contrast {fg_name} must be opaque"
                );
                let cr_canvas = contrast(fg, pal.window_bg);
                let cr_surface = contrast(fg, pal.surface_bg);
                assert!(
                    cr_canvas >= 7.0,
                    "high contrast dark={dark} {fg_name} vs window_bg CR={cr_canvas:.2} < 7.0"
                );
                assert!(
                    cr_surface >= 7.0,
                    "high contrast dark={dark} {fg_name} vs surface_bg CR={cr_surface:.2} < 7.0"
                );
            }

            let cr_on_accent = contrast(pal.on_accent, pal.accent);
            assert!(
                cr_on_accent >= 7.0,
                "high contrast dark={dark} on_accent vs accent CR={cr_on_accent:.2} < 7.0"
            );

            // 按钮实体色板边框与底板同样维持极高对比
            let btn = button_theme_surface_tokens_with_high_contrast(pal, true);
            assert!((btn.bg.a - 1.0).abs() < 0.001);
            assert!((btn.border.a - 1.0).abs() < 0.001);
            assert!(contrast(btn.border, btn.bg) >= 15.0);
            assert!(contrast(pal.text_primary, btn.bg) >= 15.0);
        }
    }
}

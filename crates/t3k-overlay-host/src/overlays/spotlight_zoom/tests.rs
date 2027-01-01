use super::*;
use crate::native_win::{destroy_native_window, lock_test_ui, with_overlay_gfx};
use crate::overlay_i18n::OverlayI18n;
use crate::visual_snapshot::render_d2d_offscreen_premul;
use t3k_graphics::{ColorF, PixelFormat};

#[test]
fn spotlight_uses_vw_minus_1_and_suppresses_during_capture_modal() {
    let mut host = SpotlightZoomHostOverlay::default();
    host.update_virtual_desktop(RectI::new(0, 0, 2560, 1440), 16384);
    assert_eq!(host.avoidance_bounds.width, 2559);
    assert_eq!(host.avoidance_bounds.height, 1439);

    host.sync_capture_modal_visible(true);
    assert!(!host.trigger_spotlight((500, 500), false));
    assert!(!host.toggle_by_hotkey((500, 500)));

    host.sync_capture_modal_visible(false);
    assert_eq!(host.zoom_phase(), CinemaZoomPhase::Idle);
}

#[test]
fn spotlight_tick_advances_fade_in_and_local_effects_use_hysteresis_bounds() {
    let mut host = SpotlightZoomHostOverlay::default();
    host.update_virtual_desktop(RectI::new(0, 0, 1920, 1080), 16384);
    host.sync_settings_json(&json!({
        "clickRippleEnabled": true,
        "mouseTrailEnabled": true,
        "clickRippleStyle": "sparkle_burst",
        "mouseTrailStyle": "stardust_orbs",
        "leftClickColor": "#38BDF8",
        "rightClickColor": "#FB7185",
        "middleClickColor": "#FBBF24",
        "triggerShakeMouse": true,
        "spotlightAnimStyle": "tactical_sonar",
        "holdDurationMs": 1200,
    }));
    assert!(host.needs_input_stream());
    assert!(host.spotlight.settings().click_ripple_enabled);
    assert!(host.spotlight.settings().mouse_trail_enabled);
    assert!(host.spotlight.settings().trigger_shake_mouse);
    assert_eq!(host.spotlight.settings().spotlight_anim_style, "tactical_sonar");

    // 仅独立水波纹活跃时：必须采用局部最小包围盒，绝不建全屏窗！
    host.push_click_ripple_button((400, 300), 1);
    let local_bounds = host.compute_current_render_bounds();
    assert!(local_bounds.is_valid());
    assert!(!local_bounds.is_fullscreen);
    assert!(local_bounds.width < 400);
    assert!(local_bounds.height < 400);

    // 经典聚光灯非减弱动画下首帧采用高可见起步不透明度，tick() 平滑推进 FadeIn -> Holding
    host.spotlight.trigger((600, 400), 1000, false, false);
    assert!(
        (host.spotlight.current_alpha()
            - t3k_overlays::spotlight::SPOTLIGHT_FADE_IN_INITIAL_ALPHA)
            .abs()
            < 0.01
    );
    let _ = host.spotlight.tick(1500, false);
    assert_eq!(host.spotlight.anim_state(), SpotlightAnimState::Holding);
    assert!((host.spotlight.current_alpha() - 1.0).abs() < 0.01);

    // Ctrl+0 复位为用户配置倍率而非硬编码 2.0x
    host.sync_settings_json(&json!({ "zoomLevel": 3.25 }));
    host.cinema_zoom_active = true;
    host.cinema_zoom.activate(
        (500, 500),
        CinemaZoomConfig {
            target_zoom: 3.25,
            follow_cursor: true,
            wheel_adjust: true,
        },
    );
    host.adjust_zoom_by_wheel(-240);
    assert!(host.target_zoom_factor < 3.0);
    host.reset_zoom_to_configured();
    assert!((host.target_zoom_factor - 3.25).abs() < 0.01);

    destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
    destroy_native_window("cinema_zoom_overlay", &mut host.zoom_hwnd_raw);
}

#[test]
fn spotlight_wheel_resize_alt_dim_and_smooth_follow_clamp_cleanly() {
    let mut host = SpotlightZoomHostOverlay::default();
    let r1 = host.adjust_radius_by_wheel(120);
    assert!((r1 - (DEFAULT_RADIUS_PX + WHEEL_RADIUS_STEP)).abs() < 0.01);
    for _ in 0..50 {
        host.adjust_radius_by_wheel(1200);
    }
    assert_eq!(host.target_radius_px, MAX_SPOTLIGHT_RADIUS);
    for _ in 0..50 {
        host.adjust_radius_by_wheel(-1200);
    }
    assert_eq!(host.target_radius_px, MIN_SPOTLIGHT_RADIUS);

    for _ in 0..40 {
        host.adjust_dim_opacity_by_wheel(1200);
    }
    assert_eq!(host.target_dim_opacity, MAX_DIM_OPACITY);
    for _ in 0..40 {
        host.adjust_dim_opacity_by_wheel(-1200);
    }
    assert_eq!(host.target_dim_opacity, MIN_DIM_OPACITY);

    host.cursor_pt = (1400, 820);
    host.smooth_cursor = (400.0, 220.0);
    host.spotlight.trigger((1400, 820), 1000, false, false);
    host.last_tick_ms = 1000;
    let _ = host.tick_animation();
    assert!(host.smooth_cursor.0 >= 400.0);
    assert!(host.smooth_cursor.0 <= 1400.0);
    destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
}

#[test]
fn cinemazoom_mode_routing_zoom_clamping_and_offscreen_d2d_smoke() {
    let mut host = SpotlightZoomHostOverlay::default();
    host.sync_settings_json(&json!({
        "doubleCtrlMode": "cinema_zoom_ring",
        "radius": 210.0,
        "dimOpacity": 0.72,
        "zoomFactor": 9.5,
        "spotlightColor": "#3B82F6",
    }));
    assert_eq!(host.mode, CinemaZoomMode::CinemaZoomRing);
    assert!((host.target_radius_px - 210.0).abs() < 0.01);
    assert!((host.target_dim_opacity - 0.72).abs() < 0.001);
    assert_eq!(host.target_zoom_factor, MAX_ZOOM_FACTOR);

    let src_rect = compute_zoom_source_rect(1920.0, 1080.0, 960.0, 540.0, 2.0);
    assert!((src_rect.width() - 960.0).abs() < 0.5);
    assert!((src_rect.height() - 540.0).abs() < 0.5);

    let _ui_guard = lock_test_ui();
    let hub = OverlayThemeHub::global();
    let palette = hub.current_palette();
    let floating = hub.current_floating_style();
    let i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::ZhCN);

    let scene = SpotlightRenderScene {
        canvas_size: (640.0, 360.0),
        center_local: (320.0, 180.0),
        radius_px: 110.0,
        dim_opacity: 0.70,
        cinema_zoom_level: 1.0,
        ring_only_mode: false,
        ..Default::default()
    };

    let spot_buf = with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, 640, 360, |rt| {
            render_spotlight_scene_d2d(gfx, rt, &scene, &palette, &i18n);
        })
    })
    .expect("gfx init")
    .expect("spotlight offscreen d2d render");
    let corner_alpha = spot_buf.as_bytes()[3];
    let center_idx = (180 * spot_buf.stride()) + 320 * 4 + 3;
    let center_alpha = spot_buf.as_bytes()[center_idx];
    assert!(
        corner_alpha > center_alpha + 40,
        "aperture expected darker corners ({corner_alpha}) than center ({center_alpha})"
    );

    let mut fake_bg = ImageBuf::new_zeroed(640, 360, PixelFormat::Bgra8Straight).unwrap();
    for px in fake_bg.as_bytes_mut().as_chunks_mut::<4>().0 {
        px[0] = 90;
        px[1] = 140;
        px[2] = 210;
        px[3] = 255;
    }
    let zoom_buf = with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, 640, 360, |rt| {
            render_cinemazoom_scene_d2d(
                gfx,
                rt,
                Some(&fake_bg),
                RectF::new(0.0, 0.0, 640.0, 360.0),
                (320.0, 180.0),
                2.0,
                &palette,
                floating,
                None,
                &i18n,
            );
        })
    })
    .expect("gfx init")
    .expect("cinemazoom offscreen d2d render");
    assert_eq!(zoom_buf.width(), 640);
    assert!(zoom_buf.as_bytes().as_chunks::<4>().0.iter().any(|p| p[3] > 0));

    destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
    destroy_native_window("cinema_zoom_overlay", &mut host.zoom_hwnd_raw);
    let _ = ColorF::rgba(0.0, 0.0, 0.0, 0.0);
}

#[test]
fn settings_sync_negative_multimonitor_coords_and_cursor_only_cinemazoom_work_correctly() {
    let mut host = SpotlightZoomHostOverlay::default();
    host.sync_settings_json(&json!({
        "doubleCtrlMode": "cinema_zoom",
        "spotlightSize": 320.0,
        "zoomLevel": 2.75,
        "zoomFollowCursor": false,
        "zoomWheelAdjust": false,
    }));
    assert_eq!(host.mode, CinemaZoomMode::CinemaZoom);
    assert!((host.target_radius_px - 160.0).abs() < 0.01);
    assert!((host.target_zoom_factor - 2.75).abs() < 0.01);
    assert!(!host.zoom_follow_cursor);
    assert!(!host.zoom_wheel_adjust);

    let unchanged = host.adjust_zoom_by_wheel(120);
    assert!((unchanged - 2.75).abs() < 0.01);

    host.update_virtual_desktop(RectI::new(-1920, -200, 1920, 1080), 16384);
    host.spotlight.trigger((-1000, 300), 1000, false, true);
    host.cursor_pt = (-1000, 300);
    host.smooth_cursor = (-1000.0, 300.0);
    host.cinema_zoom_active = true;
    host.zoom_factor = 2.5;
    host.ripples.push(ClickRipple {
        x: -1120,
        y: 260,
        start_ms: 1000,
        max_radius: 72.0,
        duration_ms: 520.0,
    });
    host.trail.push(TrailParticle {
        x: -980,
        y: 340,
        time_ms: 1000,
        kind: TrailParticleKind::OrbMain,
        size: 10.0,
        duration_ms: 320.0,
    });

    let scene = host.build_spotlight_scene(1050);
    assert!(scene.cinema_zoom_level > 1.01);
    assert!(!scene.ring_only_mode);
    assert!((scene.center_local.0 - 920.0).abs() < 0.1);
    assert!((scene.center_local.1 - 500.0).abs() < 0.1);
    assert_eq!(scene.ripples[0].x, 800);
    assert_eq!(scene.ripples[0].y, 460);
    assert_eq!(scene.trail[0].x, 940);
    assert_eq!(scene.trail[0].y, 540);

    let _ui_guard = lock_test_ui();
    let hub = OverlayThemeHub::global();
    let palette = hub.current_palette();
    let i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::ZhCN);
    let cursor_only_scene = SpotlightRenderScene {
        canvas_size: (320.0, 200.0),
        ring_only_mode: false,
        cinema_zoom_level: 2.5,
        dim_opacity: 0.80,
        ..Default::default()
    };
    let buf = with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, 320, 200, |rt| {
            render_spotlight_scene_d2d(gfx, rt, &cursor_only_scene, &palette, &i18n);
        })
    })
    .expect("gfx init")
    .expect("cursor_only offscreen render");
    assert_eq!(buf.as_bytes()[3], 0);

    {
        let mut g = global_spotlight_overlay().lock().unwrap_or_else(|p| p.into_inner());
        g.cinema_zoom_active = true;
        g.spotlight.trigger((400, 400), 1000, false, true);
    }
    unsafe {
        let _ = spotlight_wnd_proc(HWND::default(), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
    }
    {
        let mut g = global_spotlight_overlay().lock().unwrap_or_else(|p| p.into_inner());
        assert!(g.cinema_zoom_active);
        g.dismiss_spotlight();
        destroy_native_window("spotlight_overlay", &mut g.hwnd_raw);
        destroy_native_window("cinema_zoom_overlay", &mut g.zoom_hwnd_raw);
    }

    let mut race_host = SpotlightZoomHostOverlay::default();
    let inline = json!({
        "doubleCtrlMode": "cinema_zoom_ring",
        "zoomLevel": 2.4,
        "spotlightSize": 260.0,
    });
    assert!(race_host.toggle_by_hotkey_with_settings((300, 200), Some(&inline)));
    assert_eq!(race_host.mode, CinemaZoomMode::CinemaZoomRing);
    assert!(race_host.cinema_zoom_active);
    assert!((race_host.target_radius_px - 130.0).abs() < 0.01);
    assert!(!race_host.toggle_by_hotkey_with_settings((300, 200), Some(&inline)));
    // 硬件放大初始化成功时进入平滑 ZoomingOut（二次调用则立即急停），软件降级模式直接退场
    if race_host.is_any_active() {
        assert_eq!(race_host.zoom_phase(), CinemaZoomPhase::ZoomingOut);
        race_host.request_zoom_out();
    }
    assert!(!race_host.is_any_active());

    let mut stream_host = SpotlightZoomHostOverlay::default();
    stream_host.spotlight.trigger((400, 400), 1000, false, true);
    let init_r = stream_host.target_radius_px;
    stream_host.consume_stream_events(&[InputStreamSlot {
        event_kind: InputStreamEventKind::MouseWheel as u32,
        delta: 120,
        ..Default::default()
    }]);
    assert!(stream_host.target_radius_px > init_r);
    // 非修饰键退场：非 reduced_motion 下走 380ms 扩张柔散 FadeOut，而非生硬跳灭
    stream_host.consume_stream_events(&[InputStreamSlot {
        event_kind: InputStreamEventKind::KeyDown as u32,
        vk_or_button: b'A' as u32,
        ..Default::default()
    }]);
    if !OverlayThemeHub::global().capabilities().reduced_motion {
        assert_eq!(stream_host.spotlight.anim_state(), SpotlightAnimState::FadeOut);
        assert!(stream_host.needs_animation_tick());
        // 二次温和退场立即急停归零
        stream_host.dismiss_spotlight_graceful();
    }
    assert!(!stream_host.is_any_active());

    destroy_native_window("spotlight_overlay", &mut race_host.hwnd_raw);
    destroy_native_window("zoom_hwnd", &mut race_host.zoom_hwnd_raw);
    destroy_native_window("spotlight_overlay", &mut stream_host.hwnd_raw);
    destroy_native_window("zoom_hwnd", &mut stream_host.zoom_hwnd_raw);
}

#[test]
fn spotlight_graceful_fade_out_across_click_key_and_hotkey_entries() {
    let _ui_guard = lock_test_ui();
    if OverlayThemeHub::global().capabilities().reduced_motion {
        return;
    }

    // 1. 鼠标点击输入流退场 -> 进入 FadeOut 380ms 淡出，结束后自动归 Idle
    let mut click_host = SpotlightZoomHostOverlay::default();
    click_host.spotlight.trigger((400, 300), 1000, false, false);
    let _ = click_host.spotlight.tick(1600, false);
    assert_eq!(click_host.spotlight.anim_state(), SpotlightAnimState::Holding);
    click_host.consume_stream_events(&[InputStreamSlot {
        event_kind: InputStreamEventKind::MouseButtonDown as u32,
        x: 420,
        y: 310,
        vk_or_button: 1,
        ..Default::default()
    }]);
    assert_eq!(click_host.spotlight.anim_state(), SpotlightAnimState::FadeOut);
    // 推进超过 380ms 自动归零
    let done_ts = now_epoch_ms().saturating_add(500);
    let _ = click_host.spotlight.tick(done_ts, false);
    assert_eq!(click_host.spotlight.anim_state(), SpotlightAnimState::Idle);
    destroy_native_window("spotlight_overlay", &mut click_host.hwnd_raw);

    // 2. 双击 Ctrl 热键关闭 -> 进入 FadeOut
    let mut hk_host = SpotlightZoomHostOverlay::default();
    hk_host.mode = CinemaZoomMode::Spotlight;
    assert!(hk_host.toggle_by_hotkey((500, 400)));
    assert!(!hk_host.toggle_by_hotkey((500, 400)));
    assert_eq!(hk_host.spotlight.anim_state(), SpotlightAnimState::FadeOut);
    // Esc 硬急停必须立刻清零
    hk_host.consume_stream_events(&[InputStreamSlot {
        event_kind: InputStreamEventKind::KeyDown as u32,
        vk_or_button: VK_ESCAPE.0 as u32,
        ..Default::default()
    }]);
    assert_eq!(hk_host.spotlight.anim_state(), SpotlightAnimState::Idle);
    assert!(!hk_host.is_any_active());
    destroy_native_window("spotlight_overlay", &mut hk_host.hwnd_raw);
}

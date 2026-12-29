use super::*;
use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use t3k_capture_markup::{MarkupTool, PointI};
use t3k_screen_selector::ScreenRect;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

#[test]
fn modeless_httransparent_outside_and_interactive_inside() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let _ = ov
        .selector
        .set_selection_clamped(ScreenRect::new(200, 200, 300, 200), 4);
    ov.scene.primary_toolbar_rect = RectF::new(200.0, 412.0, 620.0, 452.0);
    let size_hud = RectF::new(200.0, 160.0, 360.0, 194.0);

    assert!(is_modeless_point_interactive(&ov, size_hud, (300, 300)));
    assert!(is_modeless_point_interactive(&ov, size_hud, (300, 430)));
    assert!(is_modeless_point_interactive(&ov, size_hud, (250, 175)));
    assert!(!is_modeless_point_interactive(&ov, size_hud, (50, 50)));
    assert!(!is_modeless_point_interactive(&ov, size_hud, (1000, 800)));
}

#[test]
fn export_image_pipeline_composes_translate_markup_beauty_and_watermark() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let sel = RectI::new(100, 100, 300, 260);
    let base = ImageBuf::new_zeroed(200, 160, PixelFormat::Bgra8Straight).unwrap();
    let mut tr_img = ImageBuf::new_zeroed(200, 160, PixelFormat::Bgra8Straight).unwrap();
    tr_img.row_mut(10)[40..44].copy_from_slice(&[10, 200, 40, 255]);
    ov.translate_session = Some(crate::capture::inplace_translate_flow::TranslateSessionState {
        mode: InPlaceTranslateMode::Translated,
        rendered_translated: Some(tr_img),
        ..Default::default()
    });
    let mut rect_el = t3k_capture_markup::MarkupElement::new(0, MarkupTool::Rectangle);
    rect_el.start_pt = PointI::new(120, 120);
    rect_el.end_pt = PointI::new(180, 170);
    rect_el.color = t3k_capture_markup::MarkupColor::RED;
    ov.push_annotation(rect_el);
    ov.beauty_shell.enabled = true;
    ov.beauty_shell.padding = 16;
    ov.watermark_enabled = true;
    ov.watermark_config.text_template = "Tools3000".to_string();

    let exported = compose_capture_export_image(&ov, sel, base);
    // 美壳 padding=16 会将 200x160 扩大
    assert!(exported.width() > 200);
    assert!(exported.height() > 160);
}

#[test]
fn modeless_pin_edit_expanded_canvas_composes_alpha_and_shifted_elements() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let mut pin_img = ImageBuf::new_zeroed(100, 80, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..80 {
        let row = pin_img.row_mut(y);
        for x in 0..100 {
            let o = (x as usize) * 4;
            row[o..o + 4].copy_from_slice(&[30, 80, 220, 255]);
        }
    }
    let base_rc = RectI::new(200, 200, 300, 280);
    ov.begin_modeless_pin_edit(99, base_rc, pin_img);

    // 向外扩画布至 (160, 180) -> (340, 300) 即 180x120
    let expanded_sel = RectI::new(160, 180, 340, 300);
    let _ = ov
        .selector
        .set_selection_clamped(ScreenRect::new(160, 180, 180, 120), 4);
    let mut el = t3k_capture_markup::MarkupElement::new(0, MarkupTool::Rectangle);
    el.start_pt = PointI::new(170, 190);
    el.end_pt = PointI::new(220, 240);
    el.color = t3k_capture_markup::MarkupColor::GREEN;
    ov.push_annotation(el);

    let out = compose_modeless_pin_commit_image(&ov, expanded_sel).expect("expanded commit img");
    assert_eq!(out.width(), 180);
    assert_eq!(out.height(), 120);
    // 扩展外框角落未落图元像素为透明 alpha=0，原贴图中心保留 alpha=255
    assert_eq!(out.row(0)[3], 0);
    assert_eq!(out.row(60)[(90 * 4) + 3], 255);
}

#[test]
fn capture_open_closed_notify_guard_is_strictly_paired_and_idempotent() {
    CAPTURE_OPEN_NOTIFIED.store(false, Ordering::Release);
    assert!(!try_claim_capture_closed_notify());
    for _ in 0..4 {
        assert!(try_claim_capture_opened_notify());
        assert!(!try_claim_capture_opened_notify());
        assert!(try_claim_capture_closed_notify());
        assert!(!try_claim_capture_closed_notify());
    }
}

#[test]
fn inactive_overlay_ignores_escape_keydown_and_char_input() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = false;
    assert_eq!(
        dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
        KeyOutcome::Ignored
    );
    assert!(!dispatch_capture_char_for_state(&mut ov, VK_ESCAPE.0 as u32));

    ov.active = true;
    // 弹窗展开时按 Esc 只关弹窗不退截屏，WM_CHAR(0x1B) 绝不关闭
    ov.set_active_popup(ActiveCapturePopup::SizeMenuPopup(
        t3k_capture_markup::SizeMenuPopupState {
            rect: t3k_capture_markup::PopupRect::default(),
            unit_dp: false,
        },
    ));
    assert_eq!(
        dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
        KeyOutcome::Redraw
    );
    assert!(!ov.active_popup.is_open());
    assert!(!dispatch_capture_char_for_state(&mut ov, VK_ESCAPE.0 as u32));

    // D-18：零标注（零沉没成本）时即使激活标注工具，按 1 次 Esc 直接退出覆层
    ov.active_tool = Some(MarkupTool::Arrow);
    assert_eq!(
        dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
        KeyOutcome::CloseOverlay
    );

    // 已有标注时按 Esc 先退工具/清选保护劳动成果，再按 Esc 才退出覆层
    let mut r = t3k_capture_markup::MarkupElement::new(0, MarkupTool::Rectangle);
    r.start_pt = PointI::new(100, 100);
    r.end_pt = PointI::new(200, 180);
    let _ = ov.push_annotation(r);
    ov.active_tool = Some(MarkupTool::Arrow);
    assert_eq!(
        dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
        KeyOutcome::Redraw
    );
    assert!(ov.active_tool.is_none());

    // 无弹窗无激活工具时按 Esc 才退出覆层
    assert_eq!(
        dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
        KeyOutcome::CloseOverlay
    );
}

#[test]
fn resolve_capture_shortcut_vk_from_process_key_handles_imm_and_scancode() {
    // 1) 文本输入态透传 VK_PROCESSKEY，绝不篡改 IME 输入法键
    assert_eq!(
        resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0012_0001, b'E' as u32, true),
        VK_PROCESSKEY.0
    );
    // 2) 非文本态下优先采信 ImmGetVirtualKey 返回（含 L/R 修饰键归一化）
    assert_eq!(
        resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0, b'E' as u32, false),
        b'E' as u16
    );
    assert_eq!(
        resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0, VK_LSHIFT.0 as u32, false),
        VK_SHIFT.0
    );
    // 3) imm_vk 为 0 或 VK_PROCESSKEY 时回退 lParam 扫描码解析（scanCode 0x12 => 'E', 0x01 => Esc）
    assert_eq!(
        resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0012_0001, 0, false),
        b'E' as u16
    );
    assert_eq!(
        resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0001_0001, VK_PROCESSKEY.0 as u32, false),
        VK_ESCAPE.0
    );
    // 4) 非 VK_PROCESSKEY 直接透传原虚拟键
    assert_eq!(
        resolve_capture_shortcut_vk_from_process_key(b'R' as u16, 0, 0, false),
        b'R' as u16
    );
}

#[test]
fn extract_selected_capture_image_returns_none_when_inactive_with_stale_selection() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let _ = ov
        .selector
        .set_selection_clamped(ScreenRect::new(100, 100, 300, 200), 4);
    ov.frozen_canvas = None;
    ov.active = false;
    assert!(extract_selected_capture_image_from_state(&ov).is_none());

    ov.active = true;
    let (sel, img) = extract_selected_capture_image_from_state(&ov)
        .expect("active selection returns valid fallback buffer");
    assert_eq!(sel, RectI::new(100, 100, 400, 300));
    assert_eq!(img.width(), 300);
    assert_eq!(img.height(), 200);
}

#[test]
fn render_timer_gate_runs_only_for_active_animations_and_idles_to_zero() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = false;
    assert!(!should_run_render_timer(&ov, 10_000));

    ov.active = true;
    assert!(!should_run_render_timer(&ov, 10_000), "纯空闲态必须停表归零功耗");

    // 1) Toast 有效期内保持 16ms 刷新，超时后立即停表
    ov.loupe_toast_text = "HEX: #FF0000".to_string();
    ov.loupe_toast_until_ms = 11_200;
    assert!(should_run_render_timer(&ov, 10_500));
    assert!(!should_run_render_timer(&ov, 11_300));
    ov.loupe_toast_text.clear();
    ov.loupe_toast_until_ms = 0;

    // 2) 层级徽章淡出期内 (until + 360ms) 持续刷新，过期后停表
    ov.hierarchy_badge_text = "窗口层级 2/4".to_string();
    ov.hierarchy_badge_until_ms = 12_000;
    assert!(should_run_render_timer(&ov, 12_250));
    assert!(!should_run_render_timer(&ov, 12_500));
    ov.hierarchy_badge_text.clear();
    ov.hierarchy_badge_until_ms = 0;

    // 3) 弹簧动画激活时运行，收敛后停表
    ov.spring_animator.snap_to(RectF::new(10.0, 10.0, 100.0, 100.0));
    ov.spring_animator.animate_hierarchy_to(RectF::new(0.0, 0.0, 400.0, 300.0));
    assert!(should_run_render_timer(&ov, 13_000));
    ov.spring_animator.active = false;
    assert!(!should_run_render_timer(&ov, 13_000));

    // 4) 内联文本编辑态保持 480ms 光标闪烁
    ov.inline_text_edit = Some(crate::capture::capture_overlay::InlineTextEditState {
        element_id: 1,
        caret_pos: 0,
        sel_range: None,
        blink_start_ms: 13_000,
    });
    assert!(should_run_render_timer(&ov, 13_100));
    ov.inline_text_edit = None;
    assert!(!should_run_render_timer(&ov, 13_100));
}

#[test]
fn non_beauty_export_applies_rounded_corners_alpha_and_partial_dirty_plan() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.beauty_shell.enabled = false;
    ov.scene.corner_radius = 18.0;
    let sel = RectI::new(100, 100, 260, 220);
    let base = ImageBuf::filled_bgra(160, 120, PixelFormat::Bgra8Straight, [40, 120, 220, 255]).unwrap();
    let exported = compose_capture_export_image(&ov, sel, base);
    assert_eq!((exported.width(), exported.height()), (160, 120));
    // [2.4] 非美壳圆角导出必须真实应用 apply_rounded_corners：四角像素透明、中心保持不透明
    assert_eq!(exported.row(0)[3], 0, "左上角应被圆角裁切为透明");
    assert_eq!(exported.row(60)[(80 * 4) + 3], 255, "图像中心应保持不透明");

    // #110 内联打字局部脏区计算与 Present1 脏计划验证（含负坐标左副屏客户端偏移换算）
    let vbounds = RectI::new(-1920, 0, 1920, 1080);
    let dirty_scr = compute_inline_text_dirty_rect(
        Some(RectI::new(-1500, 200, -1380, 240)),
        Some(RectI::new(-1500, 200, -1320, 244)),
        1.5,
        vbounds,
    )
    .expect("inline text dirty rect");
    assert!(dirty_scr.left < -1500 && dirty_scr.right > -1320);
    let plan = build_capture_viewport_dirty_plan(vbounds, Some(dirty_scr));
    assert!(plan.dirty);
    assert!(!plan.full_viewport, "局部文本脏区必须启用 Present1 局部提交而非 full_viewport");
    assert_eq!(plan.present_dirty_rects.len(), 1);
    let local_rc = plan.present_dirty_rects[0];
    assert!(local_rc.left >= 0 && local_rc.right <= vbounds.width());
    assert!(local_rc.width() < 400 && local_rc.height() < 200);

    // 无局部脏区时回退完整视口
    let full_plan = build_capture_viewport_dirty_plan(vbounds, None);
    assert!(full_plan.full_viewport);

    // #110 Selected 态空白区无悬停/拖拽/特效变化时跳过重绘，悬停手柄或十字线激活时不跳过
    let idle = self::wndproc::MouseMoveVisualSnap {
        has_selection: true,
        dragging_any: false,
        hovered_handle: t3k_capture_grab::HitArea::None,
        hovered_corner: None,
        hovered_toolbar_cmd: None,
        hovered_toolbar_custom_id: None,
        hovered_grip: false,
        hovered_size_hud: false,
        hovered_qr_chip: false,
        hovered_record_dock: false,
        tooltip_visible: false,
        popup_open: false,
        first_run_hovered: t3k_graphics::first_run_guide::FirstRunGuideHit::None,
        hovered_snap_rect: None,
        text_replace_hovered: None,
        needs_cursor_overlay: false,
    };
    assert!(self::wndproc::should_skip_idle_selected_mousemove_redraw(
        &idle,
        &idle,
        &self::hover_menu::HoverMenuDecision::NoChange,
    ));
    let mut hover_handle = idle;
    hover_handle.hovered_handle = t3k_capture_grab::HitArea::RB;
    assert!(!self::wndproc::should_skip_idle_selected_mousemove_redraw(
        &idle,
        &hover_handle,
        &self::hover_menu::HoverMenuDecision::NoChange,
    ));
    let mut with_crosshair = idle;
    with_crosshair.needs_cursor_overlay = true;
    assert!(!self::wndproc::should_skip_idle_selected_mousemove_redraw(
        &with_crosshair,
        &with_crosshair,
        &self::hover_menu::HoverMenuDecision::NoChange,
    ));
}

#[test]
fn modeless_negative_monitor_hit_test_and_lossless_reedit_preserve_vectors() {
    use crate::capture::capture_overlay::ModelessEditTarget;

    // 1) [R-5] 左侧副屏负坐标 virtual_bounds (-1920, 0)..(1920, 1080) 非模态命中与侧边 4 钮不穿透
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(-1920, 0, 1920, 1080),
        ..Default::default()
    };
    let mut el = t3k_capture_markup::MarkupElement::new(7, MarkupTool::Rectangle);
    el.start_pt = PointI::new(-1400, 220);
    el.end_pt = PointI::new(-1200, 340);
    let base = ImageBuf::filled_bgra(300, 200, PixelFormat::Bgra8Straight, [30, 60, 180, 255]).unwrap();

    // [R-1] begin_modeless_edit_with_elements 必须完整保留原有矢量图层，绝不清空！
    ov.begin_modeless_edit_with_elements(
        ModelessEditTarget::Pin(42),
        RectI::new(-1500, 200, -1200, 400),
        base,
        vec![el],
        false,
    );
    assert!(ov.is_modeless_session());
    assert_eq!(ov.modeless_target.pin_id(), Some(42));
    assert_eq!(ov.document.len(), 1, "贴图二次标注必须无损保留原有矢量图元");

    ov.scene.primary_toolbar_rect = RectF::new(-1500.0, 412.0, -1100.0, 452.0);
    let size_hud = RectF::new(-1500.0, 160.0, -1340.0, 194.0);
    let side_bar = RectF::new(-1188.0, 210.0, -1156.0, 350.0);

    assert!(is_modeless_point_interactive_with_side(&ov, size_hud, side_bar, (-1350, 300)));
    assert!(is_modeless_point_interactive_with_side(&ov, size_hud, side_bar, (-1170, 260)));
    assert!(!is_modeless_point_interactive_with_side(&ov, size_hud, side_bar, (-1850, 50)));
    assert!(!is_modeless_point_interactive_with_side(&ov, size_hud, side_bar, (600, 500)));
}

#[test]
fn standalone_sidecar_and_long_image_sessions_do_not_spawn_pins_and_match_p1_contract() {
    use crate::capture::capture_overlay::{
        ModelessEditTarget, StandaloneImageSessionMeta, StandaloneSidecarSessionMeta,
    };
    use crate::capture::live_window::standalone_session::{
        build_reannotated_image_event_payload, build_sidecar_store, compute_standalone_canvas_rect,
    };
    use crate::capture::pin_windows::live_pin_count;
    use std::path::Path;

    let pins_before = live_pin_count();

    // 1) [R-3] 独立 Sidecar 重标注会话无 pinId、不新增桌面贴图，载荷字段 100% 对齐 P1 契约
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let (_, default_sidecar_dir) = build_sidecar_store(None);
    assert_eq!(
        default_sidecar_dir.file_name().and_then(|s| s.to_str()),
        Some(t3k_capture_markup::constants::SIDECAR_SUBDIR_NAME)
    );
    let meta = StandaloneSidecarSessionMeta {
        source_image_path: std::path::PathBuf::from("C:\\tmp\\clip.png"),
        sidecar_dir: default_sidecar_dir.clone(),
        base_group_key: "base_hash_abc".to_string(),
        source_clipboard_id: Some(77),
        replace_same_base: true,
    };
    let img = ImageBuf::filled_bgra(400, 300, PixelFormat::Bgra8Straight, [10, 20, 30, 255]).unwrap();
    ov.begin_modeless_edit_with_elements(
        ModelessEditTarget::StandaloneSidecar(meta),
        RectI::new(760, 390, 1160, 690),
        img.clone(),
        Vec::new(),
        false,
    );
    assert!(ov.is_modeless_session());
    assert_eq!(ov.modeless_target.pin_id(), None);
    assert_eq!(live_pin_count(), pins_before, "独立重标注绝不可创建临时贴图");

    let ev = build_reannotated_image_event_payload(
        Path::new("C:\\tmp\\reannotated.png"),
        "base_hash_abc",
        Some(77),
        true,
        &default_sidecar_dir,
        true,
        400,
        300,
    );
    assert_eq!(ev["imagePath"], "C:\\tmp\\reannotated.png");
    assert_eq!(ev["baseGroupKey"], "base_hash_abc");
    assert_eq!(ev["sourceClipboardId"], 77);
    assert_eq!(ev["replaceSameBase"], true);
    assert_eq!(ev["hasSidecar"], true);
    assert_eq!(ev["width"], 400);
    assert_eq!(ev["height"], 300);

    // 2) [R-16] 长截图 / 拼图独立标注入口：常规图 1:1 居中，超屏长图自动启用长画布滚卷视口
    let work = RectI::new(0, 0, 1920, 1040);
    let (normal_rc, normal_long) = compute_standalone_canvas_rect(600, 400, work, false);
    assert!(!normal_long);
    assert_eq!((normal_rc.width(), normal_rc.height()), (600, 400));

    let (tall_rc, tall_long) = compute_standalone_canvas_rect(800, 4200, work, false);
    assert!(tall_long, "超屏长图必须自动启用 1:1 长画布模式而非压扁拉伸");
    assert_eq!(tall_rc.width(), 800);
    assert!(tall_rc.height() <= work.height() - 140);

    ov.begin_modeless_edit_with_elements(
        ModelessEditTarget::StandaloneImage(StandaloneImageSessionMeta::default()),
        tall_rc,
        img,
        Vec::new(),
        tall_long,
    );
    assert!(ov.is_modeless_session());
    assert!(ov.is_long_canvas_session);
    assert_eq!(ov.modeless_target.pin_id(), None);
}

#[test]
fn opaque_freeze_alpha_policy_and_toolbar_layout_dirty_cache_work() {
    use crate::capture::live_window::scene_render::{
        clear_toolbar_layout_cache, solve_toolbar_layout_cached, toolbar_layout_solve_count,
    };
    use t3k_capture_grab::{AspectRatioPreset, OverlayLifecycleState, OverlayModeKind};
    use t3k_capture_markup::{BeautyShellOptions, MarkupPreferences};
    use t3k_graphics::MonitorWorkArea;

    // 1. 常规冻屏截图必须返回 false（启用 DXGI_ALPHA_MODE_IGNORE 直通/MPO）；仅录屏与非模态返回 true
    assert!(!resolve_capture_transparent_per_pixel(false, false));
    assert!(resolve_capture_transparent_per_pixel(true, false));
    assert!(resolve_capture_transparent_per_pixel(false, true));
    assert!(resolve_capture_transparent_per_pixel(true, true));

    // 2. 工具栏布局脏签名缓存：相同状态连续求解（如内联打字多帧）0 重算，任一维度改变立刻失效重算
    clear_toolbar_layout_cache();
    let prefs = MarkupPreferences::default();
    let beauty = BeautyShellOptions::default();
    let monitors = [MonitorWorkArea {
        bounds: RectF::new(0.0, 0.0, 3456.0, 2100.0),
        dpi_scale: 1.5,
    }];
    let order = vec!["rect".to_string(), "text".to_string(), "copy".to_string()];
    let hidden: Vec<String> = Vec::new();
    let sel = RectI::new(400, 300, 1400, 1000);
    let rec_extras = RecordToolbarExtras::default();
    let avoid = ToolbarAvoidanceExtras::default();
    let extra = ToolbarExtraContext {
        beauty_options: Some(&beauty),
        locked_anchor: None,
        selection_corner_radius: 0.0,
        has_saved_invert: false,
        is_modeless: false,
        record_mic_label: "",
    };

    let c0 = toolbar_layout_solve_count();
    let input = ToolbarLayoutInput {
        selection: sel,
        mode: OverlayModeKind::Screenshot,
        lifecycle: OverlayLifecycleState::Selected,
        active_tool: Some(MarkupTool::Text),
        prefs: &prefs,
        can_undo: true,
        can_redo: false,
        has_annotations: true,
        beauty_enabled: false,
        watermark_enabled: false,
        aspect_ratio: AspectRatioPreset::Free,
        toolbar_order: &order,
        toolbar_hidden: &hidden,
        has_custom_origin: false,
        custom_origin: t3k_graphics::PointF::new(0.0, 0.0),
        monitors: &monitors,
        is_customizer_open: false,
        record_format_idx: 0,
        record_fps: 30,
        record_bitrate_mbps: 8,
        record_studio_mode: false,
        record_mic: true,
        record_sys: true,
    };
    let l1 = solve_toolbar_layout_cached(&input, rec_extras, None, &extra, avoid);
    assert_eq!(toolbar_layout_solve_count(), c0 + 1);

    for _ in 0..8 {
        let l_hit = solve_toolbar_layout_cached(&input, rec_extras, None, &extra, avoid);
        assert_eq!(l_hit.primary_rect, l1.primary_rect);
    }
    assert_eq!(
        toolbar_layout_solve_count(),
        c0 + 1,
        "unchanged toolbar layout signature (typing frames) must hit cache with 0 recomputations"
    );

    // 修改文字粗体属性或选区尺寸必须立即失效重算
    let mut prefs2 = prefs.clone();
    prefs2.current_text_bold = !prefs2.current_text_bold;
    let input_changed = ToolbarLayoutInput {
        prefs: &prefs2,
        ..input
    };
    let _ = solve_toolbar_layout_cached(&input_changed, rec_extras, None, &extra, avoid);
    assert_eq!(toolbar_layout_solve_count(), c0 + 2);

    clear_toolbar_layout_cache();
}

#[test]
fn tooltip_hover_snap_and_render_timer_gate_never_suppress_toolbar_tooltips() {
    use self::hover_menu::HoverMenuDecision;
    use self::toolbar_layout::{ToolbarButtonItem, ToolbarCommand};
    use self::wndproc::{MouseMoveVisualSnap, should_skip_idle_selected_mousemove_redraw};

    // 1) 从选区空白移入工具栏按钮时，prev_pt 与 curr_pt 采样出的悬停快照绝不相等 -> 必重绘渲染 Tooltip
    let mut ov = CaptureOverlayMultiMonitor {
        active: true,
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    set_selection_rect(&mut ov, RectI::new(220, 140, 780, 480));
    ov.scene.primary_toolbar_rect = RectF::new(220.0, 490.0, 920.0, 540.0);

    let mut st = CaptureInteractionState::default();
    st.last_toolbar_layout.primary_rect = ov.scene.primary_toolbar_rect;
    st.last_toolbar_layout.grip_rect = RectF::new(228.0, 494.0, 244.0, 536.0);
    st.last_toolbar_layout.primary_buttons.push(ToolbarButtonItem {
        command: ToolbarCommand::SelectTool(MarkupTool::Rectangle),
        rect: RectF::new(250.0, 494.0, 290.0, 536.0),
        label: String::new(),
        tooltip: "矩形 (R)".to_string(),
        is_active: false,
        is_secondary: false,
        is_disabled: false,
        separator_before: false,
        custom_id: "rect",
        icon: None,
        swatch_color: None,
        swatch_disabled: false,
        is_confirm: false,
        is_danger: false,
        in_segmented_group: false,
        is_palette_indicator: false,
    });

    let blank_snap = MouseMoveVisualSnap {
        has_selection: true,
        dragging_any: false,
        hovered_handle: t3k_capture_grab::HitArea::None,
        hovered_corner: None,
        hovered_toolbar_cmd: None,
        hovered_toolbar_custom_id: None,
        hovered_grip: false,
        hovered_size_hud: false,
        hovered_qr_chip: false,
        hovered_record_dock: false,
        tooltip_visible: false,
        popup_open: false,
        first_run_hovered: t3k_graphics::first_run_guide::FirstRunGuideHit::None,
        hovered_snap_rect: None,
        text_replace_hovered: None,
        needs_cursor_overlay: false,
    };
    let mut hover_rect = blank_snap;
    hover_rect.hovered_toolbar_cmd = Some(ToolbarCommand::SelectTool(MarkupTool::Rectangle));
    hover_rect.hovered_toolbar_custom_id = Some("rect");
    assert!(
        !should_skip_idle_selected_mousemove_redraw(&blank_snap, &hover_rect, &HoverMenuDecision::NoChange),
        "鼠标滑入工具栏 rect 按钮必须触发重绘显示高亮与 Tooltip"
    );

    let mut hover_grip = blank_snap;
    hover_grip.hovered_grip = true;
    assert!(
        !should_skip_idle_selected_mousemove_redraw(&blank_snap, &hover_grip, &HoverMenuDecision::NoChange),
        "鼠标滑入工具栏握把必须触发重绘显示握把 Tooltip"
    );

    // 2) 光标停在主工具栏且 Tooltip 尚未绘制时，should_run_render_timer 必须为 true；绘制完成写入 last_tooltip_rect 后归零功耗
    ov.cursor_pos = (270, 515);
    ov.scene.active_popups.last_tooltip_rect = None;
    assert!(
        should_run_render_timer(&ov, 20_000),
        "悬停工具栏且 Tooltip 尚未同步时渲染定时器必须保持活跃"
    );
    ov.scene.active_popups.last_tooltip_rect = Some(RectF::new(240.0, 546.0, 320.0, 574.0));
    assert!(
        !should_run_render_timer(&ov, 20_000),
        "Tooltip 已渲染且无其他动画时必须停表归零功耗"
    );
}

#[test]
fn inline_text_typing_commit_right_click_and_circle_number_cursor_regression() {
    use self::cursor_policy::{CaptureCursorKind, resolve_capture_cursor_kind};
    use self::input_handler::{
        RightClickOutcome, handle_left_button_down, handle_right_button_up,
    };
    use self::text_ime::compute_ime_composition_client_point;
    use t3k_capture_markup::{MarkupElement, PointI};

    let mut ov = CaptureOverlayMultiMonitor {
        active: true,
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.scene.dpi_scale = 1.5;
    ov.monitor_works = vec![t3k_graphics::MonitorWorkArea {
        bounds: RectF::new(0.0, 0.0, 1920.0, 1080.0),
        dpi_scale: 1.5,
    }];
    let sel = RectI::new(220, 140, 780, 480);
    set_selection_rect(&mut ov, sel);

    // 放置一个 150% DPI 圆形序号 1 在 (640, 380)
    let mut num_el = MarkupElement::new(0, MarkupTool::Number);
    num_el.start_pt = PointI::new(640, 380);
    num_el.dpi_scale = 1.5;
    num_el.number_size_scale = 1.5;
    let _num_id = ov.push_annotation(num_el);

    // 1) 激活文字工具并点击 (340, 400) 建空文本框 -> 刚落点 (340, 400) 光标应为 IBeam 而非 SizeNwSe
    let mut st = CaptureInteractionState::default();
    ov.select_markup_tool(MarkupTool::Text);
    let _ = handle_left_button_down(&mut ov, &mut st, (340, 400));
    assert!(ov.inline_text_edit.is_some());
    assert!(is_text_input_active(&ov));
    assert_eq!(
        resolve_capture_cursor_kind(&ov, &st, (340, 400)),
        CaptureCursorKind::IBeam,
        "新建空文本框瞬间在起点 (340, 400) 应保持 IBeam 而非误变 SizeNwSe"
    );
    // 锁内纯算 IME 候选框客户区坐标不依赖任何 Win32 调用
    let ime_pt = compute_ime_composition_client_point(&ov).expect("ime caret pos");
    assert!(ime_pt.0 >= 340 && ime_pt.1 > 400);

    // 2) 模拟 TypeUnicodeString("Tools3000") 经 VK_PACKET -> WM_CHAR 逐字上屏
    for ch in "Tools3000".chars() {
        assert!(
            dispatch_capture_char_for_state(&mut ov, ch as u32),
            "char '{ch}' must be consumed by active inline text editor"
        );
    }
    let text_eid = ov.inline_text_edit.as_ref().unwrap().element_id;
    let typed = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == text_eid)
        .unwrap()
        .text
        .clone();
    assert_eq!(typed, "Tools3000");

    // 3) 点击选区空白处 (720, 430) 优雅提交文本框，保留 "Tools3000"
    let _ = handle_left_button_down(&mut ov, &mut st, (720, 430));
    assert!(ov.inline_text_edit.is_none());
    assert_eq!(ov.selected_element_id, Some(text_eid));
    assert_eq!(
        ov.document.elements().iter().find(|e| e.id == text_eid).unwrap().text,
        "Tools3000"
    );

    // 4) 第 1 次右键取消图元选中，第 2 次右键退出文字工具；在 (680, 420) 未选中圆形序号外接空角处应为 SizeAll 而非 SizeNwSe
    assert_eq!(handle_right_button_up(&mut ov, &mut st, (680, 420)), RightClickOutcome::Redraw);
    assert!(ov.selected_element_id.is_none());
    assert_eq!(ov.active_tool, Some(MarkupTool::Text));

    assert_eq!(handle_right_button_up(&mut ov, &mut st, (680, 420)), RightClickOutcome::Redraw);
    assert!(ov.active_tool.is_none());
    assert_eq!(
        resolve_capture_cursor_kind(&ov, &st, (680, 420)),
        CaptureCursorKind::SizeAll,
        "两层右键退出工具后，选区内部 (680, 420) 未选中圆序号外角不得误报 IDC_SIZENWSE"
    );
}

#[test]
fn synthetic_postmessage_drag_ignores_spurious_zero_wparam_mousemove_and_preserves_520x340_selection() {
    use self::input_handler::{
        handle_left_button_down, handle_left_button_up, handle_mouse_move_with_buttons,
    };

    let mut ov = CaptureOverlayMultiMonitor {
        active: true,
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let mut st = CaptureInteractionState::default();

    // 模拟 test_scroll_capture_all_modes_e2e.ps1 通过 PostMessageW 合成 520x340 拖拽 (220,130)->(740,470)
    let _ = handle_left_button_down(&mut ov, &mut st, (220, 130));
    assert!(st.dragging_select);
    st.synthetic_postmessage_drag = true;

    // 拖拽途中穿插硬件物理指针 (0, 331) 处的杂散 WM_MOUSEMOVE(wParam=0)：绝不可误判丢松手自愈截断选区为 220x201！
    let (_, self_healed) = handle_mouse_move_with_buttons(&mut ov, &mut st, (0, 331), false);
    assert!(!self_healed, "合成 PostMessageW 拖拽必须忽略杂散 wParam=0 WM_MOUSEMOVE");
    assert!(st.dragging_select);

    // 继续合成带 MK_LBUTTON 的移动直到终点 (740, 470) 并松手
    for step in 1..=10 {
        let x = 220 + (520 * step) / 10;
        let y = 130 + (340 * step) / 10;
        let (_, healed) = handle_mouse_move_with_buttons(&mut ov, &mut st, (x, y), true);
        assert!(!healed);
    }
    let _ = handle_left_button_up(&mut ov, &mut st, (740, 470));
    let sel = current_selection_rect(&ov).expect("520x340 selection committed");
    assert_eq!((sel.width(), sel.height()), (520, 340));
    assert!(!st.synthetic_postmessage_drag);

    // 对照验证：真实物理拖拽（synthetic_postmessage_drag == false）丢 WM_LBUTTONUP 时仍正常自愈收口
    let mut ov2 = CaptureOverlayMultiMonitor {
        active: true,
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let mut st2 = CaptureInteractionState::default();
    let _ = handle_left_button_down(&mut ov2, &mut st2, (100, 100));
    assert!(!st2.synthetic_postmessage_drag);
    let (_, healed_phys) = handle_mouse_move_with_buttons(&mut ov2, &mut st2, (420, 340), false);
    assert!(healed_phys, "真实物理拖拽漏松手仍必须自动自愈收口");
    assert!(!st2.dragging_select);
    let sel2 = current_selection_rect(&ov2).expect("self-healed selection");
    assert_eq!((sel2.width(), sel2.height()), (320, 240));
}

#[test]
fn modeless_pin_edit_uses_layered_presenter_and_lock_free_region_plan() {
    use self::wndproc::{ModelessRegionPlan, plan_modeless_window_region};
    use crate::capture::capture_overlay::ModelessEditTarget;

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let img = ImageBuf::filled_bgra(200, 150, PixelFormat::Bgra8Straight, [20, 140, 220, 255]).unwrap();
    ov.begin_modeless_edit_with_elements(
        ModelessEditTarget::Pin(42),
        RectI::new(300, 200, 500, 350),
        img,
        Vec::new(),
        false,
    );
    assert_eq!(
        ov.presenter_kind,
        SurfacePresenterKind::LayeredFallback,
        "非模态编辑窗口必须声明 LayeredFallback 与实际 LayeredPresenter 保持一致"
    );

    let st = CaptureInteractionState::default();
    let plan = plan_modeless_window_region(&ov, &st, RectF::new(300.0, 170.0, 420.0, 196.0));
    match plan {
        ModelessRegionPlan::Rects(rects) => {
            assert!(!rects.is_empty(), "静止非模态态必须生成有效复合交互 HRGN 矩形集");
        }
        other => panic!("expected ModelessRegionPlan::Rects, got {other:?}"),
    }
}

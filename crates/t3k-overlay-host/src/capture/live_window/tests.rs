use super::*;
use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use t3k_capture_markup::PointI;
use t3k_screen_selector::ScreenRect;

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

    // 标注工具激活时按 Esc 只退工具不关覆层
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

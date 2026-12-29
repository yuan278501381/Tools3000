//! 屏幕实时画笔标注单元测试（拆离自 `mod.rs` 以严守单文件 <= 2200 行红线）。

use super::*;
use t3k_graphics::FloatingOverlayStyle;
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_system::SurfaceMaterialKind;

#[test]
fn annotator_canvas_keeps_focus_assist_safe_bounds_and_lifecycle() {
    let _ui_guard = crate::native_win::lock_test_ui();
    let mut host = ScreenAnnotatorHostOverlay::default();
    host.update_virtual_desktop(RectI::new(-1920, 0, 1920, 1080));
    assert_eq!(host.safe_canvas_rect.width(), 3839);
    assert_eq!(host.safe_canvas_rect.height(), 1079);

    let mode = host.toggle();
    assert_eq!(mode, AnnotatorMode::Drawing);
    assert_ne!(host.hwnd_raw, 0);
    assert_ne!(host.toolbar_hwnd_raw, 0);

    let pass = host.toggle_passthrough();
    assert_eq!(pass, AnnotatorMode::Passthrough);
    let back = host.toggle_passthrough();
    assert_eq!(back, AnnotatorMode::Drawing);

    let exit = host.toggle();
    assert_eq!(exit, AnnotatorMode::Inactive);
    crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
    crate::native_win::destroy_native_window("screen_annotator_overlay", &mut host.hwnd_raw);
}

#[test]
fn annotator_dismiss_preserves_user_exit_behavior_and_color_exits_eraser_and_passthrough() {
    let _ui_guard = crate::native_win::lock_test_ui();
    let mut host = ScreenAnnotatorHostOverlay::default();
    host.sync_settings_json(&json!({
        "enabled": true,
        "exitBehavior": "keep",
        "showToolbar": true,
    }));
    assert_eq!(host.inner.settings().exit_behavior, "keep");
    assert_eq!(host.toggle(), AnnotatorMode::Drawing);

    // dismiss() 绝不可永久覆写用户配置的 exitBehavior="keep"
    host.dismiss();
    assert_eq!(host.inner.mode(), AnnotatorMode::Inactive);
    assert_eq!(host.inner.settings().exit_behavior, "keep");

    // 选色自动退出橡皮擦并退出穿透态
    assert_eq!(host.toggle(), AnnotatorMode::Drawing);
    host.select_tool(AnnotatorTool::Eraser);
    assert_eq!(host.toggle_passthrough(), AnnotatorMode::Passthrough);
    host.set_color_hex("#3B82F6");
    assert_eq!(host.active_tool, AnnotatorTool::Pen);
    assert_eq!(host.effective_mode(), AnnotatorMode::Drawing);

    // 穿透态双击 Esc 450ms 内自动退场
    assert_eq!(host.toggle_passthrough(), AnnotatorMode::Passthrough);
    host.consume_stream_events(&[InputStreamSlot {
        event_kind: InputStreamEventKind::KeyDown as u32,
        vk_or_button: VK_ESCAPE.0 as u32,
        ..Default::default()
    }]);
    assert_eq!(host.effective_mode(), AnnotatorMode::Passthrough);
    host.consume_stream_events(&[InputStreamSlot {
        event_kind: InputStreamEventKind::KeyDown as u32,
        vk_or_button: VK_ESCAPE.0 as u32,
        ..Default::default()
    }]);
    assert_eq!(host.inner.mode(), AnnotatorMode::Inactive);

    // 运行期 enabled:false 立即关闭活跃画板
    assert_eq!(host.toggle(), AnnotatorMode::Drawing);
    host.sync_settings_json(&json!({ "enabled": false }));
    assert_eq!(host.inner.mode(), AnnotatorMode::Inactive);

    crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
    crate::native_win::destroy_native_window("screen_annotator_overlay", &mut host.hwnd_raw);
}

#[test]
fn annotator_supports_128_step_undo_redo_and_hit_test_element_drag() {
    let mut host = ScreenAnnotatorHostOverlay::default();

    for i in 0..130 {
        let x = 40.0 + (i as f32) * 3.0;
        host.select_tool(AnnotatorTool::Line);
        host.begin_input_stroke(x, 60.0);
        host.update_input_stroke(x + 20.0, 120.0, false);
        host.end_input_stroke(true);
    }
    assert_eq!(host.inner.document().strokes().len(), 130);

    let mut undo_count = 0usize;
    while host.undo() {
        undo_count += 1;
    }
    assert_eq!(undo_count, 128);
    assert_eq!(host.inner.document().strokes().len(), 2);

    let mut redo_count = 0usize;
    while host.redo() {
        redo_count += 1;
    }
    assert_eq!(redo_count, 128);
    assert_eq!(host.inner.document().strokes().len(), 130);

    host.clear_strokes();
    assert!(host.inner.document().strokes().is_empty());
    assert!(host.undo());
    assert_eq!(host.inner.document().strokes().len(), 130);

    let target = host.inner.document().strokes().last().unwrap().clone();
    let hit_x = target.points[0].x;
    let hit_y = target.points[0].y;
    let hit_id = find_topmost_hit_any_stroke(
        host.inner.document().strokes(),
        hit_x,
        hit_y,
        10.0,
    )
    .expect("should hit topmost stroke");
    assert_eq!(hit_id, target.id);
    assert!(host.begin_drag_existing_stroke(hit_id, hit_x, hit_y));
    host.update_drag_existing_stroke(hit_x + 45.0, hit_y - 22.0);
    assert!(host.end_drag_existing_stroke());

    let moved = host
        .inner
        .document()
        .strokes()
        .iter()
        .find(|s| s.id == hit_id)
        .unwrap();
    assert!((moved.points[0].x - (hit_x + 45.0)).abs() < 0.01);
    assert!((moved.points[0].y - (hit_y - 22.0)).abs() < 0.01);

    assert!(host.undo());
    let restored = host
        .inner
        .document()
        .strokes()
        .iter()
        .find(|s| s.id == hit_id)
        .unwrap();
    assert!((restored.points[0].x - hit_x).abs() < 0.01);
}

#[test]
fn annotator_inline_text_editor_and_offscreen_d2d_render_all_tools_and_materials() {
    let mut host = ScreenAnnotatorHostOverlay::default();
    host.set_board_mode(AnnotatorBoardMode::Blackboard);
    host.begin_text_edit_at(120.0, 140.0);
    host.text_editor.insert_text("Tools3000 标注");
    host.text_editor.set_ime_composition("测试");
    let snap = host.text_editor.composition_display();
    assert_eq!(snap.display_text, "Tools3000 标注测试");
    host.text_editor.clear_ime_composition();
    host.commit_active_text_edit(true);
    assert_eq!(host.inner.document().strokes().len(), 1);
    assert_eq!(host.inner.document().strokes()[0].tool, AnnotatorTool::Text);

    host.select_tool(AnnotatorTool::Pen);
    host.begin_input_stroke(40.0, 40.0);
    host.update_input_stroke(90.0, 80.0, false);
    host.update_input_stroke(140.0, 60.0, false);
    host.end_input_stroke(true);

    host.select_tool(AnnotatorTool::Highlighter);
    host.begin_input_stroke(40.0, 110.0);
    host.update_input_stroke(180.0, 110.0, false);
    host.end_input_stroke(true);

    host.select_tool(AnnotatorTool::Arrow);
    host.begin_input_stroke(200.0, 180.0);
    host.update_input_stroke(340.0, 260.0, false);
    host.end_input_stroke(true);

    host.select_tool(AnnotatorTool::Rect);
    host.begin_input_stroke(60.0, 200.0);
    host.update_input_stroke(180.0, 300.0, true);
    host.end_input_stroke(true);

    host.select_tool(AnnotatorTool::Ellipse);
    host.begin_input_stroke(360.0, 160.0);
    host.update_input_stroke(460.0, 260.0, false);
    host.end_input_stroke(true);

    host.select_laser();
    host.begin_input_stroke(280.0, 80.0);
    host.update_input_stroke(360.0, 110.0, false);
    host.end_input_stroke(true);
    assert!(host.tick_animations(now_epoch_ms() + 100));

    let gfx = SharedGraphics::new().expect("SharedGraphics::new");
    let scene = host.build_render_scene(now_epoch_ms(), false);
    let canvas_img = render_annotator_snapshot_offscreen(&gfx, &scene, 640, 400)
        .expect("render annotator scene offscreen");
    assert_eq!((canvas_img.width(), canvas_img.height()), (640, 400));

    let layout = compute_annotator_toolbar_layout(1.0, false);
    assert_eq!(layout.tool_rects.len(), 8);
    assert_eq!(layout.divider_xs.len(), 3);
    assert_eq!(layout.window_height, 64);
    let hit = hit_test_toolbar_item(
        &layout,
        layout.close_rect.center().x,
        layout.close_rect.center().y,
    );
    assert_eq!(hit, ToolbarItemKind::Close);

    let i18n = OverlayI18n::global();
    let state = AnnotatorToolbarRenderState {
        mode: AnnotatorMode::Drawing,
        active_tool: AnnotatorTool::Arrow,
        laser_active: false,
        color_hex: "#EF4444".to_string(),
        stroke_width: 4.0,
        font_size: 26.0,
        is_editing_text: false,
        board_mode: AnnotatorBoardMode::Whiteboard,
        can_undo: true,
        can_redo: false,
        has_strokes: true,
        hovered: ToolbarItemKind::ToolArrow,
        pressed: ToolbarItemKind::None,
        dpi_scale: 1.0,
        show_status_pill: false,
    };
    let tb_img = render_d2d_offscreen_premul(
        &gfx,
        layout.window_width as u32,
        layout.window_height as u32,
        |rt| {
            let pal = t3k_graphics::ThemePalette::resolve_for_state(
                false,
                false,
                crate::theme_sync::to_graphics_material(SurfaceMaterialKind::Acrylic),
                "blue",
            );
            render_annotator_toolbar_scene_d2d(
                &gfx,
                rt,
                (0.0, 0.0),
                &layout,
                &state,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                i18n,
            );
        },
    )
    .expect("render annotator toolbar offscreen");
    assert!(tb_img.width() > 300 && tb_img.height() > 50);
}

#[test]
fn empty_canvas_toggle_passthrough_keeps_undo_stack_clean() {
    let _ui_guard = crate::native_win::lock_test_ui();
    let mut host = ScreenAnnotatorHostOverlay::default();
    assert_eq!(host.toggle(), AnnotatorMode::Drawing);
    assert!(host.inner.document().strokes().is_empty());
    assert!(!host.inner.document().can_undo());

    assert_eq!(host.toggle_passthrough(), AnnotatorMode::Passthrough);
    assert_eq!(host.effective_mode(), AnnotatorMode::Passthrough);
    assert!(!host.inner.document().can_undo());
    assert!(!host.inner.document().can_redo());

    assert_eq!(host.toggle_passthrough(), AnnotatorMode::Drawing);
    assert_eq!(host.effective_mode(), AnnotatorMode::Drawing);
    assert!(!host.inner.document().can_undo());

    host.dismiss();
    crate::native_win::destroy_native_window("screen_annotator", &mut host.hwnd_raw);
    crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
}

#[test]
fn inline_text_editor_supports_multiline_vertical_caret_navigation() {
    let mut ed = InlineTextEditor::new("abcd\nxy\n12345");
    ed.set_caret(3, false);
    assert_eq!(ed.caret(), 3);
    ed.move_vertical(1, false);
    assert_eq!(ed.caret(), 7);
    ed.move_vertical(1, false);
    assert_eq!(ed.caret(), 11);
    ed.move_vertical(-1, false);
    assert_eq!(ed.caret(), 7);
    ed.move_vertical(-1, false);
    assert_eq!(ed.caret(), 3);
}

#[test]
fn drawing_mode_canvas_window_is_interactive_and_capturable() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
    };

    let _ui_guard = crate::native_win::lock_test_ui();
    let mut host = ScreenAnnotatorHostOverlay::default();
    assert_eq!(host.toggle(), AnnotatorMode::Drawing);
    assert!(host.hwnd_raw != 0);

    let hwnd = HWND(host.hwnd_raw as *mut c_void);
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    assert_eq!(ex_style & WS_EX_TRANSPARENT.0, 0);
    let mut affinity: u32 = 0;
    if unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) }.is_ok() {
        assert_ne!(affinity, WDA_EXCLUDEFROMCAPTURE.0);
    }
    if host.toolbar_hwnd_raw != 0 {
        let tb_hwnd = HWND(host.toolbar_hwnd_raw as *mut c_void);
        let mut tb_affinity: u32 = 0;
        if unsafe { GetWindowDisplayAffinity(tb_hwnd, &mut tb_affinity) }.is_ok() {
            assert_ne!(tb_affinity, WDA_EXCLUDEFROMCAPTURE.0);
        }
    }

    assert_eq!(host.toggle_passthrough(), AnnotatorMode::Passthrough);
    let pass_ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    assert_ne!(pass_ex & WS_EX_TRANSPARENT.0, 0);

    host.dismiss();
    crate::native_win::destroy_native_window("screen_annotator", &mut host.hwnd_raw);
    crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
}

#[test]
fn annotator_toolbar_escape_dismisses_active_annotator() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

    let _ui_guard = crate::native_win::lock_test_ui();
    {
        let mut g = global_screen_annotator().lock().unwrap();
        g.update_virtual_desktop(RectI::new(0, 0, 1920, 1080));
        assert_eq!(g.toggle(), AnnotatorMode::Drawing);
        assert_ne!(g.toolbar_hwnd_raw, 0);
    }
    let tb_hwnd = HWND(global_screen_annotator().lock().unwrap().toolbar_hwnd_raw as *mut c_void);
    unsafe {
        let _ = input::annotator_toolbar_wnd_proc(
            tb_hwnd,
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(0),
        );
    }
    let mut g = global_screen_annotator().lock().unwrap();
    assert_eq!(g.inner.mode(), AnnotatorMode::Inactive);
    crate::native_win::destroy_native_window("screen_annotator", &mut g.hwnd_raw);
    crate::native_win::destroy_native_window("annotator_toolbar", &mut g.toolbar_hwnd_raw);
}

#[test]
fn annotator_canvas_redraw_claims_foreground_once_on_entry_and_keeps_toolbar_above_canvas() {
    use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetWindow};

    let _ui_guard = crate::native_win::lock_test_ui();
    let mut host = ScreenAnnotatorHostOverlay::default();
    host.update_virtual_desktop(RectI::new(0, 0, 1920, 1080));
    assert_eq!(host.toggle(), AnnotatorMode::Drawing);
    let claims_on_entry = host.foreground_claim_count;
    assert_eq!(claims_on_entry, 1);

    for _ in 0..3 {
        let _ = host.render_canvas();
    }
    assert_eq!(host.foreground_claim_count, claims_on_entry);

    let canvas_hwnd = HWND(host.hwnd_raw as *mut c_void);
    let toolbar_hwnd = HWND(host.toolbar_hwnd_raw as *mut c_void);
    let mut toolbar_above_canvas = false;
    let mut cur = toolbar_hwnd;
    for _ in 0..64 {
        cur = unsafe { GetWindow(cur, GW_HWNDNEXT) }.unwrap_or_default();
        if cur.0.is_null() {
            break;
        }
        if cur == canvas_hwnd {
            toolbar_above_canvas = true;
            break;
        }
    }
    assert!(
        toolbar_above_canvas,
        "toolbar must stay above annotator canvas in Win32 Z-Order"
    );

    host.dismiss();
    crate::native_win::destroy_native_window("screen_annotator", &mut host.hwnd_raw);
    crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
}

#[test]
fn annotator_toolbar_tooltips_cover_all_items_with_shortcuts_and_valid_anchors() {
    let layout = compute_annotator_toolbar_layout(1.5, false);
    let i18n = OverlayI18n::global();
    let expected: &[(ToolbarItemKind, Option<&str>)] = &[
        (ToolbarItemKind::Grip, None),
        (ToolbarItemKind::ToolPen, Some("1")),
        (ToolbarItemKind::ToolHighlighter, Some("2")),
        (ToolbarItemKind::ToolLine, Some("3")),
        (ToolbarItemKind::ToolArrow, Some("4")),
        (ToolbarItemKind::ToolRect, Some("5")),
        (ToolbarItemKind::ToolEllipse, Some("6")),
        (ToolbarItemKind::ToolText, Some("7")),
        (ToolbarItemKind::ToolEraser, Some("8")),
        (ToolbarItemKind::Color0, Some("R")),
        (ToolbarItemKind::Color1, Some("B")),
        (ToolbarItemKind::Color2, Some("Y")),
        (ToolbarItemKind::Color3, Some("G")),
        (ToolbarItemKind::Color4, Some("O")),
        (ToolbarItemKind::Color5, Some("W")),
        (ToolbarItemKind::StrokeWidthBadge, Some("[ / ]")),
        (ToolbarItemKind::TogglePassthrough, Some("F9")),
        (ToolbarItemKind::Undo, Some("Ctrl+Z")),
        (ToolbarItemKind::Redo, Some("Ctrl+Y")),
        (ToolbarItemKind::Clear, Some("E")),
        (ToolbarItemKind::Close, Some("Esc")),
    ];
    for &(kind, exp_kbd) in expected {
        let (lbl, kbd) =
            toolbar_item_tooltip(kind, false, false, i18n).expect("tooltip must exist");
        assert!(!lbl.is_empty(), "empty tooltip label for {kind:?}");
        assert_eq!(kbd, exp_kbd, "shortcut keycap mismatch for {kind:?}");
        let anchor = toolbar_item_anchor_rect(&layout, kind).expect("anchor must exist");
        assert!(anchor.is_valid(), "invalid anchor rect for {kind:?}");
    }
    assert!(toolbar_item_tooltip(ToolbarItemKind::None, false, false, i18n).is_none());
}

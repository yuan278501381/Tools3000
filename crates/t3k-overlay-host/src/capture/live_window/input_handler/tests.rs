use super::*;
use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::live_window::input_commands::apply_toolbar_command;
use t3k_capture_markup::{ArrowStyle, MarkupColor, SliderPopupState, SliderPopupType};

#[test]
fn keyboard_esc_closes_popup_first_and_nudge_or_hit_test_work() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    set_selection_rect(&mut ov, RectI::new(100, 100, 500, 400));

    // 1) Esc 优先收起二级 Popover，第二次 Esc 才退出覆盖层
    ov.set_active_popup(ActiveCapturePopup::SliderPopup(SliderPopupState {
        kind: SliderPopupType::StrokeWidth,
        rect: PopupRect::default(),
        value: 4.0,
    }));
    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
    assert!(!ov.active_popup.is_open());
    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::CloseOverlay);

    // 2) 方向键微调移动选区
    assert_eq!(handle_key_down(&mut ov, VK_RIGHT.0), KeyOutcome::Redraw);
    let sel = current_selection_rect(&ov).expect("selection rect");
    assert!(sel.left >= 101);

    // 3) 图元添加 + `t3k_capture_markup::hit_test` 命中 + Delete 删除
    let mut el = MarkupElement::new(0, MarkupTool::Rectangle);
    el.start_pt = PointI::new(150, 150);
    el.end_pt = PointI::new(260, 240);
    el.color = MarkupColor::rgba(255, 60, 60, 255);
    let eid = ov.push_annotation(el);
    let hit = hit_test_markup_elements(ov.document.elements(), PointI::new(150, 150), 8);
    assert_eq!(hit.map(|h| h.0), Some(eid));

    ov.selected_element_id = Some(eid);
    assert_eq!(handle_key_down(&mut ov, VK_DELETE.0), KeyOutcome::Redraw);
    assert!(ov.document.is_empty());
    assert!(ov.document.can_undo());
}

#[test]
fn inline_text_edit_isolates_keys_and_copies_preferences_styles() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    set_selection_rect(&mut ov, RectI::new(100, 100, 700, 500));
    ov.select_markup_tool(MarkupTool::Text);
    ov.preferences.current_text_outline = true;
    ov.preferences.current_text_outline_color = MarkupColor::rgba(10, 20, 30, 255);
    ov.preferences.current_text_box_fill = true;
    ov.preferences.current_text_box_fill_color = MarkupColor::rgba(240, 240, 240, 220);
    ov.preferences.current_text_box_border = true;
    ov.preferences.current_text_box_border_color = MarkupColor::rgba(255, 0, 0, 255);
    ov.preferences.current_text_shadow = true;

    let mut st = CaptureInteractionState::default();
    let _ = handle_left_button_down(&mut ov, &mut st, (220, 220));
    assert!(ov.inline_text_edit.is_some());
    assert_eq!(ov.document.len(), 1);
    let el = &ov.document.elements()[0];
    assert!(el.text_outline);
    assert!(el.text_box_fill);
    assert!(el.text_box_border);
    assert!(el.text_shadow);
    assert_eq!(el.text_align, ov.preferences.current_text_align);

    // 内联编辑态下输入字符与 Enter 换行、w/a/s/d/Delete 绝不穿透关闭或微调选区；
    // #110 普通字符键与 VK_PROCESSKEY 返回 Ignored（杜绝 WM_KEYDOWN 前置无意义重绘），仅真实修改键返回 Redraw
    let sel_before = current_selection_rect(&ov).unwrap();
    assert!(handle_char_input(&mut ov, 'a' as u32));
    assert!(handle_char_input(&mut ov, 'b' as u32));
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::Redraw);
    assert!(handle_char_input(&mut ov, 'c' as u32));
    assert_eq!(handle_key_down(&mut ov, VK_LEFT.0), KeyOutcome::Redraw);
    assert_eq!(handle_key_down(&mut ov, VK_DELETE.0), KeyOutcome::Redraw);
    assert_eq!(handle_key_down(&mut ov, b'W' as u16), KeyOutcome::Ignored);
    assert_eq!(handle_key_down(&mut ov, b'C' as u16), KeyOutcome::Ignored);
    assert_eq!(handle_key_down(&mut ov, 0x31), KeyOutcome::Ignored);
    assert_eq!(
        handle_key_down(&mut ov, windows::Win32::UI::Input::KeyboardAndMouse::VK_PROCESSKEY.0),
        KeyOutcome::Ignored
    );
    assert_eq!(ov.document.len(), 1);
    assert_eq!(ov.document.elements()[0].text, "ab\n");
    assert_eq!(current_selection_rect(&ov).unwrap(), sel_before);

    // #110 650ms 内连续敲字合并为单条 Undo 快照（一次 Ctrl+Z 撤销整组输入）
    assert!(handle_char_input(&mut ov, 'x' as u32));
    assert!(handle_char_input(&mut ov, 'y' as u32));
    assert!(handle_char_input(&mut ov, 'z' as u32));
    assert_eq!(ov.document.elements()[0].text, "ab\nxyz");
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, b'Z' as u16, true, false, false, false, false),
        KeyOutcome::Redraw
    );
    assert!(ov.inline_text_edit.is_some(), "编辑态 Ctrl+Z 必须保活不踢出编辑态");
    assert!(ov.document.elements()[0].text.is_empty());

    // 重新输入一个字使文本框非空再 Esc 提交保留
    assert!(handle_char_input(&mut ov, 'k' as u32));
    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
    assert!(ov.inline_text_edit.is_none());
    assert_eq!(ov.document.len(), 1);
}

#[test]
fn eraser_deletes_hit_element_and_scan_qr_record_text_replace_work() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    set_selection_rect(&mut ov, RectI::new(50, 50, 450, 350));

    // 1) ScanQrCode (31) 与 TextReplace (19) 不再撞车
    assert_eq!(apply_toolbar_command(&mut ov, ToolbarCommand::ScanQrCode), Some(31));
    assert_eq!(
        apply_toolbar_command(&mut ov, ToolbarCommand::SelectTool(MarkupTool::TextReplace)),
        Some(19)
    );

    // 2) RecordRegion 7 按钮真实更新状态
    let scope0 = ov.record_scope_idx;
    let fmt0 = ov.record_format_idx;
    let fps0 = ov.record_fps;
    let q0 = ov.record_bitrate_mbps;
    let st0 = ov.record_studio_mode;
    let mic0 = ov.record_mic;
    let sys0 = ov.record_sys;
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleScope);
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleFormat);
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleFps);
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleQuality);
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordToggleStudio);
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordToggleMic);
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordToggleSys);
    assert_ne!(ov.record_scope_idx, scope0);
    assert_ne!(ov.record_format_idx, fmt0);
    assert_ne!(ov.record_fps, fps0);
    assert_ne!(ov.record_bitrate_mbps, q0);
    assert_ne!(ov.record_studio_mode, st0);
    assert_ne!(ov.record_mic, mic0);
    assert_ne!(ov.record_sys, sys0);

    // 3) Eraser 沿路径删除命中图元且不压入空图元
    let mut r = MarkupElement::new(0, MarkupTool::Rectangle);
    r.start_pt = PointI::new(120, 120);
    r.end_pt = PointI::new(220, 200);
    ov.push_annotation(r);
    assert_eq!(ov.document.len(), 1);

    ov.select_markup_tool(MarkupTool::Eraser);
    let mut st = CaptureInteractionState::default();
    let _ = handle_left_button_down(&mut ov, &mut st, (120, 120));
    handle_left_button_up(&mut ov, &mut st, (130, 120));
    assert!(ov.document.is_empty());
    assert!(ov.document.can_undo());

    // 4) TextReplace 命中行盒 -> 输入草稿 -> Enter 提交替换
    ov.frozen_canvas = t3k_graphics::ImageBuf::new_zeroed(1920, 1080, t3k_graphics::PixelFormat::Bgra8Straight).map(std::sync::Arc::new);
    ov.select_markup_tool(MarkupTool::TextReplace);
    ov.text_replace_session = Some(crate::capture::inplace_translate_flow::TextReplaceSessionState {
        line_boxes: vec![OcrLineBox {
            rect: RectI::new(140, 140, 280, 172),
            text: "Hello".into(),
            char_boxes: vec![],
            detected_lang: "en".into(),
        }],
        ..Default::default()
    });
    let _ = handle_left_button_down(&mut ov, &mut st, (160, 155));
    assert_eq!(ov.text_replace_session.as_ref().unwrap().active_index, Some(0));
    assert_eq!(handle_key_down(&mut ov, VK_BACK.0), KeyOutcome::Redraw);
    assert!(handle_char_input(&mut ov, '!' as u32));
    assert_eq!(ov.text_replace_session.as_ref().unwrap().draft_text, "Hell!");
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::Redraw);
    assert!(ov.text_replace_session.as_ref().unwrap().active_index.is_none());
    assert_eq!(ov.document.len(), 1);
    assert_eq!(ov.document.elements()[0].tool, MarkupTool::TextReplace);
}

#[test]
fn drag_selection_ignores_hovered_snap_rect_and_updates_cursor_pos() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.hovered_snap_rect = Some(RectI::new(100, 100, 160, 140));
    let mut st = CaptureInteractionState::default();

    let _ = handle_left_button_down(&mut ov, &mut st, (200, 180));
    handle_mouse_move(&mut ov, &mut st, (400, 330));
    handle_mouse_move(&mut ov, &mut st, (600, 480));
    handle_left_button_up(&mut ov, &mut st, (600, 480));

    assert_eq!(ov.cursor_pos, (600, 480));
    assert_eq!(ov.scene.current_cursor, (600, 480));
    let sel = current_selection_rect(&ov).expect("dragged selection rect");
    assert_eq!(sel, RectI::new(200, 180, 600, 480));
    assert_eq!(sel.width(), 400);
    assert_eq!(sel.height(), 300);
}

#[test]
fn active_arrow_tool_selects_drags_existing_arrow_and_wheel_updates_document() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.monitor_works = vec![t3k_graphics::MonitorWorkArea::new(
        t3k_graphics::RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0),
        1.0,
    )];
    set_selection_rect(&mut ov, RectI::new(50, 50, 900, 700));

    let mut arrow = MarkupElement::new(0, MarkupTool::Arrow);
    arrow.arrow_style = ArrowStyle::Standard;
    arrow.start_pt = PointI::new(200, 220);
    arrow.end_pt = PointI::new(420, 220);
    arrow.thickness = 4.0;
    arrow.arrow_outline_width = 0.0;
    let arrow_id = ov.push_annotation(arrow);

    // 即使当前仍激活 Arrow 工具且先取消选中，点击已有箭头仍应立刻选中并可整体/端点拖拽
    ov.select_markup_tool(MarkupTool::Arrow);
    ov.selected_element_id = None;
    let mut st = CaptureInteractionState::default();

    // 1) 整体拖拽（多帧 move 静默预览，仅在松手时写入 1 次撤销快照）
    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (310, 220)),
        MouseDownOutcome::Handled
    );
    assert_eq!(ov.selected_element_id, Some(arrow_id));
    assert_eq!(st.dragging_element_id, Some(arrow_id));
    handle_mouse_move(&mut ov, &mut st, (320, 225));
    handle_mouse_move(&mut ov, &mut st, (330, 232));
    handle_mouse_move(&mut ov, &mut st, (340, 240));
    handle_left_button_up(&mut ov, &mut st, (340, 240));
    let moved = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == arrow_id)
        .expect("arrow exists");
    assert_eq!(moved.start_pt, PointI::new(230, 240));
    assert_eq!(moved.end_pt, PointI::new(450, 240));

    // 撤销 1 次即恢复拖拽前起点，绝不每帧压入一条撤销栈；Undo/Redo 均清空陈旧选中态（D-20）
    assert!(ov.undo_annotation());
    assert_eq!(ov.selected_element_id, None);
    let undone = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == arrow_id)
        .expect("arrow exists");
    assert_eq!(undone.start_pt, PointI::new(200, 220));
    assert!(ov.redo_annotation());
    assert_eq!(ov.selected_element_id, None);

    // 2) 重新单击选中箭头后拖拽端点（未选中态不暴露隐形控制柄）
    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (300, 240)),
        MouseDownOutcome::Handled
    );
    handle_left_button_up(&mut ov, &mut st, (300, 240));
    assert_eq!(ov.selected_element_id, Some(arrow_id));

    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (450, 240)),
        MouseDownOutcome::Handled
    );
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::RightBottom));
    handle_mouse_move(&mut ov, &mut st, (475, 255));
    handle_left_button_up(&mut ov, &mut st, (475, 255));
    let resized = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == arrow_id)
        .expect("arrow exists");
    assert_eq!(resized.start_pt, PointI::new(230, 240));
    assert_eq!(resized.end_pt, PointI::new(475, 255));

    // 3) 滚轮改粗细 + Ctrl+滚轮改外描边并实时回写 ov.document（静默预览不污染撤销栈）
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (475, 255), false, false);
    assert_eq!(ov.preferences.current_stroke_width, 5);
    assert!(!ov.loupe_toast_text.is_empty());
    let wheeled = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == arrow_id)
        .expect("arrow exists");
    assert_eq!(wheeled.thickness, 5.0);

    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (475, 255), true, false);
    assert_eq!(ov.preferences.current_arrow_outline_width, 1);
    let outlined = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == arrow_id)
        .expect("arrow exists");
    assert_eq!(outlined.arrow_outline_width, 1.0);
}

#[test]
fn mouse_wheel_adjusts_number_dropdown_and_selection_corner_radius() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    set_selection_rect(&mut ov, RectI::new(80, 80, 680, 480));
    let mut st = CaptureInteractionState::default();

    // 无工具下 Ctrl+滚轮调节选区圆角
    ov.active_tool = None;
    ov.selected_element_id = None;
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), true, false);
    assert!(ov.scene.corner_radius >= 2.0);

    // 美化外壳开启时 Ctrl+滚轮调节美化圆角
    ov.beauty_shell.enabled = true;
    let b0 = ov.beauty_shell.corner_radius;
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), true, false);
    assert_eq!(ov.beauty_shell.corner_radius, b0 + 2.0);
    ov.beauty_shell.enabled = false;

    // 字体下拉长列表滚轮滚动；SliderPopup / 非字体下拉拦截滚轮防穿透改画布
    ov.set_active_popup(ActiveCapturePopup::DropdownMenu(
        t3k_capture_markup::DropdownMenuPopupState {
            kind: t3k_capture_markup::DropdownType::TextFontFamily,
            rect: PopupRect::default(),
            child_menu_rect: None,
        },
    ));
    handle_mouse_wheel_with_mods(&mut ov, &mut st, -120, (200, 200), false, false);
    assert_eq!(ov.dropdown_scroll_offset, 1);

    ov.select_markup_tool(MarkupTool::Rectangle);
    let w_before = ov.preferences.current_stroke_width;
    ov.set_active_popup(ActiveCapturePopup::SliderPopup(SliderPopupState {
        kind: SliderPopupType::StrokeWidth,
        rect: PopupRect::default(),
        value: 4.0,
    }));
    // [3.16] SliderPopup 放行滚轮步进调节滑块值，同时非字体 DropdownMenu 仍严格拦截防穿透改画布
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), false, false);
    assert_eq!(ov.preferences.current_stroke_width, w_before + 1);
    let w_after_slider = ov.preferences.current_stroke_width;
    ov.set_active_popup(ActiveCapturePopup::DropdownMenu(
        t3k_capture_markup::DropdownMenuPopupState {
            kind: t3k_capture_markup::DropdownType::ArrowStyle,
            rect: PopupRect::default(),
            child_menu_rect: None,
        },
    ));
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), false, false);
    assert_eq!(ov.preferences.current_stroke_width, w_after_slider);
    ov.set_active_popup(ActiveCapturePopup::None);

    // Number 工具 Ctrl+滚轮切换起始序号
    ov.select_markup_tool(MarkupTool::Number);
    ov.selected_element_id = None;
    let before_num = ov.document.peek_next_number();
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), true, false);
    assert_eq!(ov.document.peek_next_number(), before_num + 1);
}

#[test]
fn curved_arrow_control_point_toggle_curve_magnifier_eraser_and_inpaint_wheel_work() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.monitor_works = vec![t3k_graphics::MonitorWorkArea::new(
        t3k_graphics::RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0),
        1.0,
    )];
    set_selection_rect(&mut ov, RectI::new(50, 50, 900, 700));
    let mut st = CaptureInteractionState::default();

    // 1) 提交 CurvedArrow 时保留曲线中点控制点 (pen_points.len() == 3) 并可拖动 SelectionHandle::MidpointBend
    ov.select_markup_tool(MarkupTool::CurvedArrow);
    let _ = handle_left_button_down(&mut ov, &mut st, (150, 200));
    handle_mouse_move(&mut ov, &mut st, (350, 200));
    handle_left_button_up(&mut ov, &mut st, (350, 200));
    assert_eq!(ov.document.len(), 1);
    let curved = ov.document.elements()[0].clone();
    assert_eq!(curved.pen_points.len(), 3);
    let mid_pt = t3k_capture_markup::compute_arrow_or_line_curve_handle(&curved);
    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (mid_pt.x, mid_pt.y)),
        MouseDownOutcome::Handled
    );
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::MidpointBend));
    let before_ctrl_y = curved.pen_points[1].y;
    handle_mouse_move(&mut ov, &mut st, (mid_pt.x, mid_pt.y - 30));
    handle_left_button_up(&mut ov, &mut st, (mid_pt.x, mid_pt.y - 30));
    assert!(ov.document.elements()[0].pen_points[1].y < before_ctrl_y);

    // 2) Pen 下 ToggleCurveMode 仅切换 current_smooth_curve，不强切为 CurvedArrow；异工具切换清选中
    ov.select_markup_tool(MarkupTool::Pen);
    assert!(ov.selected_element_id.is_none());
    let smooth0 = ov.preferences.current_smooth_curve;
    let _ = apply_toolbar_command(&mut ov, ToolbarCommand::ToggleCurveMode);
    assert_eq!(ov.active_tool, Some(MarkupTool::Pen));
    assert_eq!(ov.preferences.current_smooth_curve, !smooth0);

    // 3) Magnifier 直接滚轮=倍率，Ctrl+滚轮=半径
    ov.select_markup_tool(MarkupTool::Magnifier);
    let s0 = ov.preferences.dynamic_magnifier_scale;
    let r0 = ov.preferences.dynamic_magnifier_radius;
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), false, false);
    assert!(ov.preferences.dynamic_magnifier_scale > s0);
    assert_eq!(ov.preferences.dynamic_magnifier_radius, r0);
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), true, false);
    assert!(ov.preferences.dynamic_magnifier_radius > r0);

    // 4) Eraser 滚轮改 eraser_radius；Inpaint 自由涂抹普通滚轮改 effect_brush_width
    ov.select_markup_tool(MarkupTool::Eraser);
    let e0 = ov.preferences.eraser_radius;
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), false, false);
    assert_eq!(ov.preferences.eraser_radius, e0 + 2);

    ov.select_markup_tool(MarkupTool::Inpaint);
    ov.preferences.effect_freehand_mode = true;
    let bw0 = ov.preferences.effect_brush_width;
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), false, false);
    assert_eq!(ov.preferences.effect_brush_width, bw0 + 4);
}

#[test]
fn vk_return_dispatches_by_overlay_role_and_mode() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    set_selection_rect(&mut ov, RectI::new(80, 80, 480, 360));

    // 1) Screenshot 默认模式 -> 11 (完成截图)
    ov.selector.role = SelectorClientRole::Screenshot;
    ov.scene.mode = OverlayModeKind::Screenshot;
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::InvokeCommand(11));

    // 2) OCR 独立热键模式 -> 17 (OCR 提取)
    ov.selector.role = SelectorClientRole::Ocr;
    ov.scene.mode = OverlayModeKind::Screenshot;
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::InvokeCommand(17));

    // 3) 录屏选区模式 -> 12 (开始录屏)
    ov.selector.role = SelectorClientRole::Recording;
    ov.scene.mode = OverlayModeKind::RecordRegion;
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::InvokeCommand(12));

    // 4) 滚动长截图模式 -> 13 (开始长截图)
    ov.selector.role = SelectorClientRole::Screenshot;
    ov.scene.mode = OverlayModeKind::LongImage;
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::InvokeCommand(13));
}

#[test]
fn modeless_pin_edit_extract_uses_expanded_canvas_and_body_drag_shifts_base_and_elements() {
    use crate::capture::live_window::extract_selected_capture_image_from_state;
    use t3k_graphics::{ImageBuf, PixelFormat};

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    let mut base = ImageBuf::new_zeroed(120, 80, PixelFormat::Bgra8Straight).unwrap();
    for px in base.as_bytes_mut().as_chunks_mut::<4>().0 {
        px[0] = 20;
        px[1] = 180;
        px[2] = 240;
        px[3] = 255;
    }
    let pin_rect = RectI::new(300, 200, 420, 280);
    ov.begin_modeless_pin_edit(99, pin_rect, base);

    // 1) 非模态下 extract_selected_capture_image_from_state 必须走外扩合成，严禁用屏幕坐标裁切导致全黑
    let (sel, extracted) = extract_selected_capture_image_from_state(&ov).expect("extracted");
    assert_eq!(sel, pin_rect);
    assert_eq!((extracted.width(), extracted.height()), (120, 80));
    let mid = &extracted.row(40)[60 * 4..60 * 4 + 4];
    assert_eq!(mid[2], 240, "底图内容不得因屏幕坐标越界变黑");
    assert_eq!(mid[3], 255);

    // 2) 添加标注后退出工具并拖动选区主体，modeless_base_rect 与图元必须同步平移零撕裂
    let mut el = MarkupElement::new(0, MarkupTool::Rectangle);
    el.start_pt = PointI::new(310, 210);
    el.end_pt = PointI::new(360, 250);
    ov.push_annotation(el);
    ov.deactivate_markup_tool();

    let mut st = CaptureInteractionState::default();
    // 在贴图空白区 (400, 260) 拖动选区主体（避开 (310..360, 210..250) 图元命中区）
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (400, 260)), MouseDownOutcome::Handled);
    assert_eq!(st.resizing_handle, HitArea::Body);
    handle_mouse_move(&mut ov, &mut st, (440, 290));
    handle_left_button_up(&mut ov, &mut st, (440, 290));

    assert_eq!(ov.modeless_base_rect, Some(RectI::new(340, 230, 460, 310)));
    assert_eq!(ov.document.elements()[0].start_pt, PointI::new(350, 240));

    // 3) 非模态下绘制越界图元必须自动外扩选区
    ov.select_markup_tool(MarkupTool::Rectangle);
    handle_left_button_down(&mut ov, &mut st, (440, 290));
    handle_mouse_move(&mut ov, &mut st, (540, 380));
    handle_left_button_up(&mut ov, &mut st, (540, 380));
    let expanded = current_selection_rect(&ov).expect("expanded sel");
    assert!(expanded.right >= 540 && expanded.bottom >= 380);
}

#[test]
fn live_preview_and_right_click_layered_fallback_and_beauty_ssot_work() {
    use crate::capture::live_window::live_preview::build_live_preview_element;
    use crate::capture::live_window::popover_widgets::beauty_bg_swatch_colors;
    use t3k_capture_markup::{BeautyBackgroundType, resolve_beauty_palette_rgb};

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    set_selection_rect(&mut ov, RectI::new(100, 100, 500, 400));
    ov.select_markup_tool(MarkupTool::Rectangle);

    // 1) 拖拽期实时预览产出草稿图元
    let mut st = CaptureInteractionState {
        drawing_markup: true,
        drag_origin: (150, 150),
        current_pt: (280, 240),
        ..Default::default()
    };
    let draft = build_live_preview_element(&ov, &st, false).expect("live draft");
    assert_eq!(draft.tool, MarkupTool::Rectangle);
    assert_eq!(draft.start_pt, PointI::new(150, 150));
    assert_eq!(draft.end_pt, PointI::new(280, 240));
    st.drawing_markup = false;

    // 2) 右键逐层回退：工具激活 -> 退工具 -> 仍有选区 -> 清选区 -> 无选区 -> 关闭
    assert_eq!(handle_right_button_up(&mut ov, &mut st, (200, 200)), RightClickOutcome::Redraw);
    assert!(ov.active_tool.is_none());
    assert!(current_selection_rect(&ov).is_some());
    assert_eq!(handle_right_button_up(&mut ov, &mut st, (200, 200)), RightClickOutcome::Redraw);
    assert!(current_selection_rect(&ov).is_none());
    assert_eq!(
        handle_right_button_up(&mut ov, &mut st, (200, 200)),
        RightClickOutcome::CloseWithCancel
    );

    // 3) 美化外壳 8 套预设圆球色板与 SSOT 完全对齐
    for bg in [
        BeautyBackgroundType::StudioSlate,
        BeautyBackgroundType::PaperChalk,
        BeautyBackgroundType::SilkMist,
        BeautyBackgroundType::MidnightGraphite,
        BeautyBackgroundType::PureMinimal,
        BeautyBackgroundType::AiryGlacier,
        BeautyBackgroundType::DuskMountains,
        BeautyBackgroundType::MistyLakeDawn,
    ] {
        let (c1, c3) = beauty_bg_swatch_colors(bg);
        let spec = resolve_beauty_palette_rgb(bg);
        assert!((c1.r * 255.0 - spec.c1[0] as f32).abs() < 1.0);
        assert!((c3.b * 255.0 - spec.c3[2] as f32).abs() < 1.0);
    }
}

#[test]
fn drag_release_capture_loss_and_missed_lbuttonup_self_heal_prevent_loupe_residue() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 3456, 2160),
        ..Default::default()
    };
    ov.begin_session(
        SelectorClientRole::Screenshot,
        RectI::new(0, 0, 3456, 2160),
        &[RectI::new(0, 0, 3456, 2160)],
        &[1.62],
        None,
    );
    assert!(!ov.scene.dragging);
    let mut st = CaptureInteractionState::default();

    // 1) 正常拖拽 -> 松手：dragging 立即清零，允许工具栏呈现、关闭放大镜
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (260, 180)), MouseDownOutcome::Handled);
    assert!(ov.scene.dragging);
    assert!(is_pointer_drag_active(&st));
    let (_, healed_during_drag) = handle_mouse_move_with_buttons(&mut ov, &mut st, (780, 540), true);
    assert!(!healed_during_drag);
    assert!(ov.scene.dragging);
    assert_eq!(handle_left_button_up(&mut ov, &mut st, (780, 540)), MouseDownOutcome::Handled);
    assert!(!ov.scene.dragging);
    assert!(!st.dragging_select);
    assert!(!is_pointer_drag_active(&st));
    assert_eq!(current_selection_rect(&ov), Some(RectI::new(260, 180, 780, 540)));

    // 2) 若 WM_LBUTTONUP 丢失（收到 lbutton_down=false 的 WM_MOUSEMOVE），自动自愈收敛选区并退出放大镜
    ov.selector.selection = None;
    ov.scene.drag_start = (0, 0);
    ov.scene.drag_end = (0, 0);
    let _ = handle_left_button_down(&mut ov, &mut st, (220, 140));
    let (_, healed_mid) = handle_mouse_move_with_buttons(&mut ov, &mut st, (500, 340), true);
    assert!(!healed_mid);
    let (_, healed_after) = handle_mouse_move_with_buttons(&mut ov, &mut st, (780, 480), false);
    assert!(healed_after);
    assert!(!ov.scene.dragging);
    assert!(!st.dragging_select);
    assert_eq!(current_selection_rect(&ov), Some(RectI::new(220, 140, 780, 480)));

    // 3) 8 向手柄拉伸遭遇 WM_CAPTURECHANGED / WM_CANCELMODE：
    //    [1.4] 选定态调手柄仅置 is_adjusting_selection，绝不置 scene.dragging 防误弹 Loupe！
    let _ = handle_left_button_down(&mut ov, &mut st, (780, 480));
    assert_eq!(st.resizing_handle, HitArea::RB);
    assert!(ov.is_adjusting_selection);
    assert!(!ov.scene.dragging);
    assert!(cancel_or_finalize_capture_loss(&mut ov, &mut st));
    assert!(!ov.is_adjusting_selection);
    assert!(!ov.scene.dragging);
    assert_eq!(st.resizing_handle, HitArea::None);
    assert!(ov.locked_toolbar_anchor.is_none());

    // 4) close() 必重置 scene.dragging
    ov.scene.dragging = true;
    ov.close();
    assert!(!ov.scene.dragging);
}

#[test]
fn toolbar_glass_gap_and_disabled_btn_preserve_selection_at_150_dpi_effective_scale() {
    use crate::capture::live_window::cursor_policy::{CaptureCursorKind, resolve_capture_cursor_kind};
    use crate::capture::live_window::toolbar_layout::{
        CaptureToolbarPreset, RecordToolbarExtras, ToolbarExtraContext, ToolbarLayoutInput,
        hidden_ids_for_preset, solve_toolbar_layout_full,
    };

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 3456, 2160),
        ..Default::default()
    };
    let monitors = [t3k_graphics::MonitorWorkArea::new(
        t3k_graphics::RectF::new(0.0, 0.0, 3456.0, 2088.0),
        1.62,
    )];
    ov.monitor_works = monitors.to_vec();
    ov.toolbar_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Standard);
    set_selection_rect(&mut ov, RectI::new(220, 140, 780, 480));

    let layout = solve_toolbar_layout_full(
        &ToolbarLayoutInput {
            selection: RectI::new(220, 140, 780, 480),
            mode: OverlayModeKind::Screenshot,
            lifecycle: OverlayLifecycleState::Selected,
            active_tool: None,
            prefs: &ov.preferences,
            can_undo: false,
            can_redo: false,
            has_annotations: false,
            beauty_enabled: false,
            watermark_enabled: false,
            aspect_ratio: ov.aspect_ratio,
            toolbar_order: &ov.toolbar_order,
            toolbar_hidden: &ov.toolbar_hidden,
            has_custom_origin: false,
            custom_origin: PointF::default(),
            monitors: &monitors,
            is_customizer_open: false,
            record_format_idx: 0,
            record_fps: 30,
            record_bitrate_mbps: 8,
            record_studio_mode: false,
            record_mic: true,
            record_sys: true,
        },
        RecordToolbarExtras::default(),
        None,
        &ToolbarExtraContext::default(),
    );
    let mosaic = layout.primary_buttons.iter().find(|b| b.custom_id == "mosaic").unwrap();
    let undo = layout.primary_buttons.iter().find(|b| b.custom_id == "undo").unwrap();
    let gap_pt = (
        ((mosaic.rect.right + undo.rect.left) * 0.5).round() as i32,
        ((layout.primary_rect.top + layout.primary_rect.bottom) * 0.5).round() as i32,
    );
    let disabled_undo_pt = (
        ((undo.rect.left + undo.rect.right) * 0.5).round() as i32,
        ((undo.rect.top + undo.rect.bottom) * 0.5).round() as i32,
    );

    let mut st = CaptureInteractionState {
        last_toolbar_layout: layout,
        ..Default::default()
    };

    // 点击 mosaic 与 undo 真实玻璃分隔间隙 -> 仅拦截消费，不清空选区、不激活工具、选区中心维持 SizeAll
    assert_eq!(handle_left_button_down(&mut ov, &mut st, gap_pt), MouseDownOutcome::Handled);
    assert_eq!(handle_left_button_up(&mut ov, &mut st, gap_pt), MouseDownOutcome::Handled);
    assert!(ov.active_tool.is_none());
    assert_eq!(current_selection_rect(&ov), Some(RectI::new(220, 140, 780, 480)));
    assert_eq!(resolve_capture_cursor_kind(&ov, &st, (500, 310)), CaptureCursorKind::SizeAll);

    // 点击禁用态 undo 按钮 -> 同样拦截消费，不清空选区、不激活工具
    assert_eq!(handle_left_button_down(&mut ov, &mut st, disabled_undo_pt), MouseDownOutcome::Handled);
    assert_eq!(handle_left_button_up(&mut ov, &mut st, disabled_undo_pt), MouseDownOutcome::Handled);
    assert!(ov.active_tool.is_none());
    assert_eq!(current_selection_rect(&ov), Some(RectI::new(220, 140, 780, 480)));
    assert_eq!(resolve_capture_cursor_kind(&ov, &st, (500, 310)), CaptureCursorKind::SizeAll);
}

#[test]
fn fast_4k_frosted_backdrop_respects_luminosity_corridor_and_runs_fast() {
    use crate::capture::live_window::popover_widgets::build_capture_frosted_backdrop_fast;
    use t3k_graphics::{ImageBuf, PixelFormat};

    let src = ImageBuf::filled_bgra(3456, 2160, PixelFormat::Bgra8Premul, [20, 40, 60, 255]).unwrap();
    let t0 = std::time::Instant::now();
    let light = build_capture_frosted_backdrop_fast(&src, false, false).expect("light backdrop");
    let elapsed_ms = t0.elapsed().as_millis();
    assert_eq!(light.width(), 512);
    assert_eq!(light.height(), 320);
    let lp = &light.row(160)[256 * 4..256 * 4 + 4];
    let light_luma = 0.2126 * lp[2] as f32 + 0.7152 * lp[1] as f32 + 0.0722 * lp[0] as f32;
    assert!(
        (215.0..=253.0).contains(&light_luma) && lp[3] == 255,
        "light backdrop luma={light_luma}, px={lp:?}"
    );

    let dark_src =
        ImageBuf::filled_bgra(3456, 2160, PixelFormat::Bgra8Premul, [245, 245, 245, 255]).unwrap();
    let dark = build_capture_frosted_backdrop_fast(&dark_src, true, true).expect("dark backdrop");
    assert_eq!(dark.width(), 384);
    assert_eq!(dark.height(), 240);
    let dp = &dark.row(120)[192 * 4..192 * 4 + 4];
    let dark_luma = 0.2126 * dp[2] as f32 + 0.7152 * dp[1] as f32 + 0.0722 * dp[0] as f32;
    assert!(
        (15.0..=60.0).contains(&dark_luma) && dp[3] == 255,
        "dark backdrop luma={dark_luma}, px={dp:?}"
    );

    eprintln!("[BENCH] 4K 3456x2160 fast frosted backdrop elapsed: {elapsed_ms} ms");
    // 即使在未优化 Debug 单测模式下也必须远低于 240ms，杜绝 4K 松手阻塞首帧
    assert!(
        elapsed_ms < 200,
        "4K fast frosted backdrop took too long: {elapsed_ms}ms"
    );
}

#[test]
fn tap_only_shift_cycles_loupe_format_and_cancels_on_repeat_chord_or_pointer() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_LSHIFT;

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.loupe_color_format = 0;
    let mut st = CaptureInteractionState::default();

    // 1) 纯轻触 Shift 按下 -> 松手 -> 切换格式并弹 1200ms Toast
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_LSHIFT.0, false, true, false, false, false);
    assert_eq!(ov.loupe_color_format, 0, "按下期间绝不提前切格式");
    assert_eq!(
        handle_key_up(&mut ov, &mut st, VK_SHIFT.0, false, false),
        KeyOutcome::Redraw
    );
    assert_eq!(ov.loupe_color_format, 1);
    assert!(!ov.loupe_toast_text.is_empty());
    assert!(ov.loupe_toast_until_ms > 0);

    // 2) 长按自动连发 (is_auto_repeat = true) 熔断，松手不切格式
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_SHIFT.0, false, true, false, false, false);
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_SHIFT.0, false, true, false, false, true);
    assert_eq!(
        handle_key_up(&mut ov, &mut st, VK_SHIFT.0, false, false),
        KeyOutcome::Ignored
    );
    assert_eq!(ov.loupe_color_format, 1);

    // 3) Shift+异键组合（如 Shift+1 锁比例）熔断，松手不切格式
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_SHIFT.0, false, true, false, false, false);
    let _ = handle_key_down_ex(&mut ov, &mut st, b'1' as u16, false, true, false, false, false);
    assert_eq!(
        handle_key_up(&mut ov, &mut st, VK_SHIFT.0, false, false),
        KeyOutcome::Ignored
    );
    assert_eq!(ov.loupe_color_format, 1);

    // 4) 按住 Shift 期间发生滚轮或鼠标按下 -> 熔断
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_SHIFT.0, false, true, false, false, false);
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (300, 300), false, true);
    assert_eq!(
        handle_key_up(&mut ov, &mut st, VK_SHIFT.0, false, false),
        KeyOutcome::Ignored
    );
    assert_eq!(ov.loupe_color_format, 1);
}

#[test]
fn ctrl_s_saves_as_and_shortcut_matrix_matches_main_policy() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_OEM_2, VK_OEM_COMMA, VK_OEM_PERIOD};

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    set_selection_rect(&mut ov, RectI::new(120, 120, 640, 480));
    let mut st = CaptureInteractionState::default();

    // 1) [3.2] Ctrl+S 必为另存为 (35)，绝不误切荧光笔 (27)；Ctrl+Shift+S 为快速保存 (24)
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, b'S' as u16, true, false, false, false, false),
        KeyOutcome::InvokeCommand(35)
    );
    assert_ne!(ov.active_tool, Some(MarkupTool::Highlight));
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, b'S' as u16, true, true, false, false, false),
        KeyOutcome::InvokeCommand(24)
    );

    // 2) Shift+/ (?) 展开快捷键表；无 Shift / 进入历史活画布而不触发展开
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, VK_OEM_2.0, false, true, false, false, false),
        KeyOutcome::ToggleHintExpand
    );
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, VK_OEM_2.0, false, false, false, false, false),
        KeyOutcome::Redraw
    );
    // 历史翻页 , / . 不崩溃
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_OEM_COMMA.0, false, false, false, false, false);
    let _ = handle_key_down_ex(&mut ov, &mut st, VK_OEM_PERIOD.0, false, false, false, false, false);

    // 3) 数字键 1..7 切换 7 色画笔，不切错工具
    let _ = handle_key_down_ex(&mut ov, &mut st, b'2' as u16, false, false, false, false, false);
    let c2 = ov.preferences.current_color;
    let _ = handle_key_down_ex(&mut ov, &mut st, b'5' as u16, false, false, false, false, false);
    assert_ne!(ov.preferences.current_color, c2);

    // 4) [4.7] 方向键/WASD 在有选中图元时优先平移图元而非整块选区，且 Backspace 可删除选中图元
    let mut el = MarkupElement::new(0, MarkupTool::Rectangle);
    el.start_pt = PointI::new(200, 200);
    el.end_pt = PointI::new(300, 280);
    let eid = ov.push_annotation(el);
    ov.selected_element_id = Some(eid);
    let sel_before = current_selection_rect(&ov).unwrap();
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, VK_RIGHT.0, false, false, false, false, false),
        KeyOutcome::Redraw
    );
    assert_eq!(current_selection_rect(&ov).unwrap(), sel_before);
    assert_eq!(ov.document.elements()[0].start_pt.x, 201);
    assert_eq!(
        handle_key_down_ex(&mut ov, &mut st, VK_BACK.0, false, false, false, false, false),
        KeyOutcome::Redraw
    );
    assert!(ov.document.is_empty());

    // 5) C 键已选区吸色同步更新画笔色；无选区开启 copyColorAutoExit 时自动退出
    let mut canvas =
        t3k_graphics::ImageBuf::filled_bgra(1920, 1080, t3k_graphics::PixelFormat::Bgra8Premul, [40, 160, 220, 255])
            .unwrap();
    ov.frozen_canvas = Some(std::sync::Arc::new(canvas.clone()));
    ov.cursor_pos = (300, 300);
    let _ = handle_key_down_ex(&mut ov, &mut st, b'C' as u16, false, false, false, false, false);
    assert_eq!(ov.preferences.current_color.r, 220);
    assert_eq!(ov.preferences.current_color.g, 160);
    assert_eq!(ov.preferences.current_color.b, 40);

    // 清空选区后按 C，遵循 copyColorAutoExit = true
    ov.selector.selection = None;
    ov.scene.drag_start = (0, 0);
    ov.scene.drag_end = (0, 0);
    ov.scene.lifecycle = OverlayLifecycleState::Selecting;
    ov.runtime_prefs.copy_color_auto_exit = true;
    let _ = &mut canvas;
    let color_out = handle_key_down_ex(&mut ov, &mut st, b'C' as u16, false, false, false, false, false);
    assert!(matches!(
        color_out,
        KeyOutcome::CloseOverlayAfterColorCopy | KeyOutcome::Redraw
    ));
}

#[test]
fn selection_space_pan_release_preserves_panned_rect_and_after_selection_action() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.runtime_prefs.after_selection_action = "copy".to_string();
    let mut st = CaptureInteractionState::default();

    // 拉框开始于 (100, 100)，拖到 (300, 260)，模拟按 Space 平移 (+120, +80) 到 (220, 180)..(420, 340)
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (100, 100)), MouseDownOutcome::Handled);
    handle_mouse_move(&mut ov, &mut st, (300, 260));
    ov.scene.drag_start = (220, 180);
    ov.scene.drag_end = (420, 340);

    // [2.3] 松手必须严格落定平移后的 drag_start/drag_end，绝不跳回 drag_origin (100, 100)！
    // 同时派发 afterSelectionAction="copy" -> InvokeId(25)
    let out = handle_left_button_up(&mut ov, &mut st, (420, 340));
    assert_eq!(out, MouseDownOutcome::InvokeId(25));
    assert_eq!(current_selection_rect(&ov), Some(RectI::new(220, 180, 420, 340)));
}

#[test]
fn text_enter_no_double_newline_empty_text_silent_delete_and_magnifier_shape_dpi() {
    use crate::capture::live_window::live_preview::build_element_from_drag;
    use t3k_capture_markup::NumberBadgeShape;

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.monitor_works = vec![t3k_graphics::MonitorWorkArea::new(
        t3k_graphics::RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0),
        1.5,
    )];
    set_selection_rect(&mut ov, RectI::new(100, 100, 900, 700));
    ov.scene.dpi_scale = 1.5;

    // 1) [4.5] VK_RETURN 仅插 1 个 \n，紧随的 WM_CHAR('\r') 必须被单源拦截绝不双插两行
    ov.select_markup_tool(MarkupTool::Text);
    let mut st = CaptureInteractionState::default();
    let _ = handle_left_button_down(&mut ov, &mut st, (220, 220));
    assert!(handle_char_input(&mut ov, 'A' as u32));
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::Redraw);
    assert!(!handle_char_input(&mut ov, '\r' as u32));
    assert!(handle_char_input(&mut ov, 'B' as u32));
    assert_eq!(ov.document.elements()[0].text, "A\nB");

    // 切走工具自动提交文本；新建空文本框直接 Esc 静默删除不留空图元
    ov.select_markup_tool(MarkupTool::Rectangle);
    assert!(ov.inline_text_edit.is_none());
    assert_eq!(ov.document.len(), 1);
    ov.select_markup_tool(MarkupTool::Text);
    let _ = handle_left_button_down(&mut ov, &mut st, (400, 260));
    assert_eq!(ov.document.len(), 2);
    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
    assert_eq!(ov.document.len(), 1, "空文本框取消必须静默删除");

    // 2) [1.6] / [4.2] 局部放大镜继承方镜 current_magnifier_shape + 真实 dpi_scale + Shift 同心
    ov.select_markup_tool(MarkupTool::Magnifier);
    ov.preferences.current_magnifier_shape = NumberBadgeShape::RoundedSquare;
    ov.preferences.magnifier_callout_mode = true;
    let callout_el = build_element_from_drag(
        &ov,
        MarkupTool::Magnifier,
        (300, 300),
        (300, 300),
        &[],
        false,
        false,
    )
    .expect("magnifier callout");
    assert_eq!(callout_el.number_shape, NumberBadgeShape::RoundedSquare);
    assert!((callout_el.dpi_scale - 1.5).abs() < 0.01);
    assert!(callout_el.magnifier_callout_mode);
    assert_ne!(callout_el.start_pt, callout_el.end_pt, "默认 8 向智能净空引出");

    let concentric_el = build_element_from_drag(
        &ov,
        MarkupTool::Magnifier,
        (300, 300),
        (380, 300),
        &[],
        true,
        false,
    )
    .expect("magnifier concentric");
    assert_eq!(concentric_el.number_shape, NumberBadgeShape::RoundedSquare);
    assert!(!concentric_el.magnifier_callout_mode, "Shift+拖拽强切原位同心放大镜");
    assert_eq!(concentric_el.start_pt, concentric_el.end_pt);
}

#[test]
fn right_click_reset_uses_reset_hard_and_eraser_coalesces_single_stroke_undo() {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    set_selection_rect(&mut ov, RectI::new(100, 100, 800, 600));
    let mut st = CaptureInteractionState::default();

    // 画一条横贯 (200, 300) -> (500, 300) 的多点自由画笔路径
    let mut pen = MarkupElement::new(0, MarkupTool::Pen);
    pen.thickness = 4.0;
    pen.pen_points = (0..=30).map(|i| PointI::new(200 + i * 10, 300)).collect();
    pen.start_pt = PointI::new(200, 300);
    pen.end_pt = PointI::new(500, 300);
    ov.push_annotation(pen);
    assert_eq!(ov.document.len(), 1);

    // [4.6] 橡皮擦在中段滑动两步：局部劈断路径且松手仅压入 1 条合并 Undo
    ov.select_markup_tool(MarkupTool::Eraser);
    ov.preferences.eraser_radius = 18;
    let _ = handle_left_button_down(&mut ov, &mut st, (350, 300));
    handle_mouse_move(&mut ov, &mut st, (365, 300));
    let _ = handle_left_button_up(&mut ov, &mut st, (365, 300));
    assert!(ov.document.len() >= 2, "橡皮擦应将中间段局部劈断为前后两段");
    assert!(ov.undo_annotation(), "单次 Undo 必须还原整笔擦除");
    assert_eq!(ov.document.len(), 1);

    // [4.14] 右键退出工具 -> 再右键重选必须 reset_hard 清空文档与 Undo/Redo 栈
    assert_eq!(handle_right_button_up(&mut ov, &mut st, (200, 200)), RightClickOutcome::Redraw);
    assert_eq!(handle_right_button_up(&mut ov, &mut st, (200, 200)), RightClickOutcome::Redraw);
    assert!(ov.document.is_empty());
    assert!(!ov.document.can_undo());
    assert!(!ov.document.can_redo());
}

#[test]
fn hist_063_palette_hover_ctrl_wheel_adjusts_hsv_brightness_and_shift_wheel_adjusts_opacity() {
    use crate::capture::live_window::toolbar_layout::{
        DEFAULT_TOOLBAR_ORDER, RecordToolbarExtras, ToolbarExtraContext, ToolbarLayoutInput,
        solve_toolbar_layout_full,
    };
    use t3k_capture_grab::AspectRatioPreset;
    use t3k_graphics::{MonitorWorkArea, RectF};

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    ov.scene.mode = OverlayModeKind::Screenshot;
    let sel = RectI::new(120, 120, 960, 680);
    set_selection_rect(&mut ov, sel);
    ov.select_markup_tool(MarkupTool::Arrow);
    let initial = MarkupColor::rgba(200, 80, 40, 200);
    ov.preferences.current_color = initial;
    ov.preferences.profile_for_mut(MarkupTool::Arrow).color = initial;

    let order: Vec<String> = DEFAULT_TOOLBAR_ORDER.iter().map(|s| (*s).to_string()).collect();
    let monitors = [MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1040.0), 1.0)];
    let layout = solve_toolbar_layout_full(
        &ToolbarLayoutInput {
            selection: sel,
            mode: OverlayModeKind::Screenshot,
            lifecycle: OverlayLifecycleState::Selected,
            active_tool: Some(MarkupTool::Arrow),
            prefs: &ov.preferences,
            can_undo: false,
            can_redo: false,
            has_annotations: false,
            beauty_enabled: false,
            watermark_enabled: false,
            aspect_ratio: AspectRatioPreset::Free,
            toolbar_order: &order,
            toolbar_hidden: &[],
            has_custom_origin: false,
            custom_origin: PointF::default(),
            monitors: &monitors,
            is_customizer_open: false,
            record_format_idx: 0,
            record_fps: 30,
            record_bitrate_mbps: 8,
            record_studio_mode: true,
            record_mic: false,
            record_sys: true,
        },
        RecordToolbarExtras::default(),
        None,
        &ToolbarExtraContext::default(),
    );
    let swatch_btn = layout
        .secondary_buttons
        .iter()
        .find(|b| b.is_palette_indicator)
        .expect("secondary bar palette indicator button");
    let pt = (
        ((swatch_btn.rect.left + swatch_btn.rect.right) * 0.5).round() as i32,
        ((swatch_btn.rect.top + swatch_btn.rect.bottom) * 0.5).round() as i32,
    );

    let mut st = CaptureInteractionState {
        last_toolbar_layout: layout,
        ..Default::default()
    };

    // 1) Ctrl+上滚：提升 HSV 亮度 V（保持 Alpha 不变）
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, pt, true, false);
    let brightened = ov.preferences.current_color;
    assert_eq!(brightened.a, 200, "Ctrl+滚轮调亮度不应改变透明度");
    assert!(
        brightened.r > initial.r && brightened.g > initial.g && brightened.b > initial.b,
        "Ctrl+上滚应同步提升 RGB 明度分量: before={initial:?}, after={brightened:?}"
    );

    // 2) Ctrl+下滚多次：降低 HSV 亮度 V（保持 Alpha 不变）
    handle_mouse_wheel_with_mods(&mut ov, &mut st, -120, pt, true, false);
    handle_mouse_wheel_with_mods(&mut ov, &mut st, -120, pt, true, false);
    let darkened = ov.preferences.current_color;
    assert_eq!(darkened.a, 200);
    assert!(darkened.r < brightened.r);

    // 3) Shift+上滚：调节不透明度 Alpha（保持 RGB 不变）
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, pt, false, true);
    let op_up = ov.preferences.current_color;
    assert_eq!((op_up.r, op_up.g, op_up.b), (darkened.r, darkened.g, darkened.b));
    assert_eq!(op_up.a, 216);

    // 4) 普通滚轮：循环 7 色预设色板
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, pt, false, false);
    let cycled = ov.preferences.current_color;
    assert!(POPOVER_COLOR_PALETTE.iter().any(|c| c.r == cycled.r && c.g == cycled.g && c.b == cycled.b));
}

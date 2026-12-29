use super::*;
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

    // 内联编辑态下输入字符与 Enter 换行、w/a/s/d/Delete 绝不穿透关闭或微调选区
    let sel_before = current_selection_rect(&ov).unwrap();
    assert!(handle_char_input(&mut ov, 'a' as u32));
    assert!(handle_char_input(&mut ov, 'b' as u32));
    assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::Redraw);
    assert!(handle_char_input(&mut ov, 'c' as u32));
    assert_eq!(handle_key_down(&mut ov, VK_LEFT.0), KeyOutcome::Redraw);
    assert_eq!(handle_key_down(&mut ov, VK_DELETE.0), KeyOutcome::Redraw);
    assert_eq!(handle_key_down(&mut ov, b'W' as u16), KeyOutcome::Redraw);
    assert_eq!(handle_key_down(&mut ov, b'C' as u16), KeyOutcome::Redraw);
    assert_eq!(handle_key_down(&mut ov, 0x31), KeyOutcome::Redraw);
    assert_eq!(ov.document.len(), 1);
    assert_eq!(ov.document.elements()[0].text, "ab\n");
    assert_eq!(current_selection_rect(&ov).unwrap(), sel_before);

    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
    assert!(ov.inline_text_edit.is_none());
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

    // 撤销 1 次即恢复拖拽前起点，绝不每帧压入一条撤销栈
    assert!(ov.undo_annotation());
    let undone = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == arrow_id)
        .expect("arrow exists");
    assert_eq!(undone.start_pt, PointI::new(200, 220));
    assert!(ov.redo_annotation());

    // 2) 端点拖拽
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
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (200, 200), false, false);
    assert_eq!(ov.preferences.current_stroke_width, w_before);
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

    // 1) 提交 CurvedArrow 时保留曲线中点控制点 (pen_points.len() == 3) 并可拖动 SelectionHandle::Top
    ov.select_markup_tool(MarkupTool::CurvedArrow);
    let _ = handle_left_button_down(&mut ov, &mut st, (150, 200));
    handle_mouse_move(&mut ov, &mut st, (350, 200));
    handle_left_button_up(&mut ov, &mut st, (350, 200));
    assert_eq!(ov.document.len(), 1);
    let curved = ov.document.elements()[0].clone();
    assert_eq!(curved.pen_points.len(), 3);
    let ctrl_pt = curved.pen_points[1];
    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (ctrl_pt.x, ctrl_pt.y)),
        MouseDownOutcome::Handled
    );
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::Top));
    handle_mouse_move(&mut ov, &mut st, (ctrl_pt.x, ctrl_pt.y - 30));
    handle_left_button_up(&mut ov, &mut st, (ctrl_pt.x, ctrl_pt.y - 30));
    assert_eq!(ov.document.elements()[0].pen_points[1].y, ctrl_pt.y - 30);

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

    // 3) 8 向手柄拉伸遭遇 WM_CAPTURECHANGED / WM_CANCELMODE：立即清零 dragging 与锚点防卡死
    let _ = handle_left_button_down(&mut ov, &mut st, (780, 480));
    assert_eq!(st.resizing_handle, HitArea::RB);
    assert!(ov.scene.dragging);
    assert!(cancel_or_finalize_capture_loss(&mut ov, &mut st));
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

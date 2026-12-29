//! Round 2A-2 截图标注覆盖层全链路接线防回退测试套件（D-01 ~ D-23）。

use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, FREEHAND_DEFAULT_MIN_STEP_SQ, HitTestContext,
    MAGNIFIER_MAX_SCALE, MAGNIFIER_WHEEL_STEP, MarkupColor, MarkupElement, MarkupTool,
    NumberBadgeShape, NumberFormat, PointI, QUICK_PALETTE_COLORS, SliderPopupState,
    SliderPopupType, TextMarkupMode, append_freehand_sample_point, compute_corner_radius_handles,
    compute_magnifier_focus_handle_pt, compute_rotate_handle_geometry,
    compute_text_move_grip_rect, element_selection_box, hit_test_element_with_context,
    resolve_cubic_ribbon_points, resolve_curved_text_control_points,
};
use t3k_graphics::{MonitorWorkArea, RectF, RectI};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_OEM_4, VK_OEM_6};

use crate::capture::capture_overlay::{CaptureOverlayMultiMonitor, InlineTextEditState};
use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::live_window::drag_sprite::compute_element_screen_bounds;
use crate::capture::live_window::input_commands::{
    DoubleClickOutcome, RightClickOutcome, apply_toolbar_command,
    handle_left_button_double_click, handle_right_button_up,
};
use crate::capture::live_window::input_handler::{
    CaptureInteractionState, MouseDownOutcome, compute_highlight_ocr_text_spans,
    handle_left_button_down, handle_left_button_up, handle_mouse_move,
    handle_mouse_wheel_with_mods, set_selection_rect, sync_preferences_from_element,
};
use crate::capture::live_window::input_keyboard::{KeyOutcome, handle_key_down};
use crate::capture::live_window::live_preview::build_element_from_drag;
use crate::capture::live_window::popover_dropdown::{
    apply_dropdown_or_slider_action, apply_slider_popup_at_x,
};
use crate::capture::live_window::popovers::{
    PopoverHitAction, PopupClickOutcome, handle_active_popup_click_ex, layout_active_popup,
};
use crate::capture::live_window::prefs_io::preset_color_from_digit_vk;
use crate::capture::live_window::secondary_bar::QUICK_PALETTE_COLORS as SECONDARY_QUICK_PALETTE;
use crate::capture::live_window::toolbar_layout::ToolbarCommand;

fn make_overlay_with_selection(sel: RectI) -> CaptureOverlayMultiMonitor {
    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: RectI::new(0, 0, 1920, 1080),
        ..Default::default()
    };
    ov.active = true;
    set_selection_rect(&mut ov, sel);
    ov
}

#[test]
fn d01_d02_d09_d17_freehand_continuous_draw_shift_ortho_and_eraser_clear() {
    let mut ov = make_overlay_with_selection(RectI::new(100, 100, 900, 700));
    let mut st = CaptureInteractionState::default();

    // 1. 自由画笔 / 荧光笔 / 自由涂抹打码·模糊·消除落笔均不自动选中（D-01）
    ov.select_markup_tool(MarkupTool::Pen);
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (180, 180)), MouseDownOutcome::Handled);
    handle_mouse_move(&mut ov, &mut st, (280, 280));
    handle_mouse_move(&mut ov, &mut st, (380, 380));
    handle_left_button_up(&mut ov, &mut st, (380, 380));
    assert_eq!(ov.document.len(), 1);
    assert_eq!(ov.selected_element_id, None, "Pen 落笔后绝不可自动选中弹出方框");

    // 2. 第二笔起笔落在第一笔外接矩形空白右上角 (375, 185)，顺滑开始第二笔绝不被旧画笔劫持
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (375, 185)), MouseDownOutcome::Handled);
    assert!(st.drawing_markup, "第二笔必须顺滑开始绘制而非选中第一笔");
    assert_eq!(st.dragging_element_id, None);
    handle_mouse_move(&mut ov, &mut st, (420, 240));
    handle_left_button_up(&mut ov, &mut st, (420, 240));
    assert_eq!(ov.document.len(), 2);
    assert_eq!(ov.selected_element_id, None);

    // 3. 事后显式选中自由画笔，其外接矩形空白四角绝不命中任何缩放手柄（D-02）
    let first_pen = &ov.document.elements()[0];
    let hit_empty_corner = hit_test_element_with_context(
        first_pen,
        PointI::new(380, 180),
        10,
        true,
        HitTestContext::default(),
    );
    assert_eq!(hit_empty_corner, None, "自由画笔选中态外接矩形空白角绝不可暴露隐形角柄");

    // 4. 荧光笔（自由）与自由涂抹 Mosaic / Blur / Inpaint 落笔后均不自动选中
    for tool in [
        MarkupTool::Highlight,
        MarkupTool::Mosaic,
        MarkupTool::Blur,
        MarkupTool::Inpaint,
    ] {
        ov.select_markup_tool(tool);
        if matches!(tool, MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint) {
            ov.preferences.effect_freehand_mode = true;
            ov.preferences.commit_user_edit_to_profile(tool);
        } else {
            ov.preferences.current_text_markup_mode = TextMarkupMode::Highlight;
        }
        let before = ov.document.len();
        handle_left_button_down(&mut ov, &mut st, (480, 220));
        handle_mouse_move(&mut ov, &mut st, (540, 260));
        handle_left_button_up(&mut ov, &mut st, (540, 260));
        assert_eq!(ov.document.len(), before + 1);
        assert_eq!(ov.selected_element_id, None, "{tool:?} 自由模式落笔不可自动选中");
    }

    // 5. D-17：自由采样点步长去重 + Shift 正交直线锁定
    let mut pts = vec![PointI::new(100, 100)];
    assert!(!append_freehand_sample_point(
        &mut pts,
        PointI::new(101, 101),
        false,
        FREEHAND_DEFAULT_MIN_STEP_SQ,
    ));
    assert_eq!(pts.len(), 1);
    assert!(append_freehand_sample_point(
        &mut pts,
        PointI::new(180, 112),
        true,
        FREEHAND_DEFAULT_MIN_STEP_SQ,
    ));
    assert_eq!(pts.last().copied(), Some(PointI::new(180, 100)), "Shift 必须锁为水平正交线");

    // 6. D-09：橡皮擦按下立刻清空残留 selected_element_id
    let mut rect = MarkupElement::new(0, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(600, 300);
    rect.end_pt = PointI::new(720, 400);
    let rid = ov.push_annotation(rect);
    assert_eq!(ov.selected_element_id, Some(rid));
    ov.select_markup_tool(MarkupTool::Eraser);
    handle_left_button_down(&mut ov, &mut st, (650, 350));
    assert_eq!(ov.selected_element_id, None, "橡皮擦按下必须立刻清除旧选中框");
    handle_left_button_up(&mut ov, &mut st, (650, 350));
}

#[test]
fn d03_d16_magnifier_dual_end_independent_drag_clamp_and_wheel_ssot() {
    let sel = RectI::new(100, 100, 900, 700);
    let mut ov = make_overlay_with_selection(sel);
    let mut st = CaptureInteractionState::default();

    let mut mag = MarkupElement::new(0, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(260, 260);
    mag.end_pt = PointI::new(560, 420);
    mag.magnifier_radius = 60;
    mag.magnifier_radius_y = 60;
    mag.magnifier_scale = 2.0;
    mag.number_shape = NumberBadgeShape::Circle;
    mag.dpi_scale = 2.0;
    let mag_id = ov.push_annotation(mag);

    // drag_sprite 屏幕包围盒基于 dirty_bounds()，必须同时包含源点 start_pt(260,260) 与镜面 (560,420)
    let dirty_scr = compute_element_screen_bounds(
        ov.document.elements().iter().find(|e| e.id == mag_id).unwrap(),
        2.0,
    )
    .expect("magnifier must have dirty screen bounds");
    assert!(dirty_scr.left <= 260.0 && dirty_scr.top <= 260.0);
    assert!(dirty_scr.right >= 560.0 && dirty_scr.bottom >= 420.0);

    // 1. 未选中态下仍可直接拖拽分离源点靶心 FocusSource（仅移 start_pt，且被选区边界夹紧）
    ov.selected_element_id = None;
    ov.select_markup_tool(MarkupTool::Magnifier);
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (260, 260)), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_id, Some(mag_id));
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::FocusSource));
    handle_mouse_move(&mut ov, &mut st, (40, 50)); // 故意拖出选区左上角
    handle_left_button_up(&mut ov, &mut st, (40, 50));
    let after_src = ov.document.elements().iter().find(|e| e.id == mag_id).unwrap();
    assert_eq!(after_src.end_pt, PointI::new(560, 420), "拖源点绝不可移动镜面");
    assert!(after_src.start_pt.x >= sel.left && after_src.start_pt.y >= sel.top, "源点必须夹紧选区内");

    // 2. 引出态拖镜面内部命中 LensOffset：仅移动镜面 end_pt，源点纹丝不动
    let saved_src = after_src.start_pt;
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (560, 420)), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::LensOffset));
    handle_mouse_move(&mut ov, &mut st, (640, 460));
    handle_left_button_up(&mut ov, &mut st, (640, 460));
    let after_lens = ov.document.elements().iter().find(|e| e.id == mag_id).unwrap();
    assert_eq!(after_lens.start_pt, saved_src, "拖镜面绝不可移动源点");
    assert_eq!(after_lens.end_pt, PointI::new(640, 460));

    // 3. 四边独立半轴拉伸：按 dpi_scale=2.0 归一化 rx 独立变化而 ry 保持不变
    let lens_rect = after_lens.magnifier_lens_rect();
    let right_mid = (lens_rect.right, (lens_rect.top + lens_rect.bottom) / 2);
    let rx_before = after_lens.magnifier_radius;
    let ry_before = after_lens.magnifier_radius_y;
    assert_eq!(handle_left_button_down(&mut ov, &mut st, right_mid), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::Right));
    handle_mouse_move(&mut ov, &mut st, (right_mid.0 + 40, right_mid.1));
    handle_left_button_up(&mut ov, &mut st, (right_mid.0 + 40, right_mid.1));
    let after_resize = ov.document.elements().iter().find(|e| e.id == mag_id).unwrap();
    assert_eq!(after_resize.magnifier_radius, rx_before + 20, "rx 必须除以 dpi_scale=2.0");
    assert_eq!(after_resize.magnifier_radius_y, ry_before, "横拉右边柄绝不可改变 ry");

    // 4. 同心态放大镜拖 -55° 青翠靶心一键切入引出态
    let mut conc = MarkupElement::new(0, MarkupTool::Magnifier);
    conc.start_pt = PointI::new(400, 340);
    conc.end_pt = PointI::new(400, 340);
    conc.magnifier_radius = 50;
    conc.magnifier_radius_y = 50;
    conc.dpi_scale = 1.0;
    let conc_id = ov.push_annotation(conc);
    let conc_ref = ov.document.elements().iter().find(|e| e.id == conc_id).unwrap().clone();
    let cyan_pt = compute_magnifier_focus_handle_pt(&conc_ref, 1.0);
    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (cyan_pt.x, cyan_pt.y)),
        MouseDownOutcome::Handled
    );
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::LensOffset));
    handle_mouse_move(&mut ov, &mut st, (cyan_pt.x + 120, cyan_pt.y + 40));
    handle_left_button_up(&mut ov, &mut st, (cyan_pt.x + 120, cyan_pt.y + 40));
    let pulled = ov.document.elements().iter().find(|e| e.id == conc_id).unwrap();
    assert!(pulled.is_magnifier_offset_callout(), "拖 -55° 青翠靶心必须一键拉出引出镜面");
    assert_eq!(pulled.start_pt, PointI::new(400, 340));

    // 5. D-16：滚轮步进严格对齐 MAGNIFIER_WHEEL_STEP (0.25) 与上限 MAGNIFIER_MAX_SCALE (6.0)
    ov.selected_element_id = Some(conc_id);
    ov.preferences.dynamic_magnifier_scale = 2.0;
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (500, 360), false, false);
    assert!((ov.preferences.dynamic_magnifier_scale - (2.0 + MAGNIFIER_WHEEL_STEP)).abs() < 0.01);
    for _ in 0..30 {
        handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (500, 360), false, false);
    }
    assert!((ov.preferences.dynamic_magnifier_scale - MAGNIFIER_MAX_SCALE).abs() < 0.01);
}

#[test]
fn d04_d06_d07_d08_d21_d22_d23_per_tool_isolation_slider_and_dirty_sync() {
    let mut ov = make_overlay_with_selection(RectI::new(100, 100, 900, 700));
    let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
    let anchor = RectF::new(200.0, 500.0, 260.0, 532.0);

    // 1. D-04 / D-07：修改 Pen 颜色、粗细与平滑曲线，绝不串台到 Arrow / Number / Rectangle
    ov.select_markup_tool(MarkupTool::Pen);
    let blue = MarkupColor::rgba(37, 99, 235, 255);
    apply_toolbar_command(&mut ov, ToolbarCommand::SelectColor(blue));
    apply_toolbar_command(&mut ov, ToolbarCommand::ToggleCurveMode);
    assert!(ov.preferences.profile_for(MarkupTool::Pen).smooth_curve);

    ov.select_markup_tool(MarkupTool::Arrow);
    assert_ne!(ov.preferences.current_color, blue, "Pen 改蓝绝不可污染 Arrow 默认色");
    assert!(
        !ov.preferences.profile_for(MarkupTool::Arrow).smooth_curve,
        "Pen 平滑开关绝不可把 Arrow 强行变成曲线箭头（D-07）"
    );
    let built_arrow = build_element_from_drag(
        &ov,
        MarkupTool::Arrow,
        (200, 200),
        (360, 260),
        &[],
        false,
        false,
    )
    .expect("arrow element built");
    assert_eq!(built_arrow.tool, MarkupTool::Arrow, "新建箭头应保持直线 Arrow 而非 CurvedArrow");

    // 2. D-08：单击选中历史旧矩形只回显 effective_preferences_for_ui，绝不毒害 Rectangle 默认 Profile
    ov.select_markup_tool(MarkupTool::Rectangle);
    let default_rect_color = ov.preferences.profile_for(MarkupTool::Rectangle).color;
    let mut old_rect = MarkupElement::new(0, MarkupTool::Rectangle);
    old_rect.start_pt = PointI::new(200, 200);
    old_rect.end_pt = PointI::new(340, 300);
    old_rect.color = MarkupColor::rgba(111, 112, 113, 255);
    old_rect.thickness = 9.0;
    old_rect.shape_border_width = 9.0;
    let old_id = ov.push_annotation(old_rect.clone());
    ov.selected_element_id = Some(old_id);
    sync_preferences_from_element(&mut ov, &old_rect);
    assert_eq!(
        ov.effective_preferences_for_ui().current_color,
        MarkupColor::rgba(111, 112, 113, 255),
        "二级栏回显视图必须展示被选中历史图元的颜色"
    );
    assert_eq!(
        ov.preferences.profile_for(MarkupTool::Rectangle).color,
        default_rect_color,
        "单击选中旧图元绝不可篡改 Rectangle 默认 Profile"
    );
    ov.selected_element_id = None;

    // 3. D-06：矩形工具拖动 StrokeWidth 滑块必须同步更新 current_shape_border_width 与新建图元渲染粗细
    ov.select_markup_tool(MarkupTool::Rectangle);
    ov.set_active_popup_with_anchor(
        ActiveCapturePopup::SliderPopup(SliderPopupState {
            kind: SliderPopupType::StrokeWidth,
            ..Default::default()
        }),
        anchor,
    );
    let (_, hits) = layout_active_popup(&ov, anchor, mon);
    let track = hits[0].rect;
    let out = handle_active_popup_click_ex(
        &mut ov,
        ((track.right - 2.0) as i32, ((track.top + track.bottom) * 0.5) as i32),
        anchor,
        mon,
        false,
    );
    assert!(matches!(out, PopupClickOutcome::StartedSliderDrag(_)));
    apply_slider_popup_at_x(&mut ov, SliderPopupType::StrokeWidth, track, 1.0, 12.0, track.right - 1.0);
    assert_eq!(ov.preferences.current_stroke_width, 12);
    assert_eq!(ov.preferences.current_shape_border_width, 12);
    let new_rect = build_element_from_drag(
        &ov,
        MarkupTool::Rectangle,
        (200, 200),
        (350, 320),
        &[],
        false,
        false,
    )
    .expect("rect element built");
    assert_eq!(new_rect.shape_border_width, 12.0);
    assert_eq!(new_rect.thickness, 12.0);

    // 4. D-08 / D-23：SelectMosaicType 置脏；DropdownNumberFormat 同步更新选中序号、保留选中态并置脏
    ov.prefs_dirty = false;
    apply_toolbar_command(&mut ov, ToolbarCommand::SelectMosaicType(1));
    assert!(ov.prefs_dirty, "SelectMosaicType 必须置脏触发落盘");

    ov.select_markup_tool(MarkupTool::Number);
    let mut num = MarkupElement::new(0, MarkupTool::Number);
    num.start_pt = PointI::new(320, 320);
    num.end_pt = num.start_pt;
    num.number_value = 1;
    num.number_format = NumberFormat::Arabic;
    let num_id = ov.push_annotation(num);
    ov.selected_element_id = Some(num_id);
    ov.prefs_dirty = false;
    assert_eq!(
        apply_dropdown_or_slider_action(
            &mut ov,
            &PopoverHitAction::DropdownNumberFormat(NumberFormat::UpperAlpha),
            anchor,
            anchor.left + 8.0,
        ),
        PopupClickOutcome::Consumed
    );
    assert_eq!(ov.selected_element_id, Some(num_id), "切换序号格式绝不可踢掉 selected_element_id");
    assert!(ov.prefs_dirty, "切换序号格式必须置脏");
    let updated_num = ov.document.elements().iter().find(|e| e.id == num_id).unwrap();
    assert_eq!(updated_num.number_format, NumberFormat::UpperAlpha);

    // 5. D-21：快捷键 1..7 预设色板与二级栏 7 色统一指向 QUICK_PALETTE_COLORS 单一事实源
    assert_eq!(SECONDARY_QUICK_PALETTE, QUICK_PALETTE_COLORS);
    for (idx, expected) in QUICK_PALETTE_COLORS.iter().enumerate() {
        let vk = 0x31u16 + idx as u16;
        assert_eq!(preset_color_from_digit_vk(vk), Some(*expected));
    }
}

#[test]
fn d05_d10_d11_d12_rotation_bezier_curve_handles_and_corner_radius() {
    let mut ov = make_overlay_with_selection(RectI::new(100, 100, 900, 700));
    let mut st = CaptureInteractionState::default();

    // 1. D-05：选中矩形拖拽顶部棒棒糖旋转柄 -> 旋转 + Toast -> 双击旋转柄归零 0°
    let mut rect = MarkupElement::new(0, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(300, 260);
    rect.end_pt = PointI::new(500, 400);
    rect.dpi_scale = 1.0;
    let rect_id = ov.push_annotation(rect.clone());
    ov.selected_element_id = Some(rect_id);
    let sel_box = element_selection_box(&rect);
    let rot_geom = compute_rotate_handle_geometry(sel_box, 0.0, 1.0, 1080);
    let knob = (
        rot_geom.knob_center_world.0.round() as i32,
        rot_geom.knob_center_world.1.round() as i32,
    );
    assert_eq!(handle_left_button_down(&mut ov, &mut st, knob), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::Rotate));
    handle_mouse_move(&mut ov, &mut st, (knob.0 + 90, knob.1 + 40));
    handle_left_button_up(&mut ov, &mut st, (knob.0 + 90, knob.1 + 40));
    let rotated = ov.document.elements().iter().find(|e| e.id == rect_id).unwrap().clone();
    assert!(rotated.rotation_deg.abs() > 5.0, "拖棒棒糖旋转柄必须改变 rotation_deg");
    assert!(!ov.loupe_toast_text.is_empty());

    let rot_geom2 = compute_rotate_handle_geometry(
        element_selection_box(&rotated),
        rotated.rotation_deg,
        1.0,
        1080,
    );
    let knob2 = (
        rot_geom2.knob_center_world.0.round() as i32,
        rot_geom2.knob_center_world.1.round() as i32,
    );
    assert_eq!(
        handle_left_button_double_click(&mut ov, &mut st, knob2),
        DoubleClickOutcome::Redraw
    );
    let reset_rect = ov.document.elements().iter().find(|e| e.id == rect_id).unwrap();
    assert!(reset_rect.rotation_deg.abs() < 0.01, "双击旋转柄必须一键归零至 0°");

    // 2. D-12：选中矩形拖拽内角圆角手柄增大圆角，双击内角柄切换直角/圆角
    let ch0 = compute_corner_radius_handles(sel_box, 0.0, 1.0)[0];
    let ch_pt = (ch0.x.round() as i32, ch0.y.round() as i32);
    assert_eq!(handle_left_button_down(&mut ov, &mut st, ch_pt), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::CornerRadius));
    handle_mouse_move(&mut ov, &mut st, (ch_pt.0 + 18, ch_pt.1 + 18));
    handle_left_button_up(&mut ov, &mut st, (ch_pt.0 + 18, ch_pt.1 + 18));
    let rounded = ov.document.elements().iter().find(|e| e.id == rect_id).unwrap().clone();
    assert!(rounded.corner_radius > 5.0, "拖内角柄必须增大圆角");
    let ch_now = compute_corner_radius_handles(sel_box, rounded.corner_radius, 1.0)[0];
    assert_eq!(
        handle_left_button_double_click(
            &mut ov,
            &mut st,
            (ch_now.x.round() as i32, ch_now.y.round() as i32),
        ),
        DoubleClickOutcome::Redraw
    );
    assert_eq!(
        ov.document.elements().iter().find(|e| e.id == rect_id).unwrap().corner_radius,
        0.0,
        "双击已有圆角的内角柄应一键归零直角"
    );

    // 3. D-11：CurvedText 拖动 C1 贝塞尔控制柄实时更新弯曲弧度
    let mut ct = MarkupElement::new(0, MarkupTool::CurvedText);
    ct.is_curved_text = true;
    ct.start_pt = PointI::new(200, 500);
    ct.end_pt = PointI::new(500, 500);
    ct.text = "曲线文字".to_string();
    let ct_id = ov.push_annotation(ct.clone());
    ov.selected_element_id = Some(ct_id);
    let c1 = resolve_curved_text_control_points(&ct)[1];
    assert_eq!(
        handle_left_button_down(&mut ov, &mut st, (c1.0.round() as i32, c1.1.round() as i32)),
        MouseDownOutcome::Handled
    );
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::BezierControl(1)));
    handle_mouse_move(&mut ov, &mut st, (c1.0.round() as i32, c1.1.round() as i32 - 50));
    handle_left_button_up(&mut ov, &mut st, (c1.0.round() as i32, c1.1.round() as i32 - 50));
    let ct_after = ov.document.elements().iter().find(|e| e.id == ct_id).unwrap();
    assert_eq!(ct_after.pen_points.len(), 4);
    assert!(ct_after.pen_points[1].y < c1.1.round() as i32 - 20);

    // 4. D-10：CubicRibbon 绿柄 + 多点折线中间顶点 PolylineVertex(1)
    let mut cr = MarkupElement::new(0, MarkupTool::Arrow);
    cr.arrow_style = ArrowStyle::CubicRibbon;
    cr.start_pt = PointI::new(220, 600);
    cr.end_pt = PointI::new(480, 600);
    let cr_id = ov.push_annotation(cr.clone());
    ov.selected_element_id = Some(cr_id);
    let cr_c1 = resolve_cubic_ribbon_points(&cr)[1];
    assert_eq!(
        handle_left_button_down(
            &mut ov,
            &mut st,
            (cr_c1.0.round() as i32, cr_c1.1.round() as i32),
        ),
        MouseDownOutcome::Handled
    );
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::BezierControl(1)));
    handle_mouse_move(&mut ov, &mut st, (cr_c1.0.round() as i32, cr_c1.1.round() as i32 - 35));
    handle_left_button_up(&mut ov, &mut st, (cr_c1.0.round() as i32, cr_c1.1.round() as i32 - 35));
    assert_eq!(ov.document.elements().iter().find(|e| e.id == cr_id).unwrap().pen_points.len(), 4);

    let mut poly = MarkupElement::new(0, MarkupTool::Line);
    poly.is_multi_point = true;
    poly.start_pt = PointI::new(560, 560);
    poly.end_pt = PointI::new(760, 560);
    poly.pen_points = vec![
        PointI::new(560, 560),
        PointI::new(660, 520),
        PointI::new(760, 560),
    ];
    let poly_id = ov.push_annotation(poly);
    ov.selected_element_id = Some(poly_id);
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (660, 520)), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::PolylineVertex(1)));
    handle_mouse_move(&mut ov, &mut st, (660, 480));
    handle_left_button_up(&mut ov, &mut st, (660, 480));
    assert_eq!(
        ov.document.elements().iter().find(|e| e.id == poly_id).unwrap().pen_points[1],
        PointI::new(660, 480)
    );
}

#[test]
fn d13_d14_d15_d18_d19_d20_text_grip_ocr_spans_number_slot_esc_right_cancel_undo() {
    let mut ov = make_overlay_with_selection(RectI::new(100, 100, 900, 700));
    let mut st = CaptureInteractionState::default();

    // 1. D-18：零标注时激活画笔，按 1 次 Esc 一键直退 CloseOverlay
    ov.select_markup_tool(MarkupTool::Pen);
    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::CloseOverlay);

    // 2. D-13：文本编辑态顶边微晶拖拽抓手 TextMoveBorder 拖移不退出输入 + 调宽重算自动高度 + 双击边重置
    let mut txt = MarkupElement::new(0, MarkupTool::Text);
    txt.start_pt = PointI::new(220, 220);
    txt.end_pt = PointI::new(420, 260);
    txt.text = "这是一段用于测试自动折行与高度重算的长文本内容".to_string();
    txt.font_size = 20.0;
    txt.dpi_scale = 1.0;
    let txt_id = ov.push_annotation(txt.clone());
    ov.selected_element_id = Some(txt_id);
    ov.inline_text_edit = Some(InlineTextEditState {
        element_id: txt_id,
        caret_pos: txt.text.chars().count(),
        sel_range: None,
        blink_start_ms: 0,
    });
    let grip = compute_text_move_grip_rect(element_selection_box(&txt), 1.0)
        .expect("宽度足够时必须生成顶边抓手");
    let gx = (grip.left + grip.right) / 2;
    let gy = (grip.top + grip.bottom) / 2;
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (gx, gy)), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::TextMoveBorder));
    assert!(ov.inline_text_edit.is_some(), "拖顶边抓手绝不可退出内联文本编辑态");
    handle_mouse_move(&mut ov, &mut st, (gx + 40, gy + 30));
    handle_left_button_up(&mut ov, &mut st, (gx + 40, gy + 30));
    let moved_txt = ov.document.elements().iter().find(|e| e.id == txt_id).unwrap().clone();
    assert_eq!(moved_txt.start_pt, PointI::new(260, 250));
    assert!(ov.inline_text_edit.is_some());

    // 退出编辑后拖右边柄收窄宽度，验证自动折行增高 + 双击右边重置 text_max_width = 0.0
    ov.inline_text_edit = None;
    let tb = element_selection_box(&moved_txt);
    let h_before = tb.height();
    let r_mid = (tb.right, (tb.top + tb.bottom) / 2);
    assert_eq!(handle_left_button_down(&mut ov, &mut st, r_mid), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_handle, Some(SelectionHandle::Right));
    handle_mouse_move(&mut ov, &mut st, (tb.left + 80, r_mid.1));
    handle_left_button_up(&mut ov, &mut st, (tb.left + 80, r_mid.1));
    let narrow_txt = ov.document.elements().iter().find(|e| e.id == txt_id).unwrap().clone();
    assert!(narrow_txt.has_custom_text_width);
    assert!(narrow_txt.text_max_width > 0.0);
    assert!(
        element_selection_box(&narrow_txt).height() > h_before,
        "收窄文本框必须实时重算折行高度"
    );
    let ntb = element_selection_box(&narrow_txt);
    assert_eq!(
        handle_left_button_double_click(&mut ov, &mut st, (ntb.right, (ntb.top + ntb.bottom) / 2)),
        DoubleClickOutcome::Redraw
    );
    let auto_txt = ov.document.elements().iter().find(|e| e.id == txt_id).unwrap();
    assert!(!auto_txt.has_custom_text_width, "双击文本框边必须重置自动宽高标志");
    assert!(
        element_selection_box(auto_txt).width() > ntb.width(),
        "重置自动宽高后文本应自然展开"
    );

    // 3. D-14：荧光笔 OCR 逐行吸附 compute_highlight_ocr_text_spans
    let ocr_lines = vec![
        OcrLineBox {
            text: "First OCR Line".to_string(),
            rect: RectI::new(150, 400, 450, 424),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            text: "Second OCR Line".to_string(),
            rect: RectI::new(150, 434, 480, 458),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
    ];
    let spans = compute_highlight_ocr_text_spans(
        &ocr_lines,
        PointI::new(200, 410),
        PointI::new(360, 446),
    );
    assert_eq!(spans.len(), 2, "跨两行 OCR 划词必须生成 2 段精准贴行 span");
    assert_eq!(spans[0].left, 200);
    assert_eq!(spans[0].right, 450);
    assert_eq!(spans[1].left, 150);
    assert_eq!(spans[1].right, 360);

    // 4. D-15：非阿拉伯序号制式 (UpperAlpha) 下 [ / ] 与 Ctrl+滚轮更新对应槽位而不污染 Arabic 槽
    ov.select_markup_tool(MarkupTool::Number);
    ov.preferences.current_number_format = NumberFormat::UpperAlpha;
    ov.selected_element_id = None;
    let arabic_before = ov.document.peek_next_number_for(NumberFormat::Arabic);
    assert_eq!(handle_key_down(&mut ov, VK_OEM_6.0), KeyOutcome::Redraw); // ] +1 -> 2 ('B')
    assert_eq!(ov.document.peek_next_number_for(NumberFormat::UpperAlpha), 2);
    assert_eq!(ov.document.peek_next_number_for(NumberFormat::Arabic), arabic_before);
    handle_mouse_wheel_with_mods(&mut ov, &mut st, 120, (300, 300), true, false); // Ctrl+上滚 -> 3 ('C')
    assert_eq!(ov.document.peek_next_number_for(NumberFormat::UpperAlpha), 3);
    assert_eq!(handle_key_down(&mut ov, VK_OEM_4.0), KeyOutcome::Redraw); // [ -1 -> 2 ('B')
    assert_eq!(ov.document.peek_next_number_for(NumberFormat::UpperAlpha), 2);

    // 5. D-19：拖拽已有图元途中点击右键无损回滚快照且不压 Undo 栈
    let mut r = MarkupElement::new(0, MarkupTool::Rectangle);
    r.start_pt = PointI::new(500, 200);
    r.end_pt = PointI::new(640, 300);
    let rid = ov.push_annotation(r);
    ov.selected_element_id = Some(rid);
    let count_with_rect = ov.document.len();
    assert_eq!(handle_left_button_down(&mut ov, &mut st, (500, 250)), MouseDownOutcome::Handled);
    assert_eq!(st.dragging_element_id, Some(rid));
    handle_mouse_move(&mut ov, &mut st, (560, 290));
    assert_eq!(handle_right_button_up(&mut ov, &mut st, (560, 290)), RightClickOutcome::Redraw);
    assert_eq!(st.dragging_element_id, None);
    let restored = ov.document.elements().iter().find(|e| e.id == rid).unwrap();
    assert_eq!(restored.start_pt, PointI::new(500, 200), "右键必须无损回滚拖拽中图元");

    // 6. D-18 & D-20：有标注时 Esc 先退工具；Undo 清空陈旧选中态且撤销的是新增矩形本身（证明右键取消未污染 Undo 栈）
    ov.select_markup_tool(MarkupTool::Rectangle);
    assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
    assert_eq!(ov.active_tool, None);
    ov.selected_element_id = Some(rid);
    assert!(ov.undo_annotation());
    assert_eq!(ov.selected_element_id, None);
    assert_eq!(ov.document.len(), count_with_rect - 1, "右键取消拖拽绝不可污染 Undo 栈");
}

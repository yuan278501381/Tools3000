//! Round 2A 截图标注领域模型全量防回退回归测试（覆盖 D-01 ~ D-23 全部 5 大领域升级模块）。

#![cfg(feature = "windows-pal")]

use serde_json::json;
use t3k_capture_markup::{
    ArrowStyle, ElementDragOptions, FREEHAND_DEFAULT_MIN_STEP_SQ, HitTestContext, LineCapStyle,
    LineStyle, MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_SCALE, MAGNIFIER_WHEEL_STEP,
    MARKUP_PREFS_SCHEMA_VERSION, MagnifierCalloutStyle, MarkupColor, MarkupDocument,
    MarkupElement, MarkupPreferences, MarkupTool, NumberBadgeShape, NumberFormat, PointI,
    QUICK_PALETTE_COLORS, SelectionHandle, TextMarkupMode, TextReplaceBgMode,
    TextReplaceFontClass, ToolProfileKey, append_freehand_sample_point, apply_corner_radius_drag,
    apply_element_drag_handle, apply_element_drag_handle_with_options, apply_element_rotation_drag,
    apply_magnifier_drag_clamped, compute_arrow_or_line_curve_handle,
    compute_corner_radius_handles, compute_magnifier_focus_handle_pt,
    compute_rotate_handle_geometry, compute_text_move_grip_rect, hash_element_roi_key,
    hit_test_element, hit_test_element_with_context, hit_test_elements_with_selection,
    is_freehand_path_element, reset_element_rotation, reset_text_box_auto_size,
    resolve_cubic_ribbon_points, resolve_curved_text_control_points,
    resolve_snapped_rotation_angle, should_auto_select_after_commit, toggle_element_corner_radius,
};
use t3k_config::ConfigStore;
use t3k_graphics::RectI;

#[test]
fn selection_handle_extended_variants_and_helper_predicates() {
    assert!(SelectionHandle::LeftTop.is_box_resize_handle());
    assert!(SelectionHandle::LeftTop.is_corner_resize_handle());
    assert!(!SelectionHandle::LeftTop.is_edge_resize_handle());
    assert!(SelectionHandle::Right.is_edge_resize_handle());

    assert!(SelectionHandle::FocusSource.is_magnifier_handle());
    assert!(SelectionHandle::LensOffset.is_magnifier_handle());
    assert!(SelectionHandle::FocusSource.is_move_like());
    assert!(SelectionHandle::LensOffset.is_move_like());
    assert!(SelectionHandle::TextMoveBorder.is_move_like());
    assert!(SelectionHandle::Body.is_move_like());
    assert!(!SelectionHandle::Body.is_interactive_handle());
    assert!(SelectionHandle::Rotate.is_interactive_handle());
    assert!(SelectionHandle::CornerRadius.is_interactive_handle());

    assert_eq!(SelectionHandle::BezierControl(2).bezier_index(), Some(2));
    assert_eq!(SelectionHandle::Rotate.bezier_index(), None);
    assert!(SelectionHandle::BezierControl(1).is_curve_or_vertex_handle());
    assert!(SelectionHandle::PolylineVertex(3).is_curve_or_vertex_handle());
    assert_eq!(SelectionHandle::PolylineVertex(3).polyline_vertex_index(), Some(3));
    assert!(SelectionHandle::MidpointBend.is_curve_or_vertex_handle());
}

#[test]
fn freehand_commit_policy_zero_bbox_handles_sampling_and_roi_hash() {
    // 1. should_auto_select_after_commit 权威策略真值表（D-01）
    assert!(!should_auto_select_after_commit(&MarkupElement::new(1, MarkupTool::Pen)));
    for mode in [
        TextMarkupMode::Highlight,
        TextMarkupMode::WavyUnderline,
        TextMarkupMode::StraightUnderline,
        TextMarkupMode::RectRegion,
    ] {
        let mut hl = MarkupElement::new(2, MarkupTool::Highlight);
        hl.text_markup_mode = mode;
        assert!(!should_auto_select_after_commit(&hl), "Highlight mode={mode:?} must not auto-select");
    }

    let mut mos_free = MarkupElement::new(3, MarkupTool::Mosaic);
    mos_free.effect_freehand_mode = true;
    assert!(!should_auto_select_after_commit(&mos_free));
    assert!(is_freehand_path_element(&mos_free));

    let mut mos_rect = MarkupElement::new(4, MarkupTool::Mosaic);
    mos_rect.effect_freehand_mode = false;
    assert!(should_auto_select_after_commit(&mos_rect));
    assert!(!is_freehand_path_element(&mos_rect));

    let mut blur_free = MarkupElement::new(5, MarkupTool::Blur);
    blur_free.effect_freehand_mode = true;
    assert!(!should_auto_select_after_commit(&blur_free));
    assert!(is_freehand_path_element(&blur_free));

    let mut blur_rect = MarkupElement::new(6, MarkupTool::Blur);
    blur_rect.effect_freehand_mode = false;
    assert!(should_auto_select_after_commit(&blur_rect));

    for freehand in [false, true] {
        let mut inp = MarkupElement::new(7, MarkupTool::Inpaint);
        inp.effect_freehand_mode = freehand;
        assert!(!should_auto_select_after_commit(&inp), "Inpaint freehand={freehand} must not auto-select");
        assert_eq!(is_freehand_path_element(&inp), freehand);
    }

    for tool in [
        MarkupTool::Rectangle,
        MarkupTool::RoundedRectangle,
        MarkupTool::Ellipse,
        MarkupTool::Line,
        MarkupTool::DashedLine,
        MarkupTool::Arrow,
        MarkupTool::CurvedArrow,
        MarkupTool::Number,
        MarkupTool::Spotlight,
        MarkupTool::Magnifier,
        MarkupTool::Text,
        MarkupTool::CurvedText,
        MarkupTool::TextReplace,
    ] {
        assert!(
            should_auto_select_after_commit(&MarkupElement::new(10, tool)),
            "{tool:?} should auto-select after commit"
        );
    }

    // 2. 自由路径类图元彻底禁止 8 向矩形角点缩放热区（D-02）
    let mut pen = MarkupElement::new(20, MarkupTool::Pen);
    pen.thickness = 4.0;
    pen.pen_points = vec![PointI::new(50, 50), PointI::new(150, 150), PointI::new(250, 250)];
    let mut hl_free = MarkupElement::new(21, MarkupTool::Highlight);
    hl_free.text_markup_mode = TextMarkupMode::Highlight;
    hl_free.pen_points = vec![PointI::new(50, 50), PointI::new(250, 250)];
    let mut mos_path = MarkupElement::new(22, MarkupTool::Mosaic);
    mos_path.effect_freehand_mode = true;
    mos_path.effect_brush_width = 16;
    mos_path.pen_points = vec![PointI::new(50, 50), PointI::new(250, 250)];

    for elem in [&pen, &hl_free, &mos_path] {
        assert!(is_freehand_path_element(elem));
        // 外接矩形的空白右上角 (250, 50)、左下角 (50, 250)、上中 (150, 50)、右中 (250, 150) 绝不能命中任何手柄
        for empty_corner in [
            PointI::new(250, 50),
            PointI::new(50, 250),
            PointI::new(150, 50),
            PointI::new(250, 150),
            PointI::new(150, 250),
            PointI::new(50, 150),
        ] {
            assert_eq!(
                hit_test_element(elem, empty_corner, 8, true),
                None,
                "freehand {:?} exposed bbox handle at {:?}",
                elem.tool,
                empty_corner
            );
        }
        // 真实笔迹中点 (150, 150) 仅命中 Body（哪怕 check_handles=true 也绝不返回缩放柄）
        assert_eq!(
            hit_test_element(elem, PointI::new(150, 150), 8, true),
            Some(SelectionHandle::Body)
        );
    }

    // 3. append_freehand_sample_point 最小步长去重 + Shift 正交直线锁定（D-17）
    let mut pts = Vec::new();
    assert!(append_freehand_sample_point(&mut pts, PointI::new(100, 100), false, FREEHAND_DEFAULT_MIN_STEP_SQ));
    // 仅偏移 (1, 1) -> dist_sq = 2 < 9，必须被去重过滤
    assert!(!append_freehand_sample_point(&mut pts, PointI::new(101, 101), false, FREEHAND_DEFAULT_MIN_STEP_SQ));
    assert_eq!(pts.len(), 1);
    // 偏移 (4, 0) -> dist_sq = 16 >= 9，有效追加
    assert!(append_freehand_sample_point(&mut pts, PointI::new(104, 100), false, FREEHAND_DEFAULT_MIN_STEP_SQ));
    assert_eq!(pts.len(), 2);
    // 按住 Shift 锁定水平正交线（|dx|=80 >= |dy|=12）
    assert!(append_freehand_sample_point(&mut pts, PointI::new(180, 112), true, FREEHAND_DEFAULT_MIN_STEP_SQ));
    assert_eq!(pts, vec![PointI::new(100, 100), PointI::new(180, 100)]);
    // 再切换至垂直主导（|dy|=90 > |dx|=15）
    assert!(append_freehand_sample_point(&mut pts, PointI::new(115, 190), true, FREEHAND_DEFAULT_MIN_STEP_SQ));
    assert_eq!(pts, vec![PointI::new(100, 100), PointI::new(100, 190)]);

    // 4. hash_element_roi_key 哈希首/中/尾与内部特征点防碰撞（D-17）
    let mut p_a = MarkupElement::new(30, MarkupTool::Mosaic);
    p_a.effect_freehand_mode = true;
    p_a.pen_points = vec![
        PointI::new(10, 10),
        PointI::new(50, 20),
        PointI::new(90, 30),
        PointI::new(130, 40),
        PointI::new(170, 50),
    ];
    let mut p_b = p_a.clone();
    // 保持点数、起点、终点完全不变，仅改中间点，哈希必须变化
    p_b.pen_points[2] = PointI::new(90, 80);
    assert_ne!(hash_element_roi_key(&p_a, 42), hash_element_roi_key(&p_b, 42));

    // 保持点数与尾点不变，仅改首点，哈希必须变化
    let mut p_c = p_a.clone();
    p_c.pen_points[0] = PointI::new(25, 15);
    assert_ne!(hash_element_roi_key(&p_a, 42), hash_element_roi_key(&p_c, 42));
}

#[test]
fn magnifier_dual_end_independent_model_clamping_and_dpi_radii() {
    // 0. 统一倍率常量 SSOT（D-16）
    assert!((MAGNIFIER_MIN_SCALE - 1.5).abs() < 1e-6);
    assert!((MAGNIFIER_MAX_SCALE - 6.0).abs() < 1e-6);
    assert!((MAGNIFIER_WHEEL_STEP - 0.25).abs() < 1e-6);

    let sel = RectI::new(0, 0, 800, 600);

    // 1. 引出态 bounding_box 严格只包镜面，绝不把 start_pt 和引出线框进来（D-03）
    let mut mag = MarkupElement::new(1, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(100, 100);
    mag.end_pt = PointI::new(400, 300);
    mag.magnifier_callout_mode = true;
    mag.magnifier_radius = 60;
    mag.magnifier_radius_y = 0;
    mag.dpi_scale = 1.0;

    let bbox = mag.bounding_box();
    assert_eq!(bbox, mag.magnifier_lens_rect());
    assert_eq!(bbox, RectI::new(340, 240, 460, 360));
    assert!(bbox.left > mag.start_pt.x + 200, "bounding_box must exclude start_pt!");

    // dirty_bounds 必须同时包含 start_pt 与镜面区域
    let dirty = mag.dirty_bounds();
    assert!(dirty.left <= mag.start_pt.x && dirty.top <= mag.start_pt.y);
    assert!(dirty.right >= bbox.right && dirty.bottom >= bbox.bottom);

    // 2. 分离态 focus handle 位于 start_pt；未选中态仍放行 start_pt 14*dpi 命中 FocusSource
    assert_eq!(compute_magnifier_focus_handle_pt(&mag, 1.0), mag.start_pt);
    assert_eq!(
        hit_test_element(&mag, PointI::new(108, 104), 6, false),
        Some(SelectionHandle::FocusSource)
    );
    // 引出态点击镜面内部返回 LensOffset（不再返回整体平移 Body）
    assert_eq!(
        hit_test_element(&mag, PointI::new(405, 305), 6, false),
        Some(SelectionHandle::LensOffset)
    );

    // 3. 拖 FocusSource 仅更新 start_pt，end_pt 纹丝不动，且夹紧在选区 [1, sel_w-1]
    let dragged_src = apply_magnifier_drag_clamped(
        &mag,
        SelectionHandle::FocusSource,
        -500,
        700,
        Some(sel),
        false,
    );
    assert_eq!(dragged_src.start_pt, PointI::new(1, 599));
    assert_eq!(dragged_src.end_pt, PointI::new(400, 300));

    // 4. 拖 LensOffset 仅更新 end_pt，start_pt 纹丝不动，且按 [rx, sel_w-rx] 夹紧选区
    let dragged_lens = apply_magnifier_drag_clamped(
        &mag,
        SelectionHandle::LensOffset,
        900,
        -500,
        Some(sel),
        false,
    );
    assert_eq!(dragged_lens.start_pt, PointI::new(100, 100));
    assert_eq!(dragged_lens.end_pt, PointI::new(740, 60));

    // 5. 同心态：focus handle 位于右上 -55° 弧线，点中返回 LensOffset，拖动自动切引出态拉出 end_pt
    let mut concentric = MarkupElement::new(2, MarkupTool::Magnifier);
    concentric.start_pt = PointI::new(300, 300);
    concentric.end_pt = PointI::new(300, 300);
    concentric.magnifier_callout_mode = false;
    concentric.magnifier_radius = 60;
    concentric.dpi_scale = 1.0;

    let focus_pt = compute_magnifier_focus_handle_pt(&concentric, 1.0);
    assert!(focus_pt.x > 300 && focus_pt.y < 300, "concentric focus handle must be on upper-right -55 deg arc: {focus_pt:?}");
    assert_eq!(
        hit_test_element(&concentric, focus_pt, 6, true),
        Some(SelectionHandle::LensOffset)
    );
    let pulled = apply_magnifier_drag_clamped(
        &concentric,
        SelectionHandle::LensOffset,
        140,
        -40,
        Some(sel),
        false,
    );
    assert!(pulled.magnifier_callout_mode);
    assert_eq!(pulled.start_pt, PointI::new(300, 300));
    assert_eq!(pulled.end_pt, PointI::new(440, 260));
    assert!(pulled.is_magnifier_offset_callout());

    // 6. 四边 L/R/T/B 拉伸自动展开 magnifier_radius_y==0 并严格除以 dpi_scale 独立改 rx/ry（D-16）
    let mut hidpi_mag = mag.clone();
    hidpi_mag.dpi_scale = 2.0;
    hidpi_mag.magnifier_radius = 60;
    hidpi_mag.magnifier_radius_y = 0;

    let stretched_x = apply_element_drag_handle_with_options(
        &hidpi_mag,
        SelectionHandle::Right,
        40, // 40 物理像素 / 2.0 DPI = +20 逻辑半径
        0,
        ElementDragOptions::default(),
    );
    assert_eq!(stretched_x.magnifier_radius, 80);
    assert_eq!(stretched_x.magnifier_radius_y, 60, "Y radius must initialize to 60 and remain unchanged");

    let stretched_y = apply_element_drag_handle_with_options(
        &stretched_x,
        SelectionHandle::Bottom,
        0,
        -20, // -20 物理像素 / 2.0 DPI = -10 逻辑半径
        ElementDragOptions::default(),
    );
    assert_eq!(stretched_y.magnifier_radius, 80);
    assert_eq!(stretched_y.magnifier_radius_y, 50);
    // 7. 圆角方镜 (`RoundedSquare`) 在引出态点击镜面角落仍命中 LensOffset，未选中点 start_pt 命中 FocusSource
    let mut sq_mag = mag.clone();
    sq_mag.number_shape = NumberBadgeShape::RoundedSquare;
    assert_eq!(
        hit_test_element(&sq_mag, PointI::new(450, 350), 6, false),
        Some(SelectionHandle::LensOffset)
    );
    assert_eq!(
        hit_test_element(&sq_mag, PointI::new(105, 105), 6, false),
        Some(SelectionHandle::FocusSource)
    );
}

#[test]
fn per_tool_16_profile_isolation_v1_migration_non_polluting_inspection_and_palette() {
    // 0. 全部 16 工具枚举往返解析 + 7 色单源对齐（D-21）
    assert_eq!(ToolProfileKey::ALL.len(), 16);
    for key in ToolProfileKey::ALL {
        assert_eq!(ToolProfileKey::parse_key(key.as_str()), Some(key));
        assert_eq!(ToolProfileKey::from_tool(key.representative_tool()), key);
    }
    assert_eq!(
        QUICK_PALETTE_COLORS,
        [
            MarkupColor::RED,
            MarkupColor::ORANGE,
            MarkupColor::YELLOW,
            MarkupColor::GREEN,
            MarkupColor::BLUE,
            MarkupColor::BLACK,
            MarkupColor::WHITE,
        ]
    );

    // 1. 跨工具彻底隔离（D-04, D-06, D-07, D-22）
    let mut prefs = MarkupPreferences::default();

    // 画笔设蓝色、细线 2px、虚线、开启平滑曲线
    prefs.select_tool(MarkupTool::Pen);
    prefs.current_color = MarkupColor::BLUE;
    prefs.current_stroke_width = 2;
    prefs.current_line_style = LineStyle::Dashed;
    prefs.current_smooth_curve = true;
    prefs.commit_user_edit_to_profile(MarkupTool::Pen);

    // 切到箭头：绝不被画笔污染（保持红、4px、实线、直箭头 smooth_curve=false！）
    prefs.select_tool(MarkupTool::Arrow);
    assert_eq!(prefs.current_color, MarkupColor::RED);
    assert_eq!(prefs.current_stroke_width, 4);
    assert_eq!(prefs.current_line_style, LineStyle::Solid);
    assert!(!prefs.current_smooth_curve, "Pen smooth_curve leaked into Arrow!");
    prefs.current_color = MarkupColor::GREEN;
    prefs.current_arrow_style = ArrowStyle::CubicRibbon;
    prefs.commit_user_edit_to_profile(MarkupTool::Arrow);

    // 切到矩形：修改粗细滑块（同步 current_shape_border_width）与圆角 18px（D-06）
    prefs.select_tool(MarkupTool::Rectangle);
    prefs.set_current_stroke_width(9);
    assert_eq!(prefs.current_stroke_width, 9);
    assert_eq!(prefs.current_shape_border_width, 9);
    prefs.current_element_corner_radius = 18.0;
    prefs.commit_user_edit_to_profile(MarkupTool::Rectangle);

    // 切到聚光灯：绝不继承矩形圆角 18px 或画笔蓝色
    prefs.select_tool(MarkupTool::Spotlight);
    assert!((prefs.current_element_corner_radius - 0.0).abs() < 1e-5);
    assert_eq!(prefs.current_color, MarkupColor::RED);
    prefs.current_element_corner_radius = 12.0;
    prefs.current_spotlight_dim_alpha = 0.72;
    prefs.commit_user_edit_to_profile(MarkupTool::Spotlight);

    // 隐私 3 工具（马赛克 / 模糊 / 智能消除）+ 橡皮擦彻底物理隔离（D-22）
    prefs.select_tool(MarkupTool::Mosaic);
    prefs.current_stroke_width = 10;
    prefs.effect_freehand_mode = true;
    prefs.effect_brush_width = 36;
    prefs.commit_user_edit_to_profile(MarkupTool::Mosaic);

    prefs.select_tool(MarkupTool::Blur);
    assert!(!prefs.effect_freehand_mode, "Mosaic freehand leaked into Blur");
    assert_eq!(prefs.current_stroke_width, 16);
    prefs.current_stroke_width = 26;
    prefs.effect_freehand_mode = false;
    prefs.effect_brush_width = 18;
    prefs.commit_user_edit_to_profile(MarkupTool::Blur);

    prefs.select_tool(MarkupTool::Inpaint);
    prefs.current_stroke_width = 8;
    prefs.effect_freehand_mode = true;
    prefs.effect_brush_width = 44;
    prefs.commit_user_edit_to_profile(MarkupTool::Inpaint);

    prefs.select_tool(MarkupTool::Eraser);
    prefs.eraser_radius = 30;
    prefs.commit_user_edit_to_profile(MarkupTool::Eraser);

    // 切回马赛克：自由涂抹态的粒度 10 与笔宽 36 毫发无损！
    prefs.select_tool(MarkupTool::Mosaic);
    assert!(prefs.effect_freehand_mode);
    assert_eq!(prefs.current_stroke_width, 10);
    assert_eq!(prefs.effect_brush_width, 36);

    // 原位改字与水印独立配置
    prefs.select_tool(MarkupTool::TextReplace);
    prefs.current_text_replace_font_class = TextReplaceFontClass::Monospace;
    prefs.current_text_replace_bg_mode = TextReplaceBgMode::CleanPlane;
    prefs.commit_user_edit_to_profile(MarkupTool::TextReplace);

    // 2. 临时检视快照不污染工具默认槽（D-08）
    prefs.select_tool(MarkupTool::Rectangle);
    assert_eq!(prefs.current_color, MarkupColor::RED);
    assert_eq!(prefs.current_shape_border_width, 9);

    let mut old_rect = MarkupElement::new(99, MarkupTool::Rectangle);
    old_rect.color = MarkupColor::BLACK;
    old_rect.shape_border_width = 2.0;
    old_rect.thickness = 2.0;
    old_rect.corner_radius = 3.0;
    old_rect.fill = true;

    let inspected = prefs.effective_for_ui(Some(&old_rect));
    assert_eq!(inspected.current_color, MarkupColor::BLACK);
    assert_eq!(inspected.current_shape_border_width, 2);
    assert!((inspected.current_element_corner_radius - 3.0).abs() < 1e-5);
    assert!(inspected.current_fill_mode);
    // 宿主 prefs 默认槽位 0 污染
    assert_eq!(prefs.current_color, MarkupColor::RED);
    assert_eq!(prefs.current_shape_border_width, 9);
    assert!((prefs.profile_for(MarkupTool::Rectangle).corner_radius - 18.0).abs() < 1e-5);
    assert!(!prefs.profile_for(MarkupTool::Rectangle).fill_mode);

    // 3. schemaVersion: 2 持久化与重载全量往返
    let cfg = ConfigStore::new();
    prefs.save_to_config(&cfg).unwrap();
    assert_eq!(
        cfg.get_or("/capture/markup/schemaVersion", 0u32),
        MARKUP_PREFS_SCHEMA_VERSION
    );

    let mut reloaded = MarkupPreferences::load_from_config(&cfg);
    reloaded.select_tool(MarkupTool::Pen);
    assert_eq!(reloaded.current_color, MarkupColor::BLUE);
    assert_eq!(reloaded.current_stroke_width, 2);
    assert_eq!(reloaded.current_line_style, LineStyle::Dashed);
    assert!(reloaded.current_smooth_curve);

    reloaded.select_tool(MarkupTool::Arrow);
    assert_eq!(reloaded.current_color, MarkupColor::GREEN);
    assert_eq!(reloaded.current_arrow_style, ArrowStyle::CubicRibbon);
    assert!(!reloaded.current_smooth_curve);

    reloaded.select_tool(MarkupTool::Rectangle);
    assert_eq!(reloaded.current_shape_border_width, 9);
    assert!((reloaded.current_element_corner_radius - 18.0).abs() < 1e-5);

    reloaded.select_tool(MarkupTool::Spotlight);
    assert!((reloaded.current_element_corner_radius - 12.0).abs() < 1e-5);
    assert!((reloaded.current_spotlight_dim_alpha - 0.72).abs() < 1e-3);

    reloaded.select_tool(MarkupTool::Mosaic);
    assert!(reloaded.effect_freehand_mode);
    assert_eq!(reloaded.current_stroke_width, 10);
    assert_eq!(reloaded.effect_brush_width, 36);

    reloaded.select_tool(MarkupTool::Blur);
    assert!(!reloaded.effect_freehand_mode);
    assert_eq!(reloaded.current_stroke_width, 26);
    assert_eq!(reloaded.effect_brush_width, 18);

    reloaded.select_tool(MarkupTool::Inpaint);
    assert!(reloaded.effect_freehand_mode);
    assert_eq!(reloaded.current_stroke_width, 8);
    assert_eq!(reloaded.effect_brush_width, 44);

    reloaded.select_tool(MarkupTool::Eraser);
    assert_eq!(reloaded.eraser_radius, 30);

    reloaded.select_tool(MarkupTool::TextReplace);
    assert_eq!(reloaded.current_text_replace_font_class, TextReplaceFontClass::Monospace);
    assert_eq!(reloaded.current_text_replace_bg_mode, TextReplaceBgMode::CleanPlane);

    // 4. 老配置 v1（无 toolProfiles）无损迁移测试
    let v1_cfg = ConfigStore::from_value(json!({
        "capture": {
            "markup": {
                "color": "#3b82f6",
                "strokeWidth": 6,
                "smoothCurve": true,
                "fillMode": false,
                "shapeBorderEnabled": true,
                "shapeFillColor": "#abcdef",
                "cornerRadius": 10.0,
                "families": {
                    "shapeLine": { "color": "#10b981", "strokeWidth": 5 },
                    "highlight": { "color": "#facc15", "strokeWidth": 4 },
                    "privacyBrush": { "strokeWidth": 20 },
                    "text": { "color": "#ffffff", "fontSize": 28 },
                    "magnifier": { "color": "#ef4444", "strokeWidth": 4 }
                },
                "toolStyles": {
                    "rectangle": { "fillMode": true, "shapeBorderEnabled": true, "shapeFillColor": "#112233" },
                    "ellipse": { "fillMode": false, "shapeBorderEnabled": true, "shapeFillColor": "#445566" },
                    "number": { "fillMode": true }
                },
                "magnifier": {
                    "scale": 3.5,
                    "radius": 80,
                    "calloutStyle": 3
                }
            }
        }
    }));
    let mut migrated = MarkupPreferences::load_from_config(&v1_cfg);
    assert_eq!(migrated.schema_version, MARKUP_PREFS_SCHEMA_VERSION);
    assert!(migrated.profile_for(MarkupTool::Rectangle).fill_mode);
    assert_eq!(
        migrated.profile_for(MarkupTool::Rectangle).fill_color,
        MarkupColor::rgba(0x11, 0x22, 0x33, 255)
    );
    assert!(!migrated.profile_for(MarkupTool::Ellipse).fill_mode);
    assert!(migrated.profile_for(MarkupTool::Number).fill_mode);
    assert!(migrated.profile_for(MarkupTool::Pen).smooth_curve);
    // 迁移时绝不将 v1 画笔平滑串给箭头
    assert!(!migrated.profile_for(MarkupTool::Arrow).smooth_curve);
    migrated.select_tool(MarkupTool::Magnifier);
    assert!((migrated.dynamic_magnifier_scale - 3.5).abs() < 1e-5);
    assert_eq!(migrated.dynamic_magnifier_radius, 80);
    assert_eq!(migrated.current_magnifier_callout_style, MagnifierCalloutStyle::CenterPointer);
    assert_eq!(migrated.current_magnifier_color, MarkupColor::rgba(0xef, 0x44, 0x44, 255));
}

#[test]
fn number_counter_set_next_number_for_all_5_formats() {
    let mut doc = MarkupDocument::new();
    doc.set_next_number_for(NumberFormat::UpperAlpha, 4); // D
    doc.set_next_number_for(NumberFormat::Roman, 9); // IX
    doc.set_next_number_for(NumberFormat::Chinese, 12); // 十二

    assert_eq!(doc.peek_next_number_for(NumberFormat::Arabic), 1);
    assert_eq!(doc.peek_next_number_for(NumberFormat::UpperAlpha), 4);
    assert_eq!(doc.peek_next_number_for(NumberFormat::Roman), 9);
    assert_eq!(doc.peek_next_number_for(NumberFormat::Chinese), 12);

    let mut n = MarkupElement::new(0, MarkupTool::Number);
    n.number_format = NumberFormat::UpperAlpha;
    n.number_value = 0;
    doc.push_element(n);
    assert_eq!(doc.elements()[0].number_value, 4);
    assert_eq!(NumberFormat::UpperAlpha.format_value(4), "D");
    assert_eq!(doc.peek_next_number_for(NumberFormat::UpperAlpha), 5);
    // 阿拉伯数字槽保持原位 1
    assert_eq!(doc.peek_next_number_for(NumberFormat::Arabic), 1);
}

#[test]
fn rotation_handles_snap_and_double_click_reset() {
    let mut rect = MarkupElement::new(1, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(200, 200);
    rect.end_pt = PointI::new(360, 300);
    rect.dpi_scale = 1.0;

    // 1. 顶部棒棒糖旋转柄命中 Rotate
    let rh = compute_rotate_handle_geometry(rect.bounding_box(), 0.0, 1.0, 800);
    assert!(!rh.flipped_to_bottom);
    let knob = PointI::new(
        rh.knob_center_world.0.round() as i32,
        rh.knob_center_world.1.round() as i32,
    );
    assert_eq!(
        hit_test_element_with_context(
            &rect,
            knob,
            6,
            true,
            HitTestContext {
                canvas_height: 800,
                is_editing_text: false,
            }
        ),
        Some(SelectionHandle::Rotate)
    );

    // 2. 四角外圈隐形旋转环带命中 Rotate（左上角外侧 10px 处）
    assert_eq!(
        hit_test_element(&rect, PointI::new(192, 192), 6, true),
        Some(SelectionHandle::Rotate)
    );

    // 3. 贴近画布顶边时旋转柄自动下翻到底部外侧
    let mut top_rect = rect.clone();
    top_rect.start_pt = PointI::new(200, 10);
    top_rect.end_pt = PointI::new(360, 90);
    let rh_flip = compute_rotate_handle_geometry(top_rect.bounding_box(), 0.0, 1.0, 800);
    assert!(rh_flip.flipped_to_bottom);
    assert!(rh_flip.knob_center_world.1 > 90.0);

    // 4. 拖拽旋转 + Shift 15° 吸附 + Alt 0.1° 微调 + 主轴轻磁吸 + 双击归零
    // 中心 (280, 250)：从正上方 (280, 150) [-90°] 顺时针拖至 (330, 180) [+35.5°] -> Shift 15° 吸附到 30°
    let (rot_shift_30, snap_shift_30) = apply_element_rotation_drag(
        &rect,
        PointI::new(280, 150),
        PointI::new(330, 180),
        true,
        false,
        &[],
    );
    assert!(snap_shift_30.snapped_to_cardinal);
    assert!(
        (rot_shift_30.rotation_deg - 30.0).abs() < 1e-4,
        "got {}",
        rot_shift_30.rotation_deg
    );

    // 顺时针拖至 (367, 200) [+60.1°] -> Shift 15° 吸附到 60°
    let (rot_shift, snap_shift) = apply_element_rotation_drag(
        &rect,
        PointI::new(280, 150),
        PointI::new(367, 200),
        true,
        false,
        &[],
    );
    assert!(snap_shift.snapped_to_cardinal);
    assert!((rot_shift.rotation_deg - 60.0).abs() < 1e-4, "got {}", rot_shift.rotation_deg);

    let snap_cardinal = resolve_snapped_rotation_angle(43.2, false, false, &[]);
    assert!(snap_cardinal.snapped_to_cardinal);
    assert!((snap_cardinal.angle_deg - 45.0).abs() < 1e-4);

    let snap_alt = resolve_snapped_rotation_angle(43.24, false, true, &[]);
    assert!(!snap_alt.snapped_to_cardinal);
    assert!((snap_alt.angle_deg - 43.2).abs() < 1e-3);

    let snap_img = resolve_snapped_rotation_angle(22.5, false, false, &[21.0]);
    assert!(snap_img.snapped_to_image_edge);
    assert!((snap_img.angle_deg - 21.0).abs() < 1e-4);

    let reset = reset_element_rotation(&rot_shift);
    assert_eq!(reset.rotation_deg, 0.0);

    // 不可旋转图元（Number）绝不命中 Rotate
    let mut num = MarkupElement::new(2, MarkupTool::Number);
    num.start_pt = PointI::new(280, 250);
    assert_ne!(hit_test_element(&num, PointI::new(280, 205), 6, true), Some(SelectionHandle::Rotate));
}

#[test]
fn curved_text_cubic_ribbon_sweep_fade_midpoint_polyline_corner_and_text_grip() {
    // 1. CurvedText 4 颗贝塞尔控制柄命中与拖拽（D-11）
    let mut ct = MarkupElement::new(1, MarkupTool::CurvedText);
    ct.start_pt = PointI::new(100, 200);
    ct.end_pt = PointI::new(340, 200);
    ct.text = "曲线文字".to_string();
    let cp = resolve_curved_text_control_points(&ct);
    for (idx, &(x, y)) in cp.iter().enumerate() {
        assert_eq!(
            hit_test_element(&ct, PointI::new(x.round() as i32, y.round() as i32), 8, true),
            Some(SelectionHandle::BezierControl(idx as u8)),
            "CurvedText handle {idx} missed"
        );
    }
    let ct_bent = apply_element_drag_handle(&ct, SelectionHandle::BezierControl(1), 15, -35);
    assert_eq!(ct_bent.pen_points.len(), 4);
    assert_eq!(ct_bent.pen_points[1].x, cp[1].0.round() as i32 + 15);
    assert_eq!(ct_bent.pen_points[1].y, cp[1].1.round() as i32 - 35);
    // 拖 P0 同步平移 C1 保持弧度切线
    let ct_p0 = apply_element_drag_handle(&ct_bent, SelectionHandle::BezierControl(0), 10, 20);
    assert_eq!(ct_p0.start_pt, ct_bent.pen_points[0].offset(10, 20));
    assert_eq!(ct_p0.pen_points[1], ct_bent.pen_points[1].offset(10, 20));

    // 2. CubicRibbon 挂在 MarkupTool::Arrow 上也能命中并拖动两颗绿柄 C1/C2（D-10）
    let mut ribbon = MarkupElement::new(2, MarkupTool::Arrow);
    ribbon.arrow_style = ArrowStyle::CubicRibbon;
    ribbon.start_pt = PointI::new(60, 120);
    ribbon.end_pt = PointI::new(260, 120);
    let rpts = resolve_cubic_ribbon_points(&ribbon);
    assert_eq!(
        hit_test_element(
            &ribbon,
            PointI::new(rpts[1].0.round() as i32, rpts[1].1.round() as i32),
            8,
            true
        ),
        Some(SelectionHandle::BezierControl(1))
    );
    assert_eq!(
        hit_test_element(
            &ribbon,
            PointI::new(rpts[2].0.round() as i32, rpts[2].1.round() as i32),
            8,
            true
        ),
        Some(SelectionHandle::BezierControl(2))
    );
    let ribbon_dragged =
        apply_element_drag_handle(&ribbon, SelectionHandle::BezierControl(2), 20, -30);
    assert_eq!(ribbon_dragged.pen_points.len(), 4);
    assert_eq!(
        ribbon_dragged.pen_points[2],
        PointI::new(rpts[2].0.round() as i32 + 20, rpts[2].1.round() as i32 - 30)
    );

    // 3. SweepFade（挂在 Arrow）与普通直线中点弯曲柄 MidpointBend 命中与反解控制点（D-10）
    let mut sf = MarkupElement::new(3, MarkupTool::Arrow);
    sf.arrow_style = ArrowStyle::SweepFade;
    sf.start_pt = PointI::new(50, 200);
    sf.end_pt = PointI::new(250, 200);
    let sf_mid = compute_arrow_or_line_curve_handle(&sf);
    assert_eq!(
        hit_test_element(&sf, sf_mid, 8, true),
        Some(SelectionHandle::MidpointBend)
    );

    let mut line = MarkupElement::new(4, MarkupTool::Line);
    line.start_pt = PointI::new(100, 100);
    line.end_pt = PointI::new(300, 100);
    line.has_custom_caps = true;
    line.end_cap = LineCapStyle::OpenArrow;
    assert_eq!(
        hit_test_element(&line, PointI::new(200, 100), 8, true),
        Some(SelectionHandle::MidpointBend)
    );
    let bent_line = apply_element_drag_handle(&line, SelectionHandle::MidpointBend, 0, -40);
    assert!(bent_line.smooth_curve);
    assert_eq!(bent_line.pen_points.len(), 3);
    // 曲线新中点应正好位于 (200, 60) -> 控制点 C.y = 2*60 - 100 = 20
    assert_eq!(bent_line.pen_points[1], PointI::new(200, 20));
    assert_eq!(compute_arrow_or_line_curve_handle(&bent_line), PointI::new(200, 60));

    // 4. 多点折线中间顶点 PolylineVertex(i) 命中与独立拖拽（D-10）
    let mut poly = MarkupElement::new(5, MarkupTool::Line);
    poly.is_multi_point = true;
    poly.start_pt = PointI::new(20, 20);
    poly.end_pt = PointI::new(220, 20);
    poly.pen_points = vec![
        PointI::new(20, 20),
        PointI::new(90, 80),
        PointI::new(160, 40),
        PointI::new(220, 20),
    ];
    assert_eq!(
        hit_test_element(&poly, PointI::new(90, 80), 8, true),
        Some(SelectionHandle::PolylineVertex(1))
    );
    assert_eq!(
        hit_test_element(&poly, PointI::new(160, 40), 8, true),
        Some(SelectionHandle::PolylineVertex(2))
    );
    let poly_moved = apply_element_drag_handle(&poly, SelectionHandle::PolylineVertex(1), 12, -18);
    assert_eq!(poly_moved.pen_points[1], PointI::new(102, 62));
    assert_eq!(poly_moved.pen_points[2], PointI::new(160, 40));

    // 5. 矩形 & 矩形聚光灯内角圆角柄 CornerRadius 命中与拖拽（D-12）
    let mut rect = MarkupElement::new(6, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(100, 100);
    rect.end_pt = PointI::new(300, 240);
    rect.corner_radius = 0.0;
    let chs = compute_corner_radius_handles(rect.bounding_box(), rect.corner_radius, 1.0);
    assert_eq!(chs.len(), 4);
    assert_eq!(
        hit_test_element(&rect, PointI::new(chs[0].x.round() as i32, chs[0].y.round() as i32), 6, true),
        Some(SelectionHandle::CornerRadius)
    );
    let rounded = apply_corner_radius_drag(&rect, 24, 24, 0);
    assert!((rounded.corner_radius - 24.0).abs() < 1e-4);
    let toggled_off = toggle_element_corner_radius(&rounded, 12.0);
    assert_eq!(toggled_off.corner_radius, 0.0);
    let toggled_on = toggle_element_corner_radius(&toggled_off, 12.0);
    assert!((toggled_on.corner_radius - 12.0).abs() < 1e-4);

    // 椭圆聚光灯不提供圆角柄，矩形聚光灯提供圆角柄
    let mut spot = MarkupElement::new(7, MarkupTool::Spotlight);
    spot.start_pt = PointI::new(100, 100);
    spot.end_pt = PointI::new(300, 240);
    spot.spotlight_ellipse = false;
    assert!(spot.supports_corner_radius_handles());
    spot.spotlight_ellipse = true;
    assert!(!spot.supports_corner_radius_handles());

    // 6. 文本框顶边微晶拖拽抓手 TextMoveBorder + 编辑态外围环带 + 自动宽高重置（D-13）
    let mut txt = MarkupElement::new(8, MarkupTool::Text);
    txt.start_pt = PointI::new(100, 120);
    txt.end_pt = PointI::new(320, 180);
    txt.text = "Hello World".to_string();
    txt.dpi_scale = 1.0;

    let grip = compute_text_move_grip_rect(RectI::new(100, 120, 320, 180), 1.0)
        .expect("wide textbox should expose top move grip");
    let grip_center = PointI::new((grip.left + grip.right) / 2, (grip.top + grip.bottom) / 2);
    assert_eq!(
        hit_test_element(&txt, grip_center, 6, true),
        Some(SelectionHandle::TextMoveBorder)
    );
    // 编辑态点击内部内容区返回 Body（定位光标），点击外围环带返回 TextMoveBorder（直接拖移）
    let edit_ctx = HitTestContext {
        canvas_height: 800,
        is_editing_text: true,
    };
    assert_eq!(
        hit_test_element_with_context(&txt, PointI::new(200, 150), 6, true, edit_ctx),
        Some(SelectionHandle::Body)
    );
    assert_eq!(
        hit_test_element_with_context(&txt, PointI::new(200, 186), 6, true, edit_ctx),
        Some(SelectionHandle::TextMoveBorder)
    );
    let moved_txt = apply_element_drag_handle(&txt, SelectionHandle::TextMoveBorder, 30, -20);
    assert_eq!(moved_txt.start_pt, PointI::new(130, 100));
    let widened_txt = apply_element_drag_handle(&txt, SelectionHandle::Right, 50, 0);
    assert!(widened_txt.has_custom_text_width);
    assert!((widened_txt.text_max_width - 270.0).abs() < 1e-4);
    let reset_txt = reset_text_box_auto_size(&widened_txt);
    assert!(!reset_txt.has_custom_text_width);
    assert_eq!(reset_txt.text_max_width, 0.0);

    // 未选中列表检测：普通直线未选中点击中点返回 Body
    let hit_list = hit_test_elements_with_selection(&[line], PointI::new(200, 100), 8, None);
    assert_eq!(hit_list.map(|h| h.handle), Some(SelectionHandle::Body));
}

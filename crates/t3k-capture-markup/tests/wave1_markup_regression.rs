//! Wave 1 矢量标注引擎、中文真字形导出、局部放大镜与美化外壳全量防回归集成测试。

#![cfg(feature = "windows-pal")]

use t3k_capture_markup::{
    ArrowStyle, BEAUTY_TORN_TOP, BeautyMacTheme, BeautyShell, BeautyShellOptions,
    BeautyShellStyle, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupDocument,
    MarkupElement, MarkupRasterizer, MarkupTool, NumberBadgeShape, NumberFormat, PointI,
    SelectionHandle, TextAlign, TextRasterStyle, build_curved_path_lut,
    compute_curved_text_bounds, draw_text_onto_canvas, hit_test_elements_with_selection,
    render_magnifier_element, resolve_curved_text_control_points, resolve_macos_shadow_margins,
    resolve_minimal_frame_margins,
};
use t3k_graphics::{ImageBuf, PixelFormat};

fn pixel_at(img: &ImageBuf, x: u32, y: u32) -> [u8; 4] {
    let row = img.row(y);
    let o = (x as usize) * 4;
    [row[o], row[o + 1], row[o + 2], row[o + 3]]
}

fn count_changed_pixels(img: &ImageBuf, bg: [u8; 4], tol: i32) -> usize {
    let mut n = 0usize;
    for y in 0..img.height() {
        let row = img.row(y);
        for x in 0..img.width() as usize {
            let o = x * 4;
            if (row[o] as i32 - bg[0] as i32).abs() > tol
                || (row[o + 1] as i32 - bg[1] as i32).abs() > tol
                || (row[o + 2] as i32 - bg[2] as i32).abs() > tol
            {
                n += 1;
            }
        }
    }
    n
}

fn glyph_signature(ch: &str) -> Vec<u8> {
    let mut canvas =
        ImageBuf::filled_bgra(96, 96, PixelFormat::Bgra8Straight, [255, 255, 255, 255]).unwrap();
    let style = TextRasterStyle {
        font_size: 40.0,
        color: MarkupColor::BLACK,
        ..Default::default()
    };
    draw_text_onto_canvas(&mut canvas, 16.0, 16.0, 72.0, 72.0, ch, &style, 0.0, None);
    let mut sig = Vec::with_capacity(96 * 96);
    for y in 0..96u32 {
        let row = canvas.row(y);
        for x in 0..96usize {
            sig.push(u8::from(row[x * 4] < 220));
        }
    }
    sig
}

#[test]
fn regression_4_1_chinese_directwrite_rasterization_is_real_glyphs_not_tofu() {
    let sig_yi = glyph_signature("一");
    let sig_zhong = glyph_signature("中");
    let sig_guo = glyph_signature("国");
    let ink_yi: usize = sig_yi.iter().map(|&v| v as usize).sum();
    let ink_zhong: usize = sig_zhong.iter().map(|&v| v as usize).sum();
    let ink_guo: usize = sig_guo.iter().map(|&v| v as usize).sum();
    assert!(ink_yi >= 30, "Chinese glyph '一' rendered blank: {ink_yi}");
    assert!(ink_zhong >= 80, "Chinese glyph '中' rendered blank: {ink_zhong}");
    assert!(ink_guo >= 120, "Chinese glyph '国' rendered blank: {ink_guo}");
    assert_ne!(sig_yi, sig_zhong, "'一' and '中' produced identical tofu bitmap");
    assert_ne!(sig_zhong, sig_guo, "'中' and '国' produced identical tofu bitmap");

    let bg =
        ImageBuf::filled_bgra(320, 180, PixelFormat::Bgra8Straight, [245, 245, 245, 255]).unwrap();
    let mut txt = MarkupElement::new(1, MarkupTool::Text);
    txt.start_pt = PointI::new(20, 20);
    txt.end_pt = PointI::new(260, 140);
    txt.text = "中文测试，标点！？\n第二行粗斜体".to_string();
    txt.font_size = 24.0;
    txt.font_bold = true;
    txt.font_italic = true;
    txt.text_align = TextAlign::Center;
    txt.text_max_width = 220.0;
    txt.color = MarkupColor::rgba(220, 38, 38, 255);
    txt.text_outline = true;
    txt.text_outline_color = MarkupColor::BLACK;
    txt.outline_thickness = 2.0;
    txt.text_shadow = true;

    let out = MarkupRasterizer::composite(&bg, &[txt]).unwrap();
    let changed = count_changed_pixels(&out, [245, 245, 245, 255], 10);
    assert!(changed >= 600, "Chinese multiline text export too sparse: {changed} px");
}

#[test]
fn regression_1_6_magnifier_shapes_layer_order_dpi_and_border_replicate() {
    let mut bg =
        ImageBuf::filled_bgra(320, 240, PixelFormat::Bgra8Straight, [230, 40, 40, 255]).unwrap();
    for y in 0..240u32 {
        let row = bg.row_mut(y);
        for x in 0..100usize {
            row[x * 4..x * 4 + 4].copy_from_slice(&[30, 210, 40, 255]);
        }
    }

    let mut mag_circle = MarkupElement::new(1, MarkupTool::Magnifier);
    mag_circle.start_pt = PointI::new(50, 120);
    mag_circle.end_pt = PointI::new(220, 120);
    mag_circle.magnifier_callout_mode = true;
    mag_circle.magnifier_callout_style = MagnifierCalloutStyle::CenterPointer;
    mag_circle.magnifier_radius = 40;
    mag_circle.magnifier_scale = 2.0;
    mag_circle.dpi_scale = 1.5;
    mag_circle.number_shape = NumberBadgeShape::Circle;
    mag_circle.color = MarkupColor::RED;

    let (rx_dpi, ry_dpi) = mag_circle.effective_magnifier_radii_px();
    assert!((rx_dpi - 60).abs() <= 1 && (ry_dpi - 60).abs() <= 1, "DPI radius not scaled: ({rx_dpi},{ry_dpi})");

    let mut out_circle = bg.clone();
    render_magnifier_element(&mut out_circle, &mag_circle);
    let center_px = pixel_at(&out_circle, 220, 120);
    assert!(
        center_px[1] > 180 && center_px[2] < 80,
        "callout line pierced through magnifier lens center! got BGRA={center_px:?}"
    );

    let mut mag_sq = mag_circle.clone();
    mag_sq.dpi_scale = 1.0;
    mag_sq.magnifier_radius = 44;
    mag_sq.number_shape = NumberBadgeShape::RoundedSquare;
    let mut mag_rd = mag_sq.clone();
    mag_rd.number_shape = NumberBadgeShape::Circle;

    let mut out_sq = bg.clone();
    let mut out_rd = bg.clone();
    render_magnifier_element(&mut out_sq, &mag_sq);
    render_magnifier_element(&mut out_rd, &mag_rd);
    let sq_corner_px = pixel_at(&out_sq, 220 + 34, 120 - 34);
    let rd_corner_px = pixel_at(&out_rd, 220 + 34, 120 - 34);
    assert!(sq_corner_px[1] > 150, "RoundedSquare lens missing corner fill: {sq_corner_px:?}");
    assert!(rd_corner_px[0] > 150 && rd_corner_px[1] < 100, "Circle lens leaked outside circle: {rd_corner_px:?}");

    let mut mag_edge = MarkupElement::new(2, MarkupTool::Magnifier);
    mag_edge.start_pt = PointI::new(1, 120);
    mag_edge.end_pt = PointI::new(180, 120);
    mag_edge.magnifier_radius = 36;
    mag_edge.magnifier_scale = 2.0;
    let mut out_edge = bg.clone();
    render_magnifier_element(&mut out_edge, &mag_edge);
    let left_inside = pixel_at(&out_edge, 180 - 20, 120);
    assert!(left_inside[1] > 160, "BORDER_REPLICATE failed, black edge artifact: {left_inside:?}");
}

#[test]
fn regression_4_2_4_3_three_layer_order_and_multi_spotlight_union() {
    let bg =
        ImageBuf::filled_bgra(260, 180, PixelFormat::Bgra8Straight, [240, 240, 240, 255]).unwrap();

    let mut s1 = MarkupElement::new(1, MarkupTool::Spotlight);
    s1.start_pt = PointI::new(20, 20);
    s1.end_pt = PointI::new(90, 90);
    s1.spotlight_dim_alpha = 0.65;
    s1.spotlight_border = false;

    let mut s2 = MarkupElement::new(2, MarkupTool::Spotlight);
    s2.start_pt = PointI::new(150, 20);
    s2.end_pt = PointI::new(220, 90);
    s2.spotlight_dim_alpha = 0.65;
    s2.spotlight_border = false;

    let mut fg = MarkupElement::new(3, MarkupTool::Rectangle);
    fg.start_pt = PointI::new(100, 120);
    fg.end_pt = PointI::new(140, 160);
    fg.fill = true;
    fg.shape_fill_color = MarkupColor::RED;
    fg.shape_border_enabled = false;

    let out = MarkupRasterizer::composite(&bg, &[fg, s1, s2]).unwrap();
    assert_eq!(pixel_at(&out, 55, 55)[2], 240, "spotlight 1 was dimmed by spotlight 2");
    assert_eq!(pixel_at(&out, 185, 55)[2], 240, "spotlight 2 was dimmed by spotlight 1");
    let dim_v = pixel_at(&out, 120, 55)[2];
    assert!((70..=105).contains(&dim_v), "unexpected dim alpha value (double-dim?): {dim_v}");
    let fg_px = pixel_at(&out, 120, 140);
    assert!(
        (fg_px[2] as i32 - MarkupColor::RED.r as i32).abs() <= 2
            && (fg_px[1] as i32 - MarkupColor::RED.g as i32).abs() <= 2
            && (fg_px[0] as i32 - MarkupColor::RED.b as i32).abs() <= 2,
        "foreground vector dimmed by spotlight: {fg_px:?}"
    );
}

#[test]
fn regression_4_4_4_8_caps_hollow_trim_shadow_isolation_sweep_fade_and_wavy() {
    let bg =
        ImageBuf::filled_bgra(260, 180, PixelFormat::Bgra8Straight, [250, 250, 250, 255]).unwrap();

    let plain_line = MarkupElement::new(1, MarkupTool::Line);
    assert_eq!(plain_line.end_cap, LineCapStyle::None);

    let mut rect_polluted = MarkupElement::new(2, MarkupTool::Rectangle);
    rect_polluted.start_pt = PointI::new(30, 30);
    rect_polluted.end_pt = PointI::new(90, 70);
    rect_polluted.fill = true;
    rect_polluted.shape_fill_color = MarkupColor::BLUE;
    rect_polluted.shape_border_enabled = false;
    rect_polluted.text_shadow = true;
    let out_rect = MarkupRasterizer::composite(&bg, &[rect_polluted]).unwrap();
    assert_eq!(pixel_at(&out_rect, 92, 73), [250, 250, 250, 255], "text_shadow leaked into Rectangle");

    let mut hollow_cap = MarkupElement::new(3, MarkupTool::Arrow);
    hollow_cap.start_pt = PointI::new(20, 90);
    hollow_cap.end_pt = PointI::new(180, 90);
    hollow_cap.thickness = 4.0;
    hollow_cap.color = MarkupColor::RED;
    hollow_cap.has_custom_caps = true;
    hollow_cap.end_cap = LineCapStyle::HollowCircle;
    let out_hc = MarkupRasterizer::composite(&bg, &[hollow_cap]).unwrap();
    let hc_center = pixel_at(&out_hc, 173, 90);
    assert!(hc_center[0] > 230 && hc_center[1] > 230 && hc_center[2] > 230, "shaft pierced HollowCircle center: {hc_center:?}");

    let mut sf = MarkupElement::new(4, MarkupTool::Arrow);
    sf.start_pt = PointI::new(40, 140);
    sf.end_pt = PointI::new(220, 110);
    sf.arrow_style = ArrowStyle::SweepFade;
    sf.arrow_shadow = true;
    sf.arrow_outline_width = 2.0;
    sf.color = MarkupColor::RED;
    let out_sf = MarkupRasterizer::composite(&bg, &[sf]).unwrap();
    let tail_px = pixel_at(&out_sf, 40, 140);
    assert!(tail_px[0] > 230 && tail_px[1] > 230 && tail_px[2] > 230, "SweepFade tail has dark blotch: {tail_px:?}");

    let mut wavy_rect = MarkupElement::new(5, MarkupTool::Rectangle);
    wavy_rect.start_pt = PointI::new(40, 40);
    wavy_rect.end_pt = PointI::new(160, 120);
    wavy_rect.line_style = LineStyle::Wavy;
    wavy_rect.color = MarkupColor::BLUE;
    wavy_rect.thickness = 3.0;
    let out_wavy = MarkupRasterizer::composite(&bg, &[wavy_rect]).unwrap();
    assert!(count_changed_pixels(&out_wavy, [250, 250, 250, 255], 15) > 200);
}

#[test]
fn regression_4_9_to_4_16_curved_text_badges_freehand_eraser_doc_and_hit_test() {
    let mut ct = MarkupElement::new(1, MarkupTool::CurvedText);
    ct.start_pt = PointI::new(220, 100);
    ct.end_pt = PointI::new(40, 100);
    ct.text = "反拉防倒立".to_string();
    let cp = resolve_curved_text_control_points(&ct);
    let lut = build_curved_path_lut(cp, 64);
    assert!(lut.reversed_for_readability, "CurvedText must flip when P3.x < P0.x");
    assert!(compute_curved_text_bounds(&lut, ct.font_size, ct.curved_text_show_path, 2.0, 0.0).width() > 100);

    assert_eq!(NumberFormat::Chinese.format_value(105), "一百零五");
    assert_eq!(NumberFormat::Chinese.format_value(230), "二百三十");
    let mut doc = MarkupDocument::new();
    for fmt in [
        NumberFormat::Arabic,
        NumberFormat::UpperAlpha,
        NumberFormat::LowerAlpha,
        NumberFormat::Roman,
        NumberFormat::Chinese,
    ] {
        assert_eq!(doc.peek_next_number_for(fmt), 1);
        let mut n = MarkupElement::new(0, MarkupTool::Number);
        n.number_format = fmt;
        n.number_size_scale = 0.20;
        assert_eq!(n.effective_number_radius_px(), 3, "0.20x min radius must not lock at 6px");
        doc.push_element(n);
        assert_eq!(doc.peek_next_number_for(fmt), 2);
    }

    let mut checker =
        ImageBuf::filled_bgra(120, 80, PixelFormat::Bgra8Straight, [255, 255, 255, 255]).unwrap();
    for y in 0..80u32 {
        let row = checker.row_mut(y);
        for x in 0..120usize {
            if ((x + y as usize) & 1) == 0 {
                row[x * 4..x * 4 + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    let mut mos = MarkupElement::new(10, MarkupTool::Mosaic);
    mos.effect_freehand_mode = true;
    mos.effect_brush_width = 16;
    mos.mosaic_block_size = 8;
    mos.pen_points = vec![PointI::new(20, 40), PointI::new(60, 40)];
    let mos_out = MarkupRasterizer::composite(&checker, &[mos]).unwrap();
    let mid_v = pixel_at(&mos_out, 40, 40)[0];
    assert!((80..=175).contains(&mid_v), "freehand mosaic left a bead gap at midpoint: {mid_v}");

    let mut doc2 = MarkupDocument::new();
    let mut pen = MarkupElement::new(0, MarkupTool::Pen);
    pen.pen_points = vec![PointI::new(10, 50), PointI::new(110, 50)];
    pen.thickness = 4.0;
    doc2.push_element(pen);
    let mut hollow_rect = MarkupElement::new(0, MarkupTool::Rectangle);
    hollow_rect.start_pt = PointI::new(10, 80);
    hollow_rect.end_pt = PointI::new(110, 160);
    hollow_rect.fill = false;
    doc2.push_element(hollow_rect);

    assert!(doc2.erase_at_point((60.0, 50.0), 10.0, true));
    let pen_count = doc2.elements().iter().filter(|e| e.tool == MarkupTool::Pen).count();
    assert_eq!(pen_count, 2, "eraser must split long pen stroke into 2 segments");
    assert!(!doc2.erase_at_point((60.0, 120.0), 8.0, true), "eraser must not delete hollow rect from its empty interior");

    let before_undo = doc2.can_undo();
    doc2.translate_all_silent(15, 20);
    assert_eq!(doc2.can_undo(), before_undo);
    assert!(doc2.elements().iter().any(|e| e.tool == MarkupTool::Rectangle && e.start_pt == PointI::new(25, 100)));
    doc2.reset_hard();
    assert!(doc2.elements().is_empty() && !doc2.can_undo() && !doc2.can_redo());

    assert!(!MarkupTool::Number.supports_rotation());
    for t in [
        MarkupTool::Rectangle,
        MarkupTool::RoundedRectangle,
        MarkupTool::Ellipse,
        MarkupTool::Text,
        MarkupTool::Spotlight,
        MarkupTool::Mosaic,
        MarkupTool::Blur,
        MarkupTool::Inpaint,
        MarkupTool::Highlight,
    ] {
        assert!(t.supports_rotation(), "{t:?} should support rotation");
    }
    let mut wm = MarkupElement::new(99, MarkupTool::Watermark);
    wm.start_pt = PointI::new(0, 0);
    wm.end_pt = PointI::new(200, 200);
    let mut r = MarkupElement::new(100, MarkupTool::Rectangle);
    r.start_pt = PointI::new(50, 50);
    r.end_pt = PointI::new(120, 100);
    r.fill = true;
    // Watermark 区域 (10, 10) 绝不能产生幽灵命中
    assert!(hit_test_elements_with_selection(&[wm.clone(), r.clone()], PointI::new(10, 10), 6, None).is_none());
    // 未选中时点角点 (50, 50) 仅命中 Body，不抢测缩放控柄
    let hit_unsel = hit_test_elements_with_selection(&[wm.clone(), r.clone()], PointI::new(50, 50), 6, None).unwrap();
    assert_eq!(hit_unsel.element_id, 100);
    assert_eq!(hit_unsel.handle, SelectionHandle::Body);
    // 选中后点角点 (50, 50) 命中 LeftTop 缩放控柄
    let hit_sel = hit_test_elements_with_selection(&[wm, r], PointI::new(50, 50), 6, Some(100)).unwrap();
    assert_eq!(hit_sel.element_id, 100);
    assert_eq!(hit_sel.handle, SelectionHandle::LeftTop);
}

#[test]
fn regression_2_5_2_10_beauty_shell_four_styles() {
    let src =
        ImageBuf::filled_bgra(160, 100, PixelFormat::Bgra8Straight, [60, 180, 90, 255]).unwrap();

    let mac_zero = BeautyShell::apply(
        &src,
        &BeautyShellOptions {
            enabled: true,
            style: BeautyShellStyle::MacOsWindow,
            corner_radius: 0.0,
            mac_theme: BeautyMacTheme::Light,
            ..Default::default()
        },
    )
    .unwrap();
    let (mx, mt, _) = resolve_macos_shadow_margins(src.width(), src.height() + 28);
    assert!(
        pixel_at(&mac_zero, mx, mt)[3] >= 250,
        "MacOsWindow corner_radius=0 was still forcibly rounded! alpha={}",
        pixel_at(&mac_zero, mx, mt)[3]
    );

    let min_round = BeautyShell::apply(
        &src,
        &BeautyShellOptions {
            enabled: true,
            style: BeautyShellStyle::MinimalFrame,
            corner_radius: 20.0,
            minimal_frame_border: true,
            minimal_frame_show_shadow: false,
            ..Default::default()
        },
    )
    .unwrap();
    let (fx, ft, _) = resolve_minimal_frame_margins(src.width(), src.height(), false);
    assert_eq!(
        pixel_at(&min_round, fx, ft)[3],
        0,
        "MinimalFrame drew square border outside rounded corner!"
    );

    let torn = BeautyShell::apply(
        &src,
        &BeautyShellOptions {
            enabled: true,
            style: BeautyShellStyle::TornEdge,
            torn_edges_mask: BEAUTY_TORN_TOP,
            corner_radius: 0.0,
            ..Default::default()
        },
    )
    .unwrap();
    let top_row_alphas: Vec<u8> = (0..torn.width()).map(|x| pixel_at(&torn, x, 14)[3]).collect();
    assert!(
        top_row_alphas.iter().any(|&a| a < 200) && top_row_alphas.iter().any(|&a| a > 200),
        "TornEdge top edge did not produce varied tooth alpha profile"
    );

    let thin = BeautyShell::apply(
        &src,
        &BeautyShellOptions {
            enabled: true,
            style: BeautyShellStyle::Canvas,
            padding: 4,
            corner_radius: 8.0,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(thin.width(), 168);
    assert_eq!(thin.height(), 108);
}

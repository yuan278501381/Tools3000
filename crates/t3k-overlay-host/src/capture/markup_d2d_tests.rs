//! `markup_d2d.rs` 防回归单元测试套件（从 `markup_d2d.rs` 拆分，确保核心文件维持健康行数）。

use super::*;
use crate::capture::inplace_translate_flow::OcrLineBox;
use t3k_capture_markup::{
    MarkupDocument, NumberBadgeShape, PointI, hit_test_elements, paste_bgra_roi,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, SelectObject,
};

fn render_d2d_to_bgra(
    w: i32,
    h: i32,
    draw: impl FnOnce(&SharedGraphics, &ID2D1RenderTarget),
) -> Vec<u8> {
    let gfx = SharedGraphics::new().expect("SharedGraphics::new");
    let dc_rt = gfx.create_dc_target().expect("create_dc_target");
    let rt: ID2D1RenderTarget = dc_rt.cast().expect("cast ID2D1RenderTarget");
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(mem_dc, dib.into());
        dc_rt
            .BindDC(mem_dc, &RECT { left: 0, top: 0, right: w, bottom: h })
            .unwrap();
        rt.BeginDraw();
        rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
        draw(&gfx, &rt);
        rt.EndDraw(None, None).expect("EndDraw must succeed");
        let len = pixels.len();
        pixels.copy_from_slice(std::slice::from_raw_parts(bits as *const u8, len));
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
    }
    clear_roi_bitmap_cache();
    pixels
}

#[test]
fn d2d_renders_all_20_markup_tools_and_overlays_without_error() {
    let bg =
        ImageBuf::filled_bgra(320, 240, PixelFormat::Bgra8Straight, [238, 240, 244, 255]).unwrap();
    let mut doc = MarkupDocument::new();
    let mut r = MarkupElement::new(0, MarkupTool::RoundedRectangle);
    r.start_pt = PointI::new(10, 10);
    r.end_pt = PointI::new(80, 50);
    r.fill = true;
    let sel_id = doc.push_element(r);
    let mut ell = MarkupElement::new(0, MarkupTool::Ellipse);
    ell.start_pt = PointI::new(90, 10);
    ell.end_pt = PointI::new(150, 50);
    doc.push_element(ell);
    let mut arr = MarkupElement::new(0, MarkupTool::Arrow);
    arr.start_pt = PointI::new(20, 70);
    arr.end_pt = PointI::new(140, 70);
    arr.arrow_style = ArrowStyle::HollowTapered;
    doc.push_element(arr);
    let mut sw = MarkupElement::new(0, MarkupTool::CurvedArrow);
    sw.start_pt = PointI::new(20, 100);
    sw.end_pt = PointI::new(140, 130);
    sw.arrow_style = ArrowStyle::SweepFade;
    doc.push_element(sw);
    let mut num = MarkupElement::new(0, MarkupTool::Number);
    num.start_pt = PointI::new(200, 40);
    num.end_pt = PointI::new(160, 70);
    num.has_leader_arrow = true;
    doc.push_element(num);
    let mut mos = MarkupElement::new(0, MarkupTool::Mosaic);
    mos.start_pt = PointI::new(180, 90);
    mos.end_pt = PointI::new(240, 130);
    doc.push_element(mos);
    let mut blur = MarkupElement::new(0, MarkupTool::Blur);
    blur.start_pt = PointI::new(250, 90);
    blur.end_pt = PointI::new(300, 130);
    doc.push_element(blur);
    let mut mag = MarkupElement::new(0, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(60, 180);
    mag.end_pt = PointI::new(160, 180);
    mag.magnifier_radius = 36;
    doc.push_element(mag);
    let mut txt = MarkupElement::new(0, MarkupTool::Text);
    txt.start_pt = PointI::new(20, 200);
    txt.end_pt = PointI::new(120, 226);
    txt.text = "Hello 标注".to_string();
    txt.text_outline = true;
    txt.text_box_border = true;
    doc.push_element(txt.clone());
    let mut ctxt = MarkupElement::new(0, MarkupTool::CurvedText);
    ctxt.start_pt = PointI::new(160, 210);
    ctxt.end_pt = PointI::new(300, 210);
    ctxt.text = "CURVE".to_string();
    doc.push_element(ctxt);
    let mut spot = MarkupElement::new(0, MarkupTool::Spotlight);
    spot.start_pt = PointI::new(40, 40);
    spot.end_pt = PointI::new(260, 200);
    doc.push_element(spot);

    assert_eq!(
        hit_test_elements(doc.elements(), PointI::new(10, 10), 6).map(|h| h.element_id),
        Some(sel_id)
    );
    let _ = render_d2d_to_bgra(320, 240, |gfx, rt| {
        draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), doc.elements(), Some(sel_id), Some(&bg));
        draw_active_inline_text_editor_d2d(gfx, rt, (0.0, 0.0), &txt, 3, Some((0, 3)), true);
        draw_beauty_shell_preview_d2d(
            gfx,
            rt,
            RectF::new(24.0, 24.0, 296.0, 216.0),
            &BeautyShellOptions::default(),
            Some(&bg),
        );
        draw_watermark_preview_d2d(
            gfx,
            rt,
            RectF::new(0.0, 0.0, 320.0, 240.0),
            &WatermarkConfig {
                enabled: true,
                ..Default::default()
            },
            &WatermarkContext::default(),
        );
        let tr = TextReplaceSessionState {
            line_boxes: vec![OcrLineBox {
                rect: RectI::new(20, 20, 120, 44),
                text: "Old".to_string(),
                char_boxes: Vec::new(),
                detected_lang: "en".to_string(),
            }],
            hovered_index: Some(0),
            active_index: Some(0),
            draft_text: "New".to_string(),
            editing_rect: Some(RectI::new(20, 20, 120, 44)),
            ..Default::default()
        };
        draw_text_replace_overlay_d2d(gfx, rt, (0.0, 0.0), &tr, 2, true);
    });
}

#[test]
fn d2d_and_tiny_skia_rasterizer_produce_consistent_pixels() {
    let bg =
        ImageBuf::filled_bgra(240, 160, PixelFormat::Bgra8Straight, [240, 240, 240, 255]).unwrap();
    let mut rect = MarkupElement::new(1, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(20, 20);
    rect.end_pt = PointI::new(90, 70);
    rect.fill = true;
    rect.shape_fill_color = MarkupColor::BLUE;
    rect.shape_border_enabled = false;
    let mut arrow = MarkupElement::new(2, MarkupTool::Arrow);
    arrow.arrow_style = ArrowStyle::SolidTapered;
    arrow.start_pt = PointI::new(110, 45);
    arrow.end_pt = PointI::new(210, 45);
    arrow.color = MarkupColor::RED;
    arrow.thickness = 4.0;
    let mut num = MarkupElement::new(3, MarkupTool::Number);
    num.start_pt = PointI::new(60, 115);
    num.number_value = 2;
    num.fill = true;
    num.color = MarkupColor::GREEN;
    let elements = [rect, arrow, num];
    let skia_out = MarkupRasterizer::composite(&bg, &elements).unwrap();
    let d2d_px = render_d2d_to_bgra(240, 160, |gfx, rt| {
        draw_image_buf_d2d(rt, &bg, RectF::new(0.0, 0.0, 240.0, 160.0), 1.0);
        draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), &elements, None, Some(&bg));
    });
    for (x, y, tol) in [(55usize, 45usize, 2i32), (195, 45, 4), (2, 2, 0), (60, 103, 4)] {
        let s = &skia_out.row(y as u32)[x * 4..x * 4 + 4];
        let d = &d2d_px[(y * 240 + x) * 4..(y * 240 + x) * 4 + 4];
        for c in 0..3 {
            assert!(
                (s[c] as i32 - d[c] as i32).abs() <= tol,
                "pixel ({x},{y}) ch {c}: skia={} d2d={}",
                s[c],
                d[c]
            );
        }
    }
}

#[test]
fn d2d_magnifier_edge_clip_highlight_multiply_and_rotated_number_handles_match_rasterizer() {
    let mut bg =
        ImageBuf::filled_bgra(220, 140, PixelFormat::Bgra8Straight, [240, 240, 240, 255]).unwrap();
    for y in 0..140u32 {
        for x in 0..8usize {
            bg.row_mut(y)[x * 4..x * 4 + 4].copy_from_slice(&[20, 20, 20, 255]);
        }
    }
    let mut mag = MarkupElement::new(10, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(2, 40);
    mag.end_pt = PointI::new(70, 50);
    mag.magnifier_radius = 28;
    mag.magnifier_scale = 2.0;
    let mut hl = MarkupElement::new(11, MarkupTool::Highlight);
    hl.start_pt = PointI::new(120, 20);
    hl.end_pt = PointI::new(200, 50);
    hl.text_markup_mode = TextMarkupMode::Highlight;
    hl.color = MarkupColor::rgba(255, 230, 0, 255);
    let mut num = MarkupElement::new(12, MarkupTool::Number);
    num.start_pt = PointI::new(150, 95);
    num.end_pt = PointI::new(190, 110);
    num.has_leader_arrow = true;
    num.number_value = 3;
    let elements = [mag, hl, num];
    let skia_out = MarkupRasterizer::composite(&bg, &elements).unwrap();
    let d2d_px = render_d2d_to_bgra(220, 140, |gfx, rt| {
        draw_image_buf_d2d(rt, &bg, RectF::new(0.0, 0.0, 220.0, 140.0), 1.0);
        draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), &elements, Some(12), Some(&bg));
    });
    let d_mag_r = &d2d_px[(50 * 220 + 86) * 4..(50 * 220 + 86) * 4 + 4];
    assert!(
        d_mag_r[2] > 180,
        "edge-clipped magnifier stretched left stripe: {:?}",
        d_mag_r
    );
    let (s_hl, d_hl) = (
        &skia_out.row(35)[160 * 4..160 * 4 + 4],
        &d2d_px[(35 * 220 + 160) * 4..(35 * 220 + 160) * 4 + 4],
    );
    for c in 0..3 {
        assert!(
            (s_hl[c] as i32 - d_hl[c] as i32).abs() <= 2,
            "highlight ch {c}: skia={} d2d={}",
            s_hl[c],
            d_hl[c]
        );
    }
}

#[test]
fn d2d_clipped_multi_spotlight_union_and_gpu_beauty_shell_outer_expand_regression() {
    let bg =
        ImageBuf::filled_bgra(240, 180, PixelFormat::Bgra8Straight, [240, 240, 240, 255]).unwrap();
    let mut s1 = MarkupElement::new(1, MarkupTool::Spotlight);
    s1.start_pt = PointI::new(30, 30);
    s1.end_pt = PointI::new(90, 90);
    s1.spotlight_dim_alpha = 0.6;
    s1.spotlight_border = false;
    let mut s2 = MarkupElement::new(2, MarkupTool::Spotlight);
    s2.start_pt = PointI::new(130, 30);
    s2.end_pt = PointI::new(190, 90);
    s2.spotlight_dim_alpha = 0.6;
    s2.spotlight_border = false;
    let mut rect = MarkupElement::new(3, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(10, 120);
    rect.end_pt = PointI::new(230, 160);
    rect.fill = true;
    rect.shape_fill_color = MarkupColor::RED;
    rect.shape_border_enabled = false;
    let clip = RectF::new(20.0, 20.0, 200.0, 150.0);
    let elems = [s1, s2, rect];
    let px = render_d2d_to_bgra(240, 180, |gfx, rt| {
        draw_image_buf_d2d(rt, &bg, RectF::new(0.0, 0.0, 240.0, 180.0), 1.0);
        draw_markup_elements_clipped_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &elems,
            None,
            Some(&bg),
            Some(clip),
            0.0,
        );
    });
    assert!(
        px[(60 * 240 + 60) * 4 + 2] >= 230 && px[(60 * 240 + 160) * 4 + 2] >= 230,
        "multi-spotlight dimmed each other"
    );
    let outside = &px[(135 * 240 + 12) * 4..(135 * 240 + 12) * 4 + 4];
    assert!(
        outside[0] >= 235 && outside[1] >= 235 && outside[2] >= 235,
        "clip leaked outside: {:?}",
        outside
    );

    let sel = RectF::new(40.0, 48.0, 200.0, 148.0);
    for style in [
        BeautyShellStyle::Canvas,
        BeautyShellStyle::MacOsWindow,
        BeautyShellStyle::MinimalFrame,
        BeautyShellStyle::TornEdge,
    ] {
        let opts = BeautyShellOptions {
            enabled: true,
            style,
            padding: 20,
            corner_radius: 10.0,
            ..Default::default()
        };
        let outer = compute_beauty_shell_outer_rect(sel, &opts, 1.0);
        match style {
            BeautyShellStyle::Canvas => {
                assert!((outer.left - 20.0).abs() < 0.5 && (outer.right - 220.0).abs() < 0.5);
            }
            BeautyShellStyle::MacOsWindow => {
                assert!((outer.top - 20.0).abs() < 0.5 && (outer.bottom - 148.0).abs() < 0.5);
            }
            _ => assert_eq!(outer, sel),
        }
        let inner =
            ImageBuf::filled_bgra(160, 100, PixelFormat::Bgra8Straight, [40, 200, 60, 255]).unwrap();
        let out_px = render_d2d_to_bgra(240, 180, |gfx, rt| {
            draw_beauty_shell_gpu_preview_d2d(
                gfx,
                rt,
                sel,
                &opts,
                1.0,
                Some(&inner),
                0.45,
                |rt| draw_image_buf_d2d(rt, &inner, sel, 1.0),
            );
        });
        let center = &out_px[(98 * 240 + 120) * 4..(98 * 240 + 120) * 4 + 4];
        assert!(
            center[1] > 180 && center[2] < 80,
            "{style:?} center corrupted: {:?}",
            center
        );
    }
}

#[test]
fn multi_filter_local_roi_composition_matches_full_canvas_and_caches_inline_text_layout() {
    let mut bg = ImageBuf::new_zeroed(240, 180, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..180u32 {
        let row = bg.row_mut(y);
        for x in 0..240u32 {
            let o = (x as usize) * 4;
            let checker = (((x / 8) + (y / 8)) % 2) as u8 * 140;
            row[o] = (40 + (x % 160) as u8).saturating_add(checker / 3);
            row[o + 1] = (60 + (y % 150) as u8).saturating_add(checker / 4);
            row[o + 2] = (30 + ((x + y) % 180) as u8).saturating_add(checker / 2);
            row[o + 3] = 255;
        }
    }
    let mut m1 = MarkupElement::new(101, MarkupTool::Mosaic);
    m1.start_pt = PointI::new(32, 32);
    m1.end_pt = PointI::new(112, 104);
    m1.mosaic_block_size = 8;
    let mut b2 = MarkupElement::new(102, MarkupTool::Blur);
    b2.start_pt = PointI::new(72, 56);
    b2.end_pt = PointI::new(152, 128);
    b2.blur_radius = 6.0;
    let mut inp = MarkupElement::new(103, MarkupTool::Inpaint);
    inp.start_pt = PointI::new(170, 40);
    inp.end_pt = PointI::new(206, 76);
    let elems = [m1, b2, inp];

    let mut full_ref = bg.clone();
    for el in &elems {
        let roi = compute_effect_roi(el, 240, 180).unwrap();
        let mut sub = crop_bgra_roi(&full_ref, roi).unwrap();
        let mut sh = el.clone();
        sh.translate(-roi.left, -roi.top);
        match el.tool {
            MarkupTool::Mosaic => apply_mosaic_effect(&mut sub, &sh),
            MarkupTool::Blur => apply_blur_effect(&mut sub, &sh),
            MarkupTool::Inpaint => {
                let _ = apply_inpaint_element_to_canvas(&mut sub, &sh, true);
            }
            _ => {}
        }
        paste_bgra_roi(&mut full_ref, roi, &sub);
    }

    clear_roi_bitmap_cache();
    let mut local_composed = bg.clone();
    let mut patches: Vec<(RectI, u64, ImageBuf)> = Vec::new();
    for el in &elems {
        let (roi, pk, sub) = compute_local_filter_patch(el, &bg, 0x1234, &patches).unwrap();
        assert!(
            sub.width() < bg.width() && sub.height() < bg.height(),
            "local patch must stay strictly within local ROI bounds, not full canvas"
        );
        paste_bgra_roi(&mut local_composed, roi, &sub);
        patches.push((roi, pk, sub));
    }
    assert_eq!(
        local_composed.as_bytes(),
        full_ref.as_bytes(),
        "local ROI multi-filter composition pixels must match full-canvas composition 100%"
    );

    let mut txt = MarkupElement::new(201, MarkupTool::Text);
    txt.start_pt = PointI::new(24, 24);
    txt.end_pt = PointI::new(180, 56);
    txt.text = "Hello 工具3000".to_string();
    txt.text_outline = true;
    txt.outline_thickness = 2.0;

    let mut ptr1 = None;
    let mut ptr2 = None;
    let _ = render_d2d_to_bgra(240, 120, |gfx, rt| {
        draw_active_inline_text_editor_d2d(gfx, rt, (0.0, 0.0), &txt, 5, None, true);
        ptr1 = inline_text_layout_cache_raw_ptr();
        draw_active_inline_text_editor_d2d(gfx, rt, (0.0, 0.0), &txt, 5, None, false);
        ptr2 = inline_text_layout_cache_raw_ptr();
    });
    assert!(ptr1.is_some());
    assert_eq!(
        ptr1, ptr2,
        "inline text editor must reuse cached IDWriteTextLayout across caret blinks"
    );
    assert!(
        inline_text_layout_cache_raw_ptr().is_none(),
        "clear_roi_bitmap_cache must clear inline text layout cache"
    );
}

fn region_has_visible_pixel(px: &[u8], w: i32, cx: i32, cy: i32, radius: i32) -> bool {
    for y in (cy - radius).max(0)..=(cy + radius) {
        for x in (cx - radius).max(0)..=(cx + radius) {
            let idx = ((y * w + x) * 4) as usize;
            if idx + 3 < px.len() && px[idx + 3] > 16 {
                return true;
            }
        }
    }
    false
}

#[test]
fn d2d_selection_overlay_freehand_has_no_bbox_rect_and_number_has_clear_center() {
    use crate::capture::markup_d2d_handles::draw_selection_overlay_d2d;
    use t3k_capture_markup::{
        compute_magnifier_focus_handle_pt, compute_number_scale_handle_pt,
    };

    // 1. D-02：斜对角自由画笔选中轮廓仅沿真实笔迹绘制，外接矩形空白右上/左下两角 100% 零像素
    let mut pen = MarkupElement::new(1, MarkupTool::Pen);
    pen.pen_points = vec![
        PointI::new(40, 40),
        PointI::new(100, 100),
        PointI::new(160, 160),
    ];
    pen.start_pt = PointI::new(40, 40);
    pen.end_pt = PointI::new(160, 160);
    pen.dpi_scale = 1.0;

    let pen_px = render_d2d_to_bgra(220, 220, |gfx, rt| {
        let br = unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None).unwrap() };
        draw_selection_overlay_d2d(gfx, rt, &br, &pen, 220);
    });
    assert!(
        region_has_visible_pixel(&pen_px, 220, 100, 100, 4),
        "自由画笔路径中段必须绘制路径虚线"
    );
    assert!(
        !region_has_visible_pixel(&pen_px, 220, 160, 40, 10),
        "自由画笔外接矩形右上空白角严禁出现矩形蓝框或 8 向角柄"
    );
    assert!(
        !region_has_visible_pixel(&pen_px, 220, 40, 160, 10),
        "自由画笔外接矩形左下空白角严禁出现矩形蓝框或 8 向角柄"
    );

    // 2. D-15：带引出线的序号徽章绝不在圆心 start_pt 画控制柄遮挡数字，只在环外画单缩放柄与箭尖柄
    let mut num = MarkupElement::new(2, MarkupTool::Number);
    num.start_pt = PointI::new(80, 100);
    num.end_pt = PointI::new(170, 140);
    num.has_leader_arrow = true;
    num.number_value = 3;
    num.dpi_scale = 1.0;
    let scale_pt = compute_number_scale_handle_pt(&num);

    let num_px = render_d2d_to_bgra(240, 220, |gfx, rt| {
        let br = unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None).unwrap() };
        draw_selection_overlay_d2d(gfx, rt, &br, &num, 220);
    });
    assert!(
        !region_has_visible_pixel(&num_px, 240, 80, 100, 6),
        "序号徽章圆心绝不可绘制控制柄遮挡数字"
    );
    assert!(
        region_has_visible_pixel(&num_px, 240, scale_pt.x, scale_pt.y, 5),
        "序号外环单缩放柄必须可见"
    );
    assert!(
        region_has_visible_pixel(&num_px, 240, 170, 140, 5),
        "序号引出箭尖控制柄必须可见"
    );

    // 3. D-03：分离态圆形放大镜仅包镜面圆环 + 绘制青翠源点靶心，联合大矩形空白角零像素
    let mut mag = MarkupElement::new(3, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(60, 60);
    mag.end_pt = PointI::new(190, 160);
    mag.magnifier_radius = 36;
    mag.magnifier_radius_y = 36;
    mag.number_shape = NumberBadgeShape::Circle;
    mag.dpi_scale = 1.0;
    let focus_pt = compute_magnifier_focus_handle_pt(&mag, 1.0);

    let mag_px = render_d2d_to_bgra(260, 240, |gfx, rt| {
        let br = unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None).unwrap() };
        draw_selection_overlay_d2d(gfx, rt, &br, &mag, 240);
    });
    assert!(
        region_has_visible_pixel(&mag_px, 260, focus_pt.x, focus_pt.y, 4),
        "放大镜源点青翠靶心必须渲染"
    );
    assert!(
        region_has_visible_pixel(&mag_px, 260, 190, 124, 5),
        "放大镜圆形镜面顶部象限柄必须渲染"
    );
    assert!(
        !region_has_visible_pixel(&mag_px, 260, 60, 196, 8),
        "放大镜联合大矩形左下空白角严禁出现外接大蓝框"
    );
}

#[test]
fn d2d_brush_cursor_circle_and_number_ghost_and_rotation_bubble_render_cleanly() {
    use crate::capture::markup_d2d_handles::{
        draw_brush_cursor_circle_d2d, draw_number_ghost_cursor_d2d,
        draw_rotation_angle_bubble_d2d,
    };
    use t3k_capture_markup::{MarkupPreferences, RotationSnapResult};

    // 1. D-09：双环空心圆笔刷光标（圆周有像素、圆心留空）
    let brush_px = render_d2d_to_bgra(160, 160, |_gfx, rt| {
        draw_brush_cursor_circle_d2d(rt, (80.0, 80.0), 30.0, 1.0);
    });
    assert!(
        region_has_visible_pixel(&brush_px, 160, 110, 80, 3),
        "双环空心圆笔刷光标圆周必须可见"
    );
    assert!(
        !region_has_visible_pixel(&brush_px, 160, 80, 80, 6),
        "空心圆笔刷光标圆心必须留空避免遮挡涂抹细节"
    );

    // 2. D-15：幽灵序号半透明光标预览
    let prefs = MarkupPreferences::default();
    let ghost_px = render_d2d_to_bgra(160, 160, |gfx, rt| {
        draw_number_ghost_cursor_d2d(
            gfx,
            rt,
            (80.0, 80.0),
            1.0,
            &prefs,
            7,
            RectF::new(0.0, 0.0, 160.0, 160.0),
        );
    });
    assert!(
        region_has_visible_pixel(&ghost_px, 160, 80, 80, 12),
        "幽灵序号光标预览必须有可见像素"
    );

    // 3. D-05：旋转拖拽实时角度气泡
    let mut rect = MarkupElement::new(9, MarkupTool::Rectangle);
    rect.start_pt = PointI::new(60, 80);
    rect.end_pt = PointI::new(160, 150);
    rect.rotation_deg = 45.0;
    let bubble_px = render_d2d_to_bgra(220, 220, |gfx, rt| {
        draw_rotation_angle_bubble_d2d(
            gfx,
            rt,
            &rect,
            RotationSnapResult {
                angle_deg: 45.0,
                snapped_to_cardinal: true,
                snapped_to_image_edge: false,
            },
            1.0,
            220,
        );
    });
    assert!(
        bubble_px.as_chunks::<4>().0.iter().any(|p| p[3] > 20),
        "旋转拖拽角度微晶气泡必须正常绘制"
    );
}

fn count_non_white_pixels_in_box(
    bgra: &[u8],
    stride_w: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> usize {
    let mut cnt = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let o = (y * stride_w + x) * 4;
            if o + 3 < bgra.len() {
                let (b, g, r) = (bgra[o], bgra[o + 1], bgra[o + 2]);
                if r < 235 || g < 235 || b < 235 {
                    cnt += 1;
                }
            }
        }
    }
    cnt
}

fn count_reddish_pixels_in_box(
    bgra: &[u8],
    stride_w: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> usize {
    let mut cnt = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let o = (y * stride_w + x) * 4;
            if o + 3 < bgra.len() {
                let (b, g, r) = (bgra[o] as i32, bgra[o + 1] as i32, bgra[o + 2] as i32);
                if r > 150 && r - g > 60 && r - b > 60 {
                    cnt += 1;
                }
            }
        }
    }
    cnt
}

#[test]
fn magnifier_enlarges_chinese_text_and_shapes_in_both_orders_d2d_and_png_export() {
    use t3k_capture_markup::{decode_png_bytes_to_bgra, encode_image_png_default};

    let bg =
        ImageBuf::filled_bgra(380, 240, PixelFormat::Bgra8Straight, [255, 255, 255, 255]).unwrap();

    // 中文标注「你谁啊 不知道啊」位于 (34, 96) 附近（高饱和珊瑚红 + 深色描边）
    let mut txt = MarkupElement::new(10, MarkupTool::Text);
    txt.start_pt = PointI::new(34, 88);
    txt.end_pt = PointI::new(190, 148);
    txt.text = "你谁啊\n不知道啊".to_string();
    txt.font_size = 24.0;
    txt.font_bold = true;
    txt.color = MarkupColor::rgba(239, 68, 68, 255);
    txt.text_outline = true;
    txt.outline_thickness = 2.0;
    txt.dpi_scale = 1.0;

    // 圆形引出放大镜：源点套在文字中心 (82, 112)，镜面位于右侧空白区 (278, 120)
    let mut mag = MarkupElement::new(20, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(82, 112);
    mag.end_pt = PointI::new(278, 120);
    mag.magnifier_radius = 58;
    mag.magnifier_radius_y = 58;
    mag.magnifier_scale = 2.0;
    mag.magnifier_callout_mode = true;
    mag.number_shape = NumberBadgeShape::Circle;
    mag.dpi_scale = 1.0;

    // 场景 A：先写中文标注，后加放大镜；场景 B：先加放大镜，后写中文标注
    for (order_name, elems) in [
        ("text_then_magnifier", vec![txt.clone(), mag.clone()]),
        ("magnifier_then_text", vec![mag.clone(), txt.clone()]),
    ] {
        // 1. CPU 导出 + PNG 编解码闭环验证
        let cpu_img = MarkupRasterizer::composite(&bg, &elems).expect("CPU composite");
        let png_bytes = encode_image_png_default(&cpu_img).expect("encode PNG");
        let decoded = decode_png_bytes_to_bgra(&png_bytes).expect("decode PNG");
        let cpu_non_white =
            count_non_white_pixels_in_box(decoded.as_bytes(), 380, 248, 90, 308, 150);
        let cpu_red = count_reddish_pixels_in_box(decoded.as_bytes(), 380, 248, 90, 308, 150);
        assert!(
            cpu_non_white >= 80 && cpu_red >= 25,
            "[{order_name}] CPU PNG 导出放大镜镜面中心必须包含放大后的中文标注像素 (non_white={cpu_non_white}, red={cpu_red})"
        );

        // 2. D2D 实时预览验证
        let d2d_px = render_d2d_to_bgra(380, 240, |gfx, rt| {
            draw_image_buf_d2d(rt, &bg, RectF::new(0.0, 0.0, 380.0, 240.0), 1.0);
            draw_markup_elements_clipped_d2d(
                gfx,
                rt,
                (0.0, 0.0),
                &elems,
                None,
                Some(&bg),
                Some(RectF::new(0.0, 0.0, 380.0, 240.0)),
                0.0,
            );
        });
        let d2d_non_white = count_non_white_pixels_in_box(&d2d_px, 380, 248, 90, 308, 150);
        let d2d_red = count_reddish_pixels_in_box(&d2d_px, 380, 248, 90, 308, 150);
        assert!(
            d2d_non_white >= 80 && d2d_red >= 25,
            "[{order_name}] D2D 实时预览放大镜镜面中心必须包含放大后的中文标注像素 (non_white={d2d_non_white}, red={d2d_red})"
        );
    }

    // 3. 多放大镜互不自采样递归：第 2 个放大镜源点落在第 1 个放大镜镜面正中 (278, 120)（底图此处纯白），
    //    镜面置于 (180, 185)；第 2 个放大镜镜面中心严禁把第 1 个放大镜里的红字递归放大进去！
    let mut mag2 = MarkupElement::new(21, MarkupTool::Magnifier);
    mag2.start_pt = PointI::new(278, 120);
    mag2.end_pt = PointI::new(180, 188);
    mag2.magnifier_radius = 34;
    mag2.magnifier_radius_y = 34;
    mag2.magnifier_scale = 2.0;
    mag2.magnifier_callout_mode = false;
    mag2.magnifier_show_badge = false;
    mag2.number_shape = NumberBadgeShape::Circle;
    mag2.dpi_scale = 1.0;

    let multi_elems = [txt, mag, mag2];
    let cpu_multi = MarkupRasterizer::composite(&bg, &multi_elems).expect("CPU multi");
    let cpu_mag2_red = count_reddish_pixels_in_box(cpu_multi.as_bytes(), 380, 168, 176, 192, 200);
    assert_eq!(
        cpu_mag2_red, 0,
        "CPU 导出第 2 个放大镜绝不可自采样递归第 1 个放大镜的红字像素"
    );
    let d2d_multi = render_d2d_to_bgra(380, 240, |gfx, rt| {
        draw_image_buf_d2d(rt, &bg, RectF::new(0.0, 0.0, 380.0, 240.0), 1.0);
        draw_markup_elements_clipped_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &multi_elems,
            None,
            Some(&bg),
            Some(RectF::new(0.0, 0.0, 380.0, 240.0)),
            0.0,
        );
    });
    let d2d_mag2_red = count_reddish_pixels_in_box(&d2d_multi, 380, 168, 176, 192, 200);
    assert_eq!(
        d2d_mag2_red, 0,
        "D2D 实时预览第 2 个放大镜绝不可自采样递归第 1 个放大镜的红字像素"
    );
}

#[test]
fn magnifier_gpu_layer1_cache_zero_rebuilds_when_dragging_magnifier() {
    use crate::capture::markup_d2d_handles::{
        magnifier_layer1_rebuild_count, reset_magnifier_layer1_rebuild_count,
    };

    let bg =
        ImageBuf::filled_bgra(320, 200, PixelFormat::Bgra8Straight, [245, 245, 245, 255]).unwrap();
    let mut txt = MarkupElement::new(1, MarkupTool::Text);
    txt.start_pt = PointI::new(30, 60);
    txt.end_pt = PointI::new(140, 96);
    txt.text = "缓存测试".to_string();
    txt.color = MarkupColor::BLUE;

    let mut mag = MarkupElement::new(2, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(60, 75);
    mag.end_pt = PointI::new(220, 100);
    mag.magnifier_radius = 44;
    mag.magnifier_scale = 2.0;

    clear_roi_bitmap_cache();
    reset_magnifier_layer1_rebuild_count();

    let clip = Some(RectF::new(0.0, 0.0, 320.0, 200.0));
    let _ = render_d2d_to_bgra(320, 200, |gfx, rt| {
        // 第 1 帧：构建 Layer 1 GPU 离屏位图缓存
        draw_markup_elements_clipped_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &[txt.clone(), mag.clone()],
            None,
            Some(&bg),
            clip,
            0.0,
        );
        let after_first = magnifier_layer1_rebuild_count();
        assert_eq!(after_first, 1, "首次渲染应仅构建 1 次 Layer 1 GPU 缓存");

        // 连续拖动放大镜源点、镜面位置、缩放半径与倍率 6 帧：必须 0 重绘常规标注层！
        for step in 1..=6 {
            mag.start_pt = PointI::new(60 + step * 5, 75 + step * 2);
            mag.end_pt = PointI::new(220 + step * 3, 100 - step * 2);
            mag.magnifier_scale = 1.5 + step as f32 * 0.25;
            mag.magnifier_radius = 40 + step * 2;
            draw_markup_elements_clipped_d2d(
                gfx,
                rt,
                (0.0, 0.0),
                &[txt.clone(), mag.clone()],
                None,
                Some(&bg),
                clip,
                0.0,
            );
        }
        assert_eq!(
            magnifier_layer1_rebuild_count(),
            1,
            "拖动放大镜源点/镜面/倍率期间必须 0 重绘 Layer 1 常规标注层"
        );

        // 修改常规文字标注颜色：缓存签名变更，触发恰好 1 次重建
        txt.color = MarkupColor::RED;
        draw_markup_elements_clipped_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &[txt.clone(), mag.clone()],
            None,
            Some(&bg),
            clip,
            0.0,
        );
        assert_eq!(
            magnifier_layer1_rebuild_count(),
            2,
            "修改常规标注后 Layer 1 GPU 缓存必须精准失效重建"
        );
    });
}

#[test]
fn post_foreground_mosaic_covers_earlier_shape_consistently_in_d2d_and_cpu() {
    let bg =
        ImageBuf::filled_bgra(200, 140, PixelFormat::Bgra8Straight, [255, 255, 255, 255]).unwrap();
    // 先画一条锐利垂直红条 (x=60..66, y=30..100)
    let mut bar = MarkupElement::new(1, MarkupTool::Rectangle);
    bar.start_pt = PointI::new(60, 30);
    bar.end_pt = PointI::new(66, 100);
    bar.fill = true;
    bar.shape_fill_color = MarkupColor::RED;
    bar.shape_border_enabled = false;

    // 后盖马赛克 (block=16) 覆盖 (48..112, 48..96)
    let mut mos = MarkupElement::new(2, MarkupTool::Mosaic);
    mos.start_pt = PointI::new(48, 48);
    mos.end_pt = PointI::new(112, 96);
    mos.mosaic_block_size = 16;

    let elems = [bar, mos];
    let cpu = MarkupRasterizer::composite(&bg, &elems).unwrap();
    let d2d = render_d2d_to_bgra(200, 140, |gfx, rt| {
        draw_image_buf_d2d(rt, &bg, RectF::new(0.0, 0.0, 200.0, 140.0), 1.0);
        draw_markup_elements_clipped_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &elems,
            None,
            Some(&bg),
            Some(RectF::new(0.0, 0.0, 200.0, 140.0)),
            0.0,
        );
    });

    // 在马赛克块 [48..64, 48..64] 内，原本 (60..64) 是纯红 (R=255,G=0,B=0)，(48..60) 是纯白；
    // 若马赛克正确盖在早先红条之上，块内像素 (52, 56) 与 (62, 56) 应当都被均匀混合为淡粉色而非锐利纯白/纯红！
    for (label, buf) in [("CPU", cpu.as_bytes()), ("D2D", d2d.as_slice())] {
        let p_left = &buf[(56 * 200 + 52) * 4..(56 * 200 + 52) * 4 + 4];
        let p_bar = &buf[(56 * 200 + 62) * 4..(56 * 200 + 62) * 4 + 4];
        assert!(
            (p_left[0] as i32 - p_bar[0] as i32).abs() <= 4
                && (p_left[1] as i32 - p_bar[1] as i32).abs() <= 4
                && (p_left[2] as i32 - p_bar[2] as i32).abs() <= 4,
            "[{label}] 后置马赛克必须将早先红条打散为均匀马赛克块: left={p_left:?}, bar={p_bar:?}"
        );
        assert!(
            p_bar[1] > 120 && p_bar[1] < 245,
            "[{label}] 后置马赛克块内应混合早先红条与白底像素: {p_bar:?}"
        );
    }
}

#[test]
fn magnifier_badge_and_bottom_selection_handle_have_zero_overlap() {
    use t3k_capture_markup::preview_bridge::compute_magnifier_badge_layout;

    for shape in [NumberBadgeShape::Circle, NumberBadgeShape::RoundedSquare] {
        for dpi in [1.0f32, 1.25, 1.5, 2.0] {
            for radius in [36i32, 60, 110] {
                let mut mag = MarkupElement::new(99, MarkupTool::Magnifier);
                mag.start_pt = PointI::new(100, 100);
                mag.end_pt = PointI::new(300, 200);
                mag.magnifier_radius = radius;
                mag.magnifier_radius_y = radius;
                mag.magnifier_scale = 1.5;
                mag.magnifier_show_badge = true;
                mag.number_shape = shape;
                mag.dpi_scale = dpi;

                let badge = compute_magnifier_badge_layout(&mag)
                    .expect("radius >= 36 must show magnifier badge");
                let lens = mag.magnifier_lens_rect();
                let sqrt_dpi = dpi.sqrt();
                let handle_r = (4.5 * sqrt_dpi).max(4.2);
                let handle_stroke_half = 0.75 * sqrt_dpi;
                let bottom_handle_top = lens.bottom as f32 - handle_r - handle_stroke_half;

                assert!(
                    badge.bottom <= bottom_handle_top - 1.5 * dpi,
                    "shape={shape:?} dpi={dpi} r={radius}: 倍率徽标底缘({}) 必须严格高于 Bottom 圆柄上缘({})",
                    badge.bottom,
                    bottom_handle_top
                );
                assert!(
                    badge.top >= lens.top as f32,
                    "倍率徽标不得越出镜面上缘"
                );
                assert_eq!(badge.label, "1.5x");
            }
        }
    }
}

#[test]
fn all_7_color_swatches_and_custom_palette_have_high_contrast_selected_state_across_themes() {
    use crate::capture::live_window::popover_style::{
        draw_active_button_chrome_d2d, draw_high_contrast_custom_palette_d2d,
        draw_high_contrast_swatch_d2d, draw_selected_row_chrome_d2d,
    };
    use t3k_capture_markup::QUICK_PALETTE_COLORS;
    use t3k_graphics::{ColorF, SurfaceMaterial, ThemePalette};

    let themes = [
        (
            "light",
            ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Acrylic, "blue"),
            [248u8, 250, 252, 255],
        ),
        (
            "dark",
            ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Acrylic, "blue"),
            [30u8, 34, 42, 255],
        ),
        (
            "high_contrast",
            ThemePalette::resolve_for_state(true, true, SurfaceMaterial::default(), "blue"),
            [0u8, 0, 0, 255],
        ),
    ];

    for (theme_name, palette, bg_rgba) in themes {
        let bg_col = rgba(
            bg_rgba[0] as f32 / 255.0,
            bg_rgba[1] as f32 / 255.0,
            bg_rgba[2] as f32 / 255.0,
            1.0,
        );
        let slot = RectF::from_xywh(4.0, 4.0, 24.0, 24.0);

        for (idx, mc) in QUICK_PALETTE_COLORS.iter().enumerate() {
            let swatch = mc.to_color_f();
            let unsel = render_d2d_to_bgra(32, 32, |gfx, rt| {
                unsafe { rt.Clear(Some(&bg_col)) };
                draw_high_contrast_swatch_d2d(
                    gfx, rt, slot, swatch, 1.0, false, false, false, &palette,
                );
            });
            let sel = render_d2d_to_bgra(32, 32, |gfx, rt| {
                unsafe { rt.Clear(Some(&bg_col)) };
                draw_high_contrast_swatch_d2d(
                    gfx, rt, slot, swatch, 1.0, true, false, false, &palette,
                );
            });

            // 1. 中心区 (12..20, 12..20) 与外环区像素差异必须显著可辨（反差微勾 + 双层反差环）
            let mut center_diff = 0usize;
            let mut center_max_delta = 0i32;
            let mut min_center_luma = 255i32;
            let mut max_center_luma = 0i32;
            for y in 12..20usize {
                for x in 12..20usize {
                    let o = (y * 32 + x) * 4;
                    let d = (sel[o] as i32 - unsel[o] as i32)
                        .abs()
                        .max((sel[o + 1] as i32 - unsel[o + 1] as i32).abs())
                        .max((sel[o + 2] as i32 - unsel[o + 2] as i32).abs());
                    if d >= 50 {
                        center_diff += 1;
                    }
                    center_max_delta = center_max_delta.max(d);
                    let luma = (21 * sel[o + 2] as i32 + 72 * sel[o + 1] as i32 + 7 * sel[o] as i32) / 100;
                    min_center_luma = min_center_luma.min(luma);
                    max_center_luma = max_center_luma.max(luma);
                }
            }
            assert!(
                center_diff >= 6 && center_max_delta >= 90,
                "[{theme_name}] 色块 #{idx} ({mc:?}) 选中态中心微勾对比不足: diff={center_diff}, max_delta={center_max_delta}"
            );

            // 2. 外环区（距中心 8..12px）同样必须存在清晰的双层外框环像素变化
            let mut ring_diff = 0usize;
            for y in 4..28usize {
                for x in 4..28usize {
                    let dx = (x as f32 + 0.5) - 16.0;
                    let dy = (y as f32 + 0.5) - 16.0;
                    let cheb = dx.abs().max(dy.abs());
                    if (8.0..=11.8).contains(&cheb) {
                        let o = (y * 32 + x) * 4;
                        let d = (sel[o] as i32 - unsel[o] as i32)
                            .abs()
                            .max((sel[o + 1] as i32 - unsel[o + 1] as i32).abs())
                            .max((sel[o + 2] as i32 - unsel[o + 2] as i32).abs());
                        if d >= 35 {
                            ring_diff += 1;
                        }
                    }
                }
            }
            assert!(
                ring_diff >= 20,
                "[{theme_name}] 色块 #{idx} ({mc:?}) 选中态外聚焦环辨识度不足: ring_diff={ring_diff}"
            );

            // 3. 白色块选中态中心必有深墨微勾；黑色块选中态中心必有纯白微勾
            if mc.r > 240 && mc.g > 240 && mc.b > 240 {
                assert!(
                    min_center_luma < 90,
                    "[{theme_name}] 白色块选中态中心必须绘深黑微勾: min_center_luma={min_center_luma}"
                );
                // 浅色底未选中白色块必须有清晰边界描边，绝不融白底
                if theme_name == "light" {
                    let mut border_vis = 0usize;
                    for y in 7..25usize {
                        for x in 7..25usize {
                            let o = (y * 32 + x) * 4;
                            let luma = (21 * unsel[o + 2] as i32 + 72 * unsel[o + 1] as i32 + 7 * unsel[o] as i32) / 100;
                            if luma < 220 {
                                border_vis += 1;
                            }
                        }
                    }
                    assert!(
                        border_vis >= 24,
                        "浅色底未选中白色块必须有清晰细灰描边防融白底: border_vis={border_vis}"
                    );
                }
            }
            if mc.r < 40 && mc.g < 40 && mc.b < 40 {
                assert!(
                    max_center_luma > 180,
                    "[{theme_name}] 黑色块选中态中心必须绘纯白微勾: max_center_luma={max_center_luma}"
                );
            }
        }

        // 4. 自定义调色盘按钮、工具栏激活钮与下拉选中行均产生清晰选中像素
        let custom_c = ColorF::from_hex(0x9333EA, 1.0);
        let pal_idle = render_d2d_to_bgra(32, 32, |gfx, rt| {
            unsafe { rt.Clear(Some(&bg_col)) };
            draw_high_contrast_custom_palette_d2d(
                gfx, rt, slot, custom_c, 1.0, false, false, false, &palette,
            );
        });
        let pal_sel = render_d2d_to_bgra(32, 32, |gfx, rt| {
            unsafe { rt.Clear(Some(&bg_col)) };
            draw_high_contrast_custom_palette_d2d(
                gfx, rt, slot, custom_c, 1.0, true, false, false, &palette,
            );
        });
        let pal_diff = pal_idle
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pal_sel.as_chunks::<4>().0.iter())
            .filter(|(a, b)| {
                (a[0] as i32 - b[0] as i32).abs()
                    + (a[1] as i32 - b[1] as i32).abs()
                    + (a[2] as i32 - b[2] as i32).abs()
                    >= 60
            })
            .count();
        assert!(
            pal_diff >= 35,
            "[{theme_name}] 自定义色激活时调色盘选中态必须显著高亮: pal_diff={pal_diff}"
        );

        let btn_idle = render_d2d_to_bgra(48, 36, |_gfx, rt| {
            unsafe { rt.Clear(Some(&bg_col)) };
        });
        let btn_active = render_d2d_to_bgra(48, 36, |_gfx, rt| {
            unsafe { rt.Clear(Some(&bg_col)) };
            draw_active_button_chrome_d2d(
                rt,
                RectF::from_xywh(6.0, 4.0, 36.0, 28.0),
                7.5,
                1.0,
                false,
                false,
                &palette,
            );
        });
        let btn_diff = btn_idle
            .as_chunks::<4>()
            .0
            .iter()
            .zip(btn_active.as_chunks::<4>().0.iter())
            .filter(|(a, b)| {
                (a[0] as i32 - b[0] as i32).abs()
                    + (a[1] as i32 - b[1] as i32).abs()
                    + (a[2] as i32 - b[2] as i32).abs()
                    >= 40
            })
            .count();
        assert!(
            btn_diff >= 80,
            "[{theme_name}] 主/副工具栏激活按钮必须高辨识可见: btn_diff={btn_diff}"
        );

        let row_active = render_d2d_to_bgra(120, 32, |_gfx, rt| {
            unsafe { rt.Clear(Some(&bg_col)) };
            draw_selected_row_chrome_d2d(
                rt,
                RectF::from_xywh(4.0, 2.0, 112.0, 28.0),
                6.0,
                1.0,
                &palette,
            );
        });
        let left_bar_diff = (8..24usize)
            .filter(|&y| {
                let o = (y * 120 + 7) * 4;
                (row_active[o] as i32 - bg_rgba[2] as i32).abs()
                    + (row_active[o + 1] as i32 - bg_rgba[1] as i32).abs()
                    + (row_active[o + 2] as i32 - bg_rgba[0] as i32).abs()
                    >= 50
            })
            .count();
        assert!(
            left_bar_diff >= 10,
            "[{theme_name}] 下拉/子菜单选中行左侧强调竖条必须清晰可见: left_bar_diff={left_bar_diff}"
        );
    }
}

#[test]
fn number_badge_d2d_and_rasterizer_render_inner_ring_gap_and_hide_label_cleanly() {
    use t3k_capture_markup::{
        MarkupColor, MarkupElement, MarkupRasterizer, MarkupTool, NumberBadgeShape, NumberFormat,
        PointI, encode_image_png_default,
    };
    use t3k_graphics::{ImageBuf, PixelFormat};

    let make_badge = |shape: NumberBadgeShape,
                      fill: bool,
                      hide_label: bool,
                      color: MarkupColor,
                      dpi: f32,
                      val: i32| {
        let mut el = MarkupElement::new(1, MarkupTool::Number);
        el.start_pt = PointI::new(60, 60);
        el.end_pt = el.start_pt;
        el.dpi_scale = dpi;
        el.number_size_scale = 1.0;
        el.number_shape = shape;
        el.number_format = NumberFormat::Arabic;
        el.number_value = val;
        el.fill = fill;
        el.hide_number_label = hide_label;
        el.color = color;
        el
    };

    let render_both = |el: &MarkupElement, bg_r: u8, bg_g: u8, bg_b: u8| -> (Vec<u8>, Vec<u8>) {
        let w = 120u32;
        let h = 120u32;
        let bg_col = rgba(
            bg_r as f32 / 255.0,
            bg_g as f32 / 255.0,
            bg_b as f32 / 255.0,
            1.0,
        );
        let d2d_bgra = render_d2d_to_bgra(w as i32, h as i32, |gfx, rt| {
            unsafe { rt.Clear(Some(&bg_col)) };
            draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), std::slice::from_ref(el), None, None);
        });

        let base = ImageBuf::filled_bgra(w, h, PixelFormat::Bgra8Straight, [bg_b, bg_g, bg_r, 255])
            .expect("base image");
        let cpu_img = MarkupRasterizer::composite(&base, std::slice::from_ref(el))
            .expect("cpu composite")
            .convert_to(PixelFormat::Bgra8Straight);
        let row_bytes = (w * 4) as usize;
        let stride = cpu_img.stride();
        let raw = cpu_img.as_bytes();
        let mut cpu_tight = Vec::with_capacity((h as usize) * row_bytes);
        for y in 0..h as usize {
            cpu_tight.extend_from_slice(&raw[y * stride..y * stride + row_bytes]);
        }
        (d2d_bgra, cpu_tight)
    };

    let sample_luma = |buf: &[u8], x: u32, y: u32| -> f32 {
        let o = ((y * 120 + x) * 4) as usize;
        0.299 * buf[o + 2] as f32 + 0.587 * buf[o + 1] as f32 + 0.114 * buf[o] as f32
    };
    let sample_rgb = |buf: &[u8], x: u32, y: u32| -> (u8, u8, u8) {
        let o = ((y * 120 + x) * 4) as usize;
        (buf[o + 2], buf[o + 1], buf[o])
    };

    let classic_red = MarkupColor::rgba(239, 68, 68, 255);
    let red_luma = 0.299 * 239.0 + 0.587 * 68.0 + 0.114 * 68.0; // ~119

    // 1. 圆形 & 方形实心有序号（1.5x DPI, radius=22.5px, 内环位于 r≈21.0px）：
    //    D2D 实时预览与 CPU 导出都必须清晰呈现高亮度白色内环间隙 + 柔和投影
    for shape in [NumberBadgeShape::Circle, NumberBadgeShape::RoundedSquare] {
        let el = make_badge(shape, true, false, classic_red, 1.5, 1);
        let (d2d, cpu) = render_both(&el, 255, 255, 255);
        for (backend, buf) in [("D2D", &d2d), ("CPU", &cpu)] {
            // 沿正上方 y 从中心向边缘扫描，寻找内环峰值亮度（y in 38..42 对应 r in 18..22）
            let ring_peak = (38..=42u32)
                .map(|y| sample_luma(buf, 60, y))
                .fold(0.0f32, f32::max);
            assert!(
                ring_peak > red_luma + 55.0,
                "[{backend} {shape:?}] 实心有序号必须存在清晰亮白内环间隙: ring_peak={ring_peak:.1}, red_luma={red_luma:.1}"
            );
            // 验证底侧投影区（radius=22.5 + shadow_dy=3.75 => y≈84..85）必须比纯白底暗
            let shadow_min = (84..=86u32)
                .map(|y| sample_luma(buf, 62, y))
                .fold(255.0f32, f32::min);
            assert!(
                shadow_min < 235.0,
                "[{backend} {shape:?}] 实心有序号底部必须存在柔和投影: shadow_min={shadow_min:.1}"
            );
        }
    }

    // 2. 圆形 & 方形实心 + 隐藏序号 (`hide_number_label = true`)：
    //    必须彻底关闭白色内环边框与柔和投影，还原纯净实心圆点/方点
    for shape in [NumberBadgeShape::Circle, NumberBadgeShape::RoundedSquare] {
        let el = make_badge(shape, true, true, classic_red, 1.5, 1);
        let (d2d, cpu) = render_both(&el, 32, 36, 44);
        for (backend, buf) in [("D2D", &d2d), ("CPU", &cpu)] {
            // 内环区域 (r=18..21, 即 y=39..42) 必须是纯主色红，绝不允许出现白环发亮
            for y in 40..=42u32 {
                let (r, g, b) = sample_rgb(buf, 60, y);
                assert!(
                    r >= 220 && g <= 90 && b <= 90,
                    "[{backend} {shape:?} hide_label=true] y={y} 严禁残留白色内环边框: rgb=({r},{g},{b})"
                );
            }
            // 底侧原投影区 (y=85) 必须保持纯净底色，0 阴影残留
            let (sr, sg, sb) = sample_rgb(buf, 62, 85);
            assert!(
                (sr as i32 - 32).abs() <= 2
                    && (sg as i32 - 36).abs() <= 2
                    && (sb as i32 - 44).abs() <= 2,
                "[{backend} {shape:?} hide_label=true] 严禁残留投影: rgb=({sr},{sg},{sb})"
            );
        }
    }

    // 3. 空心圆形 & 方形 (`fill = false`)：中心 100% 透明中空（直透底图），外环清晰着主色
    for shape in [NumberBadgeShape::Circle, NumberBadgeShape::RoundedSquare] {
        let el = make_badge(shape, false, true, classic_red, 1.5, 1);
        let (d2d, cpu) = render_both(&el, 24, 96, 168);
        for (backend, buf) in [("D2D", &d2d), ("CPU", &cpu)] {
            let (cr, cg, cb) = sample_rgb(buf, 60, 60);
            assert!(
                (cr as i32 - 24).abs() <= 2
                    && (cg as i32 - 96).abs() <= 2
                    && (cb as i32 - 168).abs() <= 2,
                "[{backend} {shape:?} hollow] 中心必须 100% 透明中空直透底图: rgb=({cr},{cg},{cb})"
            );
        }
    }

    // 4. 高 DPI 2.0x 防双乘 DPI 回归：radius = 15 * 2.0 = 30px，距圆心 38px 处必须仍为底色（绝非 60px）
    {
        let el = make_badge(NumberBadgeShape::Circle, true, true, classic_red, 2.0, 1);
        let (d2d, cpu) = render_both(&el, 20, 24, 30);
        for (backend, buf) in [("D2D", &d2d), ("CPU", &cpu)] {
            let (r_in, g_in, _) = sample_rgb(buf, 60, 35); // r=25 < 30 -> 红
            let (r_out, g_out, b_out) = sample_rgb(buf, 60, 22); // r=38 > 30 -> 纯底色
            assert!(
                r_in > 200 && g_in < 100,
                "[{backend} dpi=2.0] r=25 必须在徽章内: rgb=({r_in},{g_in},..)"
            );
            assert!(
                (r_out as i32 - 20).abs() <= 2
                    && (g_out as i32 - 24).abs() <= 2
                    && (b_out as i32 - 30).abs() <= 2,
                "[{backend} dpi=2.0] r=38 必须位于徽章外（严禁双乘 DPI 膨胀到 60px）: rgb=({r_out},{g_out},{b_out})"
            );
        }
    }

    // 5. 按需导出高清对照审图画廊（白底/深底 × D2D/CPU × 圆/方 × 有序号/隐藏序号/空心/亮黄/引出箭）
    if let Ok(dump_path) = std::env::var("TOOLS3000_DUMP_NUMBER_BADGE_SHEET")
        && !dump_path.trim().is_empty()
    {
        let sheet_w = 1040u32;
        let sheet_h = 560u32;
        let mut elems_light = Vec::new();
        let mut elems_dark = Vec::new();
        let yellow = MarkupColor::rgba(254, 240, 138, 255);
        let blue = MarkupColor::rgba(59, 130, 246, 255);

        let build_row = |y: i32, dpi: f32, out: &mut Vec<MarkupElement>| {
            let cases: [(NumberBadgeShape, bool, bool, MarkupColor, i32, NumberFormat, bool); 8] = [
                (NumberBadgeShape::Circle, true, false, classic_red, 1, NumberFormat::Arabic, false),
                (NumberBadgeShape::RoundedSquare, true, false, classic_red, 2, NumberFormat::Arabic, false),
                (NumberBadgeShape::Circle, true, true, classic_red, 3, NumberFormat::Arabic, false),
                (NumberBadgeShape::RoundedSquare, true, true, classic_red, 4, NumberFormat::Arabic, false),
                (NumberBadgeShape::Circle, false, false, blue, 5, NumberFormat::Arabic, false),
                (NumberBadgeShape::RoundedSquare, false, false, blue, 6, NumberFormat::Arabic, false),
                (NumberBadgeShape::Circle, true, false, yellow, 7, NumberFormat::UpperAlpha, false),
                (NumberBadgeShape::RoundedSquare, true, false, classic_red, 12, NumberFormat::Chinese, true),
            ];
            for (idx, (shape, fill, hide, col, val, fmt, arrow)) in cases.into_iter().enumerate() {
                let mut el = MarkupElement::new((idx + 1) as u64, MarkupTool::Number);
                el.start_pt = PointI::new(72 + idx as i32 * 124, y);
                el.end_pt = if arrow {
                    PointI::new(el.start_pt.x + 48, el.start_pt.y + 34)
                } else {
                    el.start_pt
                };
                el.has_leader_arrow = arrow;
                el.dpi_scale = dpi;
                el.number_size_scale = 1.0;
                el.number_shape = shape;
                el.number_format = fmt;
                el.number_value = val;
                el.fill = fill;
                el.hide_number_label = hide;
                el.color = col;
                out.push(el);
            }
        };
        build_row(72, 1.5, &mut elems_light);
        build_row(210, 1.5, &mut elems_dark);

        let d2d_strip = render_d2d_to_bgra(sheet_w as i32, 280, |gfx, rt| {
            unsafe {
                rt.Clear(Some(&rgba(1.0, 1.0, 1.0, 1.0)));
                if let Ok(br) = rt.CreateSolidColorBrush(&rgba(30.0 / 255.0, 34.0 / 255.0, 42.0 / 255.0, 1.0), None) {
                    rt.FillRectangle(&rect_f(0.0, 140.0, sheet_w as f32, 280.0), &br);
                }
            }
            draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), &elems_light, None, None);
            draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), &elems_dark, None, None);
        });

        let mut cpu_base_vec = vec![0u8; (sheet_w * 280 * 4) as usize];
        for y in 0..280u32 {
            let (r, g, b) = if y < 140 { (255, 255, 255) } else { (30, 34, 42) };
            let row = &mut cpu_base_vec[(y * sheet_w * 4) as usize..((y + 1) * sheet_w * 4) as usize];
            for px in row.as_chunks_mut::<4>().0 {
                px[0] = b;
                px[1] = g;
                px[2] = r;
                px[3] = 255;
            }
        }
        let cpu_base = ImageBuf::from_vec(
            sheet_w,
            280,
            (sheet_w * 4) as usize,
            PixelFormat::Bgra8Straight,
            cpu_base_vec,
        )
        .expect("cpu base");
        let mut all_cpu = elems_light;
        all_cpu.extend(elems_dark);
        let cpu_strip_img = MarkupRasterizer::composite(&cpu_base, &all_cpu)
            .expect("cpu sheet composite")
            .convert_to(PixelFormat::Bgra8Straight);
        let strip_row_bytes = (sheet_w * 4) as usize;
        let strip_stride = cpu_strip_img.stride();
        let strip_raw = cpu_strip_img.as_bytes();
        let mut cpu_strip = Vec::with_capacity(280 * strip_row_bytes);
        for y in 0..280usize {
            cpu_strip.extend_from_slice(&strip_raw[y * strip_stride..y * strip_stride + strip_row_bytes]);
        }

        let half_bytes = (sheet_w * 280 * 4) as usize;
        let mut full_vec = vec![0u8; (sheet_w * sheet_h * 4) as usize];
        full_vec[..half_bytes].copy_from_slice(&d2d_strip[..half_bytes]);
        full_vec[half_bytes..].copy_from_slice(&cpu_strip[..half_bytes]);
        let full = ImageBuf::from_vec(
            sheet_w,
            sheet_h,
            (sheet_w * 4) as usize,
            PixelFormat::Bgra8Straight,
            full_vec,
        )
        .expect("full sheet");
        let png = encode_image_png_default(&full).expect("encode comparison sheet png");
        std::fs::write(&dump_path, png).expect("write comparison sheet png");
    }
}

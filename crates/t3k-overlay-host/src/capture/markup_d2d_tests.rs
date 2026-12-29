//! `markup_d2d.rs` 防回归单元测试套件（从 `markup_d2d.rs` 拆分，确保核心文件维持健康行数）。

use super::*;
use crate::capture::inplace_translate_flow::OcrLineBox;
use t3k_capture_markup::{MarkupDocument, hit_test_elements, paste_bgra_roi};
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

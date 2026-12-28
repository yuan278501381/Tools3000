//! P3 D2D 实时矢量标注预览渲染器 (`markup_d2d.rs`)。
//!
//! 严格对齐 M0/SPEC §2.2.5 跨轨道公开函数签名，并与 `t3k-capture-markup::MarkupRasterizer`
//! 保持 100% 几何、配色与像素级一致。

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::ManuallyDrop;

use t3k_capture_markup::{
    ArrowStyle, BeautyShell, BeautyShellOptions, BeautyShellStyle, LineCapStyle, LineStyle,
    MagnifierCalloutStyle, MarkupColor, MarkupElement, MarkupRasterizer, MarkupTool,
    NumberBadgeShape, TextAlign, TextMarkupMode, TextReplaceEngine, TextReplaceRenderSpec,
    WatermarkConfig, WatermarkContext, WatermarkMode, WatermarkRenderer, apply_blur_effect,
    apply_inpaint_element_to_canvas, apply_mosaic_effect, build_cubic_ribbon_arrow_mesh,
    build_sweep_fade_arrow_mesh, build_tapered_arrow_mesh, compute_adaptive_text_outline_color,
    element_selection_box, eval_cubic_bezier_frame, eval_curved_text_points, eval_wavy_points,
    evaluate_beauty_torn_depth, is_endpoint_handle_tool, normalize_beauty_torn_edges_mask,
    resolve_beauty_palette_rgb, resolve_concentric_radii, resolve_cubic_ribbon_points,
    resolve_effective_beauty_padding, resolve_sweep_fade_points, sample_region_luminance,
    BEAUTY_TORN_BOTTOM, BEAUTY_TORN_LEFT, BEAUTY_TORN_RIGHT, BEAUTY_TORN_TOP,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_ALTERNATE, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM, D2D1_DASH_STYLE_DASH,
    D2D1_DASH_STYLE_DASH_DOT, D2D1_DASH_STYLE_DOT, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap, ID2D1Geometry, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_HIT_TEST_METRICS, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Interface, PCWSTR};

use crate::capture::inplace_translate_flow::TextReplaceSessionState;
use crate::native_win::{draw_image_buf_d2d, rect_f_to_d2d, to_wide_null};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, rect_f, rgba, rounded_rect};

const MAX_ROI_BITMAP_CACHE: usize = 24;

#[derive(Clone)]
struct CachedRoiEntry {
    rt_raw: usize,
    key: u64,
    roi: RectI,
    bitmap: ID2D1Bitmap,
}

thread_local! {
    static ROI_BITMAP_CACHE: RefCell<VecDeque<CachedRoiEntry>> = const { RefCell::new(VecDeque::new()) };
}

/// 冷路径/离屏渲染目标销毁前清空线程局部 ROI D2D 位图缓存，
/// 防止 `ID2D1Bitmap` 悬空并在 `LdrShutdownProcess` 期间触发 `DXGI_ERROR_INVALID_CALL` (0x87a)。
pub(crate) fn clear_roi_bitmap_cache() {
    ROI_BITMAP_CACHE.with(|cell| {
        cell.borrow_mut().clear();
    });
}

#[inline]
fn mc_to_d2d(c: MarkupColor) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: c.a as f32 / 255.0,
    }
}

#[inline]
fn pt2f(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

#[inline]
fn mat_identity() -> Matrix3x2 {
    Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: 0.0, m32: 0.0 }
}

#[inline]
fn mul_mat(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31,
        m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

#[inline]
fn mat_translate(dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: dx, m32: dy }
}

#[inline]
fn mat_rotate_at(deg: f32, cx: f32, cy: f32) -> Matrix3x2 {
    if deg.abs() < 0.05 {
        return mat_identity();
    }
    let (s, c) = deg.to_radians().sin_cos();
    Matrix3x2 {
        m11: c,
        m12: s,
        m21: -s,
        m22: c,
        m31: cx - cx * c + cy * s,
        m32: cy - cx * s - cy * c,
    }
}

fn make_stroke_style(gfx: &SharedGraphics, style: LineStyle) -> Option<ID2D1StrokeStyle> {
    if style == LineStyle::Solid || style == LineStyle::Wavy {
        return gfx.get_or_create_round_stroke_style();
    }
    let dash_style = match style {
        LineStyle::Dashed => D2D1_DASH_STYLE_DASH,
        LineStyle::Dotted => D2D1_DASH_STYLE_DOT,
        LineStyle::DashDot => D2D1_DASH_STYLE_DASH_DOT,
        LineStyle::Solid | LineStyle::Wavy => unreachable!(),
    };
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: dash_style,
        dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, None).ok() }
}

fn make_custom_dash_style(gfx: &SharedGraphics, dashes: &[f32]) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_CUSTOM,
        dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, Some(dashes)).ok() }
}

struct D2dTextFormatSpec<'a> {
    family: &'a str,
    locale: &'a str,
    font_sz: f32,
    bold: bool,
    italic: bool,
    align: TextAlign,
    center_para: bool,
    wrap: bool,
    rtl: bool,
}

fn make_text_format(
    gfx: &SharedGraphics,
    spec: &D2dTextFormatSpec<'_>,
) -> Option<IDWriteTextFormat> {
    let fam_w = to_wide_null(spec.family);
    let loc_w = to_wide_null(spec.locale);
    let weight = if spec.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
    let style = if spec.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
    unsafe {
        let fmt = gfx
            .dwrite_factory
            .CreateTextFormat(
                PCWSTR(fam_w.as_ptr()),
                None,
                weight,
                style,
                DWRITE_FONT_STRETCH_NORMAL,
                spec.font_sz.max(8.0),
                PCWSTR(loc_w.as_ptr()),
            )
            .ok()?;
        let _ = fmt.SetWordWrapping(if spec.wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        });
        let _ = fmt.SetTextAlignment(match spec.align {
            TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = fmt.SetParagraphAlignment(if spec.center_para {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        if spec.rtl {
            let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
        }
        Some(fmt)
    }
}

fn build_polygon_geometry(
    gfx: &SharedGraphics,
    pts: &[(f32, f32)],
    closed: bool,
) -> Option<ID2D1PathGeometry> {
    if pts.len() < 2 {
        return None;
    }
    unsafe {
        let geo = gfx.d2d_factory.CreatePathGeometry().ok()?;
        let sink = geo.Open().ok()?;
        let begin = if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
        sink.BeginFigure(pt2f(pts[0].0, pts[0].1), begin);
        for &p in &pts[1..] {
            sink.AddLine(pt2f(p.0, p.1));
        }
        sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        sink.Close().ok()?;
        Some(geo)
    }
}

fn create_d2d_bitmap_from_image(rt: &ID2D1RenderTarget, img: &ImageBuf) -> Option<ID2D1Bitmap> {
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    let premul = img.convert_to(PixelFormat::Bgra8Premul);
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U { width: premul.width(), height: premul.height() };
    unsafe {
        rt.CreateBitmap(size, Some(premul.as_bytes().as_ptr().cast()), premul.stride() as u32, &props).ok()
    }
}

fn hash_element_roi_key(elem: &MarkupElement, bg: &ImageBuf) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0100_0000_01b3);
    };
    for v in [
        elem.id,
        elem.tool as u64,
        elem.start_pt.x as u64,
        elem.start_pt.y as u64,
        elem.end_pt.x as u64,
        elem.end_pt.y as u64,
        elem.mosaic_block_size as u64,
        elem.blur_radius.to_bits() as u64,
        elem.inpaint_strength as u64,
        elem.effect_freehand_mode as u64,
        elem.effect_brush_width as u64,
        elem.pen_points.len() as u64,
        elem.text_spans.len() as u64,
        elem.text_markup_mode as u64,
        ((elem.color.r as u64) << 24)
            | ((elem.color.g as u64) << 16)
            | ((elem.color.b as u64) << 8)
            | (elem.color.a as u64),
        bg.width() as u64,
        bg.height() as u64,
        elem.text.len() as u64,
    ] {
        mix(&mut h, v);
    }
    if let Some(last) = elem.pen_points.last() {
        mix(&mut h, last.x as u64);
        mix(&mut h, last.y as u64);
    }
    for sp in &elem.text_spans {
        mix(&mut h, sp.left as u64);
        mix(&mut h, sp.top as u64);
        mix(&mut h, sp.right as u64);
        mix(&mut h, sp.bottom as u64);
    }
    for b in elem.text.as_bytes().iter().take(16) {
        mix(&mut h, *b as u64);
    }
    h
}

fn crop_bgra(bg: &ImageBuf, roi: RectI) -> Option<ImageBuf> {
    let w = roi.width().max(0) as u32;
    let h = roi.height().max(0) as u32;
    if w == 0 || h == 0 {
        return None;
    }
    let straight = bg.convert_to(PixelFormat::Bgra8Straight);
    let mut sub = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    let row_bytes = (w as usize) * 4;
    for y in 0..h {
        let srow = straight.row((roi.top + y as i32) as u32);
        let drow = sub.row_mut(y);
        let off = (roi.left as usize) * 4;
        drow.copy_from_slice(&srow[off..off + row_bytes]);
    }
    Some(sub)
}

fn get_or_build_effect_roi_bitmap(
    rt: &ID2D1RenderTarget,
    elem: &MarkupElement,
    bg: &ImageBuf,
) -> Option<(RectI, ID2D1Bitmap)> {
    let (bw, bh) = (bg.width() as i32, bg.height() as i32);
    if bw <= 0 || bh <= 0 {
        return None;
    }
    let bbox = elem.bounding_box();
    let pad = match elem.tool {
        MarkupTool::Blur => (elem.blur_radius.clamp(1.0, 48.0) * 1.8).ceil() as i32 + 4,
        MarkupTool::Inpaint => 28,
        MarkupTool::TextReplace => 18,
        _ => 4,
    };
    let roi = RectI::new(
        (bbox.left - pad).max(0),
        (bbox.top - pad).max(0),
        (bbox.right + pad).min(bw),
        (bbox.bottom + pad).min(bh),
    );
    if !roi.is_valid() {
        return None;
    }
    let rt_raw = rt.as_raw() as usize;
    let key = hash_element_roi_key(elem, bg);
    if let Some(hit) = ROI_BITMAP_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .find(|e| e.rt_raw == rt_raw && e.key == key && e.roi == roi)
            .map(|e| (e.roi, e.bitmap.clone()))
    }) {
        return Some(hit);
    }

    let mut sub = crop_bgra(bg, roi)?;
    let mut shifted = elem.clone();
    shifted.translate(-roi.left, -roi.top);
    match elem.tool {
        MarkupTool::Mosaic => apply_mosaic_effect(&mut sub, &shifted),
        MarkupTool::Blur => apply_blur_effect(&mut sub, &shifted),
        MarkupTool::Inpaint => {
            let _ = apply_inpaint_element_to_canvas(&mut sub, &shifted, true);
        }
        MarkupTool::TextReplace => {
            let spec = TextReplaceRenderSpec {
                source_rect: shifted.bounding_box(),
                char_boxes: shifted.replace_char_boxes.clone(),
                original_text: shifted.replace_original_text.clone(),
                new_text: shifted.text.clone(),
                text_color: shifted.color,
                font_size_px: shifted.font_size,
                font_weight: if shifted.font_bold { 700 } else { 400 },
                font_class: shifted.replace_font_class,
                offset_x: 0.0,
                offset_y: 0.0,
                bg_mode: shifted.replace_bg_mode,
                style_initialized: false,
                reflow_right_tail: false,
                right_tail_rect: RectI::default(),
            };
            let _ = TextReplaceEngine::render_replacement(&mut sub, &spec);
        }
        MarkupTool::Highlight => {
            MarkupRasterizer::render_element(&mut sub, &shifted);
        }
        _ => return None,
    }
    let bmp = create_d2d_bitmap_from_image(rt, &sub)?;
    ROI_BITMAP_CACHE.with(|cell| {
        let mut q = cell.borrow_mut();
        while q.len() >= MAX_ROI_BITMAP_CACHE {
            q.pop_front();
        }
        q.push_back(CachedRoiEntry { rt_raw, key, roi, bitmap: bmp.clone() });
    });
    Some((roi, bmp))
}

struct D2dLineCapSpec {
    tip: (f32, f32),
    dir: (f32, f32),
    cap: LineCapStyle,
    thickness: f32,
    color: MarkupColor,
}

fn draw_line_cap_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    spec: &D2dLineCapSpec,
) {
    let (tip, dir, cap, thickness, color) = (spec.tip, spec.dir, spec.cap, spec.thickness, spec.color);
    if cap == LineCapStyle::None {
        return;
    }
    let len = dir.0.hypot(dir.1);
    if len < 1e-4 {
        return;
    }
    let (ux, uy) = (dir.0 / len, dir.1 / len);
    let (nx, ny) = (-uy, ux);
    let head_len = (thickness * 3.6).clamp(10.0, 36.0);
    let head_w = head_len * 0.58;
    let round_stroke = gfx.get_or_create_round_stroke_style();
    let sw = thickness.max(1.5);

    unsafe {
        brush.SetColor(&mc_to_d2d(color));
        match cap {
            LineCapStyle::None => {}
            LineCapStyle::OpenArrow => {
                let pts = [
                    (tip.0 - ux * head_len + nx * head_w, tip.1 - uy * head_len + ny * head_w),
                    tip,
                    (tip.0 - ux * head_len - nx * head_w, tip.1 - uy * head_len - ny * head_w),
                ];
                if let Some(geo) = build_polygon_geometry(gfx, &pts, false) {
                    rt.DrawGeometry(&geo, brush, sw, round_stroke.as_ref());
                }
            }
            LineCapStyle::SolidTriangle | LineCapStyle::HollowTriangle => {
                let pts = [
                    tip,
                    (tip.0 - ux * head_len + nx * head_w, tip.1 - uy * head_len + ny * head_w),
                    (tip.0 - ux * head_len - nx * head_w, tip.1 - uy * head_len - ny * head_w),
                ];
                if let Some(geo) = build_polygon_geometry(gfx, &pts, true) {
                    if cap == LineCapStyle::SolidTriangle {
                        rt.FillGeometry(&geo, brush, None);
                    } else {
                        rt.DrawGeometry(&geo, brush, sw, round_stroke.as_ref());
                    }
                }
            }
            LineCapStyle::StealthArrow => {
                let pts = [
                    tip,
                    (tip.0 - ux * head_len + nx * head_w, tip.1 - uy * head_len + ny * head_w),
                    (tip.0 - ux * (head_len * 0.72), tip.1 - uy * (head_len * 0.72)),
                    (tip.0 - ux * head_len - nx * head_w, tip.1 - uy * head_len - ny * head_w),
                ];
                if let Some(geo) = build_polygon_geometry(gfx, &pts, true) {
                    rt.FillGeometry(&geo, brush, None);
                }
            }
            LineCapStyle::SolidCircle | LineCapStyle::HollowCircle => {
                let r = (thickness * 1.4).clamp(4.0, 14.0);
                let ell = D2D1_ELLIPSE { point: pt2f(tip.0, tip.1), radiusX: r, radiusY: r };
                if cap == LineCapStyle::SolidCircle {
                    rt.FillEllipse(&ell, brush);
                } else {
                    rt.DrawEllipse(&ell, brush, sw, round_stroke.as_ref());
                }
            }
            LineCapStyle::SolidDiamond | LineCapStyle::HollowDiamond => {
                let r = (thickness * 1.8).clamp(5.0, 18.0);
                let pts = [
                    (tip.0 + ux * r * 0.5, tip.1 + uy * r * 0.5),
                    (tip.0 - ux * r * 0.5 + nx * r * 0.7, tip.1 - uy * r * 0.5 + ny * r * 0.7),
                    (tip.0 - ux * r * 1.5, tip.1 - uy * r * 1.5),
                    (tip.0 - ux * r * 0.5 - nx * r * 0.7, tip.1 - uy * r * 0.5 - ny * r * 0.7),
                ];
                if let Some(geo) = build_polygon_geometry(gfx, &pts, true) {
                    if cap == LineCapStyle::SolidDiamond {
                        rt.FillGeometry(&geo, brush, None);
                    } else {
                        rt.DrawGeometry(&geo, brush, sw, round_stroke.as_ref());
                    }
                }
            }
            LineCapStyle::BarStop => {
                let half = (thickness * 2.0).clamp(5.0, 18.0);
                rt.DrawLine(
                    pt2f(tip.0 + nx * half, tip.1 + ny * half),
                    pt2f(tip.0 - nx * half, tip.1 - ny * half),
                    brush,
                    sw,
                    round_stroke.as_ref(),
                );
            }
        }
    }
}

unsafe fn with_offset_shadow(
    rt: &ID2D1RenderTarget,
    dx: f32,
    dy: f32,
    f: impl FnOnce(),
) {
    let mut cur = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut cur);
        rt.SetTransform(&mul_mat(mat_translate(dx, dy), cur));
        f();
        rt.SetTransform(&cur);
    }
}

fn draw_arrow_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
) {
    let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let w = (elem.thickness * eff_dpi).max(2.0 * eff_dpi);
    let border_w = if elem.arrow_outline_width > 0.05 {
        elem.arrow_outline_width.clamp(0.0, 12.0) * eff_dpi
    } else {
        0.0
    };
    let has_shadow = elem.arrow_shadow || elem.text_shadow;
    let round_stroke = gfx.get_or_create_round_stroke_style();
    let shadow_c = rgba(12.0 / 255.0, 18.0 / 255.0, 30.0 / 255.0, 66.0 / 255.0);

    if elem.arrow_style == ArrowStyle::SweepFade {
        let pts = resolve_sweep_fade_points(elem);
        let mesh = build_sweep_fade_arrow_mesh(pts[0], pts[1], pts[2], w);
        if mesh.valid
            && let Some(geo) = build_polygon_geometry(gfx, &mesh.outline, true)
        {
            unsafe {
                if has_shadow {
                    with_offset_shadow(rt, 2.0 * eff_dpi, 3.0 * eff_dpi, || {
                        brush.SetColor(&shadow_c);
                        rt.FillGeometry(&geo, brush, None);
                    });
                }
                if border_w > 0.05 {
                    brush.SetColor(&mc_to_d2d(elem.arrow_outline_color));
                    rt.DrawGeometry(&geo, brush, border_w * 2.0, round_stroke.as_ref());
                }
                let base_a = if elem.color.a > 0 { elem.color.a as f32 / 255.0 } else { 1.0 };
                let (r, g, b) = (
                    elem.color.r as f32 / 255.0,
                    elem.color.g as f32 / 255.0,
                    elem.color.b as f32 / 255.0,
                );
                let stops = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: rgba(r, g, b, 0.0) },
                    D2D1_GRADIENT_STOP { position: 0.32, color: rgba(r, g, b, base_a * 0.65) },
                    D2D1_GRADIENT_STOP { position: mesh.opaque_stop, color: rgba(r, g, b, base_a) },
                    D2D1_GRADIENT_STOP { position: 1.0, color: rgba(r, g, b, base_a) },
                ];
                if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    && let Ok(grad) = rt.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: pt2f(mesh.fade_start.0, mesh.fade_start.1),
                            endPoint: pt2f(mesh.fade_end.0, mesh.fade_end.1),
                        },
                        None,
                        &sc,
                    )
                {
                    rt.FillGeometry(&geo, &grad, None);
                    return;
                }
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.FillGeometry(&geo, brush, None);
            }
        }
        return;
    }

    if elem.arrow_style == ArrowStyle::CubicRibbon {
        let pts = resolve_cubic_ribbon_points(elem);
        let mesh = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], w);
        if mesh.valid
            && let Some(geo) = build_polygon_geometry(gfx, &mesh.outline, true)
        {
            unsafe {
                if has_shadow {
                    with_offset_shadow(rt, 2.0 * eff_dpi, 3.2 * eff_dpi, || {
                        brush.SetColor(&shadow_c);
                        rt.FillGeometry(&geo, brush, None);
                    });
                }
                if border_w > 0.05 {
                    brush.SetColor(&mc_to_d2d(elem.arrow_outline_color));
                    rt.DrawGeometry(&geo, brush, border_w * 2.0, round_stroke.as_ref());
                }
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.FillGeometry(&geo, brush, None);
            }
        }
        return;
    }

    if elem.arrow_style.is_tapered() {
        let mesh = build_tapered_arrow_mesh(p0, p1, w);
        if mesh.valid
            && let Some(geo) = build_polygon_geometry(gfx, &mesh.vertices, true)
        {
            let stroke_w = w.clamp(1.6 * eff_dpi, 7.0 * eff_dpi);
            unsafe {
                if elem.arrow_style == ArrowStyle::SolidTapered {
                    if has_shadow {
                        with_offset_shadow(rt, 1.8 * eff_dpi, 2.8 * eff_dpi, || {
                            brush.SetColor(&shadow_c);
                            rt.FillGeometry(&geo, brush, None);
                        });
                    }
                    if border_w > 0.05 {
                        brush.SetColor(&mc_to_d2d(elem.arrow_outline_color));
                        rt.DrawGeometry(&geo, brush, border_w * 2.0, round_stroke.as_ref());
                    }
                    brush.SetColor(&mc_to_d2d(elem.color));
                    rt.FillGeometry(&geo, brush, None);
                } else {
                    if has_shadow {
                        with_offset_shadow(rt, 2.0 * eff_dpi, 3.0 * eff_dpi, || {
                            brush.SetColor(&shadow_c);
                            rt.DrawGeometry(&geo, brush, stroke_w + border_w * 2.0, round_stroke.as_ref());
                        });
                    }
                    if border_w > 0.05 {
                        brush.SetColor(&mc_to_d2d(elem.arrow_outline_color));
                        rt.DrawGeometry(&geo, brush, stroke_w + border_w * 2.0, round_stroke.as_ref());
                    }
                    brush.SetColor(&mc_to_d2d(elem.color));
                    rt.DrawGeometry(&geo, brush, stroke_w, round_stroke.as_ref());
                }
            }
        }
        return;
    }

    let stroke = make_stroke_style(gfx, elem.line_style);
    let is_curved = elem.tool == MarkupTool::CurvedArrow || elem.smooth_curve || elem.pen_points.len() >= 3;
    let (end_dir, start_dir) = if is_curved {
        let [_, ctrl, _] = resolve_sweep_fade_points(elem);
        if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { geo.Open() }
        {
            unsafe {
                sink.BeginFigure(pt2f(p0.0, p0.1), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: pt2f(ctrl.0, ctrl.1),
                    point2: pt2f(p1.0, p1.1),
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sink.Close();
                if has_shadow {
                    with_offset_shadow(rt, 2.0 * eff_dpi, 3.0 * eff_dpi, || {
                        brush.SetColor(&shadow_c);
                        rt.DrawGeometry(&geo, brush, w + border_w * 2.0, stroke.as_ref());
                    });
                }
                if border_w > 0.05 {
                    brush.SetColor(&mc_to_d2d(elem.arrow_outline_color));
                    rt.DrawGeometry(&geo, brush, w + border_w * 2.0, stroke.as_ref());
                }
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.DrawGeometry(&geo, brush, w, stroke.as_ref());
            }
        }
        ((p1.0 - ctrl.0, p1.1 - ctrl.1), (p0.0 - ctrl.0, p0.1 - ctrl.1))
    } else {
        unsafe {
            if has_shadow {
                with_offset_shadow(rt, 2.0 * eff_dpi, 3.0 * eff_dpi, || {
                    brush.SetColor(&shadow_c);
                    rt.DrawLine(pt2f(p0.0, p0.1), pt2f(p1.0, p1.1), brush, w + border_w * 2.0, stroke.as_ref());
                });
            }
            if border_w > 0.05 {
                brush.SetColor(&mc_to_d2d(elem.arrow_outline_color));
                rt.DrawLine(pt2f(p0.0, p0.1), pt2f(p1.0, p1.1), brush, w + border_w * 2.0, stroke.as_ref());
            }
            brush.SetColor(&mc_to_d2d(elem.color));
            rt.DrawLine(pt2f(p0.0, p0.1), pt2f(p1.0, p1.1), brush, w, stroke.as_ref());
        }
        ((p1.0 - p0.0, p1.1 - p0.1), (p0.0 - p1.0, p0.1 - p1.1))
    };

    let end_cap = match elem.arrow_style {
        ArrowStyle::Thin => LineCapStyle::OpenArrow,
        ArrowStyle::Standard => LineCapStyle::SolidTriangle,
        _ => LineCapStyle::StealthArrow,
    };
    if border_w > 0.05 {
        draw_line_cap_d2d(gfx, rt, brush, &D2dLineCapSpec { tip: p1, dir: end_dir, cap: end_cap, thickness: w + border_w * 2.0, color: elem.arrow_outline_color });
        if elem.arrow_style == ArrowStyle::DoubleEnded {
            draw_line_cap_d2d(gfx, rt, brush, &D2dLineCapSpec { tip: p0, dir: start_dir, cap: end_cap, thickness: w + border_w * 2.0, color: elem.arrow_outline_color });
        }
    }
    draw_line_cap_d2d(gfx, rt, brush, &D2dLineCapSpec { tip: p1, dir: end_dir, cap: end_cap, thickness: w, color: elem.color });
    if elem.arrow_style == ArrowStyle::DoubleEnded {
        draw_line_cap_d2d(gfx, rt, brush, &D2dLineCapSpec { tip: p0, dir: start_dir, cap: end_cap, thickness: w, color: elem.color });
    }
}

fn draw_text_element_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    frozen_bg: Option<&ImageBuf>,
) {
    if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
        draw_curved_text_d2d(gfx, rt, brush, elem, frozen_bg);
        return;
    }

    let bbox = element_selection_box(elem);
    let pad = 6.0f32;
    let box_rect = rect_f(
        bbox.left as f32 - pad,
        bbox.top as f32 - pad,
        (bbox.right as f32 + pad).max(bbox.left as f32 + 24.0),
        (bbox.bottom as f32 + pad).max(bbox.top as f32 + elem.font_size + pad * 2.0),
    );
    let rr = rounded_rect(box_rect, elem.text_box_corner_radius);
    unsafe {
        if elem.text_box_fill {
            brush.SetColor(&mc_to_d2d(elem.text_box_fill_color));
            rt.FillRoundedRectangle(&rr, brush);
        }
        if elem.text_box_border {
            brush.SetColor(&mc_to_d2d(elem.text_box_border_color));
            let st = make_stroke_style(gfx, elem.text_box_border_style);
            rt.DrawRoundedRectangle(&rr, brush, elem.text_box_border_width.max(1.0), st.as_ref());
        }
    }
    if elem.text.is_empty() {
        return;
    }

    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let font_sz = (elem.font_size * eff_dpi).max(10.0);
    let i18n = OverlayI18n::global();
    let fam = if elem.font_family.trim().is_empty() {
        i18n.preferred_font_family()
    } else {
        elem.font_family.as_str()
    };
    let Some(fmt) = make_text_format(
        gfx,
        &D2dTextFormatSpec {
            family: fam,
            locale: i18n.dwrite_locale(),
            font_sz,
            bold: elem.font_bold,
            italic: elem.font_italic,
            align: elem.text_align,
            center_para: false,
            wrap: elem.text_max_width > 10.0,
            rtl: i18n.is_rtl(),
        },
    ) else {
        return;
    };

    let wide: Vec<u16> = elem.text.encode_utf16().collect();
    let max_w = if elem.text_max_width > 10.0 {
        elem.text_max_width * eff_dpi
    } else {
        (bbox.width().max(240) as f32).max(1024.0)
    };
    let max_h = (bbox.height().max(120) as f32).max(1024.0);
    let Ok(layout) = (unsafe { gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, max_w, max_h) }) else {
        return;
    };
    if elem.font_underline {
        unsafe {
            let _ = layout.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 });
        }
    }
    let (x, y) = (bbox.left as f32, bbox.top as f32);
    unsafe {
        if elem.text_shadow {
            brush.SetColor(&rgba(0.0, 0.0, 0.0, 120.0 / 255.0));
            rt.DrawTextLayout(pt2f(x + 1.5, y + 1.5), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if elem.text_outline {
            let outline_c = if elem.text_outline_color.is_auto() {
                let bg_luma = frozen_bg.map(|bg| sample_region_luminance(bg, bbox)).unwrap_or(0.5);
                compute_adaptive_text_outline_color(elem.color, bg_luma)
            } else {
                elem.text_outline_color
            };
            brush.SetColor(&mc_to_d2d(outline_c));
            let ot = elem.outline_thickness.clamp(1.0, 4.0) * eff_dpi;
            for &(ox, oy) in &[(-ot, 0.0), (ot, 0.0), (0.0, -ot), (0.0, ot)] {
                rt.DrawTextLayout(pt2f(x + ox, y + oy), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
        brush.SetColor(&mc_to_d2d(elem.color));
        rt.DrawTextLayout(pt2f(x, y), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
}

fn draw_curved_text_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    frozen_bg: Option<&ImageBuf>,
) {
    let pts = eval_curved_text_points(elem);
    if elem.curved_text_show_path {
        if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { geo.Open() }
        {
            unsafe {
                sink.BeginFigure(pt2f(pts[0].x as f32, pts[0].y as f32), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: pt2f(pts[1].x as f32, pts[1].y as f32),
                    point2: pt2f(pts[2].x as f32, pts[2].y as f32),
                    point3: pt2f(pts[3].x as f32, pts[3].y as f32),
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sink.Close();
                brush.SetColor(&mc_to_d2d(elem.text_box_border_color));
                let st = make_stroke_style(gfx, elem.curved_text_path_style);
                rt.DrawGeometry(&geo, brush, 2.0, st.as_ref());
            }
        }
        if elem.curved_text_show_end_dots {
            unsafe {
                brush.SetColor(&mc_to_d2d(elem.text_box_border_color));
                for &ep in &[pts[0], pts[3]] {
                    rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(ep.x as f32, ep.y as f32), radiusX: 3.5, radiusY: 3.5 }, brush);
                }
            }
        }
    }

    let chars: Vec<char> = elem.text.chars().collect();
    if chars.is_empty() {
        return;
    }
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let font_sz = (elem.font_size * eff_dpi).max(10.0);
    let i18n = OverlayI18n::global();
    let fam = if elem.font_family.trim().is_empty() { i18n.preferred_font_family() } else { elem.font_family.as_str() };
    let Some(fmt) = make_text_format(
        gfx,
        &D2dTextFormatSpec {
            family: fam,
            locale: i18n.dwrite_locale(),
            font_sz,
            bold: elem.font_bold,
            italic: elem.font_italic,
            align: TextAlign::Center,
            center_para: false,
            wrap: false,
            rtl: false,
        },
    ) else {
        return;
    };

    let outline_c = if elem.text_outline_color.is_auto() {
        let bg_luma = frozen_bg.map(|bg| sample_region_luminance(bg, element_selection_box(elem))).unwrap_or(0.5);
        compute_adaptive_text_outline_color(elem.color, bg_luma)
    } else {
        elem.text_outline_color
    };

    let n = chars.len();
    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    for (i, ch) in chars.into_iter().enumerate() {
        let t = if n == 1 { 0.5 } else { 0.08 + 0.84 * (i as f32 / (n - 1) as f32) };
        let (px, py, angle_deg) = eval_cubic_bezier_frame(&pts, t);
        let mut s_buf = [0u16; 2];
        let s_slice = ch.encode_utf16(&mut s_buf);
        let rc = rect_f(px - font_sz * 0.6, py - font_sz, px + font_sz * 0.6, py + font_sz * 0.3);
        unsafe {
            rt.SetTransform(&mul_mat(mat_rotate_at(angle_deg, px, py), base_tf));
            if elem.text_outline {
                brush.SetColor(&mc_to_d2d(outline_c));
                let r_off = rect_f(rc.left - 1.0, rc.top, rc.right - 1.0, rc.bottom);
                rt.DrawText(s_slice, &fmt, &r_off, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
            }
            brush.SetColor(&mc_to_d2d(elem.color));
            rt.DrawText(s_slice, &fmt, &rc, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
        }
    }
    unsafe { rt.SetTransform(&base_tf) };
}

fn draw_spotlight_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
) {
    let size = unsafe { rt.GetSize() };
    let bbox = elem.bounding_box();
    let hole = rect_f(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32);
    let Ok(geo) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else { return };
    let Ok(sink) = (unsafe { geo.Open() }) else { return };
    unsafe {
        sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
        let pad = 8192.0f32;
        sink.BeginFigure(pt2f(-pad, -pad), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(pt2f(size.width + pad, -pad));
        sink.AddLine(pt2f(size.width + pad, size.height + pad));
        sink.AddLine(pt2f(-pad, size.height + pad));
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        if elem.spotlight_ellipse {
            let (cx, cy) = ((hole.left + hole.right) * 0.5, (hole.top + hole.bottom) * 0.5);
            let (rx, ry) = ((hole.right - hole.left) * 0.5, (hole.bottom - hole.top) * 0.5);
            const K: f32 = 0.552_284_8;
            let (kx, ky) = (rx * K, ry * K);
            sink.BeginFigure(pt2f(cx, cy - ry), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(cx + kx, cy - ry), point2: pt2f(cx + rx, cy - ky), point3: pt2f(cx + rx, cy) });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(cx + rx, cy + ky), point2: pt2f(cx + kx, cy + ry), point3: pt2f(cx, cy + ry) });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(cx - kx, cy + ry), point2: pt2f(cx - rx, cy + ky), point3: pt2f(cx - rx, cy) });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(cx - rx, cy - ky), point2: pt2f(cx - kx, cy - ry), point3: pt2f(cx, cy - ry) });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        } else {
            let r = elem.corner_radius.clamp(0.0, (hole.right - hole.left).min(hole.bottom - hole.top) * 0.5);
            if r <= 0.25 {
                sink.BeginFigure(pt2f(hole.left, hole.top), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(pt2f(hole.right, hole.top));
                sink.AddLine(pt2f(hole.right, hole.bottom));
                sink.AddLine(pt2f(hole.left, hole.bottom));
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            } else {
                let k = r * 0.552_284_8;
                sink.BeginFigure(pt2f(hole.left + r, hole.top), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(pt2f(hole.right - r, hole.top));
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(hole.right - r + k, hole.top), point2: pt2f(hole.right, hole.top + r - k), point3: pt2f(hole.right, hole.top + r) });
                sink.AddLine(pt2f(hole.right, hole.bottom - r));
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(hole.right, hole.bottom - r + k), point2: pt2f(hole.right - r + k, hole.bottom), point3: pt2f(hole.right - r, hole.bottom) });
                sink.AddLine(pt2f(hole.left + r, hole.bottom));
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(hole.left + r - k, hole.bottom), point2: pt2f(hole.left, hole.bottom - r + k), point3: pt2f(hole.left, hole.bottom - r) });
                sink.AddLine(pt2f(hole.left, hole.top + r));
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt2f(hole.left, hole.top + r - k), point2: pt2f(hole.left + r - k, hole.top), point3: pt2f(hole.left + r, hole.top) });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        }
        let _ = sink.Close();

        brush.SetColor(&rgba(0.0, 0.0, 0.0, elem.spotlight_dim_alpha.clamp(0.15, 0.85)));
        rt.FillGeometry(&geo, brush, None);

        if elem.spotlight_border {
            brush.SetColor(&mc_to_d2d(elem.color));
            let st = make_stroke_style(gfx, elem.line_style);
            let sw = elem.thickness.max(2.0);
            if elem.spotlight_ellipse {
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: pt2f((hole.left + hole.right) * 0.5, (hole.top + hole.bottom) * 0.5),
                        radiusX: (hole.right - hole.left) * 0.5,
                        radiusY: (hole.bottom - hole.top) * 0.5,
                    },
                    brush, sw, st.as_ref(),
                );
            } else {
                rt.DrawRoundedRectangle(&rounded_rect(hole, elem.corner_radius), brush, sw, st.as_ref());
            }
        }
    }
}

fn draw_magnifier_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    frozen_bg: Option<&ImageBuf>,
) {
    let scale = elem.magnifier_scale.clamp(1.5, 6.0);
    let rx = elem.magnifier_radius.clamp(20, 240) as f32;
    let ry = if elem.magnifier_radius_y > 0 { elem.magnifier_radius_y.clamp(20, 240) as f32 } else { rx };
    let (src_cx, src_cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let dst_c = elem.magnifier_lens_center();
    let (dst_cx, dst_cy) = (dst_c.x as f32, dst_c.y as f32);
    let is_square = elem.number_shape == NumberBadgeShape::RoundedSquare;
    let sq_corner = (rx.min(ry) * 0.24).clamp(6.0, 20.0);
    let lens_rect = rect_f(dst_cx - rx, dst_cy - ry, dst_cx + rx, dst_cy + ry);

    if elem.magnifier_callout_mode && dst_c != elem.start_pt {
        let (dx, dy) = (dst_cx - src_cx, dst_cy - src_cy);
        let dist = dx.hypot(dy).max(1.0);
        let (nx, ny) = (-dy / dist, dx / dist);
        let src_r = (rx.min(ry) / scale).clamp(8.0, 48.0);
        let st = make_stroke_style(
            gfx,
            if elem.magnifier_callout_style == MagnifierCalloutStyle::DashedDirect {
                LineStyle::Dashed
            } else {
                LineStyle::Solid
            },
        );
        unsafe {
            brush.SetColor(&rgba(elem.color.r as f32 / 255.0, elem.color.g as f32 / 255.0, elem.color.b as f32 / 255.0, 0.82));
            match elem.magnifier_callout_style {
                MagnifierCalloutStyle::TangentFrustum => {
                    let lens_r = rx.min(ry);
                    for side in [-1.0f32, 1.0f32] {
                        rt.DrawLine(pt2f(src_cx + nx * src_r * side, src_cy + ny * src_r * side), pt2f(dst_cx + nx * lens_r * side, dst_cy + ny * lens_r * side), brush, 1.8, st.as_ref());
                    }
                    rt.DrawEllipse(&D2D1_ELLIPSE { point: pt2f(src_cx, src_cy), radiusX: src_r, radiusY: src_r }, brush, 1.8, st.as_ref());
                }
                MagnifierCalloutStyle::ElbowLeader => {
                    let mid_x = (src_cx + dst_cx) * 0.5;
                    rt.DrawLine(pt2f(src_cx, src_cy), pt2f(mid_x, src_cy), brush, 1.8, st.as_ref());
                    rt.DrawLine(pt2f(mid_x, src_cy), pt2f(mid_x, dst_cy), brush, 1.8, st.as_ref());
                    rt.DrawLine(pt2f(mid_x, dst_cy), pt2f(dst_cx, dst_cy), brush, 1.8, st.as_ref());
                }
                MagnifierCalloutStyle::DashedDirect | MagnifierCalloutStyle::CenterPointer => {
                    rt.DrawLine(pt2f(src_cx, src_cy), pt2f(dst_cx, dst_cy), brush, 1.8, st.as_ref());
                    if elem.magnifier_callout_style == MagnifierCalloutStyle::CenterPointer {
                        brush.SetColor(&mc_to_d2d(elem.color));
                        rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(src_cx, src_cy), radiusX: 4.0, radiusY: 4.0 }, brush);
                    }
                }
            }
        }
    }

    if let Some(bg) = frozen_bg {
        let (bw, bh) = (bg.width() as i32, bg.height() as i32);
        let half_w = (rx / scale).ceil() as i32 + 1;
        let half_h = (ry / scale).ceil() as i32 + 1;
        let roi = RectI::new(
            (elem.start_pt.x - half_w).max(0),
            (elem.start_pt.y - half_h).max(0),
            (elem.start_pt.x + half_w).min(bw),
            (elem.start_pt.y + half_h).min(bh),
        );
        if roi.is_valid()
            && let Some(sub) = crop_bgra(bg, roi)
            && let Some(bmp) = create_d2d_bitmap_from_image(rt, &sub)
        {
            let clip_geo: Option<ID2D1Geometry> = unsafe {
                if is_square {
                    gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(lens_rect, sq_corner)).ok().and_then(|g| g.cast().ok())
                } else {
                    gfx.d2d_factory.CreateEllipseGeometry(&D2D1_ELLIPSE { point: pt2f(dst_cx, dst_cy), radiusX: rx, radiusY: ry }).ok().and_then(|g| g.cast().ok())
                }
            };
            if let Some(cg) = clip_geo && let Ok(layer) = unsafe { rt.CreateLayer(None) } {
                let mut params = D2D1_LAYER_PARAMETERS {
                    contentBounds: lens_rect,
                    geometricMask: ManuallyDrop::new(Some(cg)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: mat_identity(),
                    opacity: 1.0,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                // 保持真实倍率映射：边缘被裁剪的 ROI 仅填充其按倍率映射后的目标子矩形，严禁拉伸铺满整个镜面
                let mapped_dst = rect_f(
                    dst_cx + (roi.left as f32 - src_cx) * scale,
                    dst_cy + (roi.top as f32 - src_cy) * scale,
                    dst_cx + (roi.right as f32 - src_cx) * scale,
                    dst_cy + (roi.bottom as f32 - src_cy) * scale,
                );
                let src_rect = rect_f(0.0, 0.0, sub.width() as f32, sub.height() as f32);
                unsafe {
                    rt.PushLayer(&params, &layer);
                    rt.DrawBitmap(
                        &bmp,
                        Some(&mapped_dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        Some(&src_rect),
                    );
                    rt.PopLayer();
                    ManuallyDrop::drop(&mut params.geometricMask);
                    ManuallyDrop::drop(&mut params.opacityBrush);
                }
            }
        }
    }

    unsafe {
        brush.SetColor(&mc_to_d2d(elem.color));
        let sw = elem.thickness.clamp(1.5, 8.0);
        let round_stroke = gfx.get_or_create_round_stroke_style();
        if is_square {
            rt.DrawRoundedRectangle(&rounded_rect(lens_rect, sq_corner), brush, sw, round_stroke.as_ref());
        } else {
            rt.DrawEllipse(&D2D1_ELLIPSE { point: pt2f(dst_cx, dst_cy), radiusX: rx, radiusY: ry }, brush, sw, round_stroke.as_ref());
        }
        if elem.magnifier_show_badge {
            let badge_text = format!("{:.1}x", scale);
            let br = rect_f(dst_cx - 20.0, dst_cy + ry - 9.0, dst_cx + 20.0, dst_cy + ry + 9.0);
            brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 220.0 / 255.0));
            rt.FillRoundedRectangle(&rounded_rect(br, 9.0), brush);
            if let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: "Segoe UI", locale: "en-US", font_sz: 11.0, bold: true, italic: false, align: TextAlign::Center, center_para: true, wrap: false, rtl: false }) {
                let wide: Vec<u16> = badge_text.encode_utf16().collect();
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 1.0));
                rt.DrawText(&wide, &fmt, &br, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
            }
        }
    }
}

fn draw_selection_overlay_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
) {
    let accent = rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.96);
    let white = rgba(1.0, 1.0, 1.0, 0.98);
    let dash = make_custom_dash_style(gfx, &[4.0, 3.0]);
    let round_stroke = gfx.get_or_create_round_stroke_style();

    let draw_handle = |cx: f32, cy: f32| unsafe {
        let ell = D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: 4.5, radiusY: 4.5 };
        brush.SetColor(&white);
        rt.FillEllipse(&ell, brush);
        brush.SetColor(&accent);
        rt.DrawEllipse(&ell, brush, 1.6, round_stroke.as_ref());
    };

    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    let rot_bbox = elem.bounding_box();
    let has_rot = elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05;

    if is_endpoint_handle_tool(elem) || (elem.tool == MarkupTool::Number && elem.has_leader_arrow) {
        if has_rot {
            unsafe {
                rt.SetTransform(&mul_mat(
                    mat_rotate_at(
                        elem.rotation_deg,
                        (rot_bbox.left + rot_bbox.right) as f32 * 0.5,
                        (rot_bbox.top + rot_bbox.bottom) as f32 * 0.5,
                    ),
                    base_tf,
                ));
            }
        }
        draw_handle(elem.start_pt.x as f32, elem.start_pt.y as f32);
        draw_handle(elem.end_pt.x as f32, elem.end_pt.y as f32);
        if elem.tool == MarkupTool::CurvedArrow && elem.pen_points.len() == 3 {
            draw_handle(elem.pen_points[1].x as f32, elem.pen_points[1].y as f32);
        }
        unsafe { rt.SetTransform(&base_tf) };
        return;
    }

    let sel = element_selection_box(elem);
    let (l, t, r, b) = (sel.left as f32 - 3.0, sel.top as f32 - 3.0, sel.right as f32 + 3.0, sel.bottom as f32 + 3.0);
    let (cx, cy) = ((l + r) * 0.5, (t + b) * 0.5);

    if has_rot {
        unsafe {
            rt.SetTransform(&mul_mat(
                mat_rotate_at(
                    elem.rotation_deg,
                    (rot_bbox.left + rot_bbox.right) as f32 * 0.5,
                    (rot_bbox.top + rot_bbox.bottom) as f32 * 0.5,
                ),
                base_tf,
            ));
        }
    }
    unsafe {
        brush.SetColor(&accent);
        rt.DrawRectangle(&rect_f(l, t, r, b), brush, 1.4, dash.as_ref());
    }
    for (hx, hy) in [(l, t), (cx, t), (r, t), (r, cy), (r, b), (cx, b), (l, b), (l, cy)] {
        draw_handle(hx, hy);
    }
    unsafe { rt.SetTransform(&base_tf) };
}

fn draw_single_element_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    frozen_bg: Option<&ImageBuf>,
) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        let bbox = elem.bounding_box();
        unsafe {
            rt.SetTransform(&mul_mat(
                mat_rotate_at(elem.rotation_deg, (bbox.left + bbox.right) as f32 * 0.5, (bbox.top + bbox.bottom) as f32 * 0.5),
                base_tf,
            ));
        }
    }

    match elem.tool {
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle => {
            let bbox = elem.bounding_box();
            let r = rect_f(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32);
            let radius = if elem.tool == MarkupTool::RoundedRectangle { elem.corner_radius.max(8.0) } else { elem.corner_radius };
            let rr = rounded_rect(r, radius);
            let bw = (if elem.shape_border_width > 0.0 { elem.shape_border_width } else { elem.thickness }) * eff_dpi;
            let st = make_stroke_style(gfx, elem.line_style);
            unsafe {
                if elem.arrow_shadow || elem.text_shadow {
                    let sh_rr = rounded_rect(rect_f(r.left + 2.0, r.top + 3.0, r.right + 2.0, r.bottom + 3.0), radius);
                    brush.SetColor(&rgba(12.0 / 255.0, 18.0 / 255.0, 30.0 / 255.0, 68.0 / 255.0));
                    if elem.fill { rt.FillRoundedRectangle(&sh_rr, brush); } else { rt.DrawRoundedRectangle(&sh_rr, brush, bw, st.as_ref()); }
                }
                if elem.fill {
                    let fc = if elem.shape_fill_color.is_auto() { elem.color } else { elem.shape_fill_color };
                    brush.SetColor(&mc_to_d2d(fc));
                    rt.FillRoundedRectangle(&rr, brush);
                }
                if elem.shape_border_enabled || !elem.fill {
                    let bc = if elem.shape_border_color.is_auto() { elem.color } else { elem.shape_border_color };
                    brush.SetColor(&mc_to_d2d(bc));
                    rt.DrawRoundedRectangle(&rr, brush, bw, st.as_ref());
                }
            }
        }
        MarkupTool::Ellipse => {
            let bbox = elem.bounding_box();
            let ell = D2D1_ELLIPSE {
                point: pt2f((bbox.left + bbox.right) as f32 * 0.5, (bbox.top + bbox.bottom) as f32 * 0.5),
                radiusX: bbox.width() as f32 * 0.5,
                radiusY: bbox.height() as f32 * 0.5,
            };
            let bw = (if elem.shape_border_width > 0.0 { elem.shape_border_width } else { elem.thickness }) * eff_dpi;
            let st = make_stroke_style(gfx, elem.line_style);
            unsafe {
                if elem.arrow_shadow || elem.text_shadow {
                    let sh_ell = D2D1_ELLIPSE { point: pt2f(ell.point.x + 2.0, ell.point.y + 3.0), radiusX: ell.radiusX, radiusY: ell.radiusY };
                    brush.SetColor(&rgba(12.0 / 255.0, 18.0 / 255.0, 30.0 / 255.0, 68.0 / 255.0));
                    if elem.fill { rt.FillEllipse(&sh_ell, brush); } else { rt.DrawEllipse(&sh_ell, brush, bw, st.as_ref()); }
                }
                if elem.fill {
                    let fc = if elem.shape_fill_color.is_auto() { elem.color } else { elem.shape_fill_color };
                    brush.SetColor(&mc_to_d2d(fc));
                    rt.FillEllipse(&ell, brush);
                }
                if elem.shape_border_enabled || !elem.fill {
                    let bc = if elem.shape_border_color.is_auto() { elem.color } else { elem.shape_border_color };
                    brush.SetColor(&mc_to_d2d(bc));
                    rt.DrawEllipse(&ell, brush, bw, st.as_ref());
                }
            }
        }
        MarkupTool::Line | MarkupTool::DashedLine => {
            let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
            let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
            let style = if elem.tool == MarkupTool::DashedLine && elem.line_style == LineStyle::Solid { LineStyle::Dashed } else { elem.line_style };
            let w = elem.thickness * eff_dpi;
            let st = make_stroke_style(gfx, style);
            unsafe {
                brush.SetColor(&mc_to_d2d(elem.color));
                if style == LineStyle::Wavy {
                    let pts = eval_wavy_points(p0, p1, (w * 1.4).max(3.0), (w * 4.5).max(12.0));
                    if let Some(geo) = build_polygon_geometry(gfx, &pts, false) {
                        rt.DrawGeometry(&geo, brush, w, st.as_ref());
                    }
                } else {
                    rt.DrawLine(pt2f(p0.0, p0.1), pt2f(p1.0, p1.1), brush, w, st.as_ref());
                }
            }
            draw_line_cap_d2d(gfx, rt, brush, &D2dLineCapSpec { tip: p0, dir: (p0.0 - p1.0, p0.1 - p1.1), cap: elem.start_cap, thickness: w, color: elem.color });
            if elem.tool == MarkupTool::Line && elem.end_cap != LineCapStyle::None {
                draw_line_cap_d2d(gfx, rt, brush, &D2dLineCapSpec { tip: p1, dir: (p1.0 - p0.0, p1.1 - p0.1), cap: elem.end_cap, thickness: w, color: elem.color });
            }
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => draw_arrow_d2d(gfx, rt, brush, elem),
        MarkupTool::Pen => {
            if !elem.pen_points.is_empty() {
                let w = elem.thickness * eff_dpi;
                unsafe { brush.SetColor(&mc_to_d2d(elem.color)) };
                if elem.pen_points.len() == 1 {
                    let p = elem.pen_points[0];
                    unsafe { rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(p.x as f32, p.y as f32), radiusX: w * 0.5, radiusY: w * 0.5 }, brush); }
                } else if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() } && let Ok(sink) = unsafe { geo.Open() } {
                    unsafe {
                        sink.BeginFigure(pt2f(elem.pen_points[0].x as f32, elem.pen_points[0].y as f32), D2D1_FIGURE_BEGIN_HOLLOW);
                        if elem.smooth_curve && elem.pen_points.len() >= 3 {
                            for i in 1..elem.pen_points.len() - 1 {
                                let (curr, next) = (elem.pen_points[i], elem.pen_points[i + 1]);
                                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                                    point1: pt2f(curr.x as f32, curr.y as f32),
                                    point2: pt2f((curr.x + next.x) as f32 * 0.5, (curr.y + next.y) as f32 * 0.5),
                                });
                            }
                            let last = *elem.pen_points.last().unwrap();
                            sink.AddLine(pt2f(last.x as f32, last.y as f32));
                        } else {
                            for pt in &elem.pen_points[1..] {
                                sink.AddLine(pt2f(pt.x as f32, pt.y as f32));
                            }
                        }
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sink.Close();
                        let st = make_stroke_style(gfx, elem.line_style);
                        rt.DrawGeometry(&geo, brush, w, st.as_ref());
                    }
                }
            }
        }
        MarkupTool::Highlight => {
            let hl_a = if elem.color.a == 255 { 110.0 / 255.0 } else { elem.color.a as f32 / 255.0 };
            let spans = if !elem.text_spans.is_empty() { elem.text_spans.clone() } else { vec![elem.bounding_box()] };
            let round_stroke = gfx.get_or_create_round_stroke_style();
            unsafe {
                match elem.text_markup_mode {
                    TextMarkupMode::Highlight | TextMarkupMode::RectRegion => {
                        if let Some(bg) = frozen_bg && let Some((roi, bmp)) = get_or_build_effect_roi_bitmap(rt, elem, bg) {
                            let dst = rect_f(roi.left as f32, roi.top as f32, roi.right as f32, roi.bottom as f32);
                            rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                        } else {
                            let fallback_a = (hl_a * 0.72).clamp(0.16, 0.52);
                            brush.SetColor(&rgba(elem.color.r as f32 / 255.0, elem.color.g as f32 / 255.0, elem.color.b as f32 / 255.0, fallback_a));
                            for s in spans {
                                rt.FillRoundedRectangle(&rounded_rect(rect_f(s.left as f32, s.top as f32, s.right as f32, s.bottom as f32), 3.0), brush);
                            }
                        }
                    }
                    TextMarkupMode::StraightUnderline => {
                        brush.SetColor(&mc_to_d2d(elem.color));
                        let sw = elem.thickness.max(2.0);
                        for s in spans {
                            rt.DrawLine(pt2f(s.left as f32, s.bottom as f32), pt2f(s.right as f32, s.bottom as f32), brush, sw, round_stroke.as_ref());
                        }
                    }
                    TextMarkupMode::WavyUnderline => {
                        brush.SetColor(&mc_to_d2d(elem.color));
                        let sw = elem.thickness.max(1.8);
                        for s in spans {
                            let pts = eval_wavy_points((s.left as f32, s.bottom as f32), (s.right as f32, s.bottom as f32), 2.5, 10.0);
                            if let Some(geo) = build_polygon_geometry(gfx, &pts, false) {
                                rt.DrawGeometry(&geo, brush, sw, round_stroke.as_ref());
                            }
                        }
                    }
                }
            }
        }
        MarkupTool::Number => {
            if elem.has_leader_arrow && elem.end_pt != elem.start_pt {
                let mut arrow = elem.clone();
                arrow.tool = MarkupTool::Arrow;
                draw_arrow_d2d(gfx, rt, brush, &arrow);
            }
            let (cx, cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
            let r = elem.effective_number_radius_px() as f32;
            let round_stroke = gfx.get_or_create_round_stroke_style();
            unsafe {
                brush.SetColor(&mc_to_d2d(elem.color));
                match elem.number_shape {
                    NumberBadgeShape::Circle => {
                        let ell = D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: r, radiusY: r };
                        if elem.fill { rt.FillEllipse(&ell, brush); } else { rt.DrawEllipse(&ell, brush, (r * 0.18).max(2.0), round_stroke.as_ref()); }
                    }
                    NumberBadgeShape::RoundedSquare => {
                        let rr = rounded_rect(rect_f(cx - r, cy - r, cx + r, cy + r), r * 0.35);
                        if elem.fill { rt.FillRoundedRectangle(&rr, brush); } else { rt.DrawRoundedRectangle(&rr, brush, (r * 0.18).max(2.0), round_stroke.as_ref()); }
                    }
                }
                if !elem.hide_number_label {
                    let label = elem.number_format.format_value(elem.number_value);
                    let font_sz = (r * 1.15).clamp(11.0, 48.0);
                    let label_color = if elem.fill {
                        let luma = (0.2126 * elem.color.r as f32 + 0.7152 * elem.color.g as f32 + 0.0722 * elem.color.b as f32) / 255.0;
                        if luma > 0.62 { MarkupColor::BLACK } else { MarkupColor::WHITE }
                    } else {
                        elem.color
                    };
                    if let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: "Segoe UI", locale: "en-US", font_sz, bold: true, italic: false, align: TextAlign::Center, center_para: true, wrap: false, rtl: false }) {
                        let wide: Vec<u16> = label.encode_utf16().collect();
                        brush.SetColor(&mc_to_d2d(label_color));
                        rt.DrawText(&wide, &fmt, &rect_f(cx - r, cy - r, cx + r, cy + r), brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
                    }
                }
            }
        }
        MarkupTool::Spotlight => draw_spotlight_d2d(gfx, rt, brush, elem),
        MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint | MarkupTool::TextReplace => {
            if let Some(bg) = frozen_bg && let Some((roi, bmp)) = get_or_build_effect_roi_bitmap(rt, elem, bg) {
                let dst = rect_f(roi.left as f32, roi.top as f32, roi.right as f32, roi.bottom as f32);
                unsafe { rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
            } else {
                let bbox = elem.bounding_box();
                let dst = rect_f(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32);
                let fill_c = match elem.tool {
                    MarkupTool::Inpaint => rgba(0.16, 0.80, 0.56, 0.34),
                    MarkupTool::Blur => rgba(0.58, 0.64, 0.72, 0.36),
                    _ => rgba(0.24, 0.54, 0.98, 0.32),
                };
                unsafe {
                    brush.SetColor(&fill_c);
                    rt.FillRoundedRectangle(&rounded_rect(dst, 4.0), brush);
                }
                if elem.tool == MarkupTool::TextReplace && !elem.text.is_empty() {
                    draw_text_element_d2d(gfx, rt, brush, elem, None);
                }
            }
        }
        MarkupTool::Text | MarkupTool::CurvedText => draw_text_element_d2d(gfx, rt, brush, elem, frozen_bg),
        MarkupTool::Magnifier => draw_magnifier_d2d(gfx, rt, brush, elem, frozen_bg),
        MarkupTool::Watermark | MarkupTool::Eraser => {}
    }

    unsafe { rt.SetTransform(&base_tf) };
}

/// 绘制全部矢量标注图元与选中态焦框（SPEC §2.2.5 契约）。
pub fn draw_markup_elements_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    elements: &[MarkupElement],
    selected_id: Option<u64>,
    frozen_bg: Option<&ImageBuf>,
) {
    if elements.is_empty() {
        return;
    }
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else {
        return;
    };
    let mut old_tf = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut old_tf);
        if origin_offset.0.abs() > 0.01 || origin_offset.1.abs() > 0.01 {
            rt.SetTransform(&mul_mat(mat_translate(origin_offset.0, origin_offset.1), old_tf));
        }
    }
    for elem in elements {
        draw_single_element_d2d(gfx, rt, &brush, elem, frozen_bg);
    }
    if let Some(sel_id) = selected_id && let Some(sel_elem) = elements.iter().find(|e| e.id == sel_id) {
        draw_selection_overlay_d2d(gfx, rt, &brush, sel_elem);
    }
    unsafe { rt.SetTransform(&old_tf) };
}

/// 绘制实时内联文本编辑器：四通道样式 + 多行换行 + 选区高亮 + 闪烁光标（SPEC §2.2.5 契约）。
pub fn draw_active_inline_text_editor_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    elem: &MarkupElement,
    caret_pos: usize,
    sel_range: Option<(usize, usize)>,
    caret_visible: bool,
) {
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let mut old_tf = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut old_tf);
        if origin_offset.0.abs() > 0.01 || origin_offset.1.abs() > 0.01 {
            rt.SetTransform(&mul_mat(mat_translate(origin_offset.0, origin_offset.1), old_tf));
        }
    }

    if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
        draw_curved_text_d2d(gfx, rt, &brush, elem, None);
        if caret_visible {
            let pts = eval_curved_text_points(elem);
            let chars_len = elem.text.chars().count().max(1);
            let t = (caret_pos.min(chars_len) as f32 / chars_len as f32).clamp(0.08, 0.92);
            let (px, py, _) = eval_cubic_bezier_frame(&pts, t);
            let h = (elem.font_size * elem.dpi_scale.clamp(1.0, 4.0)).max(14.0);
            unsafe {
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.DrawLine(pt2f(px, py - h), pt2f(px, py + 2.0), &brush, 1.8, None);
            }
        }
        unsafe { rt.SetTransform(&old_tf) };
        return;
    }

    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let font_sz = (elem.font_size * eff_dpi).max(12.0);
    let bbox = element_selection_box(elem);
    let max_w = if elem.text_max_width > 12.0 { elem.text_max_width * eff_dpi } else { (bbox.width().max(160) as f32).max(240.0) };
    let max_h = (bbox.height().max(32) as f32).max(font_sz * 1.4);
    let i18n = OverlayI18n::global();
    let fam = if elem.font_family.trim().is_empty() { i18n.preferred_font_family() } else { elem.font_family.as_str() };
    let Some(fmt) = make_text_format(
        gfx,
        &D2dTextFormatSpec {
            family: fam,
            locale: i18n.dwrite_locale(),
            font_sz,
            bold: elem.font_bold,
            italic: elem.font_italic,
            align: elem.text_align,
            center_para: false,
            wrap: true,
            rtl: i18n.is_rtl(),
        },
    ) else {
        unsafe { rt.SetTransform(&old_tf) };
        return;
    };

    let wide: Vec<u16> = elem.text.encode_utf16().collect();
    let Ok(layout) = (unsafe { gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, max_w, max_h * 4.0) }) else {
        unsafe { rt.SetTransform(&old_tf) };
        return;
    };
    let mut metrics = Default::default();
    let _ = unsafe { layout.GetMetrics(&mut metrics) };
    let content_w = metrics.widthIncludingTrailingWhitespace.max(metrics.width).max(32.0);
    let content_h = metrics.height.max(font_sz * 1.35);
    let (x, y) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let edit_rect = rect_f(x - 6.0, y - 6.0, x + content_w + 12.0, y + content_h + 6.0);

    unsafe {
        if elem.text_box_fill {
            brush.SetColor(&mc_to_d2d(elem.text_box_fill_color));
            rt.FillRoundedRectangle(&rounded_rect(edit_rect, elem.text_box_corner_radius), &brush);
        } else {
            brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.14));
            rt.FillRoundedRectangle(&rounded_rect(edit_rect, 6.0), &brush);
        }
        if elem.text_box_border {
            brush.SetColor(&mc_to_d2d(elem.text_box_border_color));
            let st = make_stroke_style(gfx, elem.text_box_border_style);
            rt.DrawRoundedRectangle(&rounded_rect(edit_rect, elem.text_box_corner_radius), &brush, elem.text_box_border_width.max(1.0), st.as_ref());
        } else if let Some(dash) = make_custom_dash_style(gfx, &[4.0, 3.0]) {
            brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.90));
            rt.DrawRoundedRectangle(&rounded_rect(edit_rect, 6.0), &brush, 1.3, Some(&dash));
        }

        if let Some((s0, s1)) = sel_range && s0 != s1 {
            let total = elem.text.chars().count();
            let (a, b) = (s0.min(s1).min(total), s0.max(s1).min(total));
            let u16_a: u32 = elem.text.chars().take(a).map(|c| c.len_utf16() as u32).sum();
            let u16_len: u32 = elem.text.chars().skip(a).take(b - a).map(|c| c.len_utf16() as u32).sum();
            if u16_len > 0 {
                let mut hit_buf = [DWRITE_HIT_TEST_METRICS::default(); 8];
                let mut actual = 0u32;
                let _ = layout.HitTestTextRange(u16_a, u16_len, x, y, Some(&mut hit_buf), &mut actual);
                brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.34));
                for m in &hit_buf[..(actual as usize).min(8)] {
                    rt.FillRectangle(&rect_f(m.left, m.top, m.left + m.width, m.top + m.height), &brush);
                }
            }
        }

        if elem.text_shadow {
            brush.SetColor(&rgba(0.0, 0.0, 0.0, 120.0 / 255.0));
            rt.DrawTextLayout(pt2f(x + 1.5, y + 1.5), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if elem.text_outline {
            let oc = if elem.text_outline_color.is_auto() { compute_adaptive_text_outline_color(elem.color, 0.5) } else { elem.text_outline_color };
            brush.SetColor(&mc_to_d2d(oc));
            let ot = elem.outline_thickness.clamp(1.0, 4.0) * eff_dpi;
            for &(ox, oy) in &[(-ot, 0.0), (ot, 0.0), (0.0, -ot), (0.0, ot)] {
                rt.DrawTextLayout(pt2f(x + ox, y + oy), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
        brush.SetColor(&mc_to_d2d(elem.color));
        rt.DrawTextLayout(pt2f(x, y), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);

        if caret_visible {
            let clamped = caret_pos.min(elem.text.chars().count());
            let u16_pos: u32 = elem.text.chars().take(clamped).map(|c| c.len_utf16() as u32).sum();
            let (mut cx, mut cy) = (0.0f32, 0.0f32);
            let mut hm = DWRITE_HIT_TEST_METRICS::default();
            if layout.HitTestTextPosition(u16_pos, false, &mut cx, &mut cy, &mut hm).is_ok() {
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.DrawLine(pt2f(x + cx, y + hm.top), pt2f(x + cx, y + hm.top + hm.height.max(font_sz * 1.15)), &brush, 1.8, None);
            }
        }
        rt.SetTransform(&old_tf);
    }
}

/// 美化外壳 D2D 实时预览（SPEC §2.2.5）。
pub fn draw_beauty_shell_preview_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    canvas_rect: RectF,
    options: &BeautyShellOptions,
    inner_image: Option<&ImageBuf>,
) {
    if !canvas_rect.is_valid() {
        return;
    }
    if let Some(img) = inner_image
        && img.width() <= 1600
        && img.height() <= 1200
        && let Some(beautified) = BeautyShell::apply(img, options)
    {
        draw_image_buf_d2d(rt, &beautified, canvas_rect, 1.0);
        return;
    }
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let (w, h) = (canvas_rect.width(), canvas_rect.height());
    let d2d_c = rect_f_to_d2d(canvas_rect);

    match options.style {
        BeautyShellStyle::Canvas => {
            let pad = resolve_effective_beauty_padding(options.padding, w as u32, h as u32) as f32;
            let (inner_r, outer_r) = resolve_concentric_radii(options.corner_radius, pad as u32, w as u32, h as u32);
            let pal = resolve_beauty_palette_rgb(options.bg_type);
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: rgba(pal.c1[0] as f32 / 255.0, pal.c1[1] as f32 / 255.0, pal.c1[2] as f32 / 255.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 0.5, color: rgba(pal.c2[0] as f32 / 255.0, pal.c2[1] as f32 / 255.0, pal.c2[2] as f32 / 255.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 1.0, color: rgba(pal.c3[0] as f32 / 255.0, pal.c3[1] as f32 / 255.0, pal.c3[2] as f32 / 255.0, 1.0) },
            ];
            unsafe {
                if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    && let Ok(grad) = rt.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt2f(d2d_c.left, d2d_c.top), endPoint: pt2f(d2d_c.right, d2d_c.bottom) },
                        None,
                        &sc,
                    )
                {
                    rt.FillRoundedRectangle(&rounded_rect(d2d_c, outer_r), &grad);
                }
                let inner = rect_f(
                    (d2d_c.left + pad).min(d2d_c.right - 2.0),
                    (d2d_c.top + pad).min(d2d_c.bottom - 2.0),
                    (d2d_c.right - pad).max(d2d_c.left + 2.0),
                    (d2d_c.bottom - pad).max(d2d_c.top + 2.0),
                );
                if options.shadow_opacity > 0.01 {
                    let sh = rect_f(inner.left, inner.top + options.shadow_offset_y as f32, inner.right, inner.bottom + options.shadow_offset_y as f32);
                    brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, options.shadow_opacity.clamp(0.05, 0.5)));
                    rt.FillRoundedRectangle(&rounded_rect(sh, inner_r), &brush);
                }
                if let Some(img) = inner_image {
                    draw_image_buf_d2d(rt, img, RectF::new(inner.left, inner.top, inner.right, inner.bottom), 1.0);
                }
            }
        }
        BeautyShellStyle::MacOsWindow => {
            let title_h = 28.0f32.min(h * 0.25);
            unsafe {
                brush.SetColor(&rgba(244.0 / 255.0, 241.0 / 255.0, 238.0 / 255.0, 1.0));
                rt.FillRoundedRectangle(&rounded_rect(d2d_c, options.corner_radius.max(10.0)), &brush);
                for (cx_off, col) in [
                    (16.0, rgba(1.0, 95.0 / 255.0, 92.0 / 255.0, 1.0)),
                    (36.0, rgba(1.0, 189.0 / 255.0, 46.0 / 255.0, 1.0)),
                    (56.0, rgba(40.0 / 255.0, 201.0 / 255.0, 68.0 / 255.0, 1.0)),
                ] {
                    brush.SetColor(&col);
                    rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(d2d_c.left + cx_off, d2d_c.top + title_h * 0.5), radiusX: 6.0, radiusY: 6.0 }, &brush);
                }
            }
            if let Some(img) = inner_image {
                draw_image_buf_d2d(rt, img, RectF::new(d2d_c.left, d2d_c.top + title_h, d2d_c.right, d2d_c.bottom), 1.0);
            }
        }
        BeautyShellStyle::MinimalFrame => {
            if let Some(img) = inner_image {
                draw_image_buf_d2d(rt, img, canvas_rect, 1.0);
            }
            if options.minimal_frame_border {
                unsafe {
                    brush.SetColor(&rgba(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.5));
                    rt.DrawRoundedRectangle(&rounded_rect(d2d_c, options.corner_radius), &brush, 1.0, None);
                }
            }
        }
        BeautyShellStyle::TornEdge => {
            let mask = normalize_beauty_torn_edges_mask(options.torn_edges_mask);
            let amp = (w.min(h) * 0.048).clamp(4.0, 6.6);
            let pitch = (amp * 2.0).clamp(9.0, 13.0);
            let mut pts = Vec::new();
            let (sx, sy) = ((w / 3.0).ceil().clamp(8.0, 256.0) as usize, (h / 3.0).ceil().clamp(8.0, 256.0) as usize);
            for i in 0..=sx {
                let x = (i as f32 / sx as f32) * w;
                pts.push((canvas_rect.left + x, canvas_rect.top + if (mask & BEAUTY_TORN_TOP) != 0 { evaluate_beauty_torn_depth(x, w, amp, pitch, 0x11) } else { 0.0 }));
            }
            for i in 1..=sy {
                let y = (i as f32 / sy as f32) * h;
                pts.push((canvas_rect.right - if (mask & BEAUTY_TORN_RIGHT) != 0 { evaluate_beauty_torn_depth(y, h, amp, pitch, 0x47) } else { 0.0 }, canvas_rect.top + y));
            }
            for i in 1..=sx {
                let x = w - (i as f32 / sx as f32) * w;
                pts.push((canvas_rect.left + x, canvas_rect.bottom - if (mask & BEAUTY_TORN_BOTTOM) != 0 { evaluate_beauty_torn_depth(x, w, amp, pitch, 0x23) } else { 0.0 }));
            }
            for i in 1..sy {
                let y = h - (i as f32 / sy as f32) * h;
                pts.push((canvas_rect.left + if (mask & BEAUTY_TORN_LEFT) != 0 { evaluate_beauty_torn_depth(y, h, amp, pitch, 0x31) } else { 0.0 }, canvas_rect.top + y));
            }
            if let Some(geo) = build_polygon_geometry(gfx, &pts, true) {
                unsafe {
                    with_offset_shadow(rt, 0.0, 4.0, || {
                        brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.22));
                        rt.FillGeometry(&geo, &brush, None);
                    });
                    if let Some(img) = inner_image {
                        draw_image_buf_d2d(rt, img, canvas_rect, 1.0);
                    } else {
                        brush.SetColor(&rgba(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 0.92));
                        rt.FillGeometry(&geo, &brush, None);
                    }
                    brush.SetColor(&rgba(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.45));
                    rt.DrawGeometry(&geo, &brush, 1.0, None);
                }
            }
        }
    }
}

/// 单源水印实时预览渲染（SPEC §2.2.5 契约）。
pub fn draw_watermark_preview_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    target_rect: RectF,
    config: &WatermarkConfig,
    ctx: &WatermarkContext,
) {
    if (!config.enabled && !config.policy_forced) || !target_rect.is_valid() {
        return;
    }
    let text = WatermarkRenderer::resolve_dynamic_text(&config.text_template, ctx);
    if text.trim().is_empty() && config.mode != WatermarkMode::ImageLogo {
        return;
    }
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let opacity = config.opacity.clamp(0.04, 1.0);
    let scale = config.scale.clamp(0.35, 2.80);
    let (w, h) = (target_rect.width() as u32, target_rect.height() as u32);
    let i18n = OverlayI18n::global();

    match config.mode {
        WatermarkMode::ImageLogo => {
            if !config.image_path.trim().is_empty()
                && let Ok(bytes) = std::fs::read(config.image_path.trim())
                && let Ok(img) = t3k_capture_markup::decode_png_bytes_to_bgra(&bytes)
            {
                let tw = ((img.width() as f32) * scale).round().clamp(16.0, w as f32) as u32;
                let th = ((img.height() as f32) * scale).round().clamp(16.0, h as f32) as u32;
                let bounds = WatermarkRenderer::compute_single_badge_bounds(w, h, tw, th, config);
                draw_image_buf_d2d(
                    rt,
                    &img,
                    RectF::new(target_rect.left + bounds.left as f32, target_rect.top + bounds.top as f32, target_rect.left + bounds.right as f32, target_rect.top + bounds.bottom as f32),
                    opacity,
                );
            }
        }
        WatermarkMode::CornerText => {
            let font_sz = (14.0 * scale).clamp(11.0, 48.0);
            let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Left, center_para: false, wrap: false, rtl: i18n.is_rtl() }) else { return };
            let text_w = (gfx.measure_text_width(&text, &fmt).unwrap_or(140.0) + 12.0).ceil().max(32.0) as u32;
            let text_h = (font_sz * 1.4 + 6.0).ceil() as u32;
            let bounds = WatermarkRenderer::compute_single_badge_bounds(w, h, text_w, text_h, config);
            let dst = rect_f(target_rect.left + bounds.left as f32, target_rect.top + bounds.top as f32, target_rect.left + bounds.right as f32, target_rect.top + bounds.bottom as f32);
            let wide: Vec<u16> = text.encode_utf16().collect();
            unsafe {
                brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, opacity));
                rt.DrawText(&wide, &fmt, &dst, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
            }
        }
        WatermarkMode::TiledTraceability => {
            let font_sz = (13.0 * scale).clamp(11.0, 36.0);
            let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Left, center_para: false, wrap: false, rtl: i18n.is_rtl() }) else { return };
            let tw = gfx.measure_text_width(&text, &fmt).unwrap_or(160.0).max(60.0);
            let (step_x, step_y) = ((tw * 1.45).max(160.0), (font_sz * 6.0).max(88.0));
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut old_tf = Matrix3x2::default();
            unsafe {
                rt.GetTransform(&mut old_tf);
                rt.PushAxisAlignedClip(&rect_f_to_d2d(target_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                brush.SetColor(&rgba(128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, opacity));
            }
            let mut row_idx = 0i32;
            let mut y = target_rect.top - target_rect.height() * 0.35;
            while y < target_rect.bottom + step_y {
                let x_shift = if (row_idx & 1) == 0 { 0.0 } else { step_x * 0.5 };
                let mut x = target_rect.left - target_rect.width() * 0.35 + x_shift;
                while x < target_rect.right + step_x {
                    unsafe {
                        rt.SetTransform(&mul_mat(mat_rotate_at(-24.0, x, y), old_tf));
                        rt.DrawText(&wide, &fmt, &rect_f(x, y, x + tw + 16.0, y + font_sz * 1.6), &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
                    }
                    x += step_x;
                }
                y += step_y;
                row_idx += 1;
            }
            unsafe {
                rt.SetTransform(&old_tf);
                rt.PopAxisAlignedClip();
            }
        }
    }
}

/// 文字无痕替换悬停可选行高亮与实时编辑预览叠加（SPEC §2.2.5 契约）。
pub fn draw_text_replace_overlay_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    state: &TextReplaceSessionState,
    caret_pos: usize,
    caret_visible: bool,
) {
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let mut old_tf = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut old_tf);
        if origin_offset.0.abs() > 0.01 || origin_offset.1.abs() > 0.01 {
            rt.SetTransform(&mul_mat(mat_translate(origin_offset.0, origin_offset.1), old_tf));
        }
    }
    let dash = make_custom_dash_style(gfx, &[4.0, 3.0]);
    for (idx, lb) in state.line_boxes.iter().enumerate() {
        let r = rect_f(lb.rect.left as f32, lb.rect.top as f32, lb.rect.right as f32, lb.rect.bottom as f32);
        unsafe {
            if state.active_index == Some(idx) {
                brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.12));
                rt.FillRoundedRectangle(&rounded_rect(r, 4.0), &brush);
                brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.96));
                rt.DrawRoundedRectangle(&rounded_rect(r, 4.0), &brush, 1.6, dash.as_ref());
            } else if state.hovered_index == Some(idx) {
                brush.SetColor(&rgba(14.0 / 255.0, 165.0 / 255.0, 233.0 / 255.0, 0.14));
                rt.FillRoundedRectangle(&rounded_rect(r, 4.0), &brush);
                brush.SetColor(&rgba(14.0 / 255.0, 165.0 / 255.0, 233.0 / 255.0, 0.85));
                rt.DrawRoundedRectangle(&rounded_rect(r, 4.0), &brush, 1.2, None);
            } else {
                brush.SetColor(&rgba(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.45));
                rt.DrawRoundedRectangle(&rounded_rect(r, 3.0), &brush, 0.9, dash.as_ref());
            }
        }
    }

    if let Some(active_idx) = state.active_index && let Some(lb) = state.line_boxes.get(active_idx) {
        let edit_r = state.editing_rect.unwrap_or(lb.rect);
        let font_sz = (edit_r.height().max(12) as f32 * 0.82).clamp(11.0, 72.0);
        let i18n = OverlayI18n::global();
        if let Some(fmt) = make_text_format(
            gfx,
            &D2dTextFormatSpec {
                family: i18n.preferred_font_family(),
                locale: i18n.dwrite_locale(),
                font_sz,
                bold: false,
                italic: false,
                align: TextAlign::Left,
                center_para: false,
                wrap: false,
                rtl: i18n.is_rtl(),
            },
        ) {
            let wide: Vec<u16> = state.draft_text.encode_utf16().collect();
            let max_w = (edit_r.width().max(120) as f32).max(font_sz * 10.0);
            let max_h = (edit_r.height().max(24) as f32) * 1.5;
            if let Ok(layout) = unsafe { gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, max_w, max_h) } {
                let mut metrics = Default::default();
                let _ = unsafe { layout.GetMetrics(&mut metrics) };
                let box_w = metrics.widthIncludingTrailingWhitespace.max(edit_r.width() as f32).max(32.0);
                let box_r = rect_f(edit_r.left as f32 - 3.0, edit_r.top as f32 - 2.0, edit_r.left as f32 + box_w + 6.0, edit_r.bottom as f32 + 2.0);
                unsafe {
                    brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.88));
                    rt.FillRoundedRectangle(&rounded_rect(box_r, 5.0), &brush);
                    brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.98));
                    rt.DrawRoundedRectangle(&rounded_rect(box_r, 5.0), &brush, 1.5, None);
                    brush.SetColor(&rgba(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 1.0));
                    rt.DrawTextLayout(pt2f(edit_r.left as f32, edit_r.top as f32), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    if caret_visible {
                        let clamped = caret_pos.min(state.draft_text.chars().count());
                        let u16_pos: u32 = state.draft_text.chars().take(clamped).map(|c| c.len_utf16() as u32).sum();
                        let (mut cx, mut cy) = (0.0f32, 0.0f32);
                        let mut hm = DWRITE_HIT_TEST_METRICS::default();
                        if layout.HitTestTextPosition(u16_pos, false, &mut cx, &mut cy, &mut hm).is_ok() {
                            rt.DrawLine(pt2f(edit_r.left as f32 + cx, edit_r.top as f32 + 1.0), pt2f(edit_r.left as f32 + cx, edit_r.bottom as f32 - 1.0), &brush, 1.8, None);
                        }
                    }
                }
            }
        }
    }
    unsafe { rt.SetTransform(&old_tf) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::inplace_translate_flow::OcrLineBox;
    use t3k_capture_markup::{MarkupDocument, PointI, hit_test_elements};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, SelectObject,
    };

    #[test]
    fn d2d_renders_all_20_markup_tools_and_overlays_without_error() {
        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let dc_rt = gfx.create_dc_target().expect("create_dc_target");
        let rt: ID2D1RenderTarget = dc_rt.cast().expect("cast ID2D1RenderTarget");
        let bg = ImageBuf::filled_bgra(320, 240, PixelFormat::Bgra8Straight, [238, 240, 244, 255]).unwrap();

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

        assert_eq!(hit_test_elements(doc.elements(), PointI::new(10, 10), 6).map(|h| h.element_id), Some(sel_id));

        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 320,
                    biHeight: -240,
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
            dc_rt.BindDC(mem_dc, &RECT { left: 0, top: 0, right: 320, bottom: 240 }).unwrap();
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            draw_markup_elements_d2d(&gfx, &rt, (0.0, 0.0), doc.elements(), Some(sel_id), Some(&bg));
            draw_active_inline_text_editor_d2d(&gfx, &rt, (0.0, 0.0), &txt, 3, Some((0, 3)), true);
            draw_beauty_shell_preview_d2d(&gfx, &rt, RectF::new(0.0, 0.0, 320.0, 240.0), &BeautyShellOptions::default(), Some(&bg));
            draw_watermark_preview_d2d(&gfx, &rt, RectF::new(0.0, 0.0, 320.0, 240.0), &WatermarkConfig { enabled: true, ..Default::default() }, &WatermarkContext::default());
            let tr_state = TextReplaceSessionState {
                line_boxes: vec![OcrLineBox { rect: RectI::new(20, 20, 120, 44), text: "Old".to_string(), char_boxes: Vec::new(), detected_lang: "en".to_string() }],
                hovered_index: Some(0),
                active_index: Some(0),
                draft_text: "New".to_string(),
                editing_rect: Some(RectI::new(20, 20, 120, 44)),
                ..Default::default()
            };
            draw_text_replace_overlay_d2d(&gfx, &rt, (0.0, 0.0), &tr_state, 2, true);
            rt.EndDraw(None, None).expect("EndDraw must succeed");
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
        }
    }

    #[test]
    fn d2d_and_tiny_skia_rasterizer_produce_consistent_pixels() {
        let bg = ImageBuf::filled_bgra(240, 160, PixelFormat::Bgra8Straight, [240, 240, 240, 255]).unwrap();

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

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let dc_rt = gfx.create_dc_target().expect("create_dc_target");
        let rt: ID2D1RenderTarget = dc_rt.cast().expect("cast ID2D1RenderTarget");
        let mut d2d_pixels = vec![0u8; 240 * 160 * 4];
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 240,
                    biHeight: -160,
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
            dc_rt.BindDC(mem_dc, &RECT { left: 0, top: 0, right: 240, bottom: 160 }).unwrap();
            rt.BeginDraw();
            draw_image_buf_d2d(&rt, &bg, RectF::new(0.0, 0.0, 240.0, 160.0), 1.0);
            draw_markup_elements_d2d(&gfx, &rt, (0.0, 0.0), &elements, None, Some(&bg));
            rt.EndDraw(None, None).expect("EndDraw");
            let byte_len = d2d_pixels.len();
            d2d_pixels.copy_from_slice(std::slice::from_raw_parts(bits as *const u8, byte_len));
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
        }

        let check_pixel = |x: usize, y: usize, tol: i32| {
            let s = &skia_out.row(y as u32)[x * 4..x * 4 + 4];
            let d = &d2d_pixels[(y * 240 + x) * 4..(y * 240 + x) * 4 + 4];
            for c in 0..3 {
                assert!((s[c] as i32 - d[c] as i32).abs() <= tol, "pixel ({x},{y}) ch {c}: skia={} d2d={}", s[c], d[c]);
            }
        };
        check_pixel(55, 45, 2);
        check_pixel(195, 45, 4);
        check_pixel(2, 2, 0);
        check_pixel(60, 103, 4);
    }

    #[test]
    fn d2d_magnifier_edge_clip_highlight_multiply_and_rotated_number_handles_match_rasterizer() {
        let mut bg = ImageBuf::filled_bgra(220, 140, PixelFormat::Bgra8Straight, [240, 240, 240, 255]).unwrap();
        // 在左侧边缘放置黑色竖条 (x=0..8)，非边缘处放浅灰
        for y in 0..140u32 {
            let row = bg.row_mut(y);
            for x in 0..8usize {
                row[x * 4..x * 4 + 4].copy_from_slice(&[20, 20, 20, 255]);
            }
        }

        // 1) 靠近边缘的放大镜：roi 左侧在画布外，镜面右半部分不应被黑色拉伸填满
        let mut mag = MarkupElement::new(10, MarkupTool::Magnifier);
        mag.start_pt = PointI::new(2, 40);
        mag.end_pt = PointI::new(70, 50);
        mag.magnifier_radius = 28;
        mag.magnifier_scale = 2.0;

        // 2) 荧光笔 Highlight 正片叠底与 Skia 一致
        let mut hl = MarkupElement::new(11, MarkupTool::Highlight);
        hl.start_pt = PointI::new(120, 20);
        hl.end_pt = PointI::new(200, 50);
        hl.text_markup_mode = TextMarkupMode::Highlight;
        hl.color = MarkupColor::rgba(255, 230, 0, 255);

        // 3) 带引出箭头的旋转序号气泡
        let mut num = MarkupElement::new(12, MarkupTool::Number);
        num.start_pt = PointI::new(150, 95);
        num.end_pt = PointI::new(190, 110);
        num.has_leader_arrow = true;
        num.rotation_deg = 25.0;
        num.number_value = 3;

        let elements = [mag.clone(), hl.clone(), num.clone()];
        let skia_out = MarkupRasterizer::composite(&bg, &elements).unwrap();

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let dc_rt = gfx.create_dc_target().expect("create_dc_target");
        let rt: ID2D1RenderTarget = dc_rt.cast().expect("cast ID2D1RenderTarget");
        let mut d2d_pixels = vec![0u8; 220 * 140 * 4];
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 220,
                    biHeight: -140,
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
            dc_rt.BindDC(mem_dc, &RECT { left: 0, top: 0, right: 220, bottom: 140 }).unwrap();
            rt.BeginDraw();
            draw_image_buf_d2d(&rt, &bg, RectF::new(0.0, 0.0, 220.0, 140.0), 1.0);
            draw_markup_elements_d2d(&gfx, &rt, (0.0, 0.0), &elements, Some(12), Some(&bg));
            rt.EndDraw(None, None).expect("EndDraw");
            let len = d2d_pixels.len();
            d2d_pixels.copy_from_slice(std::slice::from_raw_parts(bits as *const u8, len));
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
        }

        // 镜面右侧采样 (dst_cx + 16 = 86, y = 50 -> src_x = 2 + 16/2 = 10，处于灰底而非黑条)
        let d_mag_r = &d2d_pixels[(50 * 220 + 86) * 4..(50 * 220 + 86) * 4 + 4];
        assert!(d_mag_r[2] > 180, "edge-clipped magnifier stretched left stripe into right side: {:?}", d_mag_r);
        // 荧光笔与 Skia Multiply 像素一致
        let s_hl = &skia_out.row(35)[160 * 4..160 * 4 + 4];
        let d_hl = &d2d_pixels[(35 * 220 + 160) * 4..(35 * 220 + 160) * 4 + 4];
        for c in 0..3 {
            assert!((s_hl[c] as i32 - d_hl[c] as i32).abs() <= 2, "highlight ch {c}: skia={} d2d={}", s_hl[c], d_hl[c]);
        }
    }
}

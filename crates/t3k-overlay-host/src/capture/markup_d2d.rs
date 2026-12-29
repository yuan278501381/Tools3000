//! P3 D2D 实时矢量标注预览与纯 GPU 美化外壳渲染器 (`markup_d2d.rs`)。
//!
//! 严格对齐 `main (v1.7.25)` 与 `t3k-capture-markup` SSOT：
//! 1. 严格 3 层合成顺序（滤镜层 -> 多聚光灯并集遮罩层 -> 前景矢量层），支持选区圆角/矩形裁剪且控柄在裁剪层外绘制；
//! 2. `LayerParamsGuard` RAII 守卫彻底根治 `ManuallyDrop` COM 泄漏；
//! 3. 局部放大镜采用 `HIGH_QUALITY_CUBIC` + `BORDER_REPLICATE`、DPI 缩放半径与角标 (`>= 11.8px`)、圆/方镜双形态及先引出后镜面图层序；
//! 4. 完整复刻 10 种端帽、空心回缩不穿心、锁角虚线、全工具 `Wavy`、`SweepFade` 尾无黑印、曲线文字弧长 LUT 防倒立、自由荧光笔/多点折线；
//! 5. 导出纯 GPU D2D 外扩美化外壳实时预览 API（原图 1:1 原位不动、绝不压扁、0 每帧 CPU `BeautyShell::apply`、支持先标注后美壳）。

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::mem::ManuallyDrop;

use t3k_capture_markup::{
    AdaptiveDashResult, ArrowStyle, BeautyBackgroundType, BeautyMacTheme, BeautyShellOptions,
    BeautyShellStyle, LineCapGeometry, LineCapStyle, LineStyle, MarkupColor, MarkupElement,
    MarkupRasterizer, MarkupTool, NumberBadgeShape, PointI, TextAlign, TextMarkupMode,
    TextReplaceEngine, TextReplaceRenderSpec, WatermarkConfig, WatermarkContext, WatermarkMode,
    WatermarkRenderer, apply_blur_effect, apply_inpaint_element_to_canvas, apply_mosaic_effect,
    build_cubic_ribbon_arrow_mesh, build_curved_path_lut, build_ellipse_float_contour,
    build_line_cap_geometry, build_line_or_curve_path, build_magnifier_callout_plan,
    build_rounded_rect_float_contour, build_sweep_fade_arrow_mesh, build_tapered_arrow_mesh,
    build_torn_edge_contour_points, compute_adaptive_text_outline_color, compute_cap_trim_metrics,
    compute_effect_roi, compute_loupe_boundary_distance, crop_bgra_border_replicate, crop_bgra_roi,
    element_selection_box, eval_wavy_points, generate_catmull_rom_spline, hash_element_roi_key,
    is_endpoint_handle_tool, layout_curved_glyphs, needs_catmull_rom_smoothing,
    resolve_arrow_outline_color, resolve_beauty_palette_rgb, resolve_concentric_radii,
    resolve_cubic_ribbon_points, resolve_curved_text_control_points,
    resolve_effective_beauty_padding, resolve_effective_line_caps, resolve_sweep_fade_points,
    resolve_torn_edge_spec, sample_perimeter_luma_in_rect, sample_region_luminance,
    sample_top_edge_bgr_and_dark_in_rect, solve_closed_smooth_adaptive_dash,
    solve_open_adaptive_dash,
    solve_phase_locked_wavy_polyline, solve_rect_adaptive_dash, trim_polyline_ends,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_WINDING,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT,
    D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_EXCLUDE, D2D1_COMBINE_MODE_UNION,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DASH_STYLE_CUSTOM, D2D1_DASH_STYLE_SOLID,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_LINE_JOIN_MITER, D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap, ID2D1Brush,
    ID2D1DeviceContext, ID2D1Geometry, ID2D1LinearGradientBrush, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_HIT_TEST_METRICS,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;

use crate::capture::inplace_translate_flow::TextReplaceSessionState;
use crate::native_win::{draw_image_buf_d2d, rect_f_to_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign as D2dTextAlign, TextParaAlign, rect_f, rgba, rounded_rect,
};

const MAX_ROI_BITMAP_CACHE: usize = 24;
const MAX_LOCAL_FILTER_PATCH_CACHE: usize = 16;
const MAX_STATIC_TEXT_LAYOUT_CACHE: usize = 16;
const BEAUTY_MAC_TITLE_BAR_HEIGHT: f32 = 28.0;
const BEAUTY_THIN_LINE_PADDING_MAX: u32 = 8;

/// 高效 8 方向等距单位描边偏移表（零三角函数、减少 33% 实时预览 `DrawTextLayout` Pass 数）。
const OUTLINE_8_DIRS: [(f32, f32); 8] = [
    (1.0, 0.0),
    (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2),
    (0.0, 1.0),
    (-std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2),
    (-1.0, 0.0),
    (-std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2),
    (0.0, -1.0),
    (std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2),
];

#[derive(Clone)]
struct CachedRoiEntry {
    rt_raw: usize,
    key: u64,
    roi: RectI,
    bitmap: ID2D1Bitmap,
}

#[derive(Clone)]
struct CachedLocalPatchEntry {
    key: u64,
    roi: RectI,
    image: ImageBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedTextLayoutKey {
    factory_raw: usize,
    text: String,
    family: String,
    locale: String,
    font_size_bits: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    align: u8,
    wrap: bool,
    rtl: bool,
    max_w_bits: u32,
    max_h_bits: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineTextBitmapKey {
    rt_raw: usize,
    layout_key: CachedTextLayoutKey,
    color_rgba: [u8; 4],
    outline_enabled: bool,
    outline_rgba: [u8; 4],
    outline_px_bits: u32,
    shadow_enabled: bool,
}

struct CachedInlineTextBitmap {
    key: InlineTextBitmapKey,
    pad: f32,
    width: f32,
    height: f32,
    bitmap: ID2D1Bitmap,
}

thread_local! {
    static ROI_BITMAP_CACHE: RefCell<VecDeque<CachedRoiEntry>> = const { RefCell::new(VecDeque::new()) };
    static LOCAL_FILTER_PATCH_CACHE: RefCell<VecDeque<CachedLocalPatchEntry>> = const { RefCell::new(VecDeque::new()) };
    static INLINE_TEXT_LAYOUT_CACHE: RefCell<Option<(CachedTextLayoutKey, IDWriteTextLayout, DWRITE_TEXT_METRICS)>> = const { RefCell::new(None) };
    static STATIC_TEXT_LAYOUT_CACHE: RefCell<VecDeque<(CachedTextLayoutKey, IDWriteTextLayout)>> = const { RefCell::new(VecDeque::new()) };
    static INLINE_TEXT_BITMAP_CACHE: RefCell<Option<CachedInlineTextBitmap>> = const { RefCell::new(None) };
    static CACHED_DASH_4_3_STROKE: RefCell<Option<(usize, ID2D1StrokeStyle)>> = const { RefCell::new(None) };
}

/// 冷路径/离屏渲染目标销毁前清空全部线程局部标注 D2D/DWrite 缓存，防 `LdrShutdownProcess` 竞态。
pub(crate) fn clear_roi_bitmap_cache() {
    ROI_BITMAP_CACHE.with(|cell| cell.borrow_mut().clear());
    LOCAL_FILTER_PATCH_CACHE.with(|cell| cell.borrow_mut().clear());
    INLINE_TEXT_LAYOUT_CACHE.with(|cell| *cell.borrow_mut() = None);
    STATIC_TEXT_LAYOUT_CACHE.with(|cell| cell.borrow_mut().clear());
    INLINE_TEXT_BITMAP_CACHE.with(|cell| *cell.borrow_mut() = None);
    CACHED_DASH_4_3_STROKE.with(|cell| *cell.borrow_mut() = None);
}

#[cfg(test)]
pub(crate) fn inline_text_layout_cache_raw_ptr() -> Option<usize> {
    INLINE_TEXT_LAYOUT_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|(_, layout, _)| layout.as_raw() as usize)
    })
}

/// RAII 守卫：确保 `D2D1_LAYER_PARAMETERS` 的 `ManuallyDrop` COM 接口在任意退出路径 100% 释放。
struct LayerParamsGuard(D2D1_LAYER_PARAMETERS);
impl Drop for LayerParamsGuard {
    fn drop(&mut self) {
        unsafe {
            ManuallyDrop::drop(&mut self.0.geometricMask);
            ManuallyDrop::drop(&mut self.0.opacityBrush);
        }
    }
}

fn with_geometry_clip_layer(rt: &ID2D1RenderTarget, bounds: D2D_RECT_F, clip_geo: ID2D1Geometry, f: impl FnOnce()) {
    let Ok(layer) = (unsafe { rt.CreateLayer(None) }) else {
        f();
        return;
    };
    let guard = LayerParamsGuard(D2D1_LAYER_PARAMETERS {
        contentBounds: bounds,
        geometricMask: ManuallyDrop::new(Some(clip_geo)),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: mat_identity(),
        opacity: 1.0,
        opacityBrush: ManuallyDrop::new(None),
        layerOptions: D2D1_LAYER_OPTIONS_NONE,
    });
    unsafe { rt.PushLayer(&guard.0, &layer) };
    f();
    unsafe { rt.PopLayer() };
}

fn with_rounded_or_rect_clip(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, rc: D2D_RECT_F, r: f32, bounds: D2D_RECT_F, f: impl FnOnce()) {
    if r > 0.5
        && let Ok(rr_geo) = unsafe { gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(rc, r)) }
        && let Ok(cg) = rr_geo.cast::<ID2D1Geometry>()
    {
        with_geometry_clip_layer(rt, bounds, cg, f);
    } else {
        unsafe { rt.PushAxisAlignedClip(&rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        f();
        unsafe { rt.PopAxisAlignedClip() };
    }
}

fn draw_bitmap_high_quality_cubic(rt: &ID2D1RenderTarget, bmp: &ID2D1Bitmap, dst: D2D_RECT_F, src: Option<D2D_RECT_F>, opacity: f32) {
    if let Ok(dc) = rt.cast::<ID2D1DeviceContext>() {
        unsafe {
            dc.DrawBitmap(bmp, Some(&dst), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, src.as_ref().map(|r| r as *const D2D_RECT_F), None);
        }
    } else {
        unsafe {
            rt.DrawBitmap(bmp, Some(&dst), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, src.as_ref().map(|r| r as *const D2D_RECT_F));
        }
    }
}

#[inline]
fn mc_to_d2d(c: MarkupColor) -> D2D1_COLOR_F {
    rgba(c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a as f32 / 255.0)
}
#[inline]
fn pt2f(x: f32, y: f32) -> Vector2 { Vector2 { x, y } }
#[inline]
fn mat_identity() -> Matrix3x2 { Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: 0.0, m32: 0.0 } }
#[inline]
fn mat_translate(dx: f32, dy: f32) -> Matrix3x2 { Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: dx, m32: dy } }
#[inline]
fn infinite_rect() -> D2D_RECT_F { rect_f(-1.0e7, -1.0e7, 1.0e7, 1.0e7) }

#[inline]
fn mul_mat(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21, m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21, m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31, m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

#[inline]
fn mat_rotate_at(deg: f32, cx: f32, cy: f32) -> Matrix3x2 {
    if deg.abs() < 0.05 { return mat_identity(); }
    let (s, c) = deg.to_radians().sin_cos();
    Matrix3x2 { m11: c, m12: s, m21: -s, m22: c, m31: cx - cx * c + cy * s, m32: cy - cx * s - cy * c }
}

fn make_miter_stroke_style(gfx: &SharedGraphics) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_FLAT, endCap: D2D1_CAP_STYLE_FLAT, dashCap: D2D1_CAP_STYLE_FLAT,
        lineJoin: D2D1_LINE_JOIN_MITER, miterLimit: 3.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, None).ok() }
}

fn make_custom_dash_style(gfx: &SharedGraphics, dashes: &[f32]) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_CUSTOM, dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, Some(dashes)).ok() }
}

fn get_or_create_dash_4_3_stroke(gfx: &SharedGraphics) -> Option<ID2D1StrokeStyle> {
    let fac_raw = gfx.d2d_factory.as_raw() as usize;
    if let Some(hit) = CACHED_DASH_4_3_STROKE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|(raw, _)| *raw == fac_raw)
            .map(|(_, s)| s.clone())
    }) {
        return Some(hit);
    }
    let created = make_custom_dash_style(gfx, &[4.0, 3.0])?;
    CACHED_DASH_4_3_STROKE.with(|cell| *cell.borrow_mut() = Some((fac_raw, created.clone())));
    Some(created)
}

struct D2dTextFormatSpec<'a> {
    family: &'a str, locale: &'a str, font_sz: f32, bold: bool, italic: bool,
    align: TextAlign, center_para: bool, wrap: bool, rtl: bool,
}

fn make_text_format(gfx: &SharedGraphics, spec: &D2dTextFormatSpec<'_>) -> Option<IDWriteTextFormat> {
    let weight_u32 = if spec.bold {
        DWRITE_FONT_WEIGHT_BOLD.0 as u32
    } else {
        DWRITE_FONT_WEIGHT_NORMAL.0 as u32
    };
    let align = match spec.align {
        TextAlign::Left => D2dTextAlign::Leading,
        TextAlign::Center => D2dTextAlign::Center,
        TextAlign::Right => D2dTextAlign::Trailing,
    };
    let para = if spec.center_para {
        TextParaAlign::Center
    } else {
        TextParaAlign::Near
    };
    gfx.create_text_format_cached_ex(
        spec.family,
        spec.locale,
        spec.font_sz.max(8.0),
        weight_u32,
        spec.italic,
        align,
        para,
        spec.rtl,
        spec.wrap,
        false,
    )
    .ok()
}

fn get_or_create_inline_text_layout(
    gfx: &SharedGraphics,
    key: &CachedTextLayoutKey,
    spec: &D2dTextFormatSpec<'_>,
    max_w: f32,
    max_h: f32,
) -> Option<(IDWriteTextLayout, DWRITE_TEXT_METRICS)> {
    if let Some(hit) = INLINE_TEXT_LAYOUT_CACHE.with(|cell| {
        let guard = cell.borrow();
        guard
            .as_ref()
            .filter(|(k, _, _)| k == key)
            .map(|(_, l, m)| (l.clone(), *m))
    }) {
        return Some(hit);
    }
    let fmt = make_text_format(gfx, spec)?;
    let wide: Vec<u16> = key.text.encode_utf16().collect();
    let layout = unsafe {
        gfx.dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_w, max_h)
            .ok()?
    };
    if key.underline {
        unsafe {
            let _ = layout.SetUnderline(
                true,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                },
            );
        }
    }
    let mut metrics = DWRITE_TEXT_METRICS::default();
    let _ = unsafe { layout.GetMetrics(&mut metrics) };
    INLINE_TEXT_LAYOUT_CACHE.with(|cell| {
        *cell.borrow_mut() = Some((key.clone(), layout.clone(), metrics));
    });
    Some((layout, metrics))
}

fn get_or_create_static_text_layout(
    gfx: &SharedGraphics,
    key: &CachedTextLayoutKey,
    spec: &D2dTextFormatSpec<'_>,
    max_w: f32,
    max_h: f32,
) -> Option<IDWriteTextLayout> {
    if let Some(hit) = STATIC_TEXT_LAYOUT_CACHE.with(|cell| {
        let mut q = cell.borrow_mut();
        let pos = q.iter().position(|(k, _)| k == key)?;
        let entry = q.remove(pos)?;
        let cloned = entry.1.clone();
        q.push_back(entry);
        Some(cloned)
    }) {
        return Some(hit);
    }
    let fmt = make_text_format(gfx, spec)?;
    let wide: Vec<u16> = key.text.encode_utf16().collect();
    let layout = unsafe {
        gfx.dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_w, max_h)
            .ok()?
    };
    if key.underline {
        unsafe {
            let _ = layout.SetUnderline(
                true,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                },
            );
        }
    }
    STATIC_TEXT_LAYOUT_CACHE.with(|cell| {
        let mut q = cell.borrow_mut();
        while q.len() >= MAX_STATIC_TEXT_LAYOUT_CACHE {
            q.pop_front();
        }
        q.push_back((key.clone(), layout.clone()));
    });
    Some(layout)
}

fn build_polygon_geometry(gfx: &SharedGraphics, pts: &[(f32, f32)], closed: bool) -> Option<ID2D1PathGeometry> {
    if pts.len() < 2 { return None; }
    unsafe {
        let geo = gfx.d2d_factory.CreatePathGeometry().ok()?;
        let sink = geo.Open().ok()?;
        if closed { sink.SetFillMode(D2D1_FILL_MODE_WINDING); }
        sink.BeginFigure(pt2f(pts[0].0, pts[0].1), if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
        for &p in &pts[1..] { sink.AddLine(pt2f(p.0, p.1)); }
        sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        sink.Close().ok()?;
        Some(geo)
    }
}

fn draw_adaptive_dash_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, dash: &AdaptiveDashResult, brush: &ID2D1Brush, width: f32) {
    let rs = gfx.get_or_create_round_stroke_style();
    let sw = width.max(1.0);
    unsafe {
        for seg in &dash.segments {
            if seg.len() == 2 {
                rt.DrawLine(pt2f(seg[0].0, seg[0].1), pt2f(seg[1].0, seg[1].1), brush, sw, rs.as_ref());
            } else if let Some(geo) = build_polygon_geometry(gfx, seg, false) {
                rt.DrawGeometry(&geo, brush, sw, rs.as_ref());
            }
        }
        let r = (sw * 0.52).max(0.8);
        for &(dx, dy) in &dash.dots {
            rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(dx, dy), radiusX: r, radiusY: r }, brush);
        }
    }
}

fn draw_wavy_polyline_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, pts: &[(f32, f32)], closed: bool, brush: &ID2D1Brush, width: f32) {
    let wave = solve_phase_locked_wavy_polyline(pts, closed, width, 0.0, 0.0);
    if let Some(geo) = build_polygon_geometry(gfx, &wave, closed) {
        let rs = gfx.get_or_create_round_stroke_style();
        unsafe { rt.DrawGeometry(&geo, brush, width.max(1.0), rs.as_ref()) };
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_styled_polyline_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, pts: &[(f32, f32)], style: LineStyle,
    brush: &ID2D1Brush, width: f32, start_inset: f32, end_inset: f32, start_gap: bool, end_gap: bool,
) {
    if pts.len() < 2 { return; }
    let sw = width.max(1.0);
    match style {
        LineStyle::Solid => {
            let rs = gfx.get_or_create_round_stroke_style();
            unsafe {
                if pts.len() == 2 {
                    rt.DrawLine(pt2f(pts[0].0, pts[0].1), pt2f(pts[1].0, pts[1].1), brush, sw, rs.as_ref());
                } else if let Some(geo) = build_polygon_geometry(gfx, pts, false) {
                    rt.DrawGeometry(&geo, brush, sw, rs.as_ref());
                }
            }
        }
        LineStyle::Wavy => draw_wavy_polyline_d2d(gfx, rt, pts, false, brush, sw),
        LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot => {
            let dash = solve_open_adaptive_dash(pts, sw, style, start_inset, end_inset, start_gap, end_gap);
            draw_adaptive_dash_d2d(gfx, rt, &dash, brush, sw);
        }
    }
}

fn draw_rect_stroke_styled(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, rc: D2D_RECT_F, r: f32, style: LineStyle, brush: &ID2D1SolidColorBrush, sw: f32) {
    let rs = gfx.get_or_create_round_stroke_style();
    match style {
        LineStyle::Solid => unsafe {
            if r > 0.5 { rt.DrawRoundedRectangle(&rounded_rect(rc, r), brush, sw, rs.as_ref()); }
            else { rt.DrawRectangle(&rc, brush, sw, rs.as_ref()); }
        },
        LineStyle::Wavy => {
            let c = build_rounded_rect_float_contour(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, r, 10);
            if let Ok(b) = brush.cast::<ID2D1Brush>() { draw_wavy_polyline_d2d(gfx, rt, &c, true, &b, sw); }
        }
        _ => {
            let dash = solve_rect_adaptive_dash(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, r, sw, style, 0.0);
            if let Ok(b) = brush.cast::<ID2D1Brush>() { draw_adaptive_dash_d2d(gfx, rt, &dash, &b, sw); }
        }
    }
}

fn draw_ellipse_stroke_styled(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, cx: f32, cy: f32, rx: f32, ry: f32, style: LineStyle, brush: &ID2D1SolidColorBrush, sw: f32) {
    let rs = gfx.get_or_create_round_stroke_style();
    match style {
        LineStyle::Solid => unsafe {
            rt.DrawEllipse(&D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: rx, radiusY: ry }, brush, sw, rs.as_ref());
        },
        LineStyle::Wavy => {
            if let Ok(b) = brush.cast::<ID2D1Brush>() {
                draw_wavy_polyline_d2d(gfx, rt, &build_ellipse_float_contour(cx, cy, rx, ry, 0.0), true, &b, sw);
            }
        }
        _ => {
            let dash = solve_closed_smooth_adaptive_dash(&build_ellipse_float_contour(cx, cy, rx, ry, 0.0), sw, style, 0.0, 4);
            if let Ok(b) = brush.cast::<ID2D1Brush>() { draw_adaptive_dash_d2d(gfx, rt, &dash, &b, sw); }
        }
    }
}

fn draw_multi_layer_rr_shadow(
    rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rc: D2D_RECT_F, r: f32,
    steps: i32, max_sp: f32, max_dy: f32, dy_pow: f32, top_k: f32, peak_a: f32, rgb: (f32, f32, f32),
) {
    unsafe {
        for i in (1..=steps).rev() {
            let t = i as f32 / steps as f32;
            let sp = max_sp * t * t;
            let dy = max_dy * t.powf(dy_pow);
            brush.SetColor(&rgba(rgb.0, rgb.1, rgb.2, (1.0 - t * 0.72) * peak_a));
            let sr = rounded_rect(rect_f(rc.left - sp, rc.top + dy - sp * top_k, rc.right + sp, rc.bottom + dy + sp), r + sp);
            rt.FillRoundedRectangle(&sr, brush);
        }
    }
}

fn create_d2d_bitmap_from_image(rt: &ID2D1RenderTarget, img: &ImageBuf) -> Option<ID2D1Bitmap> {
    if img.width() == 0 || img.height() == 0 { return None; }
    let premul = img.convert_to(PixelFormat::Bgra8Premul);
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0, dpiY: 96.0,
    };
    let size = D2D_SIZE_U { width: premul.width(), height: premul.height() };
    unsafe { rt.CreateBitmap(size, Some(premul.as_bytes().as_ptr().cast()), premul.stride() as u32, &props).ok() }
}

#[inline]
fn rect_i_intersects(a: RectI, b: RectI) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

#[inline]
fn blit_patch_overlap_into_roi(dst: &mut ImageBuf, dst_roi: RectI, patch_roi: RectI, patch: &ImageBuf) {
    let il = dst_roi.left.max(patch_roi.left);
    let it = dst_roi.top.max(patch_roi.top);
    let ir = dst_roi.right.min(patch_roi.right);
    let ib = dst_roi.bottom.min(patch_roi.bottom);
    if ir <= il || ib <= it {
        return;
    }
    let copy_w = (ir - il) as usize;
    let copy_bytes = copy_w * 4;
    let dst_x_off = ((il - dst_roi.left) as usize) * 4;
    let src_x_off = ((il - patch_roi.left) as usize) * 4;
    for gy in it..ib {
        let srow = patch.row((gy - patch_roi.top) as u32);
        let drow = dst.row_mut((gy - dst_roi.top) as u32);
        if src_x_off + copy_bytes <= srow.len() && dst_x_off + copy_bytes <= drow.len() {
            drow[dst_x_off..dst_x_off + copy_bytes]
                .copy_from_slice(&srow[src_x_off..src_x_off + copy_bytes]);
        }
    }
}

/// 纯局部包围盒合成单条滤镜图元（0 整屏克隆，仅在 `roi` 上叠加相交前置补丁并运行滤镜）。
pub(crate) fn compute_local_filter_patch(
    elem: &MarkupElement,
    bg: &ImageBuf,
    bg_hash: u64,
    prior_patches: &[(RectI, u64, ImageBuf)],
) -> Option<(RectI, u64, ImageBuf)> {
    let roi = compute_effect_roi(elem, bg.width() as i32, bg.height() as i32)?;
    let mut key = hash_element_roi_key(elem, bg_hash);
    for (pr, pk, _) in prior_patches {
        if rect_i_intersects(roi, *pr) {
            key = key.wrapping_mul(0x0100_0000_01b3) ^ *pk;
        }
    }
    if let Some(hit) = LOCAL_FILTER_PATCH_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .find(|e| e.key == key && e.roi == roi)
            .map(|e| (e.roi, e.key, e.image.clone()))
    }) {
        return Some(hit);
    }
    let mut sub = crop_bgra_roi(bg, roi)?;
    for (pr, _, pimg) in prior_patches {
        if rect_i_intersects(roi, *pr) {
            blit_patch_overlap_into_roi(&mut sub, roi, *pr, pimg);
        }
    }
    let mut shifted = elem.clone();
    shifted.translate(-roi.left, -roi.top);
    match elem.tool {
        MarkupTool::Mosaic => apply_mosaic_effect(&mut sub, &shifted),
        MarkupTool::Blur => apply_blur_effect(&mut sub, &shifted),
        MarkupTool::Inpaint => {
            let _ = apply_inpaint_element_to_canvas(&mut sub, &shifted, true);
        }
        _ => return None,
    }
    LOCAL_FILTER_PATCH_CACHE.with(|cell| {
        let mut q = cell.borrow_mut();
        while q.len() >= MAX_LOCAL_FILTER_PATCH_CACHE {
            q.pop_front();
        }
        q.push_back(CachedLocalPatchEntry {
            key,
            roi,
            image: sub.clone(),
        });
    });
    Some((roi, key, sub))
}

fn get_or_build_local_filter_bitmap(
    rt: &ID2D1RenderTarget,
    elem: &MarkupElement,
    bg: &ImageBuf,
    bg_hash: u64,
    prior_patches: &[(RectI, u64, ImageBuf)],
    need_cpu_patch_for_later: bool,
) -> Option<(RectI, u64, ID2D1Bitmap, Option<ImageBuf>)> {
    let roi = compute_effect_roi(elem, bg.width() as i32, bg.height() as i32)?;
    let mut key = hash_element_roi_key(elem, bg_hash);
    for (pr, pk, _) in prior_patches {
        if rect_i_intersects(roi, *pr) {
            key = key.wrapping_mul(0x0100_0000_01b3) ^ *pk;
        }
    }
    let rt_raw = rt.as_raw() as usize;
    if !need_cpu_patch_for_later
        && let Some(hit) = ROI_BITMAP_CACHE.with(|cell| {
            cell.borrow()
                .iter()
                .find(|e| e.rt_raw == rt_raw && e.key == key && e.roi == roi)
                .map(|e| (e.roi, e.key, e.bitmap.clone(), None))
        })
    {
        return Some(hit);
    }
    let (patch_roi, patch_key, sub) = compute_local_filter_patch(elem, bg, bg_hash, prior_patches)?;
    let bmp = if let Some(hit_bmp) = ROI_BITMAP_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .find(|e| e.rt_raw == rt_raw && e.key == patch_key && e.roi == patch_roi)
            .map(|e| e.bitmap.clone())
    }) {
        hit_bmp
    } else {
        let created = create_d2d_bitmap_from_image(rt, &sub)?;
        ROI_BITMAP_CACHE.with(|cell| {
            let mut q = cell.borrow_mut();
            while q.len() >= MAX_ROI_BITMAP_CACHE {
                q.pop_front();
            }
            q.push_back(CachedRoiEntry {
                rt_raw,
                key: patch_key,
                roi: patch_roi,
                bitmap: created.clone(),
            });
        });
        created
    };
    Some((patch_roi, patch_key, bmp, need_cpu_patch_for_later.then_some(sub)))
}

fn get_or_build_effect_roi_bitmap(
    rt: &ID2D1RenderTarget,
    elem: &MarkupElement,
    bg: &ImageBuf,
    bg_hash: u64,
    prior_patches: &[(RectI, u64, ImageBuf)],
) -> Option<(RectI, ID2D1Bitmap)> {
    let roi = compute_effect_roi(elem, bg.width() as i32, bg.height() as i32)?;
    let rt_raw = rt.as_raw() as usize;
    let mut key = hash_element_roi_key(elem, bg_hash);
    for (pr, pk, _) in prior_patches {
        if rect_i_intersects(roi, *pr) {
            key = key.wrapping_mul(0x0100_0000_01b3) ^ *pk;
        }
    }
    if let Some(hit) = ROI_BITMAP_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .find(|e| e.rt_raw == rt_raw && e.key == key && e.roi == roi)
            .map(|e| (e.roi, e.bitmap.clone()))
    }) {
        return Some(hit);
    }

    let mut sub = crop_bgra_roi(bg, roi)?;
    for (pr, _, pimg) in prior_patches {
        if rect_i_intersects(roi, *pr) {
            blit_patch_overlap_into_roi(&mut sub, roi, *pr, pimg);
        }
    }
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
        MarkupTool::Highlight => MarkupRasterizer::render_element(&mut sub, &shifted),
        _ => return None,
    }
    let bmp = create_d2d_bitmap_from_image(rt, &sub)?;
    ROI_BITMAP_CACHE.with(|cell| {
        let mut q = cell.borrow_mut();
        while q.len() >= MAX_ROI_BITMAP_CACHE {
            q.pop_front();
        }
        q.push_back(CachedRoiEntry {
            rt_raw,
            key,
            roi,
            bitmap: bmp.clone(),
        });
    });
    Some((roi, bmp))
}

fn draw_line_cap_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush,
    tip: (f32, f32), dir: (f32, f32), cap: LineCapStyle, thickness: f32, max_head_len: f32, color: MarkupColor,
) {
    let Some(cmd) = build_line_cap_geometry(tip, dir, cap, thickness, max_head_len) else { return };
    let rs = gfx.get_or_create_round_stroke_style();
    unsafe {
        brush.SetColor(&mc_to_d2d(color));
        match cmd {
            LineCapGeometry::FilledPoly(pts) => {
                if let Some(g) = build_polygon_geometry(gfx, &pts, true) { rt.FillGeometry(&g, brush, None); }
            }
            LineCapGeometry::StrokedPoly { pts, closed, width } => {
                if let Some(g) = build_polygon_geometry(gfx, &pts, closed) { rt.DrawGeometry(&g, brush, width, rs.as_ref()); }
            }
            LineCapGeometry::Circle { cx, cy, r, filled, stroke_w } => {
                let ell = D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: r, radiusY: r };
                if filled { rt.FillEllipse(&ell, brush); } else { rt.DrawEllipse(&ell, brush, stroke_w, rs.as_ref()); }
            }
        }
    }
}

unsafe fn with_offset_shadow(rt: &ID2D1RenderTarget, dx: f32, dy: f32, f: impl FnOnce()) {
    let mut cur = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut cur);
        rt.SetTransform(&mul_mat(mat_translate(dx, dy), cur));
        f();
        rt.SetTransform(&cur);
    }
}

#[allow(clippy::too_many_arguments)]
fn make_sweep_fade_brush(
    rt: &ID2D1RenderTarget, start: (f32, f32), end: (f32, f32), opaque_stop: f32,
    r: f32, g: f32, b: f32, mid_a: f32, max_a: f32,
) -> Option<ID2D1LinearGradientBrush> {
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: rgba(r, g, b, 0.0) },
        D2D1_GRADIENT_STOP { position: 0.36, color: rgba(r, g, b, mid_a) },
        D2D1_GRADIENT_STOP { position: opaque_stop, color: rgba(r, g, b, max_a) },
        D2D1_GRADIENT_STOP { position: 1.0, color: rgba(r, g, b, max_a) },
    ];
    unsafe {
        let sc = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
        rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt2f(start.0, start.1), endPoint: pt2f(end.0, end.1) },
            None, &sc,
        ).ok()
    }
}

fn draw_line_or_arrow_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, elem: &MarkupElement) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let w = (elem.thickness * eff_dpi).max(1.0);
    let is_arrow = matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow);
    let border_w = if is_arrow && elem.arrow_outline_width > 0.05 { elem.arrow_outline_width.clamp(0.0, 12.0) * eff_dpi } else { 0.0 };
    let border_col = resolve_arrow_outline_color(elem);
    let has_shadow = is_arrow && elem.arrow_shadow;
    let rs = gfx.get_or_create_round_stroke_style();
    let miter = make_miter_stroke_style(gfx);
    let sh_soft = rgba(12.0 / 255.0, 18.0 / 255.0, 30.0 / 255.0, 0.14);
    let sh_core = rgba(12.0 / 255.0, 18.0 / 255.0, 30.0 / 255.0, 0.26);

    if is_arrow && elem.arrow_style == ArrowStyle::SweepFade {
        let pts = resolve_sweep_fade_points(elem);
        let mesh = build_sweep_fade_arrow_mesh(pts[0], pts[1], pts[2], w.max(2.0 * eff_dpi));
        if mesh.valid && let Some(geo) = build_polygon_geometry(gfx, &mesh.outline, true) {
            let ba = if elem.color.a > 0 { elem.color.a as f32 / 255.0 } else { 1.0 };
            unsafe {
                if has_shadow && let Some(sg) = make_sweep_fade_brush(rt, mesh.fade_start, mesh.fade_end, mesh.opaque_stop, 12.0 / 255.0, 18.0 / 255.0, 30.0 / 255.0, 0.16 * ba, 0.28 * ba) {
                    with_offset_shadow(rt, 2.0 * eff_dpi, 2.8 * eff_dpi, || rt.FillGeometry(&geo, &sg, None));
                }
                if border_w > 0.05 {
                    let oa = if border_col.a > 0 { border_col.a as f32 / 255.0 } else { 1.0 };
                    if let Some(bg) = make_sweep_fade_brush(rt, mesh.fade_start, mesh.fade_end, mesh.opaque_stop, border_col.r as f32 / 255.0, border_col.g as f32 / 255.0, border_col.b as f32 / 255.0, 0.55 * oa, oa) {
                        rt.DrawGeometry(&geo, &bg, border_w * 1.85, miter.as_ref());
                    }
                }
                if let Some(fg) = make_sweep_fade_brush(rt, mesh.fade_start, mesh.fade_end, mesh.opaque_stop, elem.color.r as f32 / 255.0, elem.color.g as f32 / 255.0, elem.color.b as f32 / 255.0, 0.56 * ba, ba) {
                    rt.FillGeometry(&geo, &fg, None);
                } else {
                    brush.SetColor(&mc_to_d2d(elem.color));
                    rt.FillGeometry(&geo, brush, None);
                }
            }
        }
        return;
    }

    if is_arrow && elem.arrow_style == ArrowStyle::CubicRibbon {
        let pts = resolve_cubic_ribbon_points(elem);
        let mesh = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], w.max(2.0 * eff_dpi));
        if mesh.valid && let Some(geo) = build_polygon_geometry(gfx, &mesh.outline, true) {
            unsafe {
                if has_shadow {
                    with_offset_shadow(rt, 3.2 * eff_dpi, 4.4 * eff_dpi, || { brush.SetColor(&sh_soft); rt.FillGeometry(&geo, brush, None); });
                    with_offset_shadow(rt, 1.8 * eff_dpi, 2.6 * eff_dpi, || { brush.SetColor(&sh_core); rt.FillGeometry(&geo, brush, None); });
                }
                if border_w > 0.05 { brush.SetColor(&mc_to_d2d(border_col)); rt.DrawGeometry(&geo, brush, border_w * 1.9, miter.as_ref()); }
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.FillGeometry(&geo, brush, None);
            }
        }
        return;
    }

    if is_arrow && elem.arrow_style.is_tapered() {
        let mesh = build_tapered_arrow_mesh((elem.start_pt.x as f32, elem.start_pt.y as f32), (elem.end_pt.x as f32, elem.end_pt.y as f32), w.max(2.0 * eff_dpi));
        if mesh.valid && let Some(geo) = build_polygon_geometry(gfx, &mesh.vertices, true) {
            let sw = w.clamp(1.6 * eff_dpi, 7.0 * eff_dpi);
            unsafe {
                if elem.arrow_style == ArrowStyle::SolidTapered {
                    if has_shadow {
                        with_offset_shadow(rt, 2.8 * eff_dpi, 4.0 * eff_dpi, || { brush.SetColor(&sh_soft); rt.FillGeometry(&geo, brush, None); });
                        with_offset_shadow(rt, 1.6 * eff_dpi, 2.5 * eff_dpi, || {
                            brush.SetColor(&sh_core);
                            if border_w > 0.05 { rt.DrawGeometry(&geo, brush, border_w * 2.0, rs.as_ref()); }
                            rt.FillGeometry(&geo, brush, None);
                        });
                    }
                    if border_w > 0.05 { brush.SetColor(&mc_to_d2d(border_col)); rt.DrawGeometry(&geo, brush, border_w * 2.0, rs.as_ref()); }
                    brush.SetColor(&mc_to_d2d(elem.color));
                    rt.FillGeometry(&geo, brush, None);
                } else {
                    if has_shadow {
                        with_offset_shadow(rt, 2.0 * eff_dpi, 3.0 * eff_dpi, || { brush.SetColor(&sh_core); rt.DrawGeometry(&geo, brush, sw + border_w * 2.0, rs.as_ref()); });
                    }
                    if border_w > 0.05 { brush.SetColor(&mc_to_d2d(border_col)); rt.DrawGeometry(&geo, brush, sw + border_w * 2.0, rs.as_ref()); }
                    brush.SetColor(&mc_to_d2d(elem.color));
                    rt.DrawGeometry(&geo, brush, sw, rs.as_ref());
                }
            }
        }
        return;
    }

    let path_pts = build_line_or_curve_path(elem);
    if path_pts.len() < 2 { return; }
    let style = if elem.tool == MarkupTool::DashedLine && elem.line_style == LineStyle::Solid { LineStyle::Dashed } else { elem.line_style };
    let (start_cap, end_cap) = resolve_effective_line_caps(elem);
    let total_len: f32 = path_pts.windows(2).map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1)).sum();
    if total_len < 0.5 { return; }
    let max_head_len = if start_cap != LineCapStyle::None && end_cap != LineCapStyle::None {
        ((total_len - w * 1.2) * 0.42).max(4.0)
    } else { total_len * 0.45 };
    let s_met = compute_cap_trim_metrics(start_cap, w, max_head_len);
    let e_met = compute_cap_trim_metrics(end_cap, w, max_head_len);

    let lookback = (w * 3.0).max(10.0 * eff_dpi).min(max_head_len.max(4.0));
    let (mut start_ref, mut acc) = (path_pts[1], 0.0f32);
    for i in 1..path_pts.len() {
        acc += (path_pts[i].0 - path_pts[i - 1].0).hypot(path_pts[i].1 - path_pts[i - 1].1);
        start_ref = path_pts[i];
        if acc >= lookback { break; }
    }
    let (mut end_ref, mut acc_e) = (path_pts[path_pts.len() - 2], 0.0f32);
    for i in (1..path_pts.len()).rev() {
        acc_e += (path_pts[i].0 - path_pts[i - 1].0).hypot(path_pts[i].1 - path_pts[i - 1].1);
        end_ref = path_pts[i - 1];
        if acc_e >= lookback { break; }
    }
    let last = *path_pts.last().unwrap();
    let start_dir = (path_pts[0].0 - start_ref.0, path_pts[0].1 - start_ref.1);
    let end_dir = (last.0 - end_ref.0, last.1 - end_ref.1);
    let is_dashed = matches!(style, LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot);
    let shaft_pts = if is_dashed { path_pts.clone() } else { trim_polyline_ends(&path_pts, s_met.solid_trim, e_met.solid_trim) };

    let draw_pass = |pass_col: MarkupColor, pass_w: f32| {
        unsafe { brush.SetColor(&mc_to_d2d(pass_col)) };
        if let Ok(b) = brush.cast::<ID2D1Brush>() {
            if is_dashed {
                draw_styled_polyline_d2d(gfx, rt, &path_pts, style, &b, pass_w, s_met.dashed_visual_edge, e_met.dashed_visual_edge, s_met.dashed_clean_gap, e_met.dashed_clean_gap);
            } else if shaft_pts.len() >= 2 {
                draw_styled_polyline_d2d(gfx, rt, &shaft_pts, style, &b, pass_w, 0.0, 0.0, false, false);
            }
        }
        draw_line_cap_d2d(gfx, rt, brush, path_pts[0], start_dir, start_cap, pass_w, max_head_len, pass_col);
        draw_line_cap_d2d(gfx, rt, brush, last, end_dir, end_cap, pass_w, max_head_len, pass_col);
    };

    if has_shadow { unsafe { with_offset_shadow(rt, 2.0 * eff_dpi, 3.0 * eff_dpi, || draw_pass(MarkupColor::rgba(12, 18, 30, 68), w + border_w * 2.0)); } }
    if border_w > 0.05 { draw_pass(border_col, w + border_w * 2.0); }
    draw_pass(elem.color, w);
}

fn draw_text_element_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, elem: &MarkupElement, frozen_bg: Option<&ImageBuf>) {
    if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
        draw_curved_text_d2d(gfx, rt, brush, elem, frozen_bg);
        return;
    }
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let bbox = element_selection_box(elem);
    let pad = 6.0 * eff_dpi;
    let box_rect = rect_f(
        bbox.left as f32 - pad, bbox.top as f32 - pad,
        (bbox.right as f32 + pad).max(bbox.left as f32 + 24.0),
        (bbox.bottom as f32 + pad).max(bbox.top as f32 + elem.font_size * eff_dpi + pad * 2.0),
    );
    let box_r = elem.text_box_corner_radius * eff_dpi;
    unsafe {
        if elem.text_shadow && (elem.text_box_fill || elem.text_box_border) {
            for (dx, dy, a) in [(2.2, 3.2, 0.14), (1.2, 1.8, 0.22)] {
                let sr = rounded_rect(rect_f(box_rect.left + dx * eff_dpi, box_rect.top + dy * eff_dpi, box_rect.right + dx * eff_dpi, box_rect.bottom + dy * eff_dpi), box_r);
                brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, a));
                rt.FillRoundedRectangle(&sr, brush);
            }
        }
        if elem.text_box_fill {
            brush.SetColor(&mc_to_d2d(elem.text_box_fill_color));
            rt.FillRoundedRectangle(&rounded_rect(box_rect, box_r), brush);
        }
        if elem.text_box_border {
            brush.SetColor(&mc_to_d2d(elem.text_box_border_color));
            draw_rect_stroke_styled(gfx, rt, box_rect, box_r, elem.text_box_border_style, brush, (elem.text_box_border_width * eff_dpi).max(1.0));
        }
    }
    if elem.text.is_empty() { return; }

    let font_sz = (elem.font_size * eff_dpi).max(10.0);
    let i18n = OverlayI18n::global();
    let fam = if elem.font_family.trim().is_empty() { i18n.preferred_font_family() } else { elem.font_family.as_str() };
    let max_w = if elem.text_max_width > 10.0 { elem.text_max_width * eff_dpi } else { (bbox.width().max(240) as f32).max(2048.0) };
    let max_h = (bbox.height().max(120) as f32).max(2048.0);
    let spec = D2dTextFormatSpec {
        family: fam, locale: i18n.dwrite_locale(), font_sz, bold: elem.font_bold, italic: elem.font_italic,
        align: elem.text_align, center_para: false, wrap: elem.text_max_width > 10.0, rtl: i18n.is_rtl(),
    };
    let layout_key = CachedTextLayoutKey {
        factory_raw: gfx.dwrite_factory.as_raw() as usize,
        text: elem.text.clone(),
        family: fam.to_string(),
        locale: i18n.dwrite_locale().to_string(),
        font_size_bits: ((font_sz * 20.0).round() / 20.0).to_bits(),
        bold: elem.font_bold,
        italic: elem.font_italic,
        underline: elem.font_underline,
        align: elem.text_align as u8,
        wrap: elem.text_max_width > 10.0,
        rtl: i18n.is_rtl(),
        max_w_bits: max_w.round().to_bits(),
        max_h_bits: max_h.round().to_bits(),
    };
    let Some(layout) = get_or_create_static_text_layout(gfx, &layout_key, &spec, max_w, max_h) else { return };
    let (x, y) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    unsafe {
        if elem.text_shadow {
            brush.SetColor(&rgba(0.0, 0.0, 0.0, 72.0 / 255.0));
            rt.DrawTextLayout(pt2f(x + 2.4 * eff_dpi, y + 3.0 * eff_dpi), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            brush.SetColor(&rgba(0.0, 0.0, 0.0, 128.0 / 255.0));
            rt.DrawTextLayout(pt2f(x + 1.2 * eff_dpi, y + 1.6 * eff_dpi), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        if elem.text_outline {
            let oc = if elem.text_outline_color.is_auto() {
                compute_adaptive_text_outline_color(elem.color, frozen_bg.map(|bg| sample_region_luminance(bg, bbox)).unwrap_or(0.5))
            } else { elem.text_outline_color };
            brush.SetColor(&mc_to_d2d(oc));
            let ot = elem.outline_thickness.clamp(1.0, 6.0) * eff_dpi;
            for &(dx, dy) in &OUTLINE_8_DIRS {
                rt.DrawTextLayout(pt2f(x + dx * ot, y + dy * ot), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
        brush.SetColor(&mc_to_d2d(elem.color));
        rt.DrawTextLayout(pt2f(x, y), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
    }
}

fn draw_curved_text_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, elem: &MarkupElement, frozen_bg: Option<&ImageBuf>) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let cp = resolve_curved_text_control_points(elem);
    let lut = build_curved_path_lut(cp, 96);
    if lut.is_empty() { return; }
    let path_w = (elem.text_box_border_width.clamp(1.5, 8.0) * eff_dpi).max(1.5);
    if elem.curved_text_show_path {
        let dot_r = (path_w * 1.45).max(3.8 * eff_dpi);
        let cap_m = compute_cap_trim_metrics(if elem.curved_text_show_end_dots { LineCapStyle::SolidCircle } else { LineCapStyle::None }, path_w, 0.0);
        let trim = if elem.curved_text_show_end_dots { (dot_r * 1.05).max(cap_m.dashed_visual_edge) } else { 0.0 };
        unsafe { brush.SetColor(&mc_to_d2d(elem.text_box_border_color)) };
        if let Ok(b) = brush.cast::<ID2D1Brush>() {
            draw_styled_polyline_d2d(gfx, rt, &lut.points, elem.curved_text_path_style, &b, path_w, trim, trim, cap_m.dashed_clean_gap, cap_m.dashed_clean_gap);
        }
        if elem.curved_text_show_end_dots {
            unsafe { for &ep in &[cp[0], cp[3]] { rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(ep.0, ep.1), radiusX: dot_r, radiusY: dot_r }, brush); } }
        }
    }
    let chars: Vec<char> = elem.text.chars().collect();
    if chars.is_empty() { return; }
    let font_sz = (elem.font_size * eff_dpi).max(10.0);
    let i18n = OverlayI18n::global();
    let fam = if elem.font_family.trim().is_empty() { i18n.preferred_font_family() } else { elem.font_family.as_str() };
    let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec {
        family: fam, locale: i18n.dwrite_locale(), font_sz, bold: elem.font_bold, italic: elem.font_italic,
        align: TextAlign::Center, center_para: true, wrap: false, rtl: false,
    }) else { return };

    let advances: Vec<f32> = chars.iter().map(|&ch| {
        let mut buf = [0u16; 2];
        let s = ch.encode_utf16(&mut buf);
        unsafe {
            gfx.dwrite_factory.CreateTextLayout(s, &fmt, font_sz * 4.0, font_sz * 2.0).ok()
                .and_then(|l| { let mut m = Default::default(); l.GetMetrics(&mut m).ok().map(|_| m.widthIncludingTrailingWhitespace.max(m.width)) })
                .unwrap_or(font_sz * 0.65).max(font_sz * 0.25)
        }
    }).collect();
    let ot = if elem.text_outline { elem.outline_thickness.clamp(1.0, 5.0) * eff_dpi } else { 0.0 };
    let placements = layout_curved_glyphs(&lut, &advances, elem.text_align, font_sz, elem.curved_text_show_path, path_w, ot);
    let outline_c = if elem.text_outline_color.is_auto() {
        compute_adaptive_text_outline_color(elem.color, frozen_bg.map(|bg| sample_region_luminance(bg, element_selection_box(elem))).unwrap_or(0.5))
    } else { elem.text_outline_color };

    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    for (idx, pl) in placements.into_iter().enumerate() {
        let Some(&ch) = chars.get(idx) else { continue };
        let mut buf = [0u16; 2];
        let s_slice = ch.encode_utf16(&mut buf);
        let hw = (pl.advance * 0.75).max(font_sz * 0.7);
        let rc = rect_f(pl.cx - hw, pl.cy - font_sz * 0.65, pl.cx + hw, pl.cy + font_sz * 0.65);
        unsafe {
            rt.SetTransform(&mul_mat(mat_rotate_at(pl.angle_deg, pl.cx, pl.cy), base_tf));
            if elem.text_shadow {
                brush.SetColor(&rgba(0.0, 0.0, 0.0, 115.0 / 255.0));
                let sr = rect_f(rc.left + 1.4 * eff_dpi, rc.top + 1.8 * eff_dpi, rc.right + 1.4 * eff_dpi, rc.bottom + 1.8 * eff_dpi);
                rt.DrawText(s_slice, &fmt, &sr, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
            }
            if elem.text_outline {
                brush.SetColor(&mc_to_d2d(outline_c));
                for step in 0..8 {
                    let ang = (step as f32) * (2.0 * PI / 8.0);
                    let (ox, oy) = (ang.cos() * ot, ang.sin() * ot);
                    let ro = rect_f(rc.left + ox, rc.top + oy, rc.right + ox, rc.bottom + oy);
                    rt.DrawText(s_slice, &fmt, &ro, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
                }
            }
            brush.SetColor(&mc_to_d2d(elem.color));
            rt.DrawText(s_slice, &fmt, &rc, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
        }
    }
    unsafe { rt.SetTransform(&base_tf) };
}

fn build_spotlight_hole_geometry(gfx: &SharedGraphics, elem: &MarkupElement) -> Option<ID2D1Geometry> {
    let bbox = elem.bounding_box();
    let hole = rect_f(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32);
    if hole.right <= hole.left + 1.0 || hole.bottom <= hole.top + 1.0 { return None; }
    let raw: ID2D1Geometry = unsafe {
        if elem.spotlight_ellipse {
            let ell = D2D1_ELLIPSE { point: pt2f((hole.left + hole.right) * 0.5, (hole.top + hole.bottom) * 0.5), radiusX: (hole.right - hole.left) * 0.5, radiusY: (hole.bottom - hole.top) * 0.5 };
            gfx.d2d_factory.CreateEllipseGeometry(&ell).ok()?.cast().ok()?
        } else {
            let r = elem.corner_radius.clamp(0.0, (hole.right - hole.left).min(hole.bottom - hole.top) * 0.5);
            if r > 0.5 { gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(hole, r)).ok()?.cast().ok()? }
            else { gfx.d2d_factory.CreateRectangleGeometry(&hole).ok()?.cast().ok()? }
        }
    };
    if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        let tf = mat_rotate_at(elem.rotation_deg, (hole.left + hole.right) * 0.5, (hole.top + hole.bottom) * 0.5);
        unsafe { gfx.d2d_factory.CreateTransformedGeometry(&raw, &tf).ok()?.cast().ok() }
    } else { Some(raw) }
}

/// Layer 2：多聚光灯几何并集 + 选区/画布范围一次性压暗 + 可选高亮描边（绝不全屏二次压黑！）。
fn draw_unified_spotlights_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, spotlights: &[&MarkupElement], bounds_rect: D2D_RECT_F) {
    let mut union_geo: Option<ID2D1Geometry> = None;
    for sp in spotlights {
        let Some(hole_geo) = build_spotlight_hole_geometry(gfx, sp) else { continue };
        union_geo = match union_geo {
            None => Some(hole_geo),
            Some(prev) => unsafe {
                gfx.d2d_factory.CreatePathGeometry().ok().and_then(|path| {
                    let sink = path.Open().ok()?;
                    prev.CombineWithGeometry(&hole_geo, D2D1_COMBINE_MODE_UNION, None, 0.25, &sink).ok()?;
                    sink.Close().ok()?;
                    path.cast::<ID2D1Geometry>().ok()
                }).or(Some(prev))
            },
        };
    }
    if let Some(lit_union) = union_geo
        && let Ok(outer_geo) = unsafe { gfx.d2d_factory.CreateRectangleGeometry(&bounds_rect) }
        && let Ok(mask_geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
        && let Ok(sink) = unsafe { mask_geo.Open() }
    {
        if unsafe { outer_geo.CombineWithGeometry(&lit_union, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink).is_ok() && sink.Close().is_ok() } {
            let dim_a = spotlights.last().map(|s| s.spotlight_dim_alpha.clamp(0.15, 0.85)).unwrap_or(0.55);
            unsafe { brush.SetColor(&rgba(0.0, 0.0, 0.0, dim_a)); rt.FillGeometry(&mask_geo, brush, None); }
        }
    }
    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    for sp in spotlights {
        if !sp.spotlight_border { continue; }
        let bbox = sp.bounding_box();
        let hole = rect_f(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32);
        let sw = (sp.thickness * sp.dpi_scale.clamp(1.0, 4.0)).max(2.0);
        if sp.supports_rotation() && sp.rotation_deg.abs() >= 0.05 {
            unsafe { rt.SetTransform(&mul_mat(mat_rotate_at(sp.rotation_deg, (hole.left + hole.right) * 0.5, (hole.top + hole.bottom) * 0.5), base_tf)); }
        }
        unsafe { brush.SetColor(&mc_to_d2d(sp.color)) };
        if sp.spotlight_ellipse {
            draw_ellipse_stroke_styled(gfx, rt, (hole.left + hole.right) * 0.5, (hole.top + hole.bottom) * 0.5, (hole.right - hole.left) * 0.5, (hole.bottom - hole.top) * 0.5, sp.line_style, brush, sw);
        } else {
            let r = sp.corner_radius.clamp(0.0, (hole.right - hole.left).min(hole.bottom - hole.top) * 0.5);
            draw_rect_stroke_styled(gfx, rt, hole, r, sp.line_style, brush, sw);
        }
        unsafe { rt.SetTransform(&base_tf) };
    }
}

fn draw_magnifier_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    frozen_bg: Option<&ImageBuf>,
    prior_patches: &[(RectI, u64, ImageBuf)],
) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let sqrt_s = eff_dpi.sqrt();
    let mag_scale = elem.magnifier_scale.clamp(1.5, 6.0);
    let (rxi, ryi) = elem.effective_magnifier_radii_px();
    let (rx, ry) = (rxi as f32, ryi as f32);
    let (src_cx, src_cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let dst_c = elem.magnifier_lens_center();
    let (dst_cx, dst_cy) = (dst_c.x as f32, dst_c.y as f32);
    let is_square = elem.number_shape == NumberBadgeShape::RoundedSquare;
    let sq_corner = (rx.min(ry) * 0.28).clamp(8.0 * eff_dpi, 32.0 * eff_dpi);
    let lens_rect = rect_f(dst_cx - rx, dst_cy - ry, dst_cx + rx, dst_cy + ry);
    let rs = gfx.get_or_create_round_stroke_style();

    let rim_lum = (0.299 * elem.color.r as f32 + 0.587 * elem.color.g as f32 + 0.114 * elem.color.b as f32) / 255.0;
    let rim_col = rgba(elem.color.r as f32 / 255.0, elem.color.g as f32 / 255.0, elem.color.b as f32 / 255.0, 0.98);
    let dark_halo = rgba(0.03, 0.05, 0.09, 0.46);
    let inner_rim = if rim_lum > 0.72 { rgba(0.06, 0.09, 0.16, 0.35) } else { rgba(1.0, 1.0, 1.0, 0.62) };
    let jewel_core = if rim_lum > 0.72 { rgba(0.12, 0.16, 0.23, 0.94) } else { rgba(1.0, 1.0, 1.0, 0.96) };

    let draw_jewel = |pt: (f32, f32), jr: f32| unsafe {
        brush.SetColor(&dark_halo);
        rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(pt.0, pt.1 + 0.5 * sqrt_s), radiusX: jr + 1.1 * sqrt_s, radiusY: jr + 1.1 * sqrt_s }, brush);
        brush.SetColor(&rim_col);
        rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(pt.0, pt.1), radiusX: jr, radiusY: jr }, brush);
        brush.SetColor(&jewel_core);
        let cr = (jr * 0.44).max(1.0);
        rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(pt.0, pt.1), radiusX: cr, radiusY: cr }, brush);
    };

    // 1. 先画引出线 + 源取景框 + 微十字（由 SSOT preview_bridge 规划，外轮廓止步不穿心）
    let callout_plan = build_magnifier_callout_plan(elem);
    if let Some(ref p) = callout_plan {
        if p.draw_src_aperture {
            let s_rect = rect_f(p.src_cx - p.src_rx, p.src_cy - p.src_ry, p.src_cx + p.src_rx, p.src_cy + p.src_ry);
            let style = if p.src_dashed { LineStyle::Dashed } else { LineStyle::Solid };
            for (col, sw) in [(dark_halo, 2.5 * sqrt_s), (rim_col, 1.35 * sqrt_s)] {
                unsafe { brush.SetColor(&col) };
                if p.is_square { draw_rect_stroke_styled(gfx, rt, s_rect, p.src_corner, style, brush, sw); }
                else { draw_ellipse_stroke_styled(gfx, rt, p.src_cx, p.src_cy, p.src_rx, p.src_ry, style, brush, sw); }
            }
            unsafe {
                for (col, sw) in [(dark_halo, 2.1 * sqrt_s), (rim_col, 1.15 * sqrt_s)] {
                    brush.SetColor(&col);
                    rt.DrawLine(pt2f(p.src_cx - p.cross_arm, p.src_cy), pt2f(p.src_cx + p.cross_arm, p.src_cy), brush, sw, rs.as_ref());
                    rt.DrawLine(pt2f(p.src_cx, p.src_cy - p.cross_arm), pt2f(p.src_cx, p.src_cy + p.cross_arm), brush, sw, rs.as_ref());
                }
            }
        }
        unsafe {
            for &(a, b, lw, hw) in &p.solid_lines {
                brush.SetColor(&dark_halo);
                rt.DrawLine(pt2f(a.0, a.1), pt2f(b.0, b.1), brush, hw, rs.as_ref());
                brush.SetColor(&rim_col);
                rt.DrawLine(pt2f(a.0, a.1), pt2f(b.0, b.1), brush, lw, rs.as_ref());
            }
        }
        if let Some((a, b)) = p.dashed_line {
            let dash = solve_open_adaptive_dash(&[a, b], (1.35 * sqrt_s).max(1.35), LineStyle::Dashed, 0.0, 0.0, true, true);
            if let Ok(bb) = brush.cast::<ID2D1Brush>() {
                unsafe { brush.SetColor(&dark_halo) };
                draw_adaptive_dash_d2d(gfx, rt, &dash, &bb, 2.5 * sqrt_s);
                unsafe { brush.SetColor(&rim_col) };
                draw_adaptive_dash_d2d(gfx, rt, &dash, &bb, 1.35 * sqrt_s);
            }
        }
        if let Some(ref poly) = p.pointer_arrow_poly && let Some(geo) = build_polygon_geometry(gfx, poly, true) {
            unsafe {
                brush.SetColor(&dark_halo);
                rt.DrawGeometry(&geo, brush, 1.6 * sqrt_s, rs.as_ref());
                brush.SetColor(&rim_col);
                rt.FillGeometry(&geo, brush, None);
            }
        }
        if let Some((pt, jr)) = p.src_jewel { draw_jewel(pt, jr); }
    }

    // 2. 五层漫射柔影
    unsafe {
        for &(dy, ex, a) in &[(1.2f32, 1.0f32, 0.20f32), (3.0, 3.2, 0.14), (5.6, 6.4, 0.09), (8.8, 10.5, 0.05), (12.0, 15.0, 0.025)] {
            brush.SetColor(&rgba(0.02, 0.04, 0.08, a));
            let (dx_s, dy_s) = (ex * sqrt_s, dy * sqrt_s);
            if is_square {
                let sr = rect_f(dst_cx - rx - dx_s, dst_cy - ry - dx_s + dy_s, dst_cx + rx + dx_s, dst_cy + ry + dx_s + dy_s);
                rt.FillRoundedRectangle(&rounded_rect(sr, sq_corner + dx_s), brush);
            } else {
                rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(dst_cx, dst_cy + dy_s), radiusX: rx + dx_s, radiusY: ry + dx_s }, brush);
            }
        }
    }

    // 3. 镜面裁切层：BORDER_REPLICATE + HIGH_QUALITY_CUBIC 插值 + 顶部玻璃高光弧
    let clip_geo: Option<ID2D1Geometry> = unsafe {
        if is_square { gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(lens_rect, sq_corner)).ok().and_then(|g| g.cast().ok()) }
        else { gfx.d2d_factory.CreateEllipseGeometry(&D2D1_ELLIPSE { point: pt2f(dst_cx, dst_cy), radiusX: rx, radiusY: ry }).ok().and_then(|g| g.cast().ok()) }
    };
    if let Some(cg) = clip_geo {
        with_geometry_clip_layer(rt, lens_rect, cg, || {
            if let Some(bg) = frozen_bg {
                let (hw, hh) = (rx / mag_scale, ry / mag_scale);
                let (x0, y0) = ((src_cx - hw).floor() as i32 - 2, (src_cy - hh).floor() as i32 - 2);
                let (x1, y1) = ((src_cx + hw).ceil() as i32 + 2, (src_cy + hh).ceil() as i32 + 2);
                if let Some(mut sub) = crop_bgra_border_replicate(bg, x0, y0, (x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32) {
                    let sub_roi = RectI::new(x0, y0, x0 + sub.width() as i32, y0 + sub.height() as i32);
                    for (pr, _, pimg) in prior_patches {
                        if rect_i_intersects(sub_roi, *pr) {
                            blit_patch_overlap_into_roi(&mut sub, sub_roi, *pr, pimg);
                        }
                    }
                    if let Some(bmp) = create_d2d_bitmap_from_image(rt, &sub) {
                        let sub_src = rect_f((src_cx - hw) - x0 as f32, (src_cy - hh) - y0 as f32, (src_cx + hw) - x0 as f32, (src_cy + hh) - y0 as f32);
                        draw_bitmap_high_quality_cubic(rt, &bmp, lens_rect, Some(sub_src), 1.0);
                    }
                }
            }
            if rx.min(ry) >= 24.0 {
                unsafe {
                    brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.24));
                    rt.DrawLine(pt2f(dst_cx - rx * 0.55, dst_cy - ry + 3.5 * sqrt_s), pt2f(dst_cx + rx * 0.55, dst_cy - ry + 3.5 * sqrt_s), brush, 1.4 * sqrt_s, rs.as_ref());
                }
            }
        });
    }

    // 4. 三明治金属镜圈 + 透镜端宝石锚点 + DPI 缩放倍率角标 (>= 11.8px)
    let rim_w = ((1.55 + elem.thickness * 0.34) * sqrt_s).clamp(2.2, 4.8 * sqrt_s);
    let (in_rx, in_ry) = ((rx - rim_w * 0.52).max(4.0), (ry - rim_w * 0.52).max(4.0));
    unsafe {
        if is_square {
            let rr = rounded_rect(lens_rect, sq_corner);
            let rr_in = rounded_rect(rect_f(dst_cx - in_rx, dst_cy - in_ry, dst_cx + in_rx, dst_cy + in_ry), (sq_corner - rim_w * 0.5).max(2.0));
            for (c, sw, target) in [(dark_halo, rim_w + 1.8 * sqrt_s, rr), (rim_col, rim_w, rr), (inner_rim, 0.95 * sqrt_s, rr_in)] {
                brush.SetColor(&c); rt.DrawRoundedRectangle(&target, brush, sw, rs.as_ref());
            }
        } else {
            let el = D2D1_ELLIPSE { point: pt2f(dst_cx, dst_cy), radiusX: rx, radiusY: ry };
            let el_in = D2D1_ELLIPSE { point: pt2f(dst_cx, dst_cy), radiusX: in_rx, radiusY: in_ry };
            for (c, sw, target) in [(dark_halo, rim_w + 1.8 * sqrt_s, el), (rim_col, rim_w, el), (inner_rim, 0.95 * sqrt_s, el_in)] {
                brush.SetColor(&c); rt.DrawEllipse(&target, brush, sw, rs.as_ref());
            }
        }
    }
    if let Some(ref p) = callout_plan && let Some((pt, jr)) = p.lens_jewel { draw_jewel(pt, jr); }
    if elem.magnifier_show_badge {
        let badge = format!("{:.1}x", mag_scale);
        let font_sz = (12.0 * eff_dpi).max(11.8);
        let (bw, bh) = ((42.0 * eff_dpi).max(font_sz * 3.1), (20.0 * eff_dpi).max(font_sz * 1.55));
        let br = rect_f(dst_cx - bw * 0.5, dst_cy + ry - bh * 0.5, dst_cx + bw * 0.5, dst_cy + ry + bh * 0.5);
        unsafe {
            brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 224.0 / 255.0));
            rt.FillRoundedRectangle(&rounded_rect(br, bh * 0.5), brush);
            brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.22));
            rt.DrawRoundedRectangle(&rounded_rect(br, bh * 0.5), brush, 1.0 * sqrt_s, rs.as_ref());
            if let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: "Segoe UI", locale: "en-US", font_sz, bold: true, italic: false, align: TextAlign::Center, center_para: true, wrap: false, rtl: false }) {
                let wide: Vec<u16> = badge.encode_utf16().collect();
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 1.0));
                rt.DrawText(&wide, &fmt, &br, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
            }
        }
    }
}

fn draw_number_badge_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, elem: &MarkupElement) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let (cx, cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let base_r = (15.0 * eff_dpi * elem.effective_number_scale()).max(2.0);
    let label = if elem.hide_number_label { String::new() } else { elem.number_format.format_value(elem.number_value) };
    let char_cnt = label.chars().count();
    let half_w = if char_cnt <= 1 { base_r } else { (base_r + (char_cnt as f32 - 1.0) * base_r * 0.42).min(base_r * 2.6) };
    let half_h = base_r;
    let is_sq = elem.number_shape == NumberBadgeShape::RoundedSquare;
    let corner_r = if is_sq { half_h * 0.35 } else { half_h };

    if elem.has_leader_arrow && elem.end_pt != elem.start_pt {
        let (dx, dy) = (elem.end_pt.x as f32 - cx, elem.end_pt.y as f32 - cy);
        let dist = dx.hypot(dy);
        if dist > 2.0 {
            let (ux, uy) = (dx / dist, dy / dist);
            let edge_d = if !elem.fill { compute_loupe_boundary_distance(ux, uy, half_w, half_h, corner_r, is_sq) } else { 0.0 };
            if dist > edge_d + 2.0 {
                let mut arrow = elem.clone();
                arrow.tool = MarkupTool::Arrow;
                arrow.start_pt = PointI::new((cx + ux * edge_d).round() as i32, (cy + uy * edge_d).round() as i32);
                draw_line_or_arrow_d2d(gfx, rt, brush, &arrow);
            }
        }
    }

    let rs = gfx.get_or_create_round_stroke_style();
    let sw = (base_r * 0.18).max(1.5);
    let badge_rc = rect_f(cx - half_w, cy - half_h, cx + half_w, cy + half_h);
    unsafe {
        brush.SetColor(&mc_to_d2d(elem.color));
        if !is_sq && (half_w - half_h).abs() < 0.5 {
            let ell = D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: half_w, radiusY: half_h };
            if elem.fill { rt.FillEllipse(&ell, brush); } else { rt.DrawEllipse(&ell, brush, sw, rs.as_ref()); }
        } else {
            let rr = rounded_rect(badge_rc, corner_r);
            if elem.fill { rt.FillRoundedRectangle(&rr, brush); } else { rt.DrawRoundedRectangle(&rr, brush, sw, rs.as_ref()); }
        }
        if !label.is_empty() {
            let font_sz = (base_r * if char_cnt >= 3 { 0.88 } else { 1.12 }).clamp(8.0, 64.0);
            let label_col = if elem.fill {
                let luma = (0.2126 * elem.color.r as f32 + 0.7152 * elem.color.g as f32 + 0.0722 * elem.color.b as f32) / 255.0;
                if luma > 0.62 { MarkupColor::BLACK } else { MarkupColor::WHITE }
            } else { elem.color };
            let i18n = OverlayI18n::global();
            if let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: true, italic: false, align: TextAlign::Center, center_para: true, wrap: false, rtl: false }) {
                let wide: Vec<u16> = label.encode_utf16().collect();
                brush.SetColor(&mc_to_d2d(label_col));
                rt.DrawText(&wide, &fmt, &badge_rc, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
            }
        }
    }
}

fn draw_selection_overlay_d2d(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, elem: &MarkupElement) {
    let accent = rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.96);
    let green = rgba(16.0 / 255.0, 185.0 / 255.0, 129.0 / 255.0, 0.96);
    let white = rgba(1.0, 1.0, 1.0, 0.98);
    let dash = make_custom_dash_style(gfx, &[4.0, 3.0]);
    let rs = gfx.get_or_create_round_stroke_style();
    let draw_h = |cx: f32, cy: f32, fill_c: D2D1_COLOR_F, ring_c: D2D1_COLOR_F| unsafe {
        let ell = D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: 4.5, radiusY: 4.5 };
        brush.SetColor(&fill_c); rt.FillEllipse(&ell, brush);
        brush.SetColor(&ring_c); rt.DrawEllipse(&ell, brush, 1.6, rs.as_ref());
    };
    if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
        let cp = resolve_curved_text_control_points(elem);
        unsafe {
            brush.SetColor(&rgba(0.60, 0.64, 0.69, 0.72));
            rt.DrawLine(pt2f(cp[0].0, cp[0].1), pt2f(cp[1].0, cp[1].1), brush, 1.1, dash.as_ref());
            rt.DrawLine(pt2f(cp[3].0, cp[3].1), pt2f(cp[2].0, cp[2].1), brush, 1.1, dash.as_ref());
        }
        draw_h(cp[0].0, cp[0].1, white, accent); draw_h(cp[3].0, cp[3].1, white, accent);
        draw_h(cp[1].0, cp[1].1, green, white); draw_h(cp[2].0, cp[2].1, green, white);
        return;
    }
    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    let rb = elem.bounding_box();
    if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        unsafe { rt.SetTransform(&mul_mat(mat_rotate_at(elem.rotation_deg, (rb.left + rb.right) as f32 * 0.5, (rb.top + rb.bottom) as f32 * 0.5), base_tf)); }
    }
    if is_endpoint_handle_tool(elem) || (elem.tool == MarkupTool::Number && elem.has_leader_arrow) {
        draw_h(elem.start_pt.x as f32, elem.start_pt.y as f32, white, accent);
        draw_h(elem.end_pt.x as f32, elem.end_pt.y as f32, white, accent);
        if (elem.tool == MarkupTool::CurvedArrow || elem.arrow_style == ArrowStyle::SweepFade) && elem.pen_points.len() == 3 {
            draw_h(elem.pen_points[1].x as f32, elem.pen_points[1].y as f32, green, white);
        } else if elem.arrow_style == ArrowStyle::CubicRibbon && elem.pen_points.len() >= 4 {
            draw_h(elem.pen_points[1].x as f32, elem.pen_points[1].y as f32, green, white);
            draw_h(elem.pen_points[2].x as f32, elem.pen_points[2].y as f32, green, white);
        }
    } else {
        let sel = element_selection_box(elem);
        let (l, t, r, b) = (sel.left as f32 - 3.0, sel.top as f32 - 3.0, sel.right as f32 + 3.0, sel.bottom as f32 + 3.0);
        let (cx, cy) = ((l + r) * 0.5, (t + b) * 0.5);
        unsafe { brush.SetColor(&accent); rt.DrawRectangle(&rect_f(l, t, r, b), brush, 1.4, dash.as_ref()); }
        for (hx, hy) in [(l, t), (cx, t), (r, t), (r, cy), (r, b), (cx, b), (l, b), (l, cy)] { draw_h(hx, hy, white, accent); }
    }
    unsafe { rt.SetTransform(&base_tf) };
}

fn draw_foreground_element_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement, effective_bg: Option<&ImageBuf>, bg_hash: u64,
    prior_patches: &[(RectI, u64, ImageBuf)],
) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        let bbox = elem.bounding_box();
        unsafe { rt.SetTransform(&mul_mat(mat_rotate_at(elem.rotation_deg, (bbox.left + bbox.right) as f32 * 0.5, (bbox.top + bbox.bottom) as f32 * 0.5), base_tf)); }
    }
    let rs = gfx.get_or_create_round_stroke_style();
    match elem.tool {
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle => {
            let bbox = elem.bounding_box();
            let r = rect_f(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32);
            let rad = (if elem.tool == MarkupTool::RoundedRectangle { elem.corner_radius.max(8.0) } else { elem.corner_radius }).clamp(0.0, (r.right - r.left).min(r.bottom - r.top) * 0.5);
            let bw = (if elem.shape_border_width > 0.0 { elem.shape_border_width } else { elem.thickness }) * eff_dpi;
            if elem.fill {
                let fc = if elem.shape_fill_color.is_auto() { elem.color } else { elem.shape_fill_color };
                unsafe { brush.SetColor(&mc_to_d2d(fc)); rt.FillRoundedRectangle(&rounded_rect(r, rad), brush); }
            }
            if elem.shape_border_enabled || !elem.fill {
                let bc = if elem.shape_border_color.is_auto() { elem.color } else { elem.shape_border_color };
                unsafe { brush.SetColor(&mc_to_d2d(bc)) };
                draw_rect_stroke_styled(gfx, rt, r, rad, elem.line_style, brush, bw);
            }
        }
        MarkupTool::Ellipse => {
            let bbox = elem.bounding_box();
            let (cx, cy) = ((bbox.left + bbox.right) as f32 * 0.5, (bbox.top + bbox.bottom) as f32 * 0.5);
            let (rx, ry) = (bbox.width() as f32 * 0.5, bbox.height() as f32 * 0.5);
            let bw = (if elem.shape_border_width > 0.0 { elem.shape_border_width } else { elem.thickness }) * eff_dpi;
            if elem.fill {
                let fc = if elem.shape_fill_color.is_auto() { elem.color } else { elem.shape_fill_color };
                unsafe { brush.SetColor(&mc_to_d2d(fc)); rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: rx, radiusY: ry }, brush); }
            }
            if elem.shape_border_enabled || !elem.fill {
                let bc = if elem.shape_border_color.is_auto() { elem.color } else { elem.shape_border_color };
                unsafe { brush.SetColor(&mc_to_d2d(bc)) };
                draw_ellipse_stroke_styled(gfx, rt, cx, cy, rx, ry, elem.line_style, brush, bw);
            }
        }
        MarkupTool::Line | MarkupTool::DashedLine | MarkupTool::Arrow | MarkupTool::CurvedArrow => draw_line_or_arrow_d2d(gfx, rt, brush, elem),
        MarkupTool::Pen => if !elem.pen_points.is_empty() {
            let w = (elem.thickness * eff_dpi).max(1.0);
            unsafe { brush.SetColor(&mc_to_d2d(elem.color)) };
            if elem.pen_points.len() == 1 {
                let p = elem.pen_points[0];
                unsafe { rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(p.x as f32, p.y as f32), radiusX: w * 0.5, radiusY: w * 0.5 }, brush); }
            } else {
                let raw: Vec<(f32, f32)> = elem.pen_points.iter().map(|p| (p.x as f32, p.y as f32)).collect();
                let pts = if needs_catmull_rom_smoothing(&elem.pen_points, elem.smooth_curve) { generate_catmull_rom_spline(&raw, 6) } else { raw };
                if let Ok(b) = brush.cast::<ID2D1Brush>() { draw_styled_polyline_d2d(gfx, rt, &pts, elem.line_style, &b, w, 0.0, 0.0, false, false); }
            }
        },
        MarkupTool::Highlight => {
            let hl_a = if elem.color.a == 255 { 110.0 / 255.0 } else { elem.color.a as f32 / 255.0 };
            let spans = if !elem.text_spans.is_empty() { elem.text_spans.clone() } else { vec![elem.bounding_box()] };
            match elem.text_markup_mode {
                TextMarkupMode::Highlight | TextMarkupMode::RectRegion => {
                    if let Some(bg) = effective_bg && let Some((roi, bmp)) = get_or_build_effect_roi_bitmap(rt, elem, bg, bg_hash, prior_patches) {
                        let dst = rect_f(roi.left as f32, roi.top as f32, roi.right as f32, roi.bottom as f32);
                        unsafe { rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
                    } else {
                        unsafe {
                            brush.SetColor(&rgba(elem.color.r as f32 / 255.0, elem.color.g as f32 / 255.0, elem.color.b as f32 / 255.0, (hl_a * 0.72).clamp(0.16, 0.52)));
                            if elem.text_markup_mode == TextMarkupMode::Highlight && !elem.pen_points.is_empty() {
                                let bw = (elem.thickness * eff_dpi * 3.5).max(14.0 * eff_dpi);
                                let pts: Vec<(f32, f32)> = elem.pen_points.iter().map(|p| (p.x as f32, p.y as f32)).collect();
                                if pts.len() == 1 { rt.FillEllipse(&D2D1_ELLIPSE { point: pt2f(pts[0].0, pts[0].1), radiusX: bw * 0.5, radiusY: bw * 0.5 }, brush); }
                                else if let Some(g) = build_polygon_geometry(gfx, &pts, false) { rt.DrawGeometry(&g, brush, bw, rs.as_ref()); }
                            } else {
                                for s in spans { rt.FillRoundedRectangle(&rounded_rect(rect_f(s.left as f32, s.top as f32, s.right as f32, s.bottom as f32), 3.0), brush); }
                            }
                        }
                    }
                }
                TextMarkupMode::StraightUnderline => unsafe {
                    brush.SetColor(&mc_to_d2d(elem.color));
                    let sw = (elem.thickness * eff_dpi).max(2.0 * eff_dpi);
                    for s in spans { rt.DrawLine(pt2f(s.left as f32, s.bottom as f32), pt2f(s.right as f32, s.bottom as f32), brush, sw, rs.as_ref()); }
                },
                TextMarkupMode::WavyUnderline => unsafe {
                    brush.SetColor(&mc_to_d2d(elem.color));
                    let sw = (elem.thickness * eff_dpi).max(1.8 * eff_dpi);
                    for s in spans {
                        let pts = eval_wavy_points((s.left as f32, s.bottom as f32), (s.right as f32, s.bottom as f32), 2.5 * eff_dpi, 10.0 * eff_dpi);
                        if let Some(g) = build_polygon_geometry(gfx, &pts, false) { rt.DrawGeometry(&g, brush, sw, rs.as_ref()); }
                    }
                },
            }
        }
        MarkupTool::Number => draw_number_badge_d2d(gfx, rt, brush, elem),
        MarkupTool::TextReplace => {
            if let Some(bg) = effective_bg && let Some((roi, bmp)) = get_or_build_effect_roi_bitmap(rt, elem, bg, bg_hash, prior_patches) {
                let dst = rect_f(roi.left as f32, roi.top as f32, roi.right as f32, roi.bottom as f32);
                unsafe { rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
            } else if !elem.text.is_empty() { draw_text_element_d2d(gfx, rt, brush, elem, None); }
        }
        MarkupTool::Text | MarkupTool::CurvedText => draw_text_element_d2d(gfx, rt, brush, elem, effective_bg),
        MarkupTool::Magnifier => draw_magnifier_d2d(gfx, rt, brush, elem, effective_bg, prior_patches),
        MarkupTool::Spotlight | MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint | MarkupTool::Watermark | MarkupTool::Eraser => {}
    }
    unsafe { rt.SetTransform(&base_tf) };
}

/// 带选区裁剪与严格 3 层合成顺序的矢量标注实时渲染 API（供 Sub-wave 1B 直接接线）。
#[allow(clippy::too_many_arguments)]
pub fn draw_markup_elements_clipped_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, origin_offset: (f32, f32), elements: &[MarkupElement],
    selected_id: Option<u64>, frozen_bg: Option<&ImageBuf>, clip_rect: Option<RectF>, clip_corner_radius: f32,
) {
    if elements.is_empty() { return; }
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let mut old_tf = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut old_tf);
        if origin_offset.0.abs() > 0.01 || origin_offset.1.abs() > 0.01 {
            rt.SetTransform(&mul_mat(mat_translate(origin_offset.0, origin_offset.1), old_tf));
        }
    }
    let rt_sz = unsafe { rt.GetSize() };
    let spot_bounds = clip_rect.map(rect_f_to_d2d).unwrap_or_else(|| {
        rect_f(-origin_offset.0, -origin_offset.1, rt_sz.width - origin_offset.0, rt_sz.height - origin_offset.1)
    });

    let render_layers = || {
        let is_filter = |t: MarkupTool| matches!(t, MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint);
        let filter_indices: Vec<usize> = elements
            .iter()
            .enumerate()
            .filter_map(|(idx, e)| is_filter(e.tool).then_some(idx))
            .collect();
        let has_bg_reading_foreground = elements.iter().any(|e| {
            matches!(
                e.tool,
                MarkupTool::Magnifier | MarkupTool::Highlight | MarkupTool::TextReplace
            )
        });
        let bg_hash = frozen_bg
            .map(|b| ((b.width() as u64) << 32) ^ (b.height() as u64) ^ (b.as_bytes().as_ptr() as u64))
            .unwrap_or(0);
        let mut prior_patches: Vec<(RectI, u64, ImageBuf)> = Vec::new();
        let mut spotlights: Vec<&MarkupElement> = Vec::new();

        for (idx, elem) in elements.iter().enumerate() {
            if elem.tool == MarkupTool::Spotlight {
                spotlights.push(elem);
            } else if is_filter(elem.tool) {
                if let Some(bg) = frozen_bg {
                    // 仅当后续还有滤镜或读取底图的前景元素时才暂存该滤镜的局部 ROI CPU 补丁，
                    // 彻底消灭每帧 60MB 整屏 `convert_to` + `clone()` 堆拷贝！
                    let has_later_filter = filter_indices.iter().any(|&fi| fi > idx);
                    let need_patch = has_later_filter || has_bg_reading_foreground;
                    if let Some((roi, pkey, bmp, patch_opt)) =
                        get_or_build_local_filter_bitmap(rt, elem, bg, bg_hash, &prior_patches, need_patch)
                    {
                        let dst = rect_f(roi.left as f32, roi.top as f32, roi.right as f32, roi.bottom as f32);
                        unsafe {
                            rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                        }
                        if let Some(patch_img) = patch_opt {
                            prior_patches.push((roi, pkey, patch_img));
                        }
                    }
                } else {
                    let b = elem.bounding_box();
                    let fc = match elem.tool {
                        MarkupTool::Inpaint => rgba(0.16, 0.80, 0.56, 0.34),
                        MarkupTool::Blur => rgba(0.58, 0.64, 0.72, 0.36),
                        _ => rgba(0.24, 0.54, 0.98, 0.32),
                    };
                    unsafe {
                        brush.SetColor(&fc);
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f(b.left as f32, b.top as f32, b.right as f32, b.bottom as f32), 4.0),
                            &brush,
                        );
                    }
                }
            }
        }
        if !spotlights.is_empty() {
            draw_unified_spotlights_d2d(gfx, rt, &brush, &spotlights, spot_bounds);
        }
        for elem in elements {
            if elem.tool == MarkupTool::Spotlight || is_filter(elem.tool) {
                continue;
            }
            draw_foreground_element_d2d(gfx, rt, &brush, elem, frozen_bg, bg_hash, &prior_patches);
        }
    };

    if let Some(cr) = clip_rect.filter(|r| r.is_valid()) {
        let d2d_cr = rect_f_to_d2d(cr);
        let rad = clip_corner_radius.clamp(0.0, cr.width().min(cr.height()) * 0.5);
        with_rounded_or_rect_clip(gfx, rt, d2d_cr, rad, d2d_cr, render_layers);
    } else {
        render_layers();
    }
    if let Some(sel_id) = selected_id && let Some(sel_elem) = elements.iter().find(|e| e.id == sel_id) {
        draw_selection_overlay_d2d(gfx, rt, &brush, sel_elem);
    }
    unsafe { rt.SetTransform(&old_tf) };
}

/// 绘制全部矢量标注图元与选中态焦框（向后兼容旧签名，委托 `draw_markup_elements_clipped_d2d`）。
pub fn draw_markup_elements_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, origin_offset: (f32, f32),
    elements: &[MarkupElement], selected_id: Option<u64>, frozen_bg: Option<&ImageBuf>,
) {
    draw_markup_elements_clipped_d2d(gfx, rt, origin_offset, elements, selected_id, frozen_bg, None, 0.0);
}

/// 绘制实时内联文本编辑器：四通道样式 + 多行换行 + 选区高亮 + 闪烁光标（SPEC §2.2.5 契约）。
pub fn draw_active_inline_text_editor_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, origin_offset: (f32, f32), elem: &MarkupElement,
    caret_pos: usize, sel_range: Option<(usize, usize)>, caret_visible: bool,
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
            let lut = build_curved_path_lut(resolve_curved_text_control_points(elem), 96);
            if !lut.is_empty() {
                let n = elem.text.chars().count().max(1);
                let s = lut.sample(lut.total_length * (caret_pos.min(n) as f32 / n as f32).clamp(0.05, 0.95));
                let h = (elem.font_size * elem.dpi_scale.clamp(1.0, 4.0)).max(14.0);
                unsafe { brush.SetColor(&mc_to_d2d(elem.color)); rt.DrawLine(pt2f(s.x, s.y - h * 0.9), pt2f(s.x, s.y + 2.0), &brush, 1.8, None); }
            }
        }
        unsafe { rt.SetTransform(&old_tf) };
        return;
    }

    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let font_sz = (elem.font_size * eff_dpi).max(12.0);
    let bbox = element_selection_box(elem);
    // elem.text_max_width 已为物理像素坐标（由 sync_text_element_bounds 依选区右界计算），严禁再次乘以 eff_dpi。
    let max_w = if elem.text_max_width > 12.0 { elem.text_max_width } else { (bbox.width().max(160) as f32).max(240.0) };
    let max_h = (bbox.height().max(32) as f32).max(font_sz * 1.4) * 4.0;
    let i18n = OverlayI18n::global();
    let fam = if elem.font_family.trim().is_empty() { i18n.preferred_font_family() } else { elem.font_family.as_str() };
    let spec = D2dTextFormatSpec {
        family: fam, locale: i18n.dwrite_locale(), font_sz, bold: elem.font_bold, italic: elem.font_italic,
        align: elem.text_align, center_para: false, wrap: true, rtl: i18n.is_rtl(),
    };
    let layout_key = CachedTextLayoutKey {
        factory_raw: gfx.dwrite_factory.as_raw() as usize,
        text: elem.text.clone(),
        family: fam.to_string(),
        locale: i18n.dwrite_locale().to_string(),
        font_size_bits: ((font_sz * 20.0).round() / 20.0).to_bits(),
        bold: elem.font_bold,
        italic: elem.font_italic,
        underline: elem.font_underline,
        align: elem.text_align as u8,
        wrap: true,
        rtl: i18n.is_rtl(),
        max_w_bits: max_w.round().to_bits(),
        max_h_bits: max_h.round().to_bits(),
    };
    let Some((layout, metrics)) = get_or_create_inline_text_layout(gfx, &layout_key, &spec, max_w, max_h) else {
        unsafe { rt.SetTransform(&old_tf) };
        return;
    };
    let (x, y) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let text_w = metrics.widthIncludingTrailingWhitespace.max(metrics.width);
    let text_h = metrics.height.max(font_sz * 1.35);
    let edit_rc = rect_f(x - 6.0, y - 6.0, x + text_w.max(32.0) + 12.0, y + text_h + 6.0);
    unsafe {
        if elem.text_box_fill { brush.SetColor(&mc_to_d2d(elem.text_box_fill_color)); rt.FillRoundedRectangle(&rounded_rect(edit_rc, elem.text_box_corner_radius), &brush); }
        else { brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.14)); rt.FillRoundedRectangle(&rounded_rect(edit_rc, 6.0), &brush); }
        if elem.text_box_border {
            brush.SetColor(&mc_to_d2d(elem.text_box_border_color));
            let rs = gfx.get_or_create_round_stroke_style();
            rt.DrawRoundedRectangle(&rounded_rect(edit_rc, elem.text_box_corner_radius), &brush, elem.text_box_border_width.max(1.0), rs.as_ref());
        } else if let Some(dash) = get_or_create_dash_4_3_stroke(gfx) {
            brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.90));
            rt.DrawRoundedRectangle(&rounded_rect(edit_rc, 6.0), &brush, 1.3, Some(&dash));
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
                for m in &hit_buf[..(actual as usize).min(8)] { rt.FillRectangle(&rect_f(m.left, m.top, m.left + m.width, m.top + m.height), &brush); }
            }
        }
        let ot = if elem.text_outline { elem.outline_thickness.clamp(1.0, 5.0) * eff_dpi } else { 0.0 };
        let oc = if elem.text_outline {
            if elem.text_outline_color.is_auto() { compute_adaptive_text_outline_color(elem.color, 0.5) } else { elem.text_outline_color }
        } else { MarkupColor::rgba(0, 0, 0, 0) };

        // 编辑态描边提速：开启描边时优先走 GPU 单层离屏位图缓存（1 次 DrawBitmap 替代多 Pass DrawTextLayout），
        // 并在未命中或离屏目标不可用时采用 8 方向常量表（较原 12 方向降 33% 渲染开销）。
        let mut drew_cached_layer = false;
        if elem.text_outline && !elem.text.is_empty() && text_w > 0.5 && text_h > 0.5 && text_w <= 2048.0 && text_h <= 1024.0 {
            let bmp_key = InlineTextBitmapKey {
                rt_raw: rt.as_raw() as usize,
                layout_key,
                color_rgba: [elem.color.r, elem.color.g, elem.color.b, elem.color.a],
                outline_enabled: elem.text_outline,
                outline_rgba: [oc.r, oc.g, oc.b, oc.a],
                outline_px_bits: ot.to_bits(),
                shadow_enabled: elem.text_shadow,
            };
            let pad = (ot + 4.0).ceil();
            let bw = (text_w.ceil() + pad * 2.0).max(4.0);
            let bh = (text_h.ceil() + pad * 2.0).max(4.0);
            let cached = INLINE_TEXT_BITMAP_CACHE.with(|cell| {
                let mut slot = cell.borrow_mut();
                if let Some(hit) = slot.as_ref() && hit.key == bmp_key {
                    return Some((hit.pad, hit.width, hit.height, hit.bitmap.clone()));
                }
                let pf = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
                let sz_f = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: bw, height: bh };
                let sz_u = D2D_SIZE_U { width: bw as u32, height: bh as u32 };
                let compat = rt.CreateCompatibleRenderTarget(Some(&sz_f), Some(&sz_u), Some(&pf), D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
                let crt: ID2D1RenderTarget = compat.cast().ok()?;
                let cbr = crt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None).ok()?;
                crt.BeginDraw();
                crt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
                if elem.text_shadow {
                    cbr.SetColor(&rgba(0.0, 0.0, 0.0, 120.0 / 255.0));
                    crt.DrawTextLayout(pt2f(pad + 1.5, pad + 1.5), &layout, &cbr, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                cbr.SetColor(&mc_to_d2d(oc));
                for &(dx, dy) in &OUTLINE_8_DIRS {
                    crt.DrawTextLayout(pt2f(pad + dx * ot, pad + dy * ot), &layout, &cbr, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                cbr.SetColor(&mc_to_d2d(elem.color));
                crt.DrawTextLayout(pt2f(pad, pad), &layout, &cbr, D2D1_DRAW_TEXT_OPTIONS_NONE);
                if crt.EndDraw(None, None).is_err() { return None; }
                let bmp = compat.GetBitmap().ok()?;
                *slot = Some(CachedInlineTextBitmap { key: bmp_key, pad, width: bw, height: bh, bitmap: bmp.clone() });
                Some((pad, bw, bh, bmp))
            });
            if let Some((cpad, cw, ch, bmp)) = cached {
                let dst = rect_f(x - cpad, y - cpad, x - cpad + cw, y - cpad + ch);
                rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
                drew_cached_layer = true;
            }
        }
        if !drew_cached_layer {
            if elem.text_shadow {
                brush.SetColor(&rgba(0.0, 0.0, 0.0, 120.0 / 255.0));
                rt.DrawTextLayout(pt2f(x + 1.5, y + 1.5), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            if elem.text_outline {
                brush.SetColor(&mc_to_d2d(oc));
                for &(dx, dy) in &OUTLINE_8_DIRS {
                    rt.DrawTextLayout(pt2f(x + dx * ot, y + dy * ot), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            }
            brush.SetColor(&mc_to_d2d(elem.color));
            rt.DrawTextLayout(pt2f(x, y), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        if caret_visible {
            let u16_pos: u32 = elem.text.chars().take(caret_pos.min(elem.text.chars().count())).map(|c| c.len_utf16() as u32).sum();
            let (mut cx, mut cy, mut hm) = (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
            if layout.HitTestTextPosition(u16_pos, false, &mut cx, &mut cy, &mut hm).is_ok() {
                brush.SetColor(&mc_to_d2d(elem.color));
                rt.DrawLine(pt2f(x + cx, y + hm.top), pt2f(x + cx, y + hm.top + hm.height.max(font_sz * 1.15)), &brush, 1.8, None);
            }
        }
        rt.SetTransform(&old_tf);
    }
}

/// 计算 4 套美化外壳在纯 GPU 外扩实时预览下的外框矩形（供 HUD 避让与选区交互框定位）。
pub fn compute_beauty_shell_outer_rect(sel_rect: RectF, options: &BeautyShellOptions, dpi_scale: f32) -> RectF {
    if !options.enabled || !sel_rect.is_valid() { return sel_rect; }
    let scale = dpi_scale.clamp(1.0, 5.0);
    match options.style {
        BeautyShellStyle::Canvas => {
            let p = resolve_effective_beauty_padding(options.padding, (sel_rect.width() / scale).round().max(1.0) as u32, (sel_rect.height() / scale).round().max(1.0) as u32) as f32 * scale;
            RectF::new(sel_rect.left - p, sel_rect.top - p, sel_rect.right + p, sel_rect.bottom + p)
        }
        BeautyShellStyle::MacOsWindow => RectF::new(sel_rect.left, sel_rect.top - BEAUTY_MAC_TITLE_BAR_HEIGHT * scale, sel_rect.right, sel_rect.bottom),
        BeautyShellStyle::MinimalFrame | BeautyShellStyle::TornEdge => sel_rect,
    }
}

/// 纯 GPU Direct2D 外扩美化外壳实时预览 API（零拷贝 ROI 边缘采样版本，彻底消除 `crop_image_buf`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_beauty_shell_gpu_preview_subrect_d2d<F>(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    sel_rect: RectF,
    options: &BeautyShellOptions,
    dpi_scale: f32,
    full_bg: Option<(&ImageBuf, RectI)>,
    torn_backdrop_dim_alpha: f32,
    draw_inner_content: F,
) where
    F: FnOnce(&ID2D1RenderTarget),
{
    if !sel_rect.is_valid() { return; }
    if !options.enabled { draw_inner_content(rt); return; }
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { draw_inner_content(rt); return; };
    let gs = dpi_scale.clamp(1.0, 5.0);
    let rect = rect_f_to_d2d(sel_rect);
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let (sel_w, sel_h) = ((w / gs).round().max(1.0) as u32, (h / gs).round().max(1.0) as u32);

    match options.style {
        BeautyShellStyle::MacOsWindow => {
            let win_rc = rect_f(rect.left, rect.top - BEAUTY_MAC_TITLE_BAR_HEIGHT * gs, rect.right, rect.bottom);
            let r = (options.corner_radius * gs).clamp(0.0, (win_rc.right - win_rc.left).min(win_rc.bottom - win_rc.top) * 0.5);
            draw_multi_layer_rr_shadow(rt, &brush, win_rc, r, 10, 16.0 * gs, 9.0 * gs, 1.35, 0.45, 0.046, (0.03, 0.05, 0.09));
            let (edge_bgr, sampled_dark) = full_bg
                .map(|(img, roi)| sample_top_edge_bgr_and_dark_in_rect(img, roi))
                .unwrap_or(([246.0, 244.0, 242.0], false));
            let is_dark = match options.mac_theme { BeautyMacTheme::Auto => sampled_dark, BeautyMacTheme::Dark => true, BeautyMacTheme::Light => false };

            with_rounded_or_rect_clip(gfx, rt, win_rc, r, infinite_rect(), || {
                draw_inner_content(rt);
                let bar = rect_f(win_rc.left, win_rc.top, win_rc.right, rect.top);
                let mut tc = if is_dark { [47.0 / 255.0, 50.0 / 255.0, 55.0 / 255.0] } else { [245.0 / 255.0, 246.0 / 255.0, 248.0 / 255.0] };
                let mut bc = if is_dark { [36.0 / 255.0, 39.0 / 255.0, 43.0 / 255.0] } else { [233.0 / 255.0, 235.0 / 255.0, 238.0 / 255.0] };
                if options.mac_theme == BeautyMacTheme::Auto {
                    let e = [edge_bgr[2] / 255.0, edge_bgr[1] / 255.0, edge_bgr[0] / 255.0];
                    for c in 0..3 { tc[c] = tc[c] * 0.85 + e[c] * 0.15; bc[c] = bc[c] * 0.85 + e[c] * 0.15; }
                }
                let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: rgba(tc[0], tc[1], tc[2], 1.0) }, D2D1_GRADIENT_STOP { position: 1.0, color: rgba(bc[0], bc[1], bc[2], 1.0) }];
                unsafe {
                    if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                        && let Ok(g) = rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt2f(bar.left, bar.top), endPoint: pt2f(bar.left, bar.bottom) }, None, &sc)
                    { rt.FillRectangle(&bar, &g); }
                    brush.SetColor(&if is_dark { rgba(1.0, 1.0, 1.0, 0.08) } else { rgba(0.0, 0.0, 0.0, 0.09) });
                    rt.DrawLine(pt2f(bar.left, bar.bottom - 0.5 * gs), pt2f(bar.right, bar.bottom - 0.5 * gs), &brush, 1.0 * gs, None);
                    let win_w = bar.right - bar.left;
                    if win_w >= 44.0 * gs {
                        let compact = win_w < 76.0 * gs;
                        let (cy, dr, sx, gx) = ((bar.top + bar.bottom) * 0.5, (if compact { 4.2 } else { 5.6 }) * gs, bar.left + (if compact { 11.0 } else { 16.0 }) * gs, (if compact { 13.0 } else { 19.0 }) * gs);
                        let dots = [
                            (rgba(1.0, 95.0 / 255.0, 86.0 / 255.0, 1.0), rgba(224.0 / 255.0, 68.0 / 255.0, 62.0 / 255.0, 0.85)),
                            (rgba(1.0, 189.0 / 255.0, 46.0 / 255.0, 1.0), rgba(222.0 / 255.0, 161.0 / 255.0, 35.0 / 255.0, 0.85)),
                            (rgba(39.0 / 255.0, 201.0 / 255.0, 63.0 / 255.0, 1.0), rgba(26.0 / 255.0, 171.0 / 255.0, 41.0 / 255.0, 0.85)),
                        ];
                        for (di, (fc, rc)) in dots.into_iter().enumerate() {
                            let cx = sx + gx * di as f32;
                            if cx + dr + 2.0 * gs > bar.right { continue; }
                            let ell = D2D1_ELLIPSE { point: pt2f(cx, cy), radiusX: dr, radiusY: dr };
                            brush.SetColor(&fc); rt.FillEllipse(&ell, &brush);
                            brush.SetColor(&rc); rt.DrawEllipse(&ell, &brush, 0.9 * gs, None);
                        }
                    }
                }
            });
            unsafe {
                let out_rr = rounded_rect(rect_f(win_rc.left - 0.5 * gs, win_rc.top - 0.5 * gs, win_rc.right + 0.5 * gs, win_rc.bottom + 0.5 * gs), r + 0.5 * gs);
                let in_rr = rounded_rect(rect_f(win_rc.left + 0.6 * gs, win_rc.top + 0.6 * gs, win_rc.right - 0.6 * gs, win_rc.bottom - 0.6 * gs), (r - 0.6 * gs).max(0.0));
                brush.SetColor(&rgba(0.0, 0.0, 0.0, 0.20)); rt.DrawRoundedRectangle(&out_rr, &brush, 1.0 * gs, None);
                brush.SetColor(&rgba(1.0, 1.0, 1.0, if is_dark { 0.22 } else { 0.42 })); rt.DrawRoundedRectangle(&in_rr, &brush, 1.0 * gs, None);
            }
        }
        BeautyShellStyle::MinimalFrame => {
            let r = (options.corner_radius * gs).clamp(0.0, w.min(h) * 0.5);
            if options.minimal_frame_show_shadow {
                draw_multi_layer_rr_shadow(rt, &brush, rect, r, 8, 12.0 * gs, 6.5 * gs, 1.3, 0.42, 0.036, (0.04, 0.07, 0.12));
            }
            with_rounded_or_rect_clip(gfx, rt, rect, r, infinite_rect(), || draw_inner_content(rt));
            if options.minimal_frame_border {
                let is_light = full_bg
                    .map(|(img, roi)| sample_perimeter_luma_in_rect(img, roi) >= 145.0)
                    .unwrap_or(true);
                let out_rc = rect_f(rect.left - 0.5 * gs, rect.top - 0.5 * gs, rect.right + 0.5 * gs, rect.bottom + 0.5 * gs);
                let in_rc = rect_f(rect.left + 0.6 * gs, rect.top + 0.6 * gs, rect.right - 0.6 * gs, rect.bottom - 0.6 * gs);
                unsafe {
                    let draw_box = |rc: D2D_RECT_F, rad: f32, col: D2D1_COLOR_F, sw: f32| {
                        brush.SetColor(&col);
                        if r > 0.5 { rt.DrawRoundedRectangle(&rounded_rect(rc, rad), &brush, sw, None); }
                        else { rt.DrawRectangle(&rc, &brush, sw, None); }
                    };
                    draw_box(out_rc, r + 0.5 * gs, rgba(203.0 / 255.0, 213.0 / 255.0, 225.0 / 255.0, 0.36), 1.5 * gs);
                    draw_box(out_rc, r + 0.5 * gs, rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, if is_light { 0.24 } else { 0.30 }), 1.0 * gs);
                    if !is_light { draw_box(in_rc, (r - 0.6 * gs).max(0.0), rgba(1.0, 1.0, 1.0, 0.24), 1.0 * gs); }
                }
            }
        }
        BeautyShellStyle::TornEdge => {
            if torn_backdrop_dim_alpha > 0.001 {
                unsafe { brush.SetColor(&rgba(0.0, 0.0, 0.0, torn_backdrop_dim_alpha.clamp(0.0, 0.95))); rt.FillRectangle(&rect, &brush); }
            }
            let spec = resolve_torn_edge_spec(sel_w, sel_h, options.torn_edges_mask);
            let pts = build_torn_edge_contour_points(rect.left, rect.top, w, h, spec, options.corner_radius, gs);
            let Some(torn_geo) = build_polygon_geometry(gfx, &pts, true) else { draw_inner_content(rt); return; };
            let mut saved_tf = Matrix3x2::default();
            unsafe {
                rt.GetTransform(&mut saved_tf);
                for i in (1..=7).rev() {
                    let t = i as f32 / 7.0;
                    brush.SetColor(&rgba(0.03, 0.05, 0.09, (1.0 - t * 0.65) * 0.075));
                    rt.SetTransform(&mul_mat(mat_translate(0.8 * gs * t, 7.0 * gs * t * t), saved_tf));
                    rt.FillGeometry(&torn_geo, &brush, None);
                }
                rt.SetTransform(&saved_tf);
            }
            if let Ok(cg) = torn_geo.cast::<ID2D1Geometry>() {
                with_geometry_clip_layer(rt, infinite_rect(), cg, || draw_inner_content(rt));
            }
            unsafe {
                brush.SetColor(&rgba(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 0.42)); rt.DrawGeometry(&torn_geo, &brush, 1.6 * gs, None);
                brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.24)); rt.DrawGeometry(&torn_geo, &brush, 1.0 * gs, None);
            }
        }
        BeautyShellStyle::Canvas => {
            let eff_pad_px = resolve_effective_beauty_padding(options.padding, sel_w, sel_h);
            let (in_r_px, out_r_px) = resolve_concentric_radii(options.corner_radius, eff_pad_px, sel_w, sel_h);
            let r = in_r_px * gs;
            if eff_pad_px == 0 {
                with_rounded_or_rect_clip(gfx, rt, rect, r, infinite_rect(), || draw_inner_content(rt));
                return;
            }
            let pad = eff_pad_px as f32 * gs;
            let thin = eff_pad_px <= BEAUTY_THIN_LINE_PADDING_MAX;
            let shell_rc = rect_f(rect.left - pad, rect.top - pad, rect.right + pad, rect.bottom + pad);
            let shell_rr = rounded_rect(shell_rc, out_r_px * gs);
            let pal = resolve_beauty_palette_rgb(options.bg_type);
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: rgba(pal.c1[0] as f32 / 255.0, pal.c1[1] as f32 / 255.0, pal.c1[2] as f32 / 255.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 0.5, color: rgba(pal.c2[0] as f32 / 255.0, pal.c2[1] as f32 / 255.0, pal.c2[2] as f32 / 255.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 1.0, color: rgba(pal.c3[0] as f32 / 255.0, pal.c3[1] as f32 / 255.0, pal.c3[2] as f32 / 255.0, 1.0) },
            ];
            unsafe {
                if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    && let Ok(g) = rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt2f(shell_rc.left, shell_rc.top), endPoint: pt2f(shell_rc.right, shell_rc.bottom) }, None, &sc)
                { rt.FillRoundedRectangle(&shell_rr, &g); }
                let bloom_a = if options.bg_type == BeautyBackgroundType::MidnightGraphite { 0.08 } else { 0.14 };
                let bs = [D2D1_GRADIENT_STOP { position: 0.0, color: rgba(1.0, 1.0, 1.0, bloom_a) }, D2D1_GRADIENT_STOP { position: 1.0, color: rgba(1.0, 1.0, 1.0, 0.0) }];
                if let Ok(bsc) = rt.CreateGradientStopCollection(&bs, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    && let Ok(rb) = rt.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: pt2f(shell_rc.left + (shell_rc.right - shell_rc.left) * 0.18, shell_rc.top + (shell_rc.bottom - shell_rc.top) * 0.15),
                        gradientOriginOffset: pt2f(0.0, 0.0), radiusX: (shell_rc.right - shell_rc.left) * 0.65, radiusY: (shell_rc.bottom - shell_rc.top) * 0.65,
                    }, None, &bsc)
                { rt.FillRoundedRectangle(&shell_rr, &rb); }
            }
            if !thin && options.shadow_opacity > 0.01 {
                draw_multi_layer_rr_shadow(rt, &brush, rect, r, 10, (pad * 0.72).min(22.0 * gs), (pad * 0.38).min(10.0 * gs), 1.35, 0.45, 0.046, (0.02, 0.04, 0.09));
            }
            with_rounded_or_rect_clip(gfx, rt, rect, r, infinite_rect(), || draw_inner_content(rt));
            unsafe {
                let out_rr = rounded_rect(rect_f(rect.left - 0.5 * gs, rect.top - 0.5 * gs, rect.right + 0.5 * gs, rect.bottom + 0.5 * gs), r + 0.5 * gs);
                let in_rr = rounded_rect(rect_f(rect.left + 0.5 * gs, rect.top + 0.5 * gs, rect.right - 0.5 * gs, rect.bottom - 0.5 * gs), (r - 0.5 * gs).max(0.0));
                brush.SetColor(&rgba(0.0, 0.0, 0.0, if thin { 0.10 } else { 0.16 })); rt.DrawRoundedRectangle(&out_rr, &brush, 1.0 * gs, None);
                brush.SetColor(&rgba(1.0, 1.0, 1.0, if thin { 0.24 } else { 0.36 })); rt.DrawRoundedRectangle(&in_rr, &brush, 1.0 * gs, None);
            }
        }
    }
}

/// 纯 GPU Direct2D 外扩美化外壳实时预览 API（向后兼容旧签名，委托零拷贝 ROI 管线）。
#[allow(clippy::too_many_arguments)]
pub fn draw_beauty_shell_gpu_preview_d2d<F>(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, sel_rect: RectF, options: &BeautyShellOptions,
    dpi_scale: f32, content_bg: Option<&ImageBuf>, torn_backdrop_dim_alpha: f32, draw_inner_content: F,
) where F: FnOnce(&ID2D1RenderTarget) {
    let full_bg = content_bg.map(|img| {
        (img, RectI::new(0, 0, img.width() as i32, img.height() as i32))
    });
    draw_beauty_shell_gpu_preview_subrect_d2d(
        gfx,
        rt,
        sel_rect,
        options,
        dpi_scale,
        full_bg,
        torn_backdrop_dim_alpha,
        draw_inner_content,
    );
}

/// 美化外壳 D2D 实时预览（向后兼容旧签名，已彻底移除每帧 CPU `BeautyShell::apply`，改走纯 GPU 外扩管线）。
pub fn draw_beauty_shell_preview_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, canvas_rect: RectF, options: &BeautyShellOptions, inner_image: Option<&ImageBuf>,
) {
    let mut gpu_opts = options.clone();
    gpu_opts.enabled = true;
    draw_beauty_shell_gpu_preview_d2d(gfx, rt, canvas_rect, &gpu_opts, 1.0, inner_image, 0.0, |rt| {
        if let Some(img) = inner_image { draw_image_buf_d2d(rt, img, canvas_rect, 1.0); }
    });
}

/// 单源水印实时预览渲染（SPEC §2.2.5 契约，CornerText 补齐微晶胶囊底衬与导出同构）。
pub fn draw_watermark_preview_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, target_rect: RectF, config: &WatermarkConfig, ctx: &WatermarkContext,
) {
    if (!config.enabled && !config.policy_forced) || !target_rect.is_valid() { return; }
    let text = WatermarkRenderer::resolve_dynamic_text(&config.text_template, ctx);
    if text.trim().is_empty() && config.mode != WatermarkMode::ImageLogo { return; }
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let (opacity, scale) = (config.opacity.clamp(0.04, 1.0), config.scale.clamp(0.35, 2.80));
    let (w, h) = (target_rect.width() as u32, target_rect.height() as u32);
    let i18n = OverlayI18n::global();

    match config.mode {
        WatermarkMode::ImageLogo => {
            if !config.image_path.trim().is_empty()
                && let Ok(bytes) = std::fs::read(config.image_path.trim())
                && let Ok(img) = t3k_capture_markup::decode_png_bytes_to_bgra(&bytes)
            {
                let (tw, th) = (((img.width() as f32) * scale).round().clamp(16.0, w as f32) as u32, ((img.height() as f32) * scale).round().clamp(16.0, h as f32) as u32);
                let b = WatermarkRenderer::compute_single_badge_bounds(w, h, tw, th, config);
                draw_image_buf_d2d(rt, &img, RectF::new(target_rect.left + b.left as f32, target_rect.top + b.top as f32, target_rect.left + b.right as f32, target_rect.top + b.bottom as f32), opacity);
            }
        }
        WatermarkMode::CornerText => {
            let font_sz = (14.0 * scale).clamp(11.8, 48.0);
            let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Center, center_para: true, wrap: false, rtl: i18n.is_rtl() }) else { return };
            let (px, py) = ((10.0 * scale).clamp(6.0, 22.0), (5.0 * scale).clamp(3.0, 12.0));
            let tw = (gfx.measure_text_width(&text, &fmt).unwrap_or(140.0) + px * 2.0).ceil().max(40.0) as u32;
            let th = (font_sz * 1.35 + py * 2.0).ceil() as u32;
            let b = WatermarkRenderer::compute_single_badge_bounds(w, h, tw, th, config);
            let dst = rect_f(target_rect.left + b.left as f32, target_rect.top + b.top as f32, target_rect.left + b.right as f32, target_rect.top + b.bottom as f32);
            let rr = rounded_rect(dst, (dst.bottom - dst.top) * 0.45);
            let wide: Vec<u16> = text.encode_utf16().collect();
            unsafe {
                brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, (opacity * 0.56).clamp(0.10, 0.72))); rt.FillRoundedRectangle(&rr, &brush);
                brush.SetColor(&rgba(1.0, 1.0, 1.0, (opacity * 0.30).clamp(0.08, 0.38))); rt.DrawRoundedRectangle(&rr, &brush, 1.0, None);
                brush.SetColor(&rgba(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, opacity.max(0.28))); rt.DrawText(&wide, &fmt, &dst, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
            }
        }
        WatermarkMode::TiledTraceability => {
            let font_sz = (13.0 * scale).clamp(11.8, 36.0);
            let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Left, center_para: false, wrap: false, rtl: i18n.is_rtl() }) else { return };
            let tw = gfx.measure_text_width(&text, &fmt).unwrap_or(160.0).max(60.0);
            let (sx, sy) = ((tw * 1.45).max(160.0), (font_sz * 6.0).max(88.0));
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut old_tf = Matrix3x2::default();
            unsafe {
                rt.GetTransform(&mut old_tf);
                rt.PushAxisAlignedClip(&rect_f_to_d2d(target_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                brush.SetColor(&rgba(0.5, 0.5, 0.5, opacity));
            }
            let (mut row_idx, mut y) = (0i32, target_rect.top - target_rect.height() * 0.35);
            while y < target_rect.bottom + sy {
                let mut x = target_rect.left - target_rect.width() * 0.35 + if (row_idx & 1) == 0 { 0.0 } else { sx * 0.5 };
                while x < target_rect.right + sx {
                    unsafe {
                        rt.SetTransform(&mul_mat(mat_rotate_at(-24.0, x, y), old_tf));
                        rt.DrawText(&wide, &fmt, &rect_f(x, y, x + tw + 16.0, y + font_sz * 1.6), &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
                    }
                    x += sx;
                }
                y += sy;
                row_idx += 1;
            }
            unsafe { rt.SetTransform(&old_tf); rt.PopAxisAlignedClip(); }
        }
    }
}

/// 文字无痕替换悬停可选行高亮与实时编辑预览叠加（SPEC §2.2.5 契约）。
pub fn draw_text_replace_overlay_d2d(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, origin_offset: (f32, f32),
    state: &TextReplaceSessionState, caret_pos: usize, caret_visible: bool,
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
                brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.12)); rt.FillRoundedRectangle(&rounded_rect(r, 4.0), &brush);
                brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.96)); rt.DrawRoundedRectangle(&rounded_rect(r, 4.0), &brush, 1.6, dash.as_ref());
            } else if state.hovered_index == Some(idx) {
                brush.SetColor(&rgba(14.0 / 255.0, 165.0 / 255.0, 233.0 / 255.0, 0.14)); rt.FillRoundedRectangle(&rounded_rect(r, 4.0), &brush);
                brush.SetColor(&rgba(14.0 / 255.0, 165.0 / 255.0, 233.0 / 255.0, 0.85)); rt.DrawRoundedRectangle(&rounded_rect(r, 4.0), &brush, 1.2, None);
            } else {
                brush.SetColor(&rgba(148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.45)); rt.DrawRoundedRectangle(&rounded_rect(r, 3.0), &brush, 0.9, dash.as_ref());
            }
        }
    }
    if let Some(active_idx) = state.active_index && let Some(lb) = state.line_boxes.get(active_idx) {
        let edit_r = state.editing_rect.unwrap_or(lb.rect);
        let font_sz = (edit_r.height().max(12) as f32 * 0.82).clamp(11.8, 72.0);
        let i18n = OverlayI18n::global();
        if let Some(fmt) = make_text_format(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Left, center_para: false, wrap: false, rtl: i18n.is_rtl() }) {
            let wide: Vec<u16> = state.draft_text.encode_utf16().collect();
            if let Ok(layout) = unsafe { gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, (edit_r.width().max(120) as f32).max(font_sz * 10.0), (edit_r.height().max(24) as f32) * 1.5) } {
                let mut m = Default::default();
                let _ = unsafe { layout.GetMetrics(&mut m) };
                let box_w = m.widthIncludingTrailingWhitespace.max(edit_r.width() as f32).max(32.0);
                let box_r = rect_f(edit_r.left as f32 - 3.0, edit_r.top as f32 - 2.0, edit_r.left as f32 + box_w + 6.0, edit_r.bottom as f32 + 2.0);
                unsafe {
                    brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.88)); rt.FillRoundedRectangle(&rounded_rect(box_r, 5.0), &brush);
                    brush.SetColor(&rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.98)); rt.DrawRoundedRectangle(&rounded_rect(box_r, 5.0), &brush, 1.5, None);
                    brush.SetColor(&rgba(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 1.0)); rt.DrawTextLayout(pt2f(edit_r.left as f32, edit_r.top as f32), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    if caret_visible {
                        let u16_pos: u32 = state.draft_text.chars().take(caret_pos.min(state.draft_text.chars().count())).map(|c| c.len_utf16() as u32).sum();
                        let (mut cx, mut cy, mut hm) = (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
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
#[path = "markup_d2d_tests.rs"]
mod tests;

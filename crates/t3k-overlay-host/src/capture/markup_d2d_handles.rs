//! 截图标注形态贴合选中控柄、实时双环笔刷光标、序号幽灵预览与旋转角度气泡 (`markup_d2d_handles.rs`)。
//!
//! 从 `markup_d2d.rs` 物理拆分，保持单文件健康行数与高内聚职责：
//! 1. **自由路径零方框轮廓（D-02）**：对 `is_freehand_path_element` 仅渲染沿真实笔迹的
//!    「白衬蓝芯虚线 + 起止 2 颗轻锚点」，零矩形外框、零 8 向缩放柄；
//! 2. **局部放大镜双端控柄（D-03）**：圆镜贴合圆环 + 4 象限柄、方镜仅包镜面，
//!    在 `compute_magnifier_focus_handle_pt` 绘制高辨识度青翠双层靶心圆柄（同心 `-55°` / 分离 `start_pt`）；
//! 3. **序号外光圈 + 右上避让单缩放柄（D-15）**：绝不在圆心画柄遮挡数字，带引出线绘虚线引出与箭尖柄；
//! 4. **全线旋转棒棒糖柄 + 角度提示气泡（D-05）**：8 类可旋转图元顶部（贴顶自动下翻）棒棒糖圆钮 + 260° 循环弧箭头；
//! 5. **曲线箭头绿柄 / 直线中点弯曲柄 / 折线顶点 / 曲面文字 4 贝塞尔柄 / 内角圆角柄 / 文本顶边抓手（D-10~D-13）**；
//! 6. **实时 1:1 物理半径双环笔刷光标（D-09）与序号半透明幽灵光标预览（D-15）**。

use std::cell::{Cell, RefCell};

use t3k_capture_markup::preview_bridge::{
    build_magnifier_callout_plan, compute_magnifier_badge_layout,
};
use t3k_capture_markup::{
    ArrowStyle, BeautyBackgroundType, BeautyMacTheme, BeautyShellOptions, BeautyShellStyle,
    LineStyle, MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_SCALE, MarkupColor, MarkupElement,
    MarkupPreferences, MarkupTool, NumberBadgeShape, PointI, RotationSnapResult, TextAlign,
    WatermarkConfig, WatermarkContext, WatermarkMode, WatermarkRenderer,
    build_torn_edge_contour_points, compute_arrow_or_line_curve_handle,
    compute_corner_radius_handles, compute_magnifier_focus_handle_pt,
    compute_number_badge_half_extents, compute_number_scale_handle_pt,
    compute_rotate_handle_geometry, compute_text_move_grip_rect, crop_bgra_border_replicate,
    crop_bgra_roi, element_selection_box, generate_catmull_rom_spline, is_endpoint_handle_tool,
    is_freehand_path_element, needs_catmull_rom_smoothing, resolve_beauty_palette_rgb,
    resolve_concentric_radii, resolve_cubic_ribbon_points, resolve_curved_text_control_points,
    resolve_effective_beauty_padding, resolve_torn_edge_spec, sample_perimeter_luma_in_rect,
    sample_top_edge_bgr_and_dark_in_rect, solve_open_adaptive_dash,
};
use t3k_graphics::{ImageBuf, RectF, RectI, SharedGpuContext};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_BRUSH_PROPERTIES, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, ID2D1Bitmap, ID2D1Brush, ID2D1DeviceContext,
    ID2D1Geometry, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;

use crate::capture::inplace_translate_flow::TextReplaceSessionState;
use crate::capture::markup_d2d::{
    D2dTextFormatSpec, blit_patch_overlap_into_roi_pub, build_polygon_geometry_pub,
    create_d2d_bitmap_from_image_pub, draw_adaptive_dash_d2d_pub,
    draw_bitmap_high_quality_cubic_pub, draw_ellipse_stroke_styled_pub,
    draw_multi_layer_rr_shadow_pub, draw_number_badge_d2d_pub, draw_rect_stroke_styled_pub,
    make_custom_dash_style_pub, make_text_format_pub, mat_rotate_at_pub, mul_mat_pub,
    rect_i_intersects_pub, with_geometry_clip_layer_pub, with_rounded_or_rect_clip_pub,
};
use crate::native_win::{draw_image_buf_d2d, rect_f_to_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::render::bitmap_cache::{D2dBitmapCache, compute_image_buf_cache_key};
use crate::render::d2d::{SharedGraphics, rect_f, rgba, rounded_rect};

#[inline]
fn pt2f(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

/// 绘制单颗微晶控柄圆点（白衬/填色 + 轮廓环）。
#[inline]
fn draw_handle_dot(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rs: Option<&ID2D1StrokeStyle>,
    cx: f32,
    cy: f32,
    radius: f32,
    fill_c: D2D1_COLOR_F,
    ring_c: D2D1_COLOR_F,
    ring_w: f32,
) {
    let ell = D2D1_ELLIPSE {
        point: pt2f(cx, cy),
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        brush.SetColor(&fill_c);
        rt.FillEllipse(&ell, brush);
        brush.SetColor(&ring_c);
        rt.DrawEllipse(&ell, brush, ring_w, rs);
    }
}

/// 1:1 复刻 `main:MarkupEngine.cpp:2002-2043` 顶部棒棒糖旋转柄（支持自动下翻与 260° 循环弧图标，D-05）。
pub(crate) fn draw_rotate_lollipop_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    local_box: t3k_graphics::RectI,
    rotation_deg: f32,
    dpi_scale: f32,
    canvas_height: i32,
    accent: D2D1_COLOR_F,
) {
    if local_box.width() < 4 || local_box.height() < 4 {
        return;
    }
    let dpi = dpi_scale.clamp(1.0, 5.0);
    let sqrt_dpi = dpi.sqrt();
    let rh = compute_rotate_handle_geometry(local_box, rotation_deg, dpi, canvas_height);
    let rs = gfx.get_or_create_round_stroke_style();
    let knob_r = (8.0 * sqrt_dpi).max(7.5);
    let p_stem = pt2f(rh.stem_start_world.0, rh.stem_start_world.1);
    let p_knob = pt2f(rh.knob_center_world.0, rh.knob_center_world.1);

    unsafe {
        // 1. 细连杆：纯白防消失外衬 + 主题蓝细杆
        brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.94));
        rt.DrawLine(p_stem, p_knob, brush, 3.0 * sqrt_dpi, rs.as_ref());
        brush.SetColor(&accent);
        rt.DrawLine(p_stem, p_knob, brush, 1.3 * sqrt_dpi, rs.as_ref());

        // 2. 微晶圆钮底座：柔暗晕 + 纯白瓷面 + 精工蓝边框
        let halo_ell = D2D1_ELLIPSE {
            point: p_knob,
            radiusX: knob_r + 1.1 * sqrt_dpi,
            radiusY: knob_r + 1.1 * sqrt_dpi,
        };
        brush.SetColor(&rgba(0.06, 0.09, 0.16, 0.24));
        rt.DrawEllipse(&halo_ell, brush, 1.2 * sqrt_dpi, rs.as_ref());
        let knob_ell = D2D1_ELLIPSE {
            point: p_knob,
            radiusX: knob_r,
            radiusY: knob_r,
        };
        brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.98));
        rt.FillEllipse(&knob_ell, brush);
        brush.SetColor(&accent);
        rt.DrawEllipse(&knob_ell, brush, 1.35 * sqrt_dpi, rs.as_ref());
    }

    // 3. 圆钮内部 255° 循环弧线 + 精致顺时针箭尖（随旋转角同向微转）
    let icon_r = (knob_r * 0.48).max(3.2);
    let start_deg = -130.0 + rotation_deg;
    let end_deg = 125.0 + rotation_deg;
    const ARC_SEGS: usize = 14;
    if let Ok(path) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
        && let Ok(sink) = unsafe { path.Open() }
    {
        let a0 = start_deg.to_radians();
        unsafe {
            sink.BeginFigure(
                pt2f(p_knob.x + icon_r * a0.cos(), p_knob.y + icon_r * a0.sin()),
                D2D1_FIGURE_BEGIN_HOLLOW,
            );
            for i in 1..=ARC_SEGS {
                let t = i as f32 / ARC_SEGS as f32;
                let a = (start_deg + (end_deg - start_deg) * t).to_radians();
                sink.AddLine(pt2f(p_knob.x + icon_r * a.cos(), p_knob.y + icon_r * a.sin()));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                brush.SetColor(&accent);
                rt.DrawGeometry(&path, brush, (1.25 * sqrt_dpi).max(1.1), rs.as_ref());
            }
        }
    }
    let tip_rad = end_deg.to_radians();
    let tip_x = p_knob.x + icon_r * tip_rad.cos();
    let tip_y = p_knob.y + icon_r * tip_rad.sin();
    let tx = -tip_rad.sin();
    let ty = tip_rad.cos();
    let nx = -ty;
    let ny = tx;
    let w_len = (icon_r * 0.65).max(2.4);
    let w_spread = (icon_r * 0.50).max(1.8);
    let tip = pt2f(tip_x, tip_y);
    let w1 = pt2f(tip_x - tx * w_len + nx * w_spread, tip_y - ty * w_len + ny * w_spread);
    let w2 = pt2f(tip_x - tx * w_len - nx * w_spread, tip_y - ty * w_len - ny * w_spread);
    unsafe {
        brush.SetColor(&accent);
        rt.DrawLine(tip, w1, brush, (1.25 * sqrt_dpi).max(1.1), rs.as_ref());
        rt.DrawLine(tip, w2, brush, (1.25 * sqrt_dpi).max(1.1), rs.as_ref());
    }
}

/// 绘制文本框顶边左翼微晶拖移抓手胶囊（选中态与内联编辑态共享，D-13）。
pub(crate) fn draw_text_move_grip_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    local_box: t3k_graphics::RectI,
    dpi_scale: f32,
) {
    let Some(grip) = compute_text_move_grip_rect(local_box, dpi_scale) else {
        return;
    };
    let dpi = dpi_scale.clamp(1.0, 5.0);
    let gr = rect_f(grip.left as f32, grip.top as f32, grip.right as f32, grip.bottom as f32);
    let rad = (gr.bottom - gr.top) * 0.5;
    let accent = rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.96);
    let rs = gfx.get_or_create_round_stroke_style();
    unsafe {
        // 柔和底衬 + 瓷白胶囊 + 主题蓝描边
        brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.16));
        rt.FillRoundedRectangle(
            &rounded_rect(rect_f(gr.left, gr.top + 1.0 * dpi, gr.right, gr.bottom + 1.0 * dpi), rad),
            brush,
        );
        brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.96));
        rt.FillRoundedRectangle(&rounded_rect(gr, rad), brush);
        brush.SetColor(&accent);
        rt.DrawRoundedRectangle(&rounded_rect(gr, rad), brush, 1.15 * dpi.sqrt(), rs.as_ref());

        // 3 颗精致水平抓手圆点
        let cy = (gr.top + gr.bottom) * 0.5;
        let cx = (gr.left + gr.right) * 0.5;
        let step = 4.6 * dpi;
        let dot_r = (1.15 * dpi).max(1.0);
        for offset in [-step, 0.0, step] {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt2f(cx + offset, cy),
                    radiusX: dot_r,
                    radiusY: dot_r,
                },
                brush,
            );
        }
    }
}

/// 绘制贴合椭圆/圆形的虚线环 + 4 象限控制柄（零外切矩形框，D-02 / D-03）。
fn draw_ellipse_selection_handles_d2d(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    local_box: t3k_graphics::RectI,
    dpi_scale: f32,
    accent: D2D1_COLOR_F,
    white: D2D1_COLOR_F,
    dash: Option<&ID2D1StrokeStyle>,
    rs: Option<&ID2D1StrokeStyle>,
) {
    let l = local_box.left as f32;
    let t = local_box.top as f32;
    let r = local_box.right as f32;
    let b = local_box.bottom as f32;
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let rx = ((r - l) * 0.5).max(1.0);
    let ry = ((b - t) * 0.5).max(1.0);
    let sqrt_dpi = dpi_scale.clamp(1.0, 5.0).sqrt();
    let ell = D2D1_ELLIPSE {
        point: pt2f(cx, cy),
        radiusX: rx,
        radiusY: ry,
    };
    unsafe {
        // 白衬防深色背景隐身 + 主题蓝虚线环
        brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.85));
        rt.DrawEllipse(&ell, brush, 2.4 * sqrt_dpi, dash);
        brush.SetColor(&accent);
        rt.DrawEllipse(&ell, brush, 1.35 * sqrt_dpi, dash);
    }
    let hr = (4.5 * sqrt_dpi).max(4.2);
    for (hx, hy) in [(cx, t), (r, cy), (cx, b), (l, cy)] {
        draw_handle_dot(rt, brush, rs, hx, hy, hr, white, accent, 1.5 * sqrt_dpi);
    }
}

/// 形态贴合选中覆盖层渲染总入口（D-02, D-03, D-05, D-10, D-11, D-12, D-13, D-15）。
pub(crate) fn draw_selection_overlay_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    canvas_height: i32,
) {
    let accent = rgba(59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.96);
    let green = rgba(16.0 / 255.0, 185.0 / 255.0, 129.0 / 255.0, 0.96);
    let focus_cyan = rgba(6.0 / 255.0, 182.0 / 255.0, 212.0 / 255.0, 0.98);
    let white = rgba(1.0, 1.0, 1.0, 0.98);
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let sqrt_dpi = eff_dpi.sqrt();
    let dash = make_custom_dash_style_pub(gfx, &[4.0, 3.0]);
    let rs = gfx.get_or_create_round_stroke_style();
    let handle_r = (4.5 * sqrt_dpi).max(4.2);

    // 1. 自由路径类图元（Pen / 自由 Highlight / 自由 Mosaic·Blur·Inpaint）：
    //    彻底消灭大矩形蓝框与 8 向手柄！仅绘沿真实笔迹的「白衬蓝芯虚线 + 起止 2 颗轻锚点」（D-02）
    if is_freehand_path_element(elem) {
        if !elem.pen_points.is_empty() {
            let raw: Vec<(f32, f32)> = elem
                .pen_points
                .iter()
                .map(|p| (p.x as f32, p.y as f32))
                .collect();
            let pts = if elem.tool == MarkupTool::Pen
                && needs_catmull_rom_smoothing(&elem.pen_points, elem.smooth_curve)
            {
                generate_catmull_rom_spline(&raw, 4)
            } else {
                raw
            };
            if pts.len() >= 2
                && let Some(geo) = build_polygon_geometry_pub(gfx, &pts, false)
            {
                unsafe {
                    brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.88));
                    rt.DrawGeometry(&geo, brush, 2.5 * sqrt_dpi, dash.as_ref());
                    brush.SetColor(&accent);
                    rt.DrawGeometry(&geo, brush, 1.35 * sqrt_dpi, dash.as_ref());
                }
            }
            let anchor_r = (3.8 * sqrt_dpi).max(3.5);
            let first = pts[0];
            draw_handle_dot(rt, brush, rs.as_ref(), first.0, first.1, anchor_r, white, accent, 1.4 * sqrt_dpi);
            if let Some(&last) = pts.last()
                && (last.0 - first.0).hypot(last.1 - first.1) > anchor_r * 2.2
            {
                draw_handle_dot(rt, brush, rs.as_ref(), last.0, last.1, anchor_r, white, accent, 1.4 * sqrt_dpi);
            }
        }
        return;
    }

    // 1b. 智能划词荧光笔 (`text_spans` 非空)：沿各文本行绘轻柔贴身微框，无外切大矩形
    if elem.tool == MarkupTool::Highlight && !elem.text_spans.is_empty() {
        unsafe {
            for s in &elem.text_spans {
                let rc = rect_f(
                    s.left as f32 - 2.0,
                    s.top as f32 - 2.0,
                    s.right as f32 + 2.0,
                    s.bottom as f32 + 2.0,
                );
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.85));
                rt.DrawRoundedRectangle(&rounded_rect(rc, 3.0), brush, 2.2 * sqrt_dpi, dash.as_ref());
                brush.SetColor(&accent);
                rt.DrawRoundedRectangle(&rounded_rect(rc, 3.0), brush, 1.2 * sqrt_dpi, dash.as_ref());
            }
        }
        return;
    }

    // 2. 曲面文字 (`CurvedText`)：4 颗贝塞尔控制柄 + 青灰虚切线（D-11）
    if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
        let cp = resolve_curved_text_control_points(elem);
        unsafe {
            brush.SetColor(&rgba(0.60, 0.64, 0.69, 0.78));
            rt.DrawLine(pt2f(cp[0].0, cp[0].1), pt2f(cp[1].0, cp[1].1), brush, 1.2 * sqrt_dpi, dash.as_ref());
            rt.DrawLine(pt2f(cp[3].0, cp[3].1), pt2f(cp[2].0, cp[2].1), brush, 1.2 * sqrt_dpi, dash.as_ref());
        }
        draw_handle_dot(rt, brush, rs.as_ref(), cp[0].0, cp[0].1, handle_r, white, accent, 1.6 * sqrt_dpi);
        draw_handle_dot(rt, brush, rs.as_ref(), cp[3].0, cp[3].1, handle_r, white, accent, 1.6 * sqrt_dpi);
        draw_handle_dot(rt, brush, rs.as_ref(), cp[1].0, cp[1].1, handle_r, green, white, 1.6 * sqrt_dpi);
        draw_handle_dot(rt, brush, rs.as_ref(), cp[2].0, cp[2].1, handle_r, green, white, 1.6 * sqrt_dpi);
        return;
    }

    // 3. 局部放大镜 (`MarkupTool::Magnifier`)：仅包镜面 + 青翠双层靶心圆柄（D-03 / D-16）
    if elem.tool == MarkupTool::Magnifier {
        let lens = elem.magnifier_lens_rect();
        if elem.number_shape == NumberBadgeShape::Circle {
            draw_ellipse_selection_handles_d2d(
                rt,
                brush,
                lens,
                eff_dpi,
                accent,
                white,
                dash.as_ref(),
                rs.as_ref(),
            );
        } else {
            let l = lens.left as f32;
            let t = lens.top as f32;
            let r = lens.right as f32;
            let b = lens.bottom as f32;
            let (cx, cy) = ((l + r) * 0.5, (t + b) * 0.5);
            unsafe {
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.85));
                rt.DrawRectangle(&rect_f(l, t, r, b), brush, 2.3 * sqrt_dpi, dash.as_ref());
                brush.SetColor(&accent);
                rt.DrawRectangle(&rect_f(l, t, r, b), brush, 1.35 * sqrt_dpi, dash.as_ref());
            }
            for (hx, hy) in [(l, t), (cx, t), (r, t), (r, cy), (r, b), (cx, b), (l, b), (l, cy)] {
                draw_handle_dot(rt, brush, rs.as_ref(), hx, hy, handle_r, white, accent, 1.5 * sqrt_dpi);
            }
        }
        // 绘制高辨识度青翠双层靶心圆柄（同心 -55° 一键拉出引出镜；分离态位于源中心 start_pt）
        let focus_pt = compute_magnifier_focus_handle_pt(elem, eff_dpi);
        let outer_r = (6.8 * sqrt_dpi).max(6.2);
        let inner_r = (2.4 * sqrt_dpi).max(2.0);
        draw_handle_dot(
            rt,
            brush,
            rs.as_ref(),
            focus_pt.x as f32,
            focus_pt.y as f32,
            outer_r,
            white,
            focus_cyan,
            2.0 * sqrt_dpi,
        );
        unsafe {
            brush.SetColor(&focus_cyan);
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt2f(focus_pt.x as f32, focus_pt.y as f32),
                    radiusX: inner_r,
                    radiusY: inner_r,
                },
                brush,
            );
        }
        return;
    }

    // 4. 步骤序号 (`MarkupTool::Number`)：贴合外光圈 + 右上避让单缩放柄 + 可选引出箭尖柄（绝不在圆心遮挡数字，D-15）
    if elem.tool == MarkupTool::Number {
        let (half_w, half_h) = compute_number_badge_half_extents(elem);
        let pad = 3.0 * eff_dpi;
        let cx = elem.start_pt.x as f32;
        let cy = elem.start_pt.y as f32;
        let is_capsule = elem.number_shape == NumberBadgeShape::RoundedSquare
            || (half_w - half_h).abs() > 0.5;
        let halo_r = half_h + pad;
        unsafe {
            if is_capsule {
                let hr = rect_f(cx - half_w - pad, cy - half_h - pad, cx + half_w + pad, cy + half_h + pad);
                let cr = if elem.number_shape == NumberBadgeShape::RoundedSquare {
                    halo_r * 0.38
                } else {
                    halo_r
                };
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.84));
                rt.DrawRoundedRectangle(&rounded_rect(hr, cr), brush, 2.2 * sqrt_dpi, dash.as_ref());
                brush.SetColor(&accent);
                rt.DrawRoundedRectangle(&rounded_rect(hr, cr), brush, 1.3 * sqrt_dpi, dash.as_ref());
            } else {
                let ell = D2D1_ELLIPSE {
                    point: pt2f(cx, cy),
                    radiusX: halo_r,
                    radiusY: halo_r,
                };
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.84));
                rt.DrawEllipse(&ell, brush, 2.2 * sqrt_dpi, dash.as_ref());
                brush.SetColor(&accent);
                rt.DrawEllipse(&ell, brush, 1.3 * sqrt_dpi, dash.as_ref());
            }
        }

        // 外环无遮挡单缩放控制柄（右上 45°，遇右上引出箭自动镜像左上）
        let scale_pt = compute_number_scale_handle_pt(elem);
        draw_handle_dot(
            rt,
            brush,
            rs.as_ref(),
            scale_pt.x as f32,
            scale_pt.y as f32,
            handle_r,
            white,
            accent,
            1.5 * sqrt_dpi,
        );

        if elem.has_leader_arrow {
            let ex = elem.end_pt.x as f32;
            let ey = elem.end_pt.y as f32;
            let dx = ex - cx;
            let dy = ey - cy;
            let dist = dx.hypot(dy);
            if dist > halo_r + 4.0 {
                let sx = cx + (dx / dist) * halo_r;
                let sy = cy + (dy / dist) * halo_r;
                unsafe {
                    brush.SetColor(&accent);
                    rt.DrawLine(pt2f(sx, sy), pt2f(ex, ey), brush, 1.2 * sqrt_dpi, dash.as_ref());
                }
            }
            draw_handle_dot(rt, brush, rs.as_ref(), ex, ey, handle_r, white, accent, 1.6 * sqrt_dpi);
        }
        return;
    }

    // 5. 直线 / 虚线 / 箭头 / 曲线箭头（D-10：多点折线中间顶点 + CubicRibbon 双绿柄 + SweepFade/直线/箭头中点弯曲绿柄）
    if is_endpoint_handle_tool(elem) {
        if elem.is_multi_point && elem.pen_points.len() >= 2 {
            let last_idx = elem.pen_points.len() - 1;
            for (i, pt) in elem.pen_points.iter().enumerate() {
                if i == 0 || i == last_idx {
                    draw_handle_dot(rt, brush, rs.as_ref(), pt.x as f32, pt.y as f32, handle_r, white, accent, 1.6 * sqrt_dpi);
                } else {
                    draw_handle_dot(rt, brush, rs.as_ref(), pt.x as f32, pt.y as f32, handle_r * 0.92, green, white, 1.5 * sqrt_dpi);
                }
            }
            return;
        }
        if matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
            && elem.arrow_style == ArrowStyle::CubicRibbon
        {
            let pts = resolve_cubic_ribbon_points(elem);
            unsafe {
                brush.SetColor(&rgba(0.60, 0.64, 0.69, 0.72));
                rt.DrawLine(pt2f(pts[0].0, pts[0].1), pt2f(pts[1].0, pts[1].1), brush, 1.1 * sqrt_dpi, dash.as_ref());
                rt.DrawLine(pt2f(pts[3].0, pts[3].1), pt2f(pts[2].0, pts[2].1), brush, 1.1 * sqrt_dpi, dash.as_ref());
            }
            draw_handle_dot(rt, brush, rs.as_ref(), pts[0].0, pts[0].1, handle_r, white, accent, 1.6 * sqrt_dpi);
            draw_handle_dot(rt, brush, rs.as_ref(), pts[3].0, pts[3].1, handle_r, white, accent, 1.6 * sqrt_dpi);
            draw_handle_dot(rt, brush, rs.as_ref(), pts[1].0, pts[1].1, handle_r, green, white, 1.6 * sqrt_dpi);
            draw_handle_dot(rt, brush, rs.as_ref(), pts[2].0, pts[2].1, handle_r, green, white, 1.6 * sqrt_dpi);
            return;
        }
        draw_handle_dot(rt, brush, rs.as_ref(), elem.start_pt.x as f32, elem.start_pt.y as f32, handle_r, white, accent, 1.6 * sqrt_dpi);
        draw_handle_dot(rt, brush, rs.as_ref(), elem.end_pt.x as f32, elem.end_pt.y as f32, handle_r, white, accent, 1.6 * sqrt_dpi);

        let span = ((elem.end_pt.x - elem.start_pt.x) as f32)
            .hypot((elem.end_pt.y - elem.start_pt.y) as f32);
        let is_tapered = matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
            && elem.arrow_style.is_tapered();
        let is_sweep_fade = matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
            && elem.arrow_style == ArrowStyle::SweepFade;
        if !is_tapered && (is_sweep_fade || span >= 28.0 || elem.pen_points.len() == 3) {
            let mid = compute_arrow_or_line_curve_handle(elem);
            draw_handle_dot(rt, brush, rs.as_ref(), mid.x as f32, mid.y as f32, handle_r, green, white, 1.6 * sqrt_dpi);
        }
        return;
    }

    // 6. 椭圆 / 椭圆聚光灯 与 常规盒式图元（支持旋转 + 顶部棒棒糖旋转柄 + 内角圆角柄 + 文本顶边抓手）
    let sel = element_selection_box(elem);
    let cx = (sel.left + sel.right) as f32 * 0.5;
    let cy = (sel.top + sel.bottom) as f32 * 0.5;
    let mut base_tf = Matrix3x2::default();
    unsafe { rt.GetTransform(&mut base_tf) };
    let is_rotated = elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05;
    if is_rotated {
        unsafe {
            rt.SetTransform(&mul_mat_pub(mat_rotate_at_pub(elem.rotation_deg, cx, cy), base_tf));
        }
    }

    let is_ellipse_shape =
        elem.tool == MarkupTool::Ellipse || (elem.tool == MarkupTool::Spotlight && elem.spotlight_ellipse);
    if is_ellipse_shape {
        draw_ellipse_selection_handles_d2d(
            rt,
            brush,
            sel,
            eff_dpi,
            accent,
            white,
            dash.as_ref(),
            rs.as_ref(),
        );
    } else {
        let (l, t, r, b) = (sel.left as f32, sel.top as f32, sel.right as f32, sel.bottom as f32);
        unsafe {
            brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.82));
            rt.DrawRectangle(&rect_f(l, t, r, b), brush, 2.3 * sqrt_dpi, dash.as_ref());
            brush.SetColor(&accent);
            rt.DrawRectangle(&rect_f(l, t, r, b), brush, 1.35 * sqrt_dpi, dash.as_ref());
        }
        for (hx, hy) in [(l, t), (cx, t), (r, t), (r, cy), (r, b), (cx, b), (l, b), (l, cy)] {
            draw_handle_dot(rt, brush, rs.as_ref(), hx, hy, handle_r, white, accent, 1.5 * sqrt_dpi);
        }

        // 内角圆角拖拽手柄（选中矩形/圆角矩形/矩形聚光灯，D-12）
        if elem.supports_corner_radius_handles() {
            let corner_handles = compute_corner_radius_handles(sel, elem.corner_radius, eff_dpi);
            let cr_r = (3.9 * sqrt_dpi).max(3.6);
            let dot_r = (1.35 * sqrt_dpi).max(1.2);
            for ch in corner_handles {
                draw_handle_dot(rt, brush, rs.as_ref(), ch.x, ch.y, cr_r, white, accent, 1.4 * sqrt_dpi);
                unsafe {
                    brush.SetColor(&accent);
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt2f(ch.x, ch.y),
                            radiusX: dot_r,
                            radiusY: dot_r,
                        },
                        brush,
                    );
                }
            }
        }

        // 文本框顶边微晶拖拽抓手胶囊（D-13）
        if elem.tool == MarkupTool::Text && !elem.is_curved_text {
            draw_text_move_grip_d2d(gfx, rt, brush, sel, eff_dpi);
        }
    }

    // 恢复世界变换后绘制世界坐标系顶部棒棒糖旋转柄（贴顶自动下翻，D-05）
    unsafe { rt.SetTransform(&base_tf) };
    if elem.supports_rotation() {
        draw_rotate_lollipop_d2d(gfx, rt, brush, sel, elem.rotation_deg, eff_dpi, canvas_height, accent);
    }
}

/// 绘制 1:1 物理半径「外白内黑双环空心圆笔刷光标」（供 `Eraser` 与自由涂抹态 `Mosaic`/`Blur`/`Inpaint` 实时跟随，D-09）。
pub fn draw_brush_cursor_circle_d2d(
    rt: &ID2D1RenderTarget,
    center_local: (f32, f32),
    radius_px: f32,
    dpi_scale: f32,
) {
    let r = radius_px.clamp(3.0, 260.0);
    let s = dpi_scale.clamp(1.0, 5.0).sqrt();
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.94), None) }) else {
        return;
    };
    let pt = pt2f(center_local.0, center_local.1);
    let outer = D2D1_ELLIPSE {
        point: pt,
        radiusX: r + 0.65 * s,
        radiusY: r + 0.65 * s,
    };
    let inner = D2D1_ELLIPSE {
        point: pt,
        radiusX: (r - 0.65 * s).max(1.5),
        radiusY: (r - 0.65 * s).max(1.5),
    };
    unsafe {
        br.SetColor(&rgba(1.0, 1.0, 1.0, 0.94));
        rt.DrawEllipse(&outer, &br, (1.5 * s).max(1.2), None);
        br.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.90));
        rt.DrawEllipse(&inner, &br, (1.15 * s).max(1.0), None);
    }
}

/// 绘制半透明幽灵序号跟随光标预览（1:1 对齐 `main:CaptureRenderer.cpp:350-435`，D-15）。
#[allow(clippy::too_many_arguments)]
pub fn draw_number_ghost_cursor_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    cursor_local: (f32, f32),
    dpi_scale: f32,
    prefs: &MarkupPreferences,
    next_number_value: i32,
    clip_rect_local: RectF,
) {
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else {
        return;
    };
    let mut ghost = MarkupElement::new(0, MarkupTool::Number);
    ghost.start_pt = PointI::new(cursor_local.0.round() as i32, cursor_local.1.round() as i32);
    ghost.end_pt = ghost.start_pt;
    ghost.dpi_scale = dpi_scale.clamp(1.0, 4.0);
    let base_c = prefs.current_color;
    // 对齐 C++ `kNumberGhostCursorOpacity (0.72)`，清晰呈现落笔前内环/纯点/位置/数字
    ghost.color = MarkupColor::rgba(
        base_c.r,
        base_c.g,
        base_c.b,
        ((base_c.a as f32) * t3k_capture_markup::NUMBER_GHOST_CURSOR_OPACITY).round() as u8,
    );
    ghost.thickness = prefs.current_stroke_width.clamp(1, 32) as f32;
    ghost.fill = prefs.current_fill_mode;
    ghost.number_shape = prefs.current_number_shape;
    ghost.number_format = prefs.current_number_format;
    ghost.hide_number_label = prefs.current_number_hide_label;
    ghost.number_size_scale = prefs.current_number_size_scale;
    ghost.number_value = next_number_value.max(1);
    ghost.has_leader_arrow = false;

    let clip_d2d = rect_f_to_d2d(clip_rect_local);
    unsafe {
        rt.PushAxisAlignedClip(&clip_d2d, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    draw_number_badge_d2d_pub(gfx, rt, &brush, &ghost);
    unsafe {
        rt.PopAxisAlignedClip();
    }
}

/// 绘制旋转拖拽实时角度微晶气泡（对齐 `main` 15° 吸附高亮提示，D-05）。
pub fn draw_rotation_angle_bubble_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    elem_local: &MarkupElement,
    snap: RotationSnapResult,
    dpi_scale: f32,
    canvas_height: i32,
) {
    let sel = element_selection_box(elem_local);
    let dpi = dpi_scale.clamp(1.0, 5.0);
    let rh = compute_rotate_handle_geometry(sel, elem_local.rotation_deg, dpi, canvas_height);
    let label = if (snap.angle_deg - snap.angle_deg.round()).abs() < 0.05 {
        format!("{}°", snap.angle_deg.round() as i32)
    } else {
        format!("{:.1}°", snap.angle_deg)
    };
    let font_sz = (12.0 * dpi).max(11.8);
    let i18n = OverlayI18n::global();
    let Some(fmt) = make_text_format_pub(
        gfx,
        &D2dTextFormatSpec {
            family: i18n.preferred_font_family(),
            locale: i18n.dwrite_locale(),
            font_sz,
            bold: true,
            italic: false,
            align: TextAlign::Center,
            center_para: true,
            wrap: false,
            rtl: false,
        },
    ) else {
        return;
    };
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else {
        return;
    };
    let bw = (48.0 * dpi).max(font_sz * 3.4);
    let bh = (22.0 * dpi).max(font_sz * 1.6);
    let y_off = if rh.flipped_to_bottom {
        16.0 * dpi
    } else {
        -(bh + 14.0 * dpi)
    };
    let bx = rh.knob_center_world.0 - bw * 0.5;
    let by = (rh.knob_center_world.1 + y_off).clamp(6.0, (canvas_height as f32 - bh - 6.0).max(6.0));
    let pill = rect_f(bx, by, bx + bw, by + bh);
    let bg = if snap.snapped_to_cardinal || snap.snapped_to_image_edge {
        rgba(37.0 / 255.0, 99.0 / 255.0, 235.0 / 255.0, 0.94)
    } else {
        rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.90)
    };
    let wide: Vec<u16> = label.encode_utf16().collect();
    unsafe {
        brush.SetColor(&bg);
        rt.FillRoundedRectangle(&rounded_rect(pill, bh * 0.5), &brush);
        brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.28));
        rt.DrawRoundedRectangle(&rounded_rect(pill, bh * 0.5), &brush, 1.0 * dpi.sqrt(), None);
        brush.SetColor(&rgba(1.0, 1.0, 1.0, 1.0));
        rt.DrawText(&wide, &fmt, &pill, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, Default::default());
    }
}

// ============================================================================
// 局部放大镜 GPU 离屏合成位图脏缓存与光学镜片渲染器
// ============================================================================

struct CachedMagnifierLayer1 {
    rt_raw: usize,
    sig: u64,
    bounds: RectI,
    bitmap: ID2D1Bitmap,
}

struct CachedMagnifierBgRoi {
    rt_raw: usize,
    bg_hash: u64,
    bounds: RectI,
    bitmap: ID2D1Bitmap,
}

thread_local! {
    static MAGNIFIER_LAYER1_CACHE: RefCell<Option<CachedMagnifierLayer1>> = const { RefCell::new(None) };
    static MAGNIFIER_BG_ROI_CACHE: RefCell<Option<CachedMagnifierBgRoi>> = const { RefCell::new(None) };
    static MAGNIFIER_LAYER1_REBUILD_COUNT: Cell<u64> = const { Cell::new(0) };
}

struct CachedWatermarkLogo {
    path: String,
    file_len: u64,
    modified_ns: u128,
    image: ImageBuf,
    cache_key: u64,
}

thread_local! {
    static WATERMARK_LOGO_DECODED: RefCell<Option<CachedWatermarkLogo>> = const { RefCell::new(None) };
    static WATERMARK_LOGO_GPU_CACHE: RefCell<D2dBitmapCache> =
        RefCell::new(D2dBitmapCache::new(4, 16 * 1024 * 1024));
}

fn with_cached_watermark_logo<F>(path: &str, f: F)
where
    F: FnOnce(&ImageBuf, u64),
{
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let meta = match std::fs::metadata(trimmed) {
        Ok(m) => m,
        Err(_) => return,
    };
    let file_len = meta.len();
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let mut f_opt = Some(f);
    let hit = WATERMARK_LOGO_DECODED.with(|cell| {
        let borrow = cell.borrow();
        if let Some(ref entry) = *borrow
            && entry.path == trimmed
            && entry.file_len == file_len
            && entry.modified_ns == modified_ns
        {
            if let Some(cb) = f_opt.take() {
                cb(&entry.image, entry.cache_key);
            }
            true
        } else {
            false
        }
    });
    if hit {
        return;
    }

    let Ok(bytes) = std::fs::read(trimmed) else {
        return;
    };
    let Ok(img) = t3k_capture_markup::decode_png_bytes_to_bgra(&bytes) else {
        return;
    };
    let cache_key = compute_image_buf_cache_key(&img) ^ (modified_ns as u64);
    WATERMARK_LOGO_DECODED.with(|cell| {
        *cell.borrow_mut() = Some(CachedWatermarkLogo {
            path: trimmed.to_string(),
            file_len,
            modified_ns,
            image: img,
            cache_key,
        });
        if let Some(ref entry) = *cell.borrow()
            && let Some(cb) = f_opt.take()
        {
            cb(&entry.image, entry.cache_key);
        }
    });
}

/// 冷路径/离屏渲染目标销毁前清空放大镜 Layer 1 与 Logo 水印 GPU 位图缓存。
pub(crate) fn clear_magnifier_gpu_cache() {
    MAGNIFIER_LAYER1_CACHE.with(|cell| *cell.borrow_mut() = None);
    MAGNIFIER_BG_ROI_CACHE.with(|cell| *cell.borrow_mut() = None);
    WATERMARK_LOGO_DECODED.with(|cell| *cell.borrow_mut() = None);
    WATERMARK_LOGO_GPU_CACHE.with(|cell| cell.borrow_mut().clear());
}

#[cfg(test)]
pub(crate) fn magnifier_layer1_rebuild_count() -> u64 {
    MAGNIFIER_LAYER1_REBUILD_COUNT.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_magnifier_layer1_rebuild_count() {
    MAGNIFIER_LAYER1_REBUILD_COUNT.with(|c| c.set(0));
}

fn get_or_build_bg_roi_bitmap(
    rt: &ID2D1RenderTarget,
    bg: &ImageBuf,
    bg_hash: u64,
    bounds: RectI,
) -> Option<ID2D1Bitmap> {
    let rt_raw = rt.as_raw() as usize;
    if let Some(hit) = MAGNIFIER_BG_ROI_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|c| c.rt_raw == rt_raw && c.bg_hash == bg_hash && c.bounds == bounds)
            .map(|c| c.bitmap.clone())
    }) {
        return Some(hit);
    }
    let bw = bg.width() as i32;
    let bh = bg.height() as i32;
    let clamped = RectI::new(
        bounds.left.clamp(0, bw),
        bounds.top.clamp(0, bh),
        bounds.right.clamp(0, bw),
        bounds.bottom.clamp(0, bh),
    );
    if !clamped.is_valid() {
        return None;
    }
    let sub = crop_bgra_roi(bg, clamped)?;
    let bmp = create_d2d_bitmap_from_image_pub(rt, &sub)?;
    MAGNIFIER_BG_ROI_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(CachedMagnifierBgRoi {
            rt_raw,
            bg_hash,
            bounds,
            bitmap: bmp.clone(),
        });
    });
    Some(bmp)
}

/// 获取或按需构建「底图 + 原位翻译 + 全部非放大镜标注」的 GPU 兼容离屏位图脏缓存。
///
/// 仅在非放大镜标注签名、底图或缓存选区尺寸变更时重绘 1 次；拖动放大镜源点/镜面或微调倍率时
/// 100% 命中缓存（0 重绘常规标注层、0 每帧 CPU 拷贝），严守 144Hz 性能红线。
#[allow(clippy::too_many_arguments)]
pub(crate) fn acquire_or_build_magnifier_layer1_bitmap<F>(
    rt: &ID2D1RenderTarget,
    sig: u64,
    bounds: RectI,
    frozen_bg: Option<&ImageBuf>,
    bg_hash: u64,
    translate_overlay: Option<(&ImageBuf, RectF)>,
    draw_layer1_non_magnifier: F,
) -> Option<ID2D1Bitmap>
where
    F: FnOnce(&ID2D1RenderTarget),
{
    let cw = bounds.width();
    let ch = bounds.height();
    if cw <= 0 || ch <= 0 || cw > 8192 || ch > 8192 {
        return None;
    }
    let rt_raw = rt.as_raw() as usize;
    if let Some(hit) = MAGNIFIER_LAYER1_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|c| c.rt_raw == rt_raw && c.sig == sig && c.bounds == bounds)
            .map(|c| c.bitmap.clone())
    }) {
        return Some(hit);
    }

    let pf = D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    };
    let sz_f = D2D_SIZE_F {
        width: cw as f32,
        height: ch as f32,
    };
    let sz_u = D2D_SIZE_U {
        width: cw as u32,
        height: ch as u32,
    };
    let compat = unsafe {
        rt.CreateCompatibleRenderTarget(
            Some(&sz_f),
            Some(&sz_u),
            Some(&pf),
            D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
        )
        .ok()?
    };
    let crt: ID2D1RenderTarget = compat.cast().ok()?;
    let bx0 = bounds.left as f32;
    let by0 = bounds.top as f32;

    // 预构建选区底图 GPU 缓存（仅在底图或选区变更时裁剪上传 1 次，改标注时 0 上传）
    let bg_bmp = frozen_bg.and_then(|bg| get_or_build_bg_roi_bitmap(rt, bg, bg_hash, bounds));

    unsafe {
        crt.BeginDraw();
        crt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
        if let (Some(bg), Some(bmp)) = (frozen_bg, bg_bmp.as_ref()) {
            let bw = bg.width() as i32;
            let bh = bg.height() as i32;
            let cl = bounds.left.clamp(0, bw);
            let ct = bounds.top.clamp(0, bh);
            let cr = bounds.right.clamp(0, bw);
            let cb = bounds.bottom.clamp(0, bh);
            if cr > cl && cb > ct {
                let dst = rect_f(
                    (cl - bounds.left) as f32,
                    (ct - bounds.top) as f32,
                    (cr - bounds.left) as f32,
                    (cb - bounds.top) as f32,
                );
                crt.DrawBitmap(
                    bmp,
                    Some(&dst),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                );
            }
        }
        if let Some((ov_img, ov_rc)) = translate_overlay {
            let shifted = RectF::new(
                ov_rc.left - bx0,
                ov_rc.top - by0,
                ov_rc.right - bx0,
                ov_rc.bottom - by0,
            );
            draw_image_buf_d2d(&crt, ov_img, shifted, 1.0);
        }
        let shift_tf = Matrix3x2 {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            m31: -bx0,
            m32: -by0,
        };
        crt.SetTransform(&shift_tf);
        draw_layer1_non_magnifier(&crt);
        crt.SetTransform(&Matrix3x2::identity());
        if crt.EndDraw(None, None).is_err() {
            return None;
        }
    }

    let bmp = unsafe { compat.GetBitmap().ok()? };
    MAGNIFIER_LAYER1_REBUILD_COUNT.with(|c| c.set(c.get().saturating_add(1)));
    MAGNIFIER_LAYER1_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(CachedMagnifierLayer1 {
            rt_raw,
            sig,
            bounds,
            bitmap: bmp.clone(),
        });
    });
    Some(bmp)
}

/// 绘制局部放大镜（Layer 2 光学镜片层）：
/// - 优先纯 GPU 采样 `gpu_source`（包含底图 + 原位翻译 + 滤镜 + 聚光灯 + 全部非放大镜常规标注），
///   使用硬件 `D2D1_EXTEND_MODE_CLAMP`（真 `BORDER_REPLICATE`）+ `HIGH_QUALITY_CUBIC` 零层直绘；
/// - 倍率角标严格复用 `compute_magnifier_badge_layout` SSOT 定位，100% 避让选中态底部 `Bottom` 白色圆柄。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_magnifier_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
    gpu_source: Option<(&ID2D1Bitmap, RectI)>,
    frozen_bg: Option<&ImageBuf>,
    prior_patches: &[(RectI, u64, ImageBuf)],
) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let sqrt_s = eff_dpi.sqrt();
    let mag_scale = elem
        .magnifier_scale
        .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
    let (rxi, ryi) = elem.effective_magnifier_radii_px();
    let (rx, ry) = (rxi as f32, ryi as f32);
    let (src_cx, src_cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let dst_c = elem.magnifier_lens_center();
    let (dst_cx, dst_cy) = (dst_c.x as f32, dst_c.y as f32);
    let is_square = elem.number_shape == NumberBadgeShape::RoundedSquare;
    let sq_corner = (rx.min(ry) * 0.28).clamp(8.0 * eff_dpi, 32.0 * eff_dpi);
    let lens_rect = rect_f(dst_cx - rx, dst_cy - ry, dst_cx + rx, dst_cy + ry);
    let rs = gfx.get_or_create_round_stroke_style();

    let rim_lum = (0.299 * elem.color.r as f32
        + 0.587 * elem.color.g as f32
        + 0.114 * elem.color.b as f32)
        / 255.0;
    let rim_col = rgba(
        elem.color.r as f32 / 255.0,
        elem.color.g as f32 / 255.0,
        elem.color.b as f32 / 255.0,
        0.98,
    );
    let dark_halo = rgba(0.03, 0.05, 0.09, 0.46);
    let inner_rim = if rim_lum > 0.72 {
        rgba(0.06, 0.09, 0.16, 0.35)
    } else {
        rgba(1.0, 1.0, 1.0, 0.62)
    };
    let jewel_core = if rim_lum > 0.72 {
        rgba(0.12, 0.16, 0.23, 0.94)
    } else {
        rgba(1.0, 1.0, 1.0, 0.96)
    };

    let draw_jewel = |pt: (f32, f32), jr: f32| unsafe {
        brush.SetColor(&dark_halo);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt2f(pt.0, pt.1 + 0.5 * sqrt_s),
                radiusX: jr + 1.1 * sqrt_s,
                radiusY: jr + 1.1 * sqrt_s,
            },
            brush,
        );
        brush.SetColor(&rim_col);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt2f(pt.0, pt.1),
                radiusX: jr,
                radiusY: jr,
            },
            brush,
        );
        brush.SetColor(&jewel_core);
        let cr = (jr * 0.44).max(1.0);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt2f(pt.0, pt.1),
                radiusX: cr,
                radiusY: cr,
            },
            brush,
        );
    };

    // 1. 先画引出线 + 源取景框 + 微十字（由 SSOT preview_bridge 规划，外轮廓止步不穿心）
    let callout_plan = build_magnifier_callout_plan(elem);
    if let Some(ref p) = callout_plan {
        if p.draw_src_aperture {
            let s_rect = rect_f(
                p.src_cx - p.src_rx,
                p.src_cy - p.src_ry,
                p.src_cx + p.src_rx,
                p.src_cy + p.src_ry,
            );
            let style = if p.src_dashed {
                LineStyle::Dashed
            } else {
                LineStyle::Solid
            };
            for (col, sw) in [(dark_halo, 2.5 * sqrt_s), (rim_col, 1.35 * sqrt_s)] {
                unsafe { brush.SetColor(&col) };
                if p.is_square {
                    draw_rect_stroke_styled_pub(gfx, rt, s_rect, p.src_corner, style, brush, sw);
                } else {
                    draw_ellipse_stroke_styled_pub(
                        gfx, rt, p.src_cx, p.src_cy, p.src_rx, p.src_ry, style, brush, sw,
                    );
                }
            }
            unsafe {
                for (col, sw) in [(dark_halo, 2.1 * sqrt_s), (rim_col, 1.15 * sqrt_s)] {
                    brush.SetColor(&col);
                    rt.DrawLine(
                        pt2f(p.src_cx - p.cross_arm, p.src_cy),
                        pt2f(p.src_cx + p.cross_arm, p.src_cy),
                        brush,
                        sw,
                        rs.as_ref(),
                    );
                    rt.DrawLine(
                        pt2f(p.src_cx, p.src_cy - p.cross_arm),
                        pt2f(p.src_cx, p.src_cy + p.cross_arm),
                        brush,
                        sw,
                        rs.as_ref(),
                    );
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
            let dash = solve_open_adaptive_dash(
                &[a, b],
                (1.35 * sqrt_s).max(1.35),
                LineStyle::Dashed,
                0.0,
                0.0,
                true,
                true,
            );
            if let Ok(bb) = brush.cast::<ID2D1Brush>() {
                unsafe { brush.SetColor(&dark_halo) };
                draw_adaptive_dash_d2d_pub(gfx, rt, &dash, &bb, 2.5 * sqrt_s);
                unsafe { brush.SetColor(&rim_col) };
                draw_adaptive_dash_d2d_pub(gfx, rt, &dash, &bb, 1.35 * sqrt_s);
            }
        }
        if let Some(ref poly) = p.pointer_arrow_poly
            && let Some(geo) = build_polygon_geometry_pub(gfx, poly, true)
        {
            unsafe {
                brush.SetColor(&dark_halo);
                rt.DrawGeometry(&geo, brush, 1.6 * sqrt_s, rs.as_ref());
                brush.SetColor(&rim_col);
                rt.FillGeometry(&geo, brush, None);
            }
        }
        if let Some((pt, jr)) = p.src_jewel {
            draw_jewel(pt, jr);
        }
    }

    // 2. 五层漫射柔影
    unsafe {
        for &(dy, ex, a) in &[
            (1.2f32, 1.0f32, 0.20f32),
            (3.0, 3.2, 0.14),
            (5.6, 6.4, 0.09),
            (8.8, 10.5, 0.05),
            (12.0, 15.0, 0.025),
        ] {
            brush.SetColor(&rgba(0.02, 0.04, 0.08, a));
            let (dx_s, dy_s) = (ex * sqrt_s, dy * sqrt_s);
            if is_square {
                let sr = rect_f(
                    dst_cx - rx - dx_s,
                    dst_cy - ry - dx_s + dy_s,
                    dst_cx + rx + dx_s,
                    dst_cy + ry + dx_s + dy_s,
                );
                rt.FillRoundedRectangle(&rounded_rect(sr, sq_corner + dx_s), brush);
            } else {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt2f(dst_cx, dst_cy + dy_s),
                        radiusX: rx + dx_s,
                        radiusY: ry + dx_s,
                    },
                    brush,
                );
            }
        }
    }

    // 3. 光学镜面放大绘制：优先纯 GPU BitmapBrush (CLAMP = 硬件 BORDER_REPLICATE + HIGH_QUALITY_CUBIC)
    let mut drew_gpu_lens = false;
    if let Some((src_bmp, src_bounds)) = gpu_source {
        let bx0 = src_bounds.left as f32;
        let by0 = src_bounds.top as f32;
        let brush_tf = Matrix3x2 {
            m11: mag_scale,
            m12: 0.0,
            m21: 0.0,
            m22: mag_scale,
            m31: dst_cx - (src_cx - bx0) * mag_scale,
            m32: dst_cy - (src_cy - by0) * mag_scale,
        };
        let brush_props = D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform: brush_tf,
        };
        let fill_with_brush = |b: &ID2D1Brush| unsafe {
            if is_square {
                rt.FillRoundedRectangle(&rounded_rect(lens_rect, sq_corner), b);
            } else {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt2f(dst_cx, dst_cy),
                        radiusX: rx,
                        radiusY: ry,
                    },
                    b,
                );
            }
        };
        if let Ok(dc) = rt.cast::<ID2D1DeviceContext>() {
            let props1 = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            };
            if let Ok(bb1) = unsafe { dc.CreateBitmapBrush(src_bmp, Some(&props1), Some(&brush_props)) }
                && let Ok(as_brush) = bb1.cast::<ID2D1Brush>()
            {
                fill_with_brush(&as_brush);
                drew_gpu_lens = true;
            }
        }
        if !drew_gpu_lens {
            let props = D2D1_BITMAP_BRUSH_PROPERTIES {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            };
            if let Ok(bb) = unsafe { rt.CreateBitmapBrush(src_bmp, Some(&props), Some(&brush_props)) }
                && let Ok(as_brush) = bb.cast::<ID2D1Brush>()
            {
                fill_with_brush(&as_brush);
                drew_gpu_lens = true;
            }
        }
    }

    // 兜底路径（仅在离屏 GPU 缓存不可用时使用 CPU 局部裁剪采样）
    if !drew_gpu_lens {
        let clip_geo: Option<ID2D1Geometry> = unsafe {
            if is_square {
                gfx.d2d_factory
                    .CreateRoundedRectangleGeometry(&rounded_rect(lens_rect, sq_corner))
                    .ok()
                    .and_then(|g| g.cast().ok())
            } else {
                gfx.d2d_factory
                    .CreateEllipseGeometry(&D2D1_ELLIPSE {
                        point: pt2f(dst_cx, dst_cy),
                        radiusX: rx,
                        radiusY: ry,
                    })
                    .ok()
                    .and_then(|g| g.cast().ok())
            }
        };
        if let Some(cg) = clip_geo {
            with_geometry_clip_layer_pub(rt, lens_rect, cg, || {
                if let Some(bg) = frozen_bg {
                    let (hw, hh) = (rx / mag_scale, ry / mag_scale);
                    let (x0, y0) = (
                        (src_cx - hw).floor() as i32 - 2,
                        (src_cy - hh).floor() as i32 - 2,
                    );
                    let (x1, y1) = (
                        (src_cx + hw).ceil() as i32 + 2,
                        (src_cy + hh).ceil() as i32 + 2,
                    );
                    if let Some(mut sub) = crop_bgra_border_replicate(
                        bg,
                        x0,
                        y0,
                        (x1 - x0).max(1) as u32,
                        (y1 - y0).max(1) as u32,
                    ) {
                        let sub_roi =
                            RectI::new(x0, y0, x0 + sub.width() as i32, y0 + sub.height() as i32);
                        for (pr, _, pimg) in prior_patches {
                            if rect_i_intersects_pub(sub_roi, *pr) {
                                blit_patch_overlap_into_roi_pub(&mut sub, sub_roi, *pr, pimg);
                            }
                        }
                        if let Some(bmp) = create_d2d_bitmap_from_image_pub(rt, &sub) {
                            let sub_src = rect_f(
                                (src_cx - hw) - x0 as f32,
                                (src_cy - hh) - y0 as f32,
                                (src_cx + hw) - x0 as f32,
                                (src_cy + hh) - y0 as f32,
                            );
                            draw_bitmap_high_quality_cubic_pub(
                                rt,
                                &bmp,
                                lens_rect,
                                Some(sub_src),
                                1.0,
                            );
                        }
                    }
                }
            });
        }
    }

    // 镜内顶部蓝宝石玻璃高光短线
    let rim_w = ((1.55 + elem.thickness * 0.34) * sqrt_s).clamp(2.2, 4.8 * sqrt_s);
    if rx.min(ry) >= 24.0 {
        let glare_y = dst_cy - ry + rim_w * 0.75 + 2.8 * sqrt_s;
        let half_span = if is_square {
            (rx - sq_corner * 0.95).max(4.0)
        } else {
            let dy_n = (glare_y - dst_cy) / ry.max(1.0);
            let chord = (1.0 - dy_n * dy_n).max(0.0).sqrt() * rx;
            (chord * 0.78).min(rx * 0.55)
        };
        if half_span > 3.0 {
            unsafe {
                brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.24));
                rt.DrawLine(
                    pt2f(dst_cx - half_span, glare_y),
                    pt2f(dst_cx + half_span, glare_y),
                    brush,
                    1.4 * sqrt_s,
                    rs.as_ref(),
                );
            }
        }
    }

    // 正在拖拽拉放大镜实时预览 (`id == u64::MAX`)：仅在镜面中心叠加极克制双层细十字准星（松手落盘后消失，不污染导出）
    if elem.id == u64::MAX {
        let arm = (7.0 * sqrt_s).min(rx.min(ry) * 0.28).max(4.5 * sqrt_s);
        let gap = 1.8 * sqrt_s;
        let segs = [
            (pt2f(dst_cx - arm, dst_cy), pt2f(dst_cx - gap, dst_cy)),
            (pt2f(dst_cx + gap, dst_cy), pt2f(dst_cx + arm, dst_cy)),
            (pt2f(dst_cx, dst_cy - arm), pt2f(dst_cx, dst_cy - gap)),
            (pt2f(dst_cx, dst_cy + gap), pt2f(dst_cx, dst_cy + arm)),
        ];
        unsafe {
            brush.SetColor(&dark_halo);
            for &(a, b) in &segs {
                rt.DrawLine(a, b, brush, 2.2 * sqrt_s, rs.as_ref());
            }
            brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.88));
            for &(a, b) in &segs {
                rt.DrawLine(a, b, brush, 1.1 * sqrt_s, rs.as_ref());
            }
        }
    }

    // 4. 三明治金属镜圈 + 透镜端宝石锚点 + SSOT 避让倍率角标（严格位于镜面内部底缘上方，绝不被 Bottom 圆柄压字）
    let (in_rx, in_ry) = ((rx - rim_w * 0.52).max(4.0), (ry - rim_w * 0.52).max(4.0));
    unsafe {
        if is_square {
            let rr = rounded_rect(lens_rect, sq_corner);
            let rr_in = rounded_rect(
                rect_f(dst_cx - in_rx, dst_cy - in_ry, dst_cx + in_rx, dst_cy + in_ry),
                (sq_corner - rim_w * 0.5).max(2.0),
            );
            for (c, sw, target) in [
                (dark_halo, rim_w + 1.8 * sqrt_s, rr),
                (rim_col, rim_w, rr),
                (inner_rim, 0.95 * sqrt_s, rr_in),
            ] {
                brush.SetColor(&c);
                rt.DrawRoundedRectangle(&target, brush, sw, rs.as_ref());
            }
        } else {
            let el = D2D1_ELLIPSE {
                point: pt2f(dst_cx, dst_cy),
                radiusX: rx,
                radiusY: ry,
            };
            let el_in = D2D1_ELLIPSE {
                point: pt2f(dst_cx, dst_cy),
                radiusX: in_rx,
                radiusY: in_ry,
            };
            for (c, sw, target) in [
                (dark_halo, rim_w + 1.8 * sqrt_s, el),
                (rim_col, rim_w, el),
                (inner_rim, 0.95 * sqrt_s, el_in),
            ] {
                brush.SetColor(&c);
                rt.DrawEllipse(&target, brush, sw, rs.as_ref());
            }
        }
    }
    if let Some(ref p) = callout_plan
        && let Some((pt, jr)) = p.lens_jewel
    {
        draw_jewel(pt, jr);
    }
    if let Some(badge) = compute_magnifier_badge_layout(elem) {
        let br = rect_f(badge.left, badge.top, badge.right, badge.bottom);
        let pill_r = badge.height * 0.5;
        unsafe {
            brush.SetColor(&rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 218.0 / 255.0));
            rt.FillRoundedRectangle(&rounded_rect(br, pill_r), brush);
            brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.34));
            rt.DrawRoundedRectangle(&rounded_rect(br, pill_r), brush, 1.0 * sqrt_s, rs.as_ref());
            if let Some(fmt) = make_text_format_pub(
                gfx,
                &D2dTextFormatSpec {
                    family: "Segoe UI",
                    locale: "en-US",
                    font_sz: badge.font_size,
                    bold: true,
                    italic: false,
                    align: TextAlign::Center,
                    center_para: true,
                    wrap: false,
                    rtl: false,
                },
            ) {
                let wide: Vec<u16> = badge.label.encode_utf16().collect();
                brush.SetColor(&rgba(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 1.0));
                rt.DrawText(
                    &wide,
                    &fmt,
                    &br,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    Default::default(),
                );
            }
        }
    }
}

const BEAUTY_MAC_TITLE_BAR_H: f32 = 28.0;
const BEAUTY_THIN_PAD_MAX: u32 = 8;

#[inline]
fn infinite_d2d_rect() -> D2D_RECT_F {
    rect_f(-1.0e7, -1.0e7, 1.0e7, 1.0e7)
}

#[inline]
fn mat_translate_2d(dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: dx, m32: dy }
}

/// 纯 GPU Direct2D 外扩美化外壳实时预览实现（由 `markup_d2d::draw_beauty_shell_gpu_preview_subrect_d2d` 转发）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_beauty_shell_gpu_preview_subrect_impl<F>(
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
            let win_rc = rect_f(rect.left, rect.top - BEAUTY_MAC_TITLE_BAR_H * gs, rect.right, rect.bottom);
            let r = (options.corner_radius * gs).clamp(0.0, (win_rc.right - win_rc.left).min(win_rc.bottom - win_rc.top) * 0.5);
            draw_multi_layer_rr_shadow_pub(rt, &brush, win_rc, r, 10, 16.0 * gs, 9.0 * gs, 1.35, 0.45, 0.046, (0.03, 0.05, 0.09));
            let (edge_bgr, sampled_dark) = full_bg
                .map(|(img, roi)| sample_top_edge_bgr_and_dark_in_rect(img, roi))
                .unwrap_or(([246.0, 244.0, 242.0], false));
            let is_dark = match options.mac_theme { BeautyMacTheme::Auto => sampled_dark, BeautyMacTheme::Dark => true, BeautyMacTheme::Light => false };

            with_rounded_or_rect_clip_pub(gfx, rt, win_rc, r, infinite_d2d_rect(), || {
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
                draw_multi_layer_rr_shadow_pub(rt, &brush, rect, r, 8, 12.0 * gs, 6.5 * gs, 1.3, 0.42, 0.036, (0.04, 0.07, 0.12));
            }
            with_rounded_or_rect_clip_pub(gfx, rt, rect, r, infinite_d2d_rect(), || draw_inner_content(rt));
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
            let Some(torn_geo) = build_polygon_geometry_pub(gfx, &pts, true) else { draw_inner_content(rt); return; };
            let mut saved_tf = Matrix3x2::default();
            unsafe {
                rt.GetTransform(&mut saved_tf);
                for i in (1..=7).rev() {
                    let t = i as f32 / 7.0;
                    brush.SetColor(&rgba(0.03, 0.05, 0.09, (1.0 - t * 0.65) * 0.075));
                    rt.SetTransform(&mul_mat_pub(mat_translate_2d(0.8 * gs * t, 7.0 * gs * t * t), saved_tf));
                    rt.FillGeometry(&torn_geo, &brush, None);
                }
                rt.SetTransform(&saved_tf);
            }
            if let Ok(cg) = torn_geo.cast::<ID2D1Geometry>() {
                with_geometry_clip_layer_pub(rt, infinite_d2d_rect(), cg, || draw_inner_content(rt));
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
                with_rounded_or_rect_clip_pub(gfx, rt, rect, r, infinite_d2d_rect(), || draw_inner_content(rt));
                return;
            }
            let pad = eff_pad_px as f32 * gs;
            let thin = eff_pad_px <= BEAUTY_THIN_PAD_MAX;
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
                draw_multi_layer_rr_shadow_pub(rt, &brush, rect, r, 10, (pad * 0.72).min(22.0 * gs), (pad * 0.38).min(10.0 * gs), 1.35, 0.45, 0.046, (0.02, 0.04, 0.09));
            }
            with_rounded_or_rect_clip_pub(gfx, rt, rect, r, infinite_d2d_rect(), || draw_inner_content(rt));
            unsafe {
                let out_rr = rounded_rect(rect_f(rect.left - 0.5 * gs, rect.top - 0.5 * gs, rect.right + 0.5 * gs, rect.bottom + 0.5 * gs), r + 0.5 * gs);
                let in_rr = rounded_rect(rect_f(rect.left + 0.5 * gs, rect.top + 0.5 * gs, rect.right - 0.5 * gs, rect.bottom - 0.5 * gs), (r - 0.5 * gs).max(0.0));
                brush.SetColor(&rgba(0.0, 0.0, 0.0, if thin { 0.10 } else { 0.16 })); rt.DrawRoundedRectangle(&out_rr, &brush, 1.0 * gs, None);
                brush.SetColor(&rgba(1.0, 1.0, 1.0, if thin { 0.24 } else { 0.36 })); rt.DrawRoundedRectangle(&in_rr, &brush, 1.0 * gs, None);
            }
        }
    }
}

/// 单源水印实时预览渲染实现（由 `markup_d2d::draw_watermark_preview_d2d` 转发）。
pub(crate) fn draw_watermark_preview_impl(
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
            with_cached_watermark_logo(&config.image_path, |img, cache_key| {
                let (tw, th) = (
                    ((img.width() as f32) * scale).round().clamp(16.0, w as f32) as u32,
                    ((img.height() as f32) * scale).round().clamp(16.0, h as f32) as u32,
                );
                let b = WatermarkRenderer::compute_single_badge_bounds(w, h, tw, th, config);
                let dst = RectF::new(
                    target_rect.left + b.left as f32,
                    target_rect.top + b.top as f32,
                    target_rect.left + b.right as f32,
                    target_rect.top + b.bottom as f32,
                );
                let drawn = WATERMARK_LOGO_GPU_CACHE.with(|cache| {
                    let epoch = SharedGpuContext::global().device_generation();
                    cache
                        .borrow_mut()
                        .draw_image_cached(rt, epoch, cache_key, img, dst, 0.0, 0, opacity)
                });
                if !drawn {
                    draw_image_buf_d2d(rt, img, dst, opacity);
                }
            });
        }
        WatermarkMode::CornerText => {
            let font_sz = (14.0 * scale).clamp(11.8, 48.0);
            let Some(fmt) = make_text_format_pub(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Center, center_para: true, wrap: false, rtl: i18n.is_rtl() }) else { return };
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
            let Some(fmt) = make_text_format_pub(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Left, center_para: false, wrap: false, rtl: i18n.is_rtl() }) else { return };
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
                        rt.SetTransform(&mul_mat_pub(mat_rotate_at_pub(-24.0, x, y), old_tf));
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

/// 文字无痕替换悬停可选行高亮与实时编辑预览叠加实现（由 `markup_d2d::draw_text_replace_overlay_d2d` 转发）。
pub(crate) fn draw_text_replace_overlay_impl(
    gfx: &SharedGraphics, rt: &ID2D1RenderTarget, origin_offset: (f32, f32),
    state: &TextReplaceSessionState, caret_pos: usize, caret_visible: bool,
) {
    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else { return };
    let mut old_tf = Matrix3x2::default();
    unsafe {
        rt.GetTransform(&mut old_tf);
        if origin_offset.0.abs() > 0.01 || origin_offset.1.abs() > 0.01 {
            rt.SetTransform(&mul_mat_pub(mat_translate_2d(origin_offset.0, origin_offset.1), old_tf));
        }
    }
    let dash = make_custom_dash_style_pub(gfx, &[4.0, 3.0]);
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
        if let Some(fmt) = make_text_format_pub(gfx, &D2dTextFormatSpec { family: i18n.preferred_font_family(), locale: i18n.dwrite_locale(), font_sz, bold: false, italic: false, align: TextAlign::Left, center_para: false, wrap: false, rtl: i18n.is_rtl() }) {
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

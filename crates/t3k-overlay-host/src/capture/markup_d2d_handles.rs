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

use t3k_capture_markup::{
    ArrowStyle, MarkupColor, MarkupElement, MarkupPreferences, MarkupTool, NumberBadgeShape,
    PointI, RotationSnapResult, TextAlign, compute_arrow_or_line_curve_handle,
    compute_corner_radius_handles, compute_magnifier_focus_handle_pt,
    compute_number_badge_half_extents, compute_number_scale_handle_pt,
    compute_rotate_handle_geometry, compute_text_move_grip_rect, element_selection_box,
    generate_catmull_rom_spline, is_endpoint_handle_tool, is_freehand_path_element,
    needs_catmull_rom_smoothing, resolve_cubic_ribbon_points, resolve_curved_text_control_points,
};
use t3k_graphics::RectF;
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};

use crate::capture::markup_d2d::{
    D2dTextFormatSpec, build_polygon_geometry_pub, draw_number_badge_d2d_pub,
    make_custom_dash_style_pub, make_text_format_pub, mat_rotate_at_pub, mul_mat_pub,
};
use crate::native_win::rect_f_to_d2d;
use crate::overlay_i18n::OverlayI18n;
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
    // 半透明幽灵透明度（约 46%），确保落笔前清晰预览位置/字号/当前数字又不刺眼
    ghost.color = MarkupColor::rgba(base_c.r, base_c.g, base_c.b, ((base_c.a as f32) * 0.46).round() as u8);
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

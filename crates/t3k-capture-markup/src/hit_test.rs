//! 截图标注图元精确命中测试与 8 向控制手柄 / 端点缩放平移求解器 (`hit_test.rs`)。
//!
//! 职责：
//! 1. 按绘制逆序精准命中全部 20 种 `MarkupTool`（矩形/圆角/椭圆边框容差、线段距离、
//!    贝塞尔曲线与锥形箭头轨迹、自由画笔、荧光笔跨度、序号气泡、聚光灯、放大镜、文本框/曲面文字）；
//! 2. 兼容绕中心旋转图元的逆变换本地空间命中；
//! 3. `apply_element_drag_handle` 支持 `Body` 整体平移、两端点移动与 8 向手柄无失真缩放。

use t3k_graphics::RectI;

use crate::curved_text::{
    build_curved_path_lut, compute_curved_text_bounds, resolve_curved_text_control_points,
};
use crate::expand_canvas::SelectionHandle;
use crate::geometry::{build_line_or_curve_path, compute_anchored_rotated_resize};
use crate::rasterizer::{
    build_cubic_ribbon_arrow_mesh, build_sweep_fade_arrow_mesh, build_tapered_arrow_mesh,
    resolve_cubic_ribbon_points, resolve_sweep_fade_points,
};
use crate::types::{
    ArrowStyle, MarkupElement, MarkupTool, NumberBadgeShape, PointI, TextMarkupMode,
};

/// 标注图元命中结果（SPEC §2.2.5 跨轨道公开契约）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkupHitResult {
    pub element_id: u64,
    pub handle: SelectionHandle,
}

/// 判定该图元在选中框上是否采用「起点/终点双控制点」模式而非 8 向包围盒。
#[inline]
pub const fn is_endpoint_handle_tool(elem: &MarkupElement) -> bool {
    matches!(
        elem.tool,
        MarkupTool::Line | MarkupTool::DashedLine | MarkupTool::Arrow | MarkupTool::CurvedArrow
    )
}

/// 计算用于选中焦框与 8 向手柄展示/命中的紧凑包围盒（像素坐标）。
pub fn element_selection_box(elem: &MarkupElement) -> RectI {
    match elem.tool {
        MarkupTool::Text | MarkupTool::TextReplace => {
            let b = elem.bounding_box();
            let min_h = (elem.font_size * elem.dpi_scale.clamp(1.0, 4.0) * 1.25)
                .ceil()
                .max(20.0) as i32;
            let min_w = (elem.text.chars().count().max(1) as f32
                * (elem.font_size * 0.6)
                * elem.dpi_scale.clamp(1.0, 4.0))
            .ceil()
            .max(28.0) as i32;
            RectI::new(
                b.left,
                b.top,
                b.right.max(b.left + min_w),
                b.bottom.max(b.top + min_h),
            )
        }
        MarkupTool::CurvedText => {
            let cp = resolve_curved_text_control_points(elem);
            let lut = build_curved_path_lut(cp, 96);
            let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
            let font_sz = (elem.font_size * eff_dpi).max(12.0);
            let path_w = elem.text_box_border_width.clamp(1.5, 8.0) * eff_dpi;
            let outline_pad = if elem.text_outline {
                elem.outline_thickness.clamp(0.5, 8.0) * eff_dpi
            } else {
                0.0
            };
            compute_curved_text_bounds(&lut, font_sz, elem.curved_text_show_path, path_w, outline_pad)
        }
        _ => elem.bounding_box(),
    }
}

#[inline]
fn world_to_local(pt: PointI, cx: f32, cy: f32, rotation_deg: f32) -> (f32, f32) {
    if rotation_deg.abs() < 0.05 {
        return (pt.x as f32, pt.y as f32);
    }
    let rad = -rotation_deg.to_radians();
    let (s, c) = rad.sin_cos();
    let dx = pt.x as f32 - cx;
    let dy = pt.y as f32 - cy;
    (cx + dx * c - dy * s, cy + dx * s + dy * c)
}

#[inline]
fn dist_sq(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    dx * dx + dy * dy
}

#[inline]
fn point_to_segment_dist_sq(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        return dist_sq(p, a);
    }
    let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len_sq).clamp(0.0, 1.0);
    let proj = (a.0 + t * vx, a.1 + t * vy);
    dist_sq(p, proj)
}

fn point_in_or_near_polygon(p: (f32, f32), poly: &[(f32, f32)], tol: f32) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut min_d2 = f32::MAX;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if (a.1 > p.1) != (b.1 > p.1) {
            let denom = b.1 - a.1;
            if denom.abs() > 1e-6 {
                let x_cross = a.0 + (p.1 - a.1) * (b.0 - a.0) / denom;
                if p.0 < x_cross {
                    inside = !inside;
                }
            }
        }
        min_d2 = min_d2.min(point_to_segment_dist_sq(p, a, b));
    }
    inside || min_d2 <= tol * tol
}

fn point_to_rect_dist_sq(p: (f32, f32), r: RectI) -> f32 {
    let dx = if p.0 < r.left as f32 {
        r.left as f32 - p.0
    } else if p.0 > r.right as f32 {
        p.0 - r.right as f32
    } else {
        0.0
    };
    let dy = if p.1 < r.top as f32 {
        r.top as f32 - p.1
    } else if p.1 > r.bottom as f32 {
        p.1 - r.bottom as f32
    } else {
        0.0
    };
    dx * dx + dy * dy
}

fn hit_test_8way_handles(bbox: RectI, local_pt: (f32, f32), half_size: f32) -> Option<SelectionHandle> {
    let l = bbox.left as f32;
    let t = bbox.top as f32;
    let r = bbox.right as f32;
    let b = bbox.bottom as f32;
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;

    let corners = [
        (SelectionHandle::LeftTop, (l, t)),
        (SelectionHandle::RightTop, (r, t)),
        (SelectionHandle::RightBottom, (r, b)),
        (SelectionHandle::LeftBottom, (l, b)),
    ];
    for (handle, center) in corners {
        if (local_pt.0 - center.0).abs() <= half_size && (local_pt.1 - center.1).abs() <= half_size {
            return Some(handle);
        }
    }
    let edges = [
        (SelectionHandle::Top, (cx, t)),
        (SelectionHandle::Right, (r, cy)),
        (SelectionHandle::Bottom, (cx, b)),
        (SelectionHandle::Left, (l, cy)),
    ];
    for (handle, center) in edges {
        if (local_pt.0 - center.0).abs() <= half_size && (local_pt.1 - center.1).abs() <= half_size {
            return Some(handle);
        }
    }
    None
}

fn hit_test_box_outline_or_fill(
    p: (f32, f32),
    bbox: RectI,
    filled: bool,
    stroke_w: f32,
    tol: f32,
) -> bool {
    let eff_tol = tol + stroke_w * 0.5;
    let l = bbox.left as f32;
    let t = bbox.top as f32;
    let r = bbox.right as f32;
    let b = bbox.bottom as f32;
    let in_outer = p.0 >= l - eff_tol && p.0 <= r + eff_tol && p.1 >= t - eff_tol && p.1 <= b + eff_tol;
    if !in_outer {
        return false;
    }
    if filled {
        return true;
    }
    let w = r - l;
    let h = b - t;
    if w <= eff_tol * 2.0 || h <= eff_tol * 2.0 {
        return true;
    }
    let in_inner = p.0 > l + eff_tol && p.0 < r - eff_tol && p.1 > t + eff_tol && p.1 < b - eff_tol;
    !in_inner
}

fn hit_test_ellipse(
    p: (f32, f32),
    bbox: RectI,
    filled: bool,
    stroke_w: f32,
    tol: f32,
) -> bool {
    let cx = (bbox.left + bbox.right) as f32 * 0.5;
    let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
    let rx = (bbox.width() as f32 * 0.5).max(1.0);
    let ry = (bbox.height() as f32 * 0.5).max(1.0);
    let eff_tol = tol + stroke_w * 0.5;
    let dx = p.0 - cx;
    let dy = p.1 - cy;

    let rx_out = rx + eff_tol;
    let ry_out = ry + eff_tol;
    let norm_out = (dx * dx) / (rx_out * rx_out) + (dy * dy) / (ry_out * ry_out);
    if norm_out > 1.0 {
        return false;
    }
    if filled || rx <= eff_tol || ry <= eff_tol {
        return true;
    }
    let rx_in = (rx - eff_tol).max(0.5);
    let ry_in = (ry - eff_tol).max(0.5);
    let norm_in = (dx * dx) / (rx_in * rx_in) + (dy * dy) / (ry_in * ry_in);
    norm_in >= 1.0
}

fn hit_test_polyline_dist_sq(p: (f32, f32), pts: &[(f32, f32)], tol: f32) -> bool {
    if pts.is_empty() {
        return false;
    }
    if pts.len() == 1 {
        return dist_sq(p, pts[0]) <= tol * tol;
    }
    let tol2 = tol * tol;
    for w in pts.windows(2) {
        if point_to_segment_dist_sq(p, w[0], w[1]) <= tol2 {
            return true;
        }
    }
    false
}

/// 命中测试单个标注图元，返回命中的控制手柄或 `SelectionHandle::Body`。
pub fn hit_test_element(
    elem: &MarkupElement,
    pt: PointI,
    tolerance_px: i32,
    check_handles: bool,
) -> Option<SelectionHandle> {
    let tol = tolerance_px.max(4) as f32;
    let handle_r = tol.clamp(6.0, 18.0);
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let stroke_w = elem.thickness.max(elem.shape_border_width).max(2.0) * eff_dpi;

    let sel_box = element_selection_box(elem);
    let cx = (sel_box.left + sel_box.right) as f32 * 0.5;
    let cy = (sel_box.top + sel_box.bottom) as f32 * 0.5;
    let local_pt = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        world_to_local(pt, cx, cy, elem.rotation_deg)
    } else {
        (pt.x as f32, pt.y as f32)
    };

    // Watermark 与 Eraser 在实时画布中非可交互图元，彻底消除 Watermark 幽灵命中
    if matches!(elem.tool, MarkupTool::Watermark | MarkupTool::Eraser) {
        return None;
    }

    // 1. 端点类图元与引出式手柄优先检测
    if check_handles {
        if is_endpoint_handle_tool(elem) {
            let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
            let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
            let span = (p1.0 - p0.0).hypot(p1.1 - p0.1);
            if elem.tool == MarkupTool::CurvedArrow && elem.pen_points.len() == 3 {
                let c = elem.pen_points[1];
                if (local_pt.0 - c.x as f32).abs() <= handle_r
                    && (local_pt.1 - c.y as f32).abs() <= handle_r
                {
                    return Some(SelectionHandle::Top);
                }
            }
            if span < 8.0 {
                // 极短箭头 (< 8px) 时避免 p1 吞掉 p0 与主体中段，确保既可拖拽终点也能整体移动或拖起点
                let d0_sq = dist_sq(local_pt, p0);
                let d1_sq = dist_sq(local_pt, p1);
                let short_r_sq = (handle_r * 0.65).powi(2);
                if d1_sq <= short_r_sq && d1_sq + 1.5 < d0_sq {
                    return Some(SelectionHandle::RightBottom);
                }
                if d0_sq <= short_r_sq && d0_sq + 1.5 < d1_sq {
                    return Some(SelectionHandle::LeftTop);
                }
            } else {
                if (local_pt.0 - p1.0).abs() <= handle_r && (local_pt.1 - p1.1).abs() <= handle_r {
                    return Some(SelectionHandle::RightBottom);
                }
                if (local_pt.0 - p0.0).abs() <= handle_r && (local_pt.1 - p0.1).abs() <= handle_r {
                    return Some(SelectionHandle::LeftTop);
                }
            }
        } else if elem.tool == MarkupTool::Number && elem.has_leader_arrow {
            let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
            let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
            if (local_pt.0 - p1.0).abs() <= handle_r && (local_pt.1 - p1.1).abs() <= handle_r {
                return Some(SelectionHandle::RightBottom);
            }
            if (local_pt.0 - p0.0).abs() <= handle_r && (local_pt.1 - p0.1).abs() <= handle_r {
                return Some(SelectionHandle::LeftTop);
            }
        } else if elem.tool == MarkupTool::Magnifier {
            let src = (elem.start_pt.x as f32, elem.start_pt.y as f32);
            let lens = elem.magnifier_lens_rect();
            if elem.magnifier_callout_mode
                && (local_pt.0 - src.0).abs() <= handle_r
                && (local_pt.1 - src.1).abs() <= handle_r
            {
                return Some(SelectionHandle::LeftTop);
            }
            if let Some(h) = hit_test_8way_handles(lens, local_pt, handle_r) {
                return Some(h);
            }
        } else if let Some(h) = hit_test_8way_handles(sel_box, local_pt, handle_r) {
            return Some(h);
        }
    }

    // 2. 图元本体几何精准命中
    let hit_body = match elem.tool {
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle => {
            let border_w = if elem.shape_border_width > 0.0 {
                elem.shape_border_width * eff_dpi
            } else {
                stroke_w
            };
            hit_test_box_outline_or_fill(local_pt, sel_box, elem.fill, border_w, tol)
        }
        MarkupTool::Ellipse => {
            let border_w = if elem.shape_border_width > 0.0 {
                elem.shape_border_width * eff_dpi
            } else {
                stroke_w
            };
            hit_test_ellipse(local_pt, sel_box, elem.fill, border_w, tol)
        }
        MarkupTool::Line | MarkupTool::DashedLine => {
            let r = tol + stroke_w * 0.5;
            let pts = build_line_or_curve_path(elem);
            hit_test_polyline_dist_sq(local_pt, &pts, r)
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            let w = (elem.thickness * eff_dpi).max(2.0 * eff_dpi);
            let border_pad = elem.arrow_outline_width.clamp(0.0, 12.0) * eff_dpi;
            let body_tol = tol + border_pad;
            if elem.arrow_style == ArrowStyle::SweepFade {
                let pts = resolve_sweep_fade_points(elem);
                let mesh = build_sweep_fade_arrow_mesh(pts[0], pts[1], pts[2], w);
                if mesh.valid {
                    point_in_or_near_polygon(local_pt, &mesh.outline, body_tol)
                        || hit_test_polyline_dist_sq(local_pt, &mesh.spine, body_tol + w * 0.5)
                } else {
                    let r = body_tol + w * 0.5;
                    point_to_segment_dist_sq(local_pt, pts[0], pts[2]) <= r * r
                }
            } else if elem.arrow_style == ArrowStyle::CubicRibbon {
                let pts = resolve_cubic_ribbon_points(elem);
                let mesh = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], w);
                if mesh.valid {
                    point_in_or_near_polygon(local_pt, &mesh.outline, body_tol)
                        || hit_test_polyline_dist_sq(local_pt, &mesh.spine, body_tol + w * 0.5)
                } else {
                    let r = body_tol + w * 0.5;
                    point_to_segment_dist_sq(local_pt, pts[0], pts[3]) <= r * r
                }
            } else if elem.arrow_style.is_tapered() {
                let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
                let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
                let mesh = build_tapered_arrow_mesh(p0, p1, w);
                if mesh.valid {
                    point_in_or_near_polygon(local_pt, &mesh.vertices, body_tol + w * 0.5)
                } else {
                    let r = body_tol + w * 0.5;
                    point_to_segment_dist_sq(local_pt, p0, p1) <= r * r
                }
            } else if elem.tool == MarkupTool::CurvedArrow
                || elem.smooth_curve
                || elem.pen_points.len() >= 3
            {
                let [p0, ctrl, p2] = resolve_sweep_fade_points(elem);
                let mut samples = Vec::with_capacity(25);
                for i in 0..=24 {
                    let t = i as f32 / 24.0;
                    let u = 1.0 - t;
                    samples.push((
                        u * u * p0.0 + 2.0 * u * t * ctrl.0 + t * t * p2.0,
                        u * u * p0.1 + 2.0 * u * t * ctrl.1 + t * t * p2.1,
                    ));
                }
                let head_len = (w * 3.6).clamp(10.0, 36.0);
                let head_w = head_len * 0.58;
                let head_r = body_tol + head_w.max(w * 1.4);
                hit_test_polyline_dist_sq(local_pt, &samples, body_tol + w * 0.5)
                    || dist_sq(local_pt, p2) <= head_r * head_r
                    || (elem.arrow_style == ArrowStyle::DoubleEnded
                        && dist_sq(local_pt, p0) <= head_r * head_r)
            } else {
                let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
                let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
                let dx = p1.0 - p0.0;
                let dy = p1.1 - p0.1;
                let len = dx.hypot(dy);
                let shaft_r = body_tol + (w * 1.2).max(5.0);
                let shaft_hit = point_to_segment_dist_sq(local_pt, p0, p1) <= shaft_r * shaft_r;
                if shaft_hit || len < 1e-4 {
                    shaft_hit
                } else {
                    let (ux, uy) = (dx / len, dy / len);
                    let head_len = (w * 3.6).clamp(10.0, 36.0);
                    let head_w = head_len * 0.58;
                    let head_mid = (p1.0 - ux * head_len * 0.5, p1.1 - uy * head_len * 0.5);
                    let head_r = body_tol + (head_len * 0.55).max(head_w);
                    let end_hit = dist_sq(local_pt, head_mid) <= head_r * head_r;
                    let start_hit = elem.arrow_style == ArrowStyle::DoubleEnded && {
                        let start_mid = (p0.0 + ux * head_len * 0.5, p0.1 + uy * head_len * 0.5);
                        dist_sq(local_pt, start_mid) <= head_r * head_r
                    };
                    end_hit || start_hit
                }
            }
        }
        MarkupTool::Pen => {
            let r = tol + stroke_w * 0.5;
            if elem.pen_points.is_empty() {
                dist_sq(local_pt, (elem.start_pt.x as f32, elem.start_pt.y as f32)) <= r * r
            } else {
                let pts: Vec<(f32, f32)> = elem
                    .pen_points
                    .iter()
                    .map(|p| (p.x as f32, p.y as f32))
                    .collect();
                hit_test_polyline_dist_sq(local_pt, &pts, r)
            }
        }
        MarkupTool::Highlight => {
            if !elem.text_spans.is_empty() {
                match elem.text_markup_mode {
                    TextMarkupMode::Highlight | TextMarkupMode::RectRegion => elem
                        .text_spans
                        .iter()
                        .any(|&s| point_to_rect_dist_sq(local_pt, s) <= tol * tol),
                    TextMarkupMode::StraightUnderline | TextMarkupMode::WavyUnderline => {
                        let r = tol + elem.thickness.max(2.0) * eff_dpi * 0.5 + 3.0;
                        let r2 = r * r;
                        elem.text_spans.iter().any(|s| {
                            point_to_segment_dist_sq(
                                local_pt,
                                (s.left as f32, s.bottom as f32),
                                (s.right as f32, s.bottom as f32),
                            ) <= r2
                        })
                    }
                }
            } else if !elem.pen_points.is_empty()
                && elem.text_markup_mode != TextMarkupMode::RectRegion
            {
                let band_r = tol + (elem.thickness * eff_dpi * 3.5).max(14.0 * eff_dpi) * 0.5;
                let pts: Vec<(f32, f32)> = elem
                    .pen_points
                    .iter()
                    .map(|p| (p.x as f32, p.y as f32))
                    .collect();
                hit_test_polyline_dist_sq(local_pt, &pts, band_r)
            } else {
                let s = elem.bounding_box();
                match elem.text_markup_mode {
                    TextMarkupMode::Highlight | TextMarkupMode::RectRegion => {
                        point_to_rect_dist_sq(local_pt, s) <= tol * tol
                    }
                    TextMarkupMode::StraightUnderline | TextMarkupMode::WavyUnderline => {
                        let r = tol + elem.thickness.max(2.0) * eff_dpi * 0.5 + 3.0;
                        point_to_segment_dist_sq(
                            local_pt,
                            (s.left as f32, s.bottom as f32),
                            (s.right as f32, s.bottom as f32),
                        ) <= r * r
                    }
                }
            }
        }
        MarkupTool::Number => {
            let r = elem.effective_number_radius_px() as f32 + tol;
            let c = (elem.start_pt.x as f32, elem.start_pt.y as f32);
            let badge_hit = match elem.number_shape {
                NumberBadgeShape::Circle => dist_sq(local_pt, c) <= r * r,
                NumberBadgeShape::RoundedSquare => {
                    (local_pt.0 - c.0).abs() <= r && (local_pt.1 - c.1).abs() <= r
                }
            };
            let leader_hit = elem.has_leader_arrow
                && elem.end_pt != elem.start_pt
                && point_to_segment_dist_sq(
                    local_pt,
                    c,
                    (elem.end_pt.x as f32, elem.end_pt.y as f32),
                ) <= (tol + stroke_w * 0.5).powi(2);
            badge_hit || leader_hit
        }
        MarkupTool::Spotlight => {
            // 聚光灯暗化覆盖整张画布，点击聚焦孔内部或边框即可选中该图元
            if elem.spotlight_ellipse {
                hit_test_ellipse(local_pt, sel_box, true, stroke_w, tol)
            } else {
                point_to_rect_dist_sq(local_pt, sel_box) <= tol * tol
            }
        }
        MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint | MarkupTool::Eraser => {
            if elem.effect_freehand_mode && !elem.pen_points.is_empty() {
                let r = tol + (elem.effect_brush_width.max(4) as f32) * 0.5;
                let pts: Vec<(f32, f32)> = elem
                    .pen_points
                    .iter()
                    .map(|p| (p.x as f32, p.y as f32))
                    .collect();
                hit_test_polyline_dist_sq(local_pt, &pts, r)
            } else {
                point_to_rect_dist_sq(local_pt, sel_box) <= tol * tol
            }
        }
        MarkupTool::Text | MarkupTool::TextReplace => {
            point_to_rect_dist_sq(local_pt, sel_box) <= tol * tol
        }
        MarkupTool::Watermark => false,
        MarkupTool::CurvedText => {
            let cp = resolve_curved_text_control_points(elem);
            let lut = build_curved_path_lut(cp, 96);
            let font_sz = (elem.font_size * eff_dpi).max(12.0);
            let path_w = elem.text_box_border_width.clamp(1.5, 8.0) * eff_dpi;
            let lift = if elem.curved_text_show_path {
                font_sz * 0.56 + path_w * 0.65 + 4.0
            } else {
                0.0
            };
            let band = tol + lift + font_sz * 0.75;
            lut.distance_to_point(local_pt.0, local_pt.1) <= band
        }
        MarkupTool::Magnifier => {
            let lens = elem.magnifier_lens_rect();
            let lens_hit = if elem.number_shape == NumberBadgeShape::RoundedSquare {
                point_to_rect_dist_sq(local_pt, lens) <= tol * tol
            } else {
                hit_test_ellipse(local_pt, lens, true, stroke_w, tol)
            };
            let src_hit = elem.magnifier_callout_mode
                && dist_sq(local_pt, (elem.start_pt.x as f32, elem.start_pt.y as f32))
                    <= (16.0 + tol).powi(2);
            let callout_hit = elem.magnifier_callout_mode
                && elem.end_pt != elem.start_pt
                && point_to_segment_dist_sq(
                    local_pt,
                    (elem.start_pt.x as f32, elem.start_pt.y as f32),
                    (
                        elem.magnifier_lens_center().x as f32,
                        elem.magnifier_lens_center().y as f32,
                    ),
                ) <= (tol + 4.0).powi(2);
            lens_hit || src_hit || callout_hit
        }
    };

    if hit_body {
        Some(SelectionHandle::Body)
    } else {
        None
    }
}

/// 按绘制逆序精准命中全部标注图元（仅对 `selected_id` 对应已选中图元检测控制手柄，未选中图元仅检测本体，
/// 彻底消除悬停未选中空心框角点外直接拖变形，1:1 对齐 `main`）。
pub fn hit_test_elements_with_selection(
    elements: &[MarkupElement],
    pt: PointI,
    tolerance_px: i32,
    selected_id: Option<u64>,
) -> Option<MarkupHitResult> {
    // 优先检测当前已选中图元的控制柄（防止上层其他图元遮挡选中手柄）
    if let Some(sel_id) = selected_id
        && let Some(sel) = elements.iter().find(|e| e.id == sel_id)
        && let Some(handle) = hit_test_element(sel, pt, tolerance_px, true)
        && handle != SelectionHandle::Body
    {
        return Some(MarkupHitResult {
            element_id: sel.id,
            handle,
        });
    }
    for elem in elements.iter().rev() {
        let check_handles = selected_id == Some(elem.id);
        if let Some(handle) = hit_test_element(elem, pt, tolerance_px, check_handles) {
            return Some(MarkupHitResult {
                element_id: elem.id,
                handle,
            });
        }
    }
    None
}

/// 按绘制逆序精准命中全部标注图元（SPEC §2.2.5 对外公开向后兼容契约）。
pub fn hit_test_elements(
    elements: &[MarkupElement],
    pt: PointI,
    tolerance_px: i32,
) -> Option<MarkupHitResult> {
    for elem in elements.iter().rev() {
        if let Some(handle) = hit_test_element(elem, pt, tolerance_px, true) {
            return Some(MarkupHitResult {
                element_id: elem.id,
                handle,
            });
        }
    }
    None
}

fn apply_rect_handle(rect: RectI, handle: SelectionHandle, dx: i32, dy: i32, min_dim: i32) -> RectI {
    let mut l = rect.left;
    let mut t = rect.top;
    let mut r = rect.right;
    let mut b = rect.bottom;
    match handle {
        SelectionHandle::Body => {
            return RectI::new(l + dx, t + dy, r + dx, b + dy);
        }
        SelectionHandle::Left | SelectionHandle::LeftTop | SelectionHandle::LeftBottom => {
            l = (l + dx).min(r - min_dim);
        }
        SelectionHandle::Right | SelectionHandle::RightTop | SelectionHandle::RightBottom => {
            r = (r + dx).max(l + min_dim);
        }
        _ => {}
    }
    match handle {
        SelectionHandle::Top | SelectionHandle::LeftTop | SelectionHandle::RightTop => {
            t = (t + dy).min(b - min_dim);
        }
        SelectionHandle::Bottom | SelectionHandle::LeftBottom | SelectionHandle::RightBottom => {
            b = (b + dy).max(t + min_dim);
        }
        _ => {}
    }
    RectI::new(l, t, r, b)
}

#[inline]
fn remap_coord(v: i32, old_min: i32, old_span: i32, new_min: i32, new_span: i32) -> i32 {
    if old_span <= 0 {
        return new_min;
    }
    let t = (v - old_min) as f64 / old_span as f64;
    (new_min as f64 + t * new_span as f64).round() as i32
}

/// 根据命中的手柄与增量 `(dx, dy)` 对图元应用无失真平移、端点移动或 8 向缩放（SPEC §2.2.5 契约）。
pub fn apply_element_drag_handle(
    elem: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
) -> MarkupElement {
    let mut out = elem.clone();
    if dx == 0 && dy == 0 {
        return out;
    }
    if handle == SelectionHandle::Body {
        out.translate(dx, dy);
        return out;
    }

    // 1. 直线 / 箭头 / 曲线箭头端点拖拽
    if is_endpoint_handle_tool(elem) {
        match handle {
            SelectionHandle::LeftTop | SelectionHandle::Left => {
                out.start_pt = out.start_pt.offset(dx, dy);
                if !out.pen_points.is_empty() {
                    out.pen_points[0] = out.start_pt;
                    if out.pen_points.len() == 3 {
                        out.pen_points[1] = out.pen_points[1].offset(dx / 2, dy / 2);
                    }
                }
            }
            SelectionHandle::RightBottom | SelectionHandle::Right | SelectionHandle::Bottom => {
                out.end_pt = out.end_pt.offset(dx, dy);
                if let Some(last) = out.pen_points.last_mut() {
                    *last = out.end_pt;
                }
                if out.pen_points.len() == 3 {
                    out.pen_points[1] = out.pen_points[1].offset(dx / 2, dy / 2);
                }
            }
            SelectionHandle::Top => {
                if out.pen_points.len() == 3 {
                    out.pen_points[1] = out.pen_points[1].offset(dx, dy);
                } else {
                    out.start_pt = out.start_pt.offset(dx, dy);
                }
            }
            _ => {}
        }
        return out;
    }

    // 2. 序号气泡（引出箭头拖拽 + 半径倍率缩放）
    if elem.tool == MarkupTool::Number {
        if elem.has_leader_arrow {
            match handle {
                SelectionHandle::LeftTop => {
                    out.start_pt = out.start_pt.offset(dx, dy);
                    return out;
                }
                SelectionHandle::RightBottom => {
                    out.end_pt = out.end_pt.offset(dx, dy);
                    return out;
                }
                _ => {}
            }
        }
        let sign_delta = match handle {
            SelectionHandle::Right | SelectionHandle::RightBottom => dx.max(dy),
            SelectionHandle::Bottom | SelectionHandle::LeftBottom => dy.max(-dx),
            SelectionHandle::Left | SelectionHandle::LeftTop => (-dx).max(-dy),
            SelectionHandle::Top | SelectionHandle::RightTop => (-dy).max(dx),
            SelectionHandle::Body => 0,
        };
        let cur_scale = if out.number_size_scale > 0.0 {
            out.number_size_scale
        } else {
            out.effective_number_radius_px() as f32 / (16.0 * out.dpi_scale.clamp(1.0, 4.0))
        };
        out.number_size_scale = (cur_scale + sign_delta as f32 / 24.0).clamp(0.20, 3.00);
        return out;
    }

    // 3. 局部放大镜（`LeftTop` 在引出模式下移动采样源中心；其余手柄调整镜面半径）
    if elem.tool == MarkupTool::Magnifier {
        if elem.magnifier_callout_mode && handle == SelectionHandle::LeftTop {
            out.start_pt = out.start_pt.offset(dx, dy);
            return out;
        }
        let d_rx = match handle {
            SelectionHandle::Right | SelectionHandle::RightTop | SelectionHandle::RightBottom => dx,
            SelectionHandle::Left | SelectionHandle::LeftTop | SelectionHandle::LeftBottom => -dx,
            _ => 0,
        };
        let d_ry = match handle {
            SelectionHandle::Bottom | SelectionHandle::LeftBottom | SelectionHandle::RightBottom => {
                dy
            }
            SelectionHandle::Top | SelectionHandle::LeftTop | SelectionHandle::RightTop => -dy,
            _ => 0,
        };
        if out.magnifier_radius_y > 0 {
            out.magnifier_radius = (out.magnifier_radius + d_rx).clamp(20, 240);
            out.magnifier_radius_y = (out.magnifier_radius_y + d_ry).clamp(20, 240);
        } else {
            let delta = if d_rx.abs() >= d_ry.abs() { d_rx } else { d_ry };
            out.magnifier_radius = (out.magnifier_radius + delta).clamp(20, 240);
        }
        return out;
    }

    // 4. 通用包围盒 8 向手柄无失真缩放（旋转图元走对侧锚点 0px 漂移算法，非旋转走常规仿射映射）
    let orig = element_selection_box(elem);
    let next = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        compute_anchored_rotated_resize(orig, elem.rotation_deg, dx, dy, handle, 4, 4)
    } else {
        apply_rect_handle(orig, handle, dx, dy, 4)
    };
    let ow = orig.width().max(1);
    let oh = orig.height().max(1);
    let nw = next.width().max(1);
    let nh = next.height().max(1);

    let map_pt = |p: PointI| -> PointI {
        PointI::new(
            remap_coord(p.x, orig.left, ow, next.left, nw),
            remap_coord(p.y, orig.top, oh, next.top, nh),
        )
    };

    if !out.pen_points.is_empty() {
        for p in &mut out.pen_points {
            *p = map_pt(*p);
        }
        out.start_pt = map_pt(out.start_pt);
        out.end_pt = map_pt(out.end_pt);
    } else if !out.text_spans.is_empty() {
        for r in &mut out.text_spans {
            let l = remap_coord(r.left, orig.left, ow, next.left, nw);
            let t = remap_coord(r.top, orig.top, oh, next.top, nh);
            let ri = remap_coord(r.right, orig.left, ow, next.left, nw);
            let b = remap_coord(r.bottom, orig.top, oh, next.top, nh);
            *r = RectI::new(l.min(ri), t.min(b), ri.max(l + 1), b.max(t + 1));
        }
        out.start_pt = PointI::new(next.left, next.top);
        out.end_pt = PointI::new(next.right, next.bottom);
    } else {
        let start_x_is_left = elem.start_pt.x <= elem.end_pt.x;
        let start_y_is_top = elem.start_pt.y <= elem.end_pt.y;
        out.start_pt = PointI::new(
            if start_x_is_left { next.left } else { next.right },
            if start_y_is_top { next.top } else { next.bottom },
        );
        out.end_pt = PointI::new(
            if start_x_is_left { next.right } else { next.left },
            if start_y_is_top { next.bottom } else { next.top },
        );
    }

    if !out.replace_char_boxes.is_empty() {
        for r in &mut out.replace_char_boxes {
            let l = remap_coord(r.left, orig.left, ow, next.left, nw);
            let t = remap_coord(r.top, orig.top, oh, next.top, nh);
            let ri = remap_coord(r.right, orig.left, ow, next.left, nw);
            let b = remap_coord(r.bottom, orig.top, oh, next.top, nh);
            *r = RectI::new(l.min(ri), t.min(b), ri.max(l + 1), b.max(t + 1));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_respects_reverse_draw_order_and_hollow_vs_filled_shapes() {
        let mut rect = MarkupElement::new(1, MarkupTool::Rectangle);
        rect.start_pt = PointI::new(20, 20);
        rect.end_pt = PointI::new(120, 100);
        rect.fill = false;
        rect.thickness = 4.0;

        // 空心矩形：中心点不命中，边框非手柄处命中 Body，上边中点命中 Top，左上角命中 LeftTop
        assert_eq!(
            hit_test_elements(&[rect.clone()], PointI::new(70, 60), 5),
            None
        );
        assert_eq!(
            hit_test_elements(&[rect.clone()], PointI::new(45, 20), 5),
            Some(MarkupHitResult {
                element_id: 1,
                handle: SelectionHandle::Body
            })
        );
        assert_eq!(
            hit_test_elements(&[rect.clone()], PointI::new(70, 20), 5),
            Some(MarkupHitResult {
                element_id: 1,
                handle: SelectionHandle::Top
            })
        );
        assert_eq!(
            hit_test_elements(&[rect.clone()], PointI::new(21, 21), 6),
            Some(MarkupHitResult {
                element_id: 1,
                handle: SelectionHandle::LeftTop
            })
        );

        // 顶层重叠实心椭圆优先命中
        let mut ell = MarkupElement::new(2, MarkupTool::Ellipse);
        ell.start_pt = PointI::new(40, 15);
        ell.end_pt = PointI::new(100, 75);
        ell.fill = true;
        let hit = hit_test_elements(&[rect, ell], PointI::new(58, 20), 5).unwrap();
        assert_eq!(hit.element_id, 2);
        assert_eq!(hit.handle, SelectionHandle::Body);
    }

    #[test]
    fn hit_test_covers_arrows_pen_number_spotlight_magnifier_and_curved_text() {
        let mut arrow = MarkupElement::new(10, MarkupTool::Arrow);
        arrow.start_pt = PointI::new(10, 10);
        arrow.end_pt = PointI::new(110, 10);
        arrow.arrow_style = ArrowStyle::SolidTapered;
        assert_eq!(
            hit_test_elements(&[arrow.clone()], PointI::new(60, 11), 6).map(|h| h.element_id),
            Some(10)
        );
        assert_eq!(
            hit_test_elements(&[arrow], PointI::new(110, 10), 6).map(|h| h.handle),
            Some(SelectionHandle::RightBottom)
        );

        let mut curved = MarkupElement::new(11, MarkupTool::CurvedArrow);
        curved.start_pt = PointI::new(20, 100);
        curved.end_pt = PointI::new(160, 100);
        curved.arrow_style = ArrowStyle::SweepFade;
        let [_, ctrl, _] = resolve_sweep_fade_points(&curved);
        let mid_y = ((20.0 + ctrl.1 * 2.0 + 100.0) * 0.25 + 30.0) as i32;
        assert!(hit_test_elements(&[curved], PointI::new(90, mid_y), 14).is_some());

        let mut pen = MarkupElement::new(12, MarkupTool::Pen);
        pen.pen_points = vec![
            PointI::new(10, 200),
            PointI::new(60, 220),
            PointI::new(120, 200),
        ];
        assert_eq!(
            hit_test_elements(&[pen], PointI::new(60, 220), 5).map(|h| h.element_id),
            Some(12)
        );

        let mut num = MarkupElement::new(13, MarkupTool::Number);
        num.start_pt = PointI::new(200, 200);
        num.number_value = 3;
        assert_eq!(
            hit_test_elements(&[num], PointI::new(203, 202), 5).map(|h| h.element_id),
            Some(13)
        );

        let mut spot = MarkupElement::new(14, MarkupTool::Spotlight);
        spot.start_pt = PointI::new(300, 50);
        spot.end_pt = PointI::new(420, 140);
        assert_eq!(
            hit_test_elements(&[spot.clone()], PointI::new(350, 90), 5).map(|h| h.element_id),
            Some(14)
        );
        assert_eq!(
            hit_test_elements(&[spot], PointI::new(10, 10), 5),
            None
        );

        let mut mag = MarkupElement::new(15, MarkupTool::Magnifier);
        mag.start_pt = PointI::new(100, 300);
        mag.end_pt = PointI::new(220, 300);
        mag.magnifier_radius = 40;
        assert_eq!(
            hit_test_elements(&[mag], PointI::new(230, 300), 5).map(|h| h.element_id),
            Some(15)
        );

        let mut ctext = MarkupElement::new(16, MarkupTool::CurvedText);
        ctext.start_pt = PointI::new(40, 400);
        ctext.end_pt = PointI::new(200, 400);
        ctext.text = "CURVE".to_string();
        assert_eq!(
            hit_test_elements(&[ctext], PointI::new(120, 372), 10).map(|h| h.element_id),
            Some(16)
        );
    }

    #[test]
    fn apply_element_drag_handle_preserves_shape_integrity_on_translate_and_resize() {
        let mut rect = MarkupElement::new(1, MarkupTool::Rectangle);
        rect.start_pt = PointI::new(50, 60);
        rect.end_pt = PointI::new(150, 140);

        let moved = apply_element_drag_handle(&rect, SelectionHandle::Body, 15, -10);
        assert_eq!(moved.start_pt, PointI::new(65, 50));
        assert_eq!(moved.end_pt, PointI::new(165, 130));

        let resized_rb = apply_element_drag_handle(&rect, SelectionHandle::RightBottom, 30, 20);
        assert_eq!(resized_rb.start_pt, PointI::new(50, 60));
        assert_eq!(resized_rb.end_pt, PointI::new(180, 160));

        // 反向极小拖拽夹紧最小尺寸 >= 4px，绝不退化成零或翻转
        let clamped = apply_element_drag_handle(&rect, SelectionHandle::LeftTop, 500, 500);
        assert_eq!(clamped.bounding_box().width(), 4);
        assert_eq!(clamped.bounding_box().height(), 4);

        // 箭头端点拖动
        let mut arrow = MarkupElement::new(2, MarkupTool::Arrow);
        arrow.start_pt = PointI::new(10, 10);
        arrow.end_pt = PointI::new(100, 50);
        let moved_tip = apply_element_drag_handle(&arrow, SelectionHandle::RightBottom, 20, -10);
        assert_eq!(moved_tip.start_pt, PointI::new(10, 10));
        assert_eq!(moved_tip.end_pt, PointI::new(120, 40));

        // 画笔整体仿射缩放
        let mut pen = MarkupElement::new(3, MarkupTool::Pen);
        pen.pen_points = vec![PointI::new(100, 100), PointI::new(200, 200)];
        let scaled_pen = apply_element_drag_handle(&pen, SelectionHandle::Right, 100, 0);
        assert!(scaled_pen.pen_points[1].x > 200);
    }

    #[test]
    fn hit_test_covers_all_8_arrow_styles_and_endpoints() {
        let all_styles = [
            ArrowStyle::Standard,
            ArrowStyle::Thin,
            ArrowStyle::Tech,
            ArrowStyle::DoubleEnded,
            ArrowStyle::SweepFade,
            ArrowStyle::CubicRibbon,
            ArrowStyle::HollowTapered,
            ArrowStyle::SolidTapered,
        ];
        for (idx, style) in all_styles.into_iter().enumerate() {
            let mut arrow = MarkupElement::new(100 + idx as u64, MarkupTool::Arrow);
            arrow.arrow_style = style;
            arrow.start_pt = PointI::new(40, 120);
            arrow.end_pt = PointI::new(220, 120);
            arrow.thickness = 4.0;
            arrow.dpi_scale = 1.25;

            // 1) 起点与终点手柄必须精确命中
            let hit_start = hit_test_elements(std::slice::from_ref(&arrow), PointI::new(42, 121), 10)
                .unwrap_or_else(|| panic!("start handle missed for {style:?}"));
            assert_eq!(hit_start.handle, SelectionHandle::LeftTop, "style={style:?}");

            let hit_end = hit_test_elements(std::slice::from_ref(&arrow), PointI::new(218, 119), 10)
                .unwrap_or_else(|| panic!("end handle missed for {style:?}"));
            assert_eq!(hit_end.handle, SelectionHandle::RightBottom, "style={style:?}");

            // 2) 矢身中心点（对曲线矢身采样中点）必须命中 Body
            let body_pt = match style {
                ArrowStyle::SweepFade => {
                    let pts = resolve_sweep_fade_points(&arrow);
                    PointI::new(
                        (0.25 * pts[0].0 + 0.5 * pts[1].0 + 0.25 * pts[2].0).round() as i32,
                        (0.25 * pts[0].1 + 0.5 * pts[1].1 + 0.25 * pts[2].1).round() as i32,
                    )
                }
                ArrowStyle::CubicRibbon => {
                    let pts = resolve_cubic_ribbon_points(&arrow);
                    let m = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], 5.0);
                    let mid = m.spine[m.spine.len() / 2];
                    PointI::new(mid.0.round() as i32, mid.1.round() as i32)
                }
                _ => PointI::new(130, 120),
            };
            let hit_body = hit_test_elements(std::slice::from_ref(&arrow), body_pt, 10)
                .unwrap_or_else(|| panic!("body missed for {style:?} at {body_pt:?}"));
            assert_eq!(hit_body.handle, SelectionHandle::Body, "style={style:?}");

            // 3) 远离区域不能误命中
            assert_eq!(
                hit_test_elements(std::slice::from_ref(&arrow), PointI::new(130, 300), 10),
                None,
                "far point must miss for {style:?}"
            );

            // 4) 拖动 Body 与 RightBottom 必须正确更新起终点
            let moved = apply_element_drag_handle(&arrow, SelectionHandle::Body, 15, -10);
            assert_eq!(moved.start_pt, PointI::new(55, 110));
            assert_eq!(moved.end_pt, PointI::new(235, 110));
            let stretched = apply_element_drag_handle(&arrow, SelectionHandle::RightBottom, 20, 30);
            assert_eq!(stretched.start_pt, PointI::new(40, 120));
            assert_eq!(stretched.end_pt, PointI::new(240, 150));
        }
    }

    #[test]
    fn short_arrows_4_to_34px_all_8_styles_never_panic_and_preserve_body_vs_endpoint_priority() {
        let all_styles = [
            ArrowStyle::Standard,
            ArrowStyle::Thin,
            ArrowStyle::Tech,
            ArrowStyle::DoubleEnded,
            ArrowStyle::SweepFade,
            ArrowStyle::CubicRibbon,
            ArrowStyle::HollowTapered,
            ArrowStyle::SolidTapered,
        ];
        for len in [4, 6, 8, 12, 18, 26, 33, 34] {
            for (idx, style) in all_styles.into_iter().enumerate() {
                let mut arrow = MarkupElement::new(200 + idx as u64, MarkupTool::Arrow);
                arrow.arrow_style = style;
                arrow.start_pt = PointI::new(100, 100);
                arrow.end_pt = PointI::new(100 + len, 100);
                arrow.thickness = 4.0;
                arrow.dpi_scale = 1.5;

                // 确保 SweepFade / CubicRibbon 等在 4..34px 短弦长下不发生 clamp panic 且能命中
                let mid = PointI::new(100 + len / 2, 100);
                let hit = hit_test_elements(std::slice::from_ref(&arrow), mid, 8);
                assert!(hit.is_some(), "short arrow len={len} style={style:?} should hit at midpoint");
                if len < 8 {
                    // < 8px 极短箭头点击中点应优先命中 Body（允许整体拖拽），点击远端外侧命中 RightBottom，起点外侧命中 LeftTop
                    assert_eq!(hit.unwrap().handle, SelectionHandle::Body, "len={len} style={style:?}");
                    let tip_hit = hit_test_elements(
                        std::slice::from_ref(&arrow),
                        PointI::new(100 + len + 4, 100),
                        8,
                    )
                    .expect("tip hit");
                    assert_eq!(tip_hit.handle, SelectionHandle::RightBottom);
                    let start_hit = hit_test_elements(
                        std::slice::from_ref(&arrow),
                        PointI::new(96, 100),
                        8,
                    )
                    .expect("start hit");
                    assert_eq!(start_hit.handle, SelectionHandle::LeftTop);
                }
            }
        }
    }
}

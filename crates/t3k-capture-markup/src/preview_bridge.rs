//! CPU/GPU 共享的标注与美壳预览几何/像素桥接层 (`preview_bridge.rs`)。
//!
//! 统一收口 10 种端点端帽几何、放大镜 4 样式引出规划、撕裂边缘闭合轮廓采样、
//! 滤镜 ROI 计算/裁剪/回填/哈希与 `BORDER_REPLICATE` 采样，消除 `markup_d2d.rs`
//! 与 `t3k-capture-markup` 之间的重复实现并保持绝对 SSOT。

use std::f32::consts::PI;

use t3k_graphics::{ImageBuf, PixelFormat, RectI};

use crate::beauty_shell::{
    BEAUTY_TORN_BOTTOM, BEAUTY_TORN_LEFT, BEAUTY_TORN_RIGHT, BEAUTY_TORN_TOP,
    BeautyTornGeometrySpec, evaluate_beauty_torn_depth,
};
use crate::constants::{MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_SCALE};
use crate::geometry::compute_loupe_boundary_distance;
use crate::inpaint::compute_inpaint_context_padding;
use crate::types::{
    LineCapStyle, MagnifierCalloutStyle, MarkupColor, MarkupElement, MarkupTool, NumberBadgeShape,
};

/// 10 种直线/箭头端点端帽的渲染无关几何指令（供 D2D 与 Skia 共享）。
#[derive(Debug, Clone)]
pub enum LineCapGeometry {
    FilledPoly(Vec<(f32, f32)>),
    StrokedPoly {
        pts: Vec<(f32, f32)>,
        closed: bool,
        width: f32,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
        filled: bool,
        stroke_w: f32,
    },
}

/// 生成 10 种端帽的精确几何指令（1:1 对齐 `main:CaptureRendererMarkup.cpp`）。
pub fn build_line_cap_geometry(
    tip: (f32, f32),
    dir: (f32, f32),
    cap: LineCapStyle,
    thickness: f32,
    max_head_len: f32,
) -> Option<LineCapGeometry> {
    if cap == LineCapStyle::None {
        return None;
    }
    let len = dir.0.hypot(dir.1);
    if len < 1e-4 {
        return None;
    }
    let (ux, uy) = (dir.0 / len, dir.1 / len);
    let (nx, ny) = (-uy, ux);
    let t = thickness.max(1.0);
    let mut head_len = (t * 3.5).max(12.0);
    if max_head_len > 4.0 && head_len > max_head_len {
        head_len = max_head_len;
    }
    let outline_w = (t * 0.85).max(1.2);

    match cap {
        LineCapStyle::None => None,
        LineCapStyle::OpenArrow => {
            let wing = PI / 6.0;
            let a = uy.atan2(ux);
            let p1 = (tip.0 - head_len * (a - wing).cos(), tip.1 - head_len * (a - wing).sin());
            let p2 = (tip.0 - head_len * (a + wing).cos(), tip.1 - head_len * (a + wing).sin());
            Some(LineCapGeometry::StrokedPoly {
                pts: vec![p1, tip, p2],
                closed: false,
                width: t,
            })
        }
        LineCapStyle::SolidTriangle | LineCapStyle::HollowTriangle => {
            let hollow = cap == LineCapStyle::HollowTriangle;
            let mut tri_len = if hollow { (t * 4.0).max(16.0) } else { head_len };
            if max_head_len > 4.0 && tri_len > max_head_len {
                tri_len = max_head_len;
            }
            let hw = tri_len * if hollow { 0.54 } else { 0.45 };
            let base = (tip.0 - ux * tri_len, tip.1 - uy * tri_len);
            let pts = vec![
                tip,
                (base.0 + nx * hw, base.1 + ny * hw),
                (base.0 - nx * hw, base.1 - ny * hw),
            ];
            if hollow {
                Some(LineCapGeometry::StrokedPoly { pts, closed: true, width: outline_w })
            } else {
                Some(LineCapGeometry::FilledPoly(pts))
            }
        }
        LineCapStyle::StealthArrow => {
            let hw = head_len * 0.55;
            Some(LineCapGeometry::FilledPoly(vec![
                tip,
                (tip.0 - ux * head_len + nx * hw, tip.1 - uy * head_len + ny * hw),
                (tip.0 - ux * (head_len * 0.65), tip.1 - uy * (head_len * 0.65)),
                (tip.0 - ux * head_len - nx * hw, tip.1 - uy * head_len - ny * hw),
            ]))
        }
        LineCapStyle::SolidCircle => {
            let mut r = (t * 1.45).max(4.5);
            if max_head_len > 4.0 && r * 1.6 > max_head_len {
                r = (max_head_len / 1.6).max(2.5);
            }
            Some(LineCapGeometry::Circle {
                cx: tip.0 - ux * r * 0.6,
                cy: tip.1 - uy * r * 0.6,
                r,
                filled: true,
                stroke_w: outline_w,
            })
        }
        LineCapStyle::HollowCircle => {
            let mut r = (t * 1.65).max(5.5);
            if max_head_len > 4.0 && r * 2.0 > max_head_len {
                r = (max_head_len * 0.5).max(2.5);
            }
            Some(LineCapGeometry::Circle {
                cx: tip.0 - ux * r,
                cy: tip.1 - uy * r,
                r,
                filled: false,
                stroke_w: outline_w,
            })
        }
        LineCapStyle::SolidDiamond | LineCapStyle::HollowDiamond => {
            let hollow = cap == LineCapStyle::HollowDiamond;
            let mut d_len = head_len * if hollow { 1.05 } else { 0.96 };
            if max_head_len > 4.0 && d_len > max_head_len {
                d_len = max_head_len;
            }
            let hw = d_len * if hollow { 0.50 } else { 0.48 };
            let mid = (tip.0 - ux * d_len * 0.5, tip.1 - uy * d_len * 0.5);
            let back = (tip.0 - ux * d_len, tip.1 - uy * d_len);
            let pts = vec![
                tip,
                (mid.0 + nx * hw, mid.1 + ny * hw),
                back,
                (mid.0 - nx * hw, mid.1 - ny * hw),
            ];
            if hollow {
                Some(LineCapGeometry::StrokedPoly { pts, closed: true, width: outline_w })
            } else {
                Some(LineCapGeometry::FilledPoly(pts))
            }
        }
        LineCapStyle::BarStop => {
            let half = (t * 2.1).max(6.0);
            Some(LineCapGeometry::StrokedPoly {
                pts: vec![
                    (tip.0 + nx * half, tip.1 + ny * half),
                    (tip.0 - nx * half, tip.1 - ny * half),
                ],
                closed: false,
                width: t,
            })
        }
    }
}

/// 求解箭头外描边高对比自动色（浅色箭头配深石板灰，其余配纯白）。
#[inline]
pub fn resolve_arrow_outline_color(elem: &MarkupElement) -> MarkupColor {
    if !elem.arrow_outline_color.is_auto() {
        return elem.arrow_outline_color;
    }
    let lum =
        (0.299 * elem.color.r as f32 + 0.587 * elem.color.g as f32 + 0.114 * elem.color.b as f32)
            / 255.0;
    if lum > 0.78 {
        MarkupColor::rgba(30, 41, 59, 255)
    } else {
        MarkupColor::WHITE
    }
}

/// 引出实线段描述符：`((x0, y0), (x1, y1), 主线宽, 外晕线宽)`。
pub type CalloutSolidLine = ((f32, f32), (f32, f32), f32, f32);

/// 局部放大镜 4 种引出线与源取景框的完整几何规划（与 CPU 导出 100% 同源）。
#[derive(Debug, Clone)]
pub struct MagnifierCalloutPlan {
    pub draw_src_aperture: bool,
    pub src_dashed: bool,
    pub is_square: bool,
    pub src_cx: f32,
    pub src_cy: f32,
    pub src_rx: f32,
    pub src_ry: f32,
    pub src_corner: f32,
    pub cross_arm: f32,
    pub solid_lines: Vec<CalloutSolidLine>,
    pub dashed_line: Option<((f32, f32), (f32, f32))>,
    pub pointer_arrow_poly: Option<Vec<(f32, f32)>>,
    pub src_jewel: Option<((f32, f32), f32)>,
    pub lens_jewel: Option<((f32, f32), f32)>,
}

/// 生成局部放大镜引出样式几何计划（若未启用引出或同心重叠则返回 `None`）。
pub fn build_magnifier_callout_plan(elem: &MarkupElement) -> Option<MagnifierCalloutPlan> {
    let dst_c = elem.magnifier_lens_center();
    if !elem.magnifier_callout_mode || dst_c == elem.start_pt {
        return None;
    }
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let sqrt_s = eff_dpi.sqrt();
    let mag_scale = elem
        .magnifier_scale
        .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
    let (rxi, ryi) = elem.effective_magnifier_radii_px();
    let (rx, ry) = (rxi as f32, ryi as f32);
    let (src_cx, src_cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let (dst_cx, dst_cy) = (dst_c.x as f32, dst_c.y as f32);
    let (dx, dy) = (dst_cx - src_cx, dst_cy - src_cy);
    let dist = dx.hypot(dy);
    if dist <= 1.0 {
        return None;
    }
    let (ux, uy) = (dx / dist, dy / dist);
    let is_square = elem.number_shape == NumberBadgeShape::RoundedSquare;
    let sq_corner = (rx.min(ry) * 0.28).clamp(8.0 * eff_dpi, 32.0 * eff_dpi);
    let lens_edge_d = compute_loupe_boundary_distance(-ux, -uy, rx, ry, sq_corner, is_square);
    let src_rx = (rx / mag_scale).clamp(8.0 * sqrt_s, (rx * 0.66).max(10.0 * sqrt_s));
    let src_ry = (ry / mag_scale).clamp(8.0 * sqrt_s, (ry * 0.66).max(10.0 * sqrt_s));
    let src_corner = if is_square {
        (src_rx.min(src_ry) * 0.28).clamp(3.5 * sqrt_s, 14.0 * sqrt_s)
    } else {
        0.0
    };
    let src_edge_d = compute_loupe_boundary_distance(ux, uy, src_rx, src_ry, src_corner, is_square);
    let cross_arm = (src_rx.min(src_ry) * 0.24).clamp(3.0 * sqrt_s, 5.2 * sqrt_s);

    let mut plan = MagnifierCalloutPlan {
        draw_src_aperture: false,
        src_dashed: false,
        is_square,
        src_cx,
        src_cy,
        src_rx,
        src_ry,
        src_corner,
        cross_arm,
        solid_lines: Vec::new(),
        dashed_line: None,
        pointer_arrow_poly: None,
        src_jewel: None,
        lens_jewel: None,
    };

    match elem.magnifier_callout_style {
        MagnifierCalloutStyle::CenterPointer => {
            if dist > lens_edge_d + 4.0 * sqrt_s {
                let lens_anchor = (dst_cx - ux * lens_edge_d, dst_cy - uy * lens_edge_d);
                let span_len = dist - lens_edge_d;
                let (dir_x, dir_y) = (-ux, -uy);
                let (nx, ny) = (-dir_y, dir_x);
                let pin_r = 2.6 * sqrt_s;
                let tip_d = pin_r + 0.8 * sqrt_s;
                let head_len = (span_len * 0.32).clamp(7.5 * sqrt_s, 11.5 * sqrt_s);
                let head_hw = head_len * 0.43;
                let show_arrow = span_len > head_len + tip_d + 4.0 * sqrt_s;
                let shaft_end = if show_arrow {
                    (
                        src_cx - dir_x * (tip_d + head_len * 0.68),
                        src_cy - dir_y * (tip_d + head_len * 0.68),
                    )
                } else {
                    (src_cx, src_cy)
                };
                plan.solid_lines.push((lens_anchor, shaft_end, 1.85 * sqrt_s, 3.1 * sqrt_s));
                if show_arrow {
                    let tip = (src_cx - dir_x * tip_d, src_cy - dir_y * tip_d);
                    let base = (tip.0 - dir_x * head_len, tip.1 - dir_y * head_len);
                    let notch = (tip.0 - dir_x * head_len * 0.74, tip.1 - dir_y * head_len * 0.74);
                    plan.pointer_arrow_poly = Some(vec![
                        tip,
                        (base.0 + nx * head_hw, base.1 + ny * head_hw),
                        notch,
                        (base.0 - nx * head_hw, base.1 - ny * head_hw),
                    ]);
                }
                plan.src_jewel = Some(((src_cx, src_cy), pin_r));
                plan.lens_jewel = Some((lens_anchor, 2.9 * sqrt_s));
            }
        }
        MagnifierCalloutStyle::ElbowLeader => {
            plan.draw_src_aperture = true;
            if dist > lens_edge_d + src_edge_d + 4.0 * sqrt_s {
                let (sx, sy) = (if dx >= 0.0 { 1.0f32 } else { -1.0 }, if dy >= 0.0 { 1.0f32 } else { -1.0 });
                let (dux, duy) = (sx * 0.707_106_77, sy * 0.707_106_77);
                let sd = compute_loupe_boundary_distance(dux, duy, src_rx, src_ry, src_corner, is_square);
                let p_src = (src_cx + dux * sd, src_cy + duy * sd);
                let p_lens = (dst_cx - ux * lens_edge_d, dst_cy - uy * lens_edge_d);
                let step = (p_lens.0 - p_src.0).abs().min((p_lens.1 - p_src.1).abs()) * 0.65;
                let elbow = (p_src.0 + sx * step, p_src.1 + sy * step);
                plan.solid_lines.push((p_src, elbow, 1.45 * sqrt_s, 2.6 * sqrt_s));
                plan.solid_lines.push((elbow, p_lens, 1.45 * sqrt_s, 2.6 * sqrt_s));
            }
        }
        MagnifierCalloutStyle::DashedDirect => {
            plan.draw_src_aperture = true;
            plan.src_dashed = true;
            if dist > lens_edge_d + src_edge_d + 3.0 * sqrt_s {
                plan.dashed_line = Some((
                    (src_cx + ux * src_edge_d, src_cy + uy * src_edge_d),
                    (dst_cx - ux * lens_edge_d, dst_cy - uy * lens_edge_d),
                ));
            }
        }
        MagnifierCalloutStyle::TangentFrustum => {
            plan.draw_src_aperture = true;
            if dist > lens_edge_d + 2.0 * sqrt_s {
                let (nx, ny) = (-uy, ux);
                let sin_t = ((rx.min(ry) - src_rx.min(src_ry)) / dist.max(1.0)).clamp(-0.82, 0.82);
                let cos_t = (1.0 - sin_t * sin_t).max(0.05).sqrt();
                for side in [-1.0f32, 1.0f32] {
                    let (vx, vy) = (-sin_t * ux + side * cos_t * nx, -sin_t * uy + side * cos_t * ny);
                    let sd = compute_loupe_boundary_distance(vx, vy, src_rx, src_ry, src_corner, is_square);
                    let ld = compute_loupe_boundary_distance(vx, vy, rx, ry, sq_corner, is_square);
                    plan.solid_lines.push((
                        (src_cx + vx * sd, src_cy + vy * sd),
                        (dst_cx + vx * ld, dst_cy + vy * ld),
                        1.35 * sqrt_s,
                        2.5 * sqrt_s,
                    ));
                }
            }
        }
    }
    Some(plan)
}

/// 生成撕裂边缘预览闭合点集（含确定性齿廓与未撕裂直边圆角平滑采样，与 CPU 导出 100% 同源）。
pub fn build_torn_edge_contour_points(
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    spec: BeautyTornGeometrySpec,
    corner_radius_px: f32,
    geom_scale: f32,
) -> Vec<(f32, f32)> {
    if width <= 2.0 || height <= 2.0 {
        return Vec::new();
    }
    let right = left + width;
    let bottom = top + height;
    let inv_s = if geom_scale > 0.01 { 1.0 / geom_scale } else { 1.0 };
    let w_log = (width * inv_s).max(1.0);
    let h_log = (height * inv_s).max(1.0);
    let torn_t = (spec.mask & BEAUTY_TORN_TOP) != 0;
    let torn_b = (spec.mask & BEAUTY_TORN_BOTTOM) != 0;
    let torn_l = (spec.mask & BEAUTY_TORN_LEFT) != 0;
    let torn_r = (spec.mask & BEAUTY_TORN_RIGHT) != 0;

    let r_str = (corner_radius_px * geom_scale).clamp(0.0, width.min(height) * 0.35);
    let (r_lt, r_rt, r_rb, r_lb) = (
        if !torn_t && !torn_l { r_str } else { 0.0 },
        if !torn_t && !torn_r { r_str } else { 0.0 },
        if !torn_b && !torn_r { r_str } else { 0.0 },
        if !torn_b && !torn_l { r_str } else { 0.0 },
    );
    let step = (2.0 * geom_scale).max(1.5);
    let d_top = |lx: f32| if torn_t { evaluate_beauty_torn_depth(lx * inv_s, w_log, spec.amplitude, spec.pitch, 101) * geom_scale } else { 0.0 };
    let d_bot = |lx: f32| if torn_b { evaluate_beauty_torn_depth(lx * inv_s, w_log, spec.amplitude, spec.pitch, 202) * geom_scale } else { 0.0 };
    let d_left = |ly: f32| if torn_l { evaluate_beauty_torn_depth(ly * inv_s, h_log, spec.amplitude, spec.pitch, 303) * geom_scale } else { 0.0 };
    let d_right = |ly: f32| if torn_r { evaluate_beauty_torn_depth(ly * inv_s, h_log, spec.amplitude, spec.pitch, 404) * geom_scale } else { 0.0 };

    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(256);
    fn push_arc(pts: &mut Vec<(f32, f32)>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
        if r <= 0.5 {
            return;
        }
        let segs = 10usize;
        for i in 1..=segs {
            let a = a0 + (a1 - a0) * (i as f32 / segs as f32);
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }

    let start_x = if torn_l { left + d_left(0.0) } else { left + r_lt };
    let start_y = if torn_t { top + d_top(start_x - left) } else { top };
    pts.push((start_x, start_y));

    let top_end_x = if torn_r { right - d_right(0.0) } else { right - r_rt };
    if torn_t {
        let n = (((top_end_x - start_x) / step).ceil() as i32).max(2);
        for i in 1..=n {
            let x = start_x + (top_end_x - start_x) * (i as f32 / n as f32);
            pts.push((x, top + d_top(x - left)));
        }
    } else {
        pts.push((top_end_x, top));
        push_arc(&mut pts, right - r_rt, top + r_rt, r_rt, -0.5 * PI, 0.0);
    }

    let right_start_y = if torn_t { top + d_top(width) } else { top + r_rt };
    let right_end_y = if torn_b { bottom - d_bot(width) } else { bottom - r_rb };
    if torn_r {
        let n = (((right_end_y - right_start_y) / step).ceil() as i32).max(2);
        for i in 1..=n {
            let y = right_start_y + (right_end_y - right_start_y) * (i as f32 / n as f32);
            pts.push((right - d_right(y - top), y));
        }
    } else {
        pts.push((right, right_end_y));
        push_arc(&mut pts, right - r_rb, bottom - r_rb, r_rb, 0.0, 0.5 * PI);
    }

    let bot_start_x = if torn_r { right - d_right(height) } else { right - r_rb };
    let bot_end_x = if torn_l { left + d_left(height) } else { left + r_lb };
    if torn_b {
        let n = (((bot_start_x - bot_end_x) / step).ceil() as i32).max(2);
        for i in 1..=n {
            let x = bot_start_x - (bot_start_x - bot_end_x) * (i as f32 / n as f32);
            pts.push((x, bottom - d_bot(x - left)));
        }
    } else {
        pts.push((bot_end_x, bottom));
        push_arc(&mut pts, left + r_lb, bottom - r_lb, r_lb, 0.5 * PI, PI);
    }

    let left_start_y = if torn_b { bottom - d_bot(0.0) } else { bottom - r_lb };
    let left_end_y = if torn_t { top + d_top(0.0) } else { top + r_lt };
    if torn_l {
        let n = (((left_start_y - left_end_y) / step).ceil() as i32).max(2);
        for i in 1..=n {
            let y = left_start_y - (left_start_y - left_end_y) * (i as f32 / n as f32);
            pts.push((left + d_left(y - top), y));
        }
    } else {
        pts.push((left, left_end_y));
        push_arc(&mut pts, left + r_lt, top + r_lt, r_lt, PI, 1.5 * PI);
    }
    pts
}

/// 计算滤镜图元 ROI（马赛克按绝对块边界对齐防跳格；Inpaint 复用 `compute_inpaint_context_padding`）。
pub fn compute_effect_roi(elem: &MarkupElement, bw: i32, bh: i32) -> Option<RectI> {
    if bw <= 0 || bh <= 0 {
        return None;
    }
    let bbox = elem.bounding_box();
    let rot_pad = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        let diag = (bbox.width() as f32).hypot(bbox.height() as f32);
        ((diag - bbox.width().min(bbox.height()) as f32) * 0.5).ceil().max(0.0) as i32 + 4
    } else {
        0
    };
    let pad = rot_pad
        + match elem.tool {
            MarkupTool::Blur => (elem.blur_radius.clamp(1.0, 48.0) * 1.8).ceil() as i32 + 4,
            MarkupTool::Inpaint => compute_inpaint_context_padding(
                bbox.width().max(1) as u32,
                bbox.height().max(1) as u32,
                elem.inpaint_strength,
                false,
            ),
            MarkupTool::TextReplace => 18,
            MarkupTool::Mosaic => elem.mosaic_block_size.clamp(2, 64),
            _ => 6,
        };
    let mut left = (bbox.left - pad).max(0);
    let mut top = (bbox.top - pad).max(0);
    if elem.tool == MarkupTool::Mosaic {
        let blk = elem.mosaic_block_size.clamp(2, 64);
        left = (left / blk) * blk;
        top = (top / blk) * blk;
    }
    let roi = RectI::new(left, top, (bbox.right + pad).min(bw), (bbox.bottom + pad).min(bh));
    roi.is_valid().then_some(roi)
}

#[inline]
fn read_pixel_bgra_straight(fmt: PixelFormat, row: &[u8], x: usize) -> [u8; 4] {
    match fmt {
        PixelFormat::Bgra8Straight => {
            let o = x * 4;
            [row[o], row[o + 1], row[o + 2], row[o + 3]]
        }
        PixelFormat::Bgra8Premul => {
            let o = x * 4;
            let a = row[o + 3];
            if a == 255 {
                [row[o], row[o + 1], row[o + 2], 255]
            } else if a == 0 {
                [0, 0, 0, 0]
            } else {
                let half = (a as u32) / 2;
                [
                    (((row[o] as u32) * 255 + half) / (a as u32)).min(255) as u8,
                    (((row[o + 1] as u32) * 255 + half) / (a as u32)).min(255) as u8,
                    (((row[o + 2] as u32) * 255 + half) / (a as u32)).min(255) as u8,
                    a,
                ]
            }
        }
        PixelFormat::Bgr8 => {
            let o = x * 3;
            [row[o], row[o + 1], row[o + 2], 255]
        }
        PixelFormat::Gray8 => {
            let v = row[x];
            [v, v, v, 255]
        }
    }
}

/// 裁剪 `ImageBuf` 指定区域为直通 `Bgra8Straight`（零全图转换与整屏堆拷贝，仅按 ROI 逐行读取）。
pub fn crop_bgra_roi(bg: &ImageBuf, roi: RectI) -> Option<ImageBuf> {
    let w = roi.width().max(0) as u32;
    let h = roi.height().max(0) as u32;
    if w == 0 || h == 0 {
        return None;
    }
    let bw = bg.width() as i32;
    let bh = bg.height() as i32;
    if roi.left < 0 || roi.top < 0 || roi.right > bw || roi.bottom > bh {
        return None;
    }
    let mut sub = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    let fmt = bg.format();
    let row_bytes = (w as usize) * 4;
    if fmt == PixelFormat::Bgra8Straight {
        let off = (roi.left as usize) * 4;
        for y in 0..h {
            let srow = bg.row((roi.top + y as i32) as u32);
            let drow = sub.row_mut(y);
            drow.copy_from_slice(&srow[off..off + row_bytes]);
        }
    } else {
        for y in 0..h {
            let srow = bg.row((roi.top + y as i32) as u32);
            let drow = sub.row_mut(y);
            for x in 0..w as usize {
                let px = read_pixel_bgra_straight(fmt, srow, roi.left as usize + x);
                let doff = x * 4;
                drow[doff..doff + 4].copy_from_slice(&px);
            }
        }
    }
    Some(sub)
}

/// 将直通 `Bgra8Straight` 局部补丁贴回累计底图。
pub fn paste_bgra_roi(dst: &mut ImageBuf, roi: RectI, patch: &ImageBuf) {
    let w = (roi.width().max(0) as u32).min(patch.width());
    let h = (roi.height().max(0) as u32).min(patch.height());
    let row_bytes = (w as usize) * 4;
    for y in 0..h {
        let gy = (roi.top + y as i32) as u32;
        if gy >= dst.height() {
            break;
        }
        let srow = patch.row(y);
        let drow = dst.row_mut(gy);
        let off = (roi.left.max(0) as usize) * 4;
        if off + row_bytes <= drow.len() {
            drow[off..off + row_bytes].copy_from_slice(&srow[..row_bytes]);
        }
    }
}

/// 以 `BORDER_REPLICATE` 边界复制裁剪图像块（杜绝放大镜靠近屏边出现黑边或错误拉伸，零全图克隆）。
pub fn crop_bgra_border_replicate(
    bg: &ImageBuf,
    x0: i32,
    y0: i32,
    w: u32,
    h: u32,
) -> Option<ImageBuf> {
    let (bw, bh) = (bg.width() as i32, bg.height() as i32);
    if bw <= 0 || bh <= 0 || w == 0 || h == 0 {
        return None;
    }
    let fmt = bg.format();
    let mut sub = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    for y in 0..h {
        let sy = (y0 + y as i32).clamp(0, bh - 1) as u32;
        let srow = bg.row(sy);
        let drow = sub.row_mut(y);
        for x in 0..w {
            let sx = (x0 + x as i32).clamp(0, bw - 1) as usize;
            let px = read_pixel_bgra_straight(fmt, srow, sx);
            let doff = (x as usize) * 4;
            drow[doff..doff + 4].copy_from_slice(&px);
        }
    }
    Some(sub)
}

/// 计算滤镜 ROI 缓存 FNV-1a 指纹键。
pub fn hash_element_roi_key(elem: &MarkupElement, bg_hash: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ bg_hash;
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
        elem.rotation_deg.to_bits() as u64,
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
        elem.text.len() as u64,
        elem.dpi_scale.to_bits() as u64,
        elem.corner_radius.to_bits() as u64,
    ] {
        mix(&mut h, v);
    }
    if !elem.pen_points.is_empty() {
        let n = elem.pen_points.len();
        let first = elem.pen_points[0];
        let mid = elem.pen_points[n / 2];
        let last = elem.pen_points[n - 1];
        for pt in [first, mid, last] {
            mix(&mut h, pt.x as u64);
            mix(&mut h, pt.y as u64);
        }
        if n > 3 {
            let step = (n / 8).max(1);
            let mut idx = step;
            while idx < n - 1 {
                let pt = elem.pen_points[idx];
                mix(&mut h, pt.x as u64);
                mix(&mut h, pt.y as u64);
                idx += step;
            }
        }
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

/// 局部放大镜倍率胶囊微标的统一布局规格（CPU 导出 `magnifier.rs` 与 D2D 实时预览 `markup_d2d.rs` 共享 SSOT）。
///
/// 定位严格处于镜面内部底缘安全内缩区，保证与选中态正下 `Bottom` 白色缩放圆柄（圆心 `(dst_cx, dst_cy + ry)`）
/// 维持至少 `2.0 * dpi` 像素的垂直空气间隙，彻底消除 `1.5x` 徽标被圆柄压住遮字的缺陷。
#[derive(Debug, Clone, PartialEq)]
pub struct MagnifierBadgeLayout {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub label: String,
}

/// 计算局部放大镜倍率胶囊微标的精确像素坐标与文案（若未开启角标或镜面过小则返回 `None`）。
pub fn compute_magnifier_badge_layout(elem: &MarkupElement) -> Option<MagnifierBadgeLayout> {
    if !elem.magnifier_show_badge {
        return None;
    }
    let dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let sqrt_dpi = dpi.sqrt();
    let (rx, ry) = elem.effective_magnifier_radii_px();
    let rxf = rx as f32;
    let ryf = ry as f32;
    if rxf.min(ryf) < 28.0 * dpi {
        return None;
    }

    let zoom = elem
        .magnifier_scale
        .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
    let label = format!("{:.1}x", zoom);
    let font_size = (12.0 * dpi).max(11.8);
    let width = (42.0 * dpi).max(font_size * 3.15);
    let height = (19.0 * dpi).max(font_size * 1.52);

    // 金属镜圈宽与选中态正下 Bottom 白色圆柄侵入深度（handle_r = max(4.2, 4.5*sqrt_dpi)，外加描边与安全呼吸缝）
    let rim_w = ((1.55 + elem.thickness * 0.34) * sqrt_dpi).clamp(2.2, 4.8 * sqrt_dpi);
    let bottom_handle_top_inset = (4.5 * sqrt_dpi).max(4.2) + 1.5 * sqrt_dpi;
    let safe_bottom_inset = (rim_w + 5.0 * dpi).max(bottom_handle_top_inset + 3.5 * dpi);

    let dst_c = elem.magnifier_lens_center();
    let lx = dst_c.x as f32;
    let ly = dst_c.y as f32;

    // 保证胶囊底缘严格高于 Bottom 圆柄上缘，且顶缘不越过镜面上缘安全边
    let max_bottom = ly + ryf - safe_bottom_inset;
    let min_top = ly - ryf + rim_w + 3.0 * dpi;
    let top = (max_bottom - height).max(min_top);
    let bottom = top + height;
    let left = lx - width * 0.5;
    let right = lx + width * 0.5;

    Some(MagnifierBadgeLayout {
        left,
        top,
        right,
        bottom,
        width,
        height,
        font_size,
        label,
    })
}

/// 计算「非放大镜合成基底场景」的 FNV-1a 完整脏签名（供 D2D GPU 离屏缓存 O(1) 复用）。
///
/// 只要所有非 `MarkupTool::Magnifier` 标注、底图、缓存区域、聚光灯边界与可选原位翻译叠层未发生变化，
/// 拖动/缩放/调倍率任意局部放大镜时本签名保持 100% 不变，从而实现 0 重绘常规标注层。
pub fn hash_non_magnifier_scene_signature(
    elements: &[MarkupElement],
    bg_hash: u64,
    cache_bounds: RectI,
    spot_bounds_q: [i32; 4],
    overlay_hash: u64,
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ bg_hash ^ overlay_hash.rotate_left(17);
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0100_0000_01b3);
    };
    let mix_color = |h: &mut u64, c: MarkupColor| {
        mix(
            h,
            ((c.r as u64) << 24) | ((c.g as u64) << 16) | ((c.b as u64) << 8) | (c.a as u64),
        );
    };
    let mix_str = |h: &mut u64, s: &str| {
        mix(h, s.len() as u64);
        for &b in s.as_bytes() {
            mix(h, b as u64);
        }
    };

    for v in [
        cache_bounds.left as u64,
        cache_bounds.top as u64,
        cache_bounds.right as u64,
        cache_bounds.bottom as u64,
        spot_bounds_q[0] as u64,
        spot_bounds_q[1] as u64,
        spot_bounds_q[2] as u64,
        spot_bounds_q[3] as u64,
    ] {
        mix(&mut h, v);
    }

    for elem in elements {
        if elem.tool == MarkupTool::Magnifier {
            continue;
        }
        for v in [
            elem.id,
            elem.tool as u64,
            elem.start_pt.x as u64,
            elem.start_pt.y as u64,
            elem.end_pt.x as u64,
            elem.end_pt.y as u64,
            elem.rotation_deg.to_bits() as u64,
            elem.thickness.to_bits() as u64,
            elem.line_style as u64,
            elem.fill as u64,
            elem.corner_radius.to_bits() as u64,
            elem.smooth_curve as u64,
            elem.dpi_scale.to_bits() as u64,
            elem.shape_border_enabled as u64,
            elem.shape_border_width.to_bits() as u64,
            elem.arrow_style as u64,
            elem.arrow_shadow as u64,
            elem.arrow_outline_width.to_bits() as u64,
            elem.start_cap as u64,
            elem.end_cap as u64,
            elem.has_leader_arrow as u64,
            elem.is_multi_point as u64,
            elem.mosaic_block_size as u64,
            elem.blur_radius.to_bits() as u64,
            elem.inpaint_strength as u64,
            elem.effect_freehand_mode as u64,
            elem.effect_brush_width as u64,
            elem.font_size.to_bits() as u64,
            elem.font_bold as u64,
            elem.font_italic as u64,
            elem.font_underline as u64,
            elem.text_align as u64,
            elem.text_max_width.to_bits() as u64,
            elem.text_outline as u64,
            elem.outline_thickness.to_bits() as u64,
            elem.text_shadow as u64,
            elem.text_box_fill as u64,
            elem.text_box_border as u64,
            elem.text_box_border_width.to_bits() as u64,
            elem.text_box_border_style as u64,
            elem.text_box_corner_radius.to_bits() as u64,
            elem.is_curved_text as u64,
            elem.curved_text_show_path as u64,
            elem.curved_text_show_end_dots as u64,
            elem.curved_text_path_style as u64,
            elem.number_value as u64,
            elem.number_shape as u64,
            elem.number_format as u64,
            elem.hide_number_label as u64,
            elem.number_size_scale.to_bits() as u64,
            elem.spotlight_dim_alpha.to_bits() as u64,
            elem.spotlight_ellipse as u64,
            elem.spotlight_border as u64,
            elem.text_markup_mode as u64,
            elem.replace_font_class as u64,
            elem.replace_bg_mode as u64,
        ] {
            mix(&mut h, v);
        }
        mix_color(&mut h, elem.color);
        mix_color(&mut h, elem.shape_fill_color);
        mix_color(&mut h, elem.shape_border_color);
        mix_color(&mut h, elem.arrow_outline_color);
        mix_color(&mut h, elem.text_outline_color);
        mix_color(&mut h, elem.text_box_fill_color);
        mix_color(&mut h, elem.text_box_border_color);
        mix_str(&mut h, &elem.text);
        mix_str(&mut h, &elem.font_family);
        mix_str(&mut h, &elem.replace_original_text);

        mix(&mut h, elem.pen_points.len() as u64);
        for pt in &elem.pen_points {
            mix(&mut h, pt.x as u64);
            mix(&mut h, pt.y as u64);
        }
        mix(&mut h, elem.text_spans.len() as u64);
        for sp in &elem.text_spans {
            mix(&mut h, sp.left as u64);
            mix(&mut h, sp.top as u64);
            mix(&mut h, sp.right as u64);
            mix(&mut h, sp.bottom as u64);
        }
        mix(&mut h, elem.replace_char_boxes.len() as u64);
        for cb in &elem.replace_char_boxes {
            mix(&mut h, cb.left as u64);
            mix(&mut h, cb.top as u64);
            mix(&mut h, cb.right as u64);
            mix(&mut h, cb.bottom as u64);
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PointI;

    #[test]
    fn non_magnifier_signature_ignores_magnifier_edits_and_tracks_regular_markup() {
        let mut txt = MarkupElement::new(1, MarkupTool::Text);
        txt.text = "原始文字".to_string();
        txt.start_pt = PointI::new(20, 40);
        txt.end_pt = PointI::new(120, 72);

        let mut mag = MarkupElement::new(2, MarkupTool::Magnifier);
        mag.start_pt = PointI::new(50, 50);
        mag.end_pt = PointI::new(200, 120);
        mag.magnifier_scale = 1.5;

        let bounds = RectI::new(0, 0, 320, 240);
        let spot_q = [0, 0, 320, 240];
        let sig1 = hash_non_magnifier_scene_signature(&[txt.clone(), mag.clone()], 42, bounds, spot_q, 0);

        mag.start_pt = PointI::new(90, 80);
        mag.end_pt = PointI::new(240, 160);
        mag.magnifier_scale = 3.5;
        let sig2 = hash_non_magnifier_scene_signature(&[txt.clone(), mag.clone()], 42, bounds, spot_q, 0);
        assert_eq!(sig1, sig2, "仅移动/缩放放大镜时非放大镜场景签名必须保持完全不变");

        txt.text = "修改后的文字".to_string();
        let sig3 = hash_non_magnifier_scene_signature(&[txt, mag], 42, bounds, spot_q, 0);
        assert_ne!(sig1, sig3, "修改文字内容后非放大镜场景签名必须立即变化");
    }

    #[test]
    fn magnifier_badge_layout_clears_bottom_handle_for_circle_and_square() {
        for shape in [NumberBadgeShape::Circle, NumberBadgeShape::RoundedSquare] {
            for dpi in [1.0f32, 1.5, 2.0] {
                let mut mag = MarkupElement::new(7, MarkupTool::Magnifier);
                mag.start_pt = PointI::new(80, 80);
                mag.end_pt = PointI::new(220, 140);
                mag.magnifier_radius = 48;
                mag.magnifier_radius_y = 48;
                mag.magnifier_scale = 1.5;
                mag.magnifier_show_badge = true;
                mag.number_shape = shape;
                mag.dpi_scale = dpi;
                let badge = compute_magnifier_badge_layout(&mag).expect("badge visible");
                let lens = mag.magnifier_lens_rect();
                let handle_top = lens.bottom as f32 - (4.5 * dpi.sqrt()).max(4.2) - 0.75 * dpi.sqrt();
                assert!(badge.bottom <= handle_top - 1.5 * dpi);
            }
        }
    }
}

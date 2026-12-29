//! 截图标注图元精确命中测试与几何控制手柄坐标引擎 (`hit_test.rs`)。
//!
//! 职责：
//! 1. 按绘制逆序精准命中全部 20 种 `MarkupTool`；
//! 2. 自由路径类图元（`is_freehand_path_element`）彻底禁止 8 向矩形角点缩放热区，仅走真实路径/宽带 `Body` 命中（D-02）；
//! 3. 局部放大镜双端独立命中（未选中态放行 `start_pt` `14*dpi` -> `FocusSource`；引出态镜面内部 -> `LensOffset`；
//!    同心态 `-55°` 青色靶心 -> `LensOffset`，D-03 / D-16）；
//! 4. 8 类可旋转图元棒棒糖旋转柄 + 四角外圈隐形旋转环带命中 `SelectionHandle::Rotate`（D-05）；
//! 5. `CurvedText` 4 颗贝塞尔柄 (`BezierControl(0..3)`)、`CubicRibbon` 双绿柄 (`BezierControl(1|2)`)、
//!    `SweepFade`/直线/普通箭头中点弯曲绿柄 (`MidpointBend`)、折线中间顶点 (`PolylineVertex(i)`)、
//!    矩形/聚光灯内角圆角柄 (`CornerRadius`) 与文本框顶边微晶拖拽抓手 (`TextMoveBorder`)（D-10 ~ D-13）；
//! 6. 几何拖拽与采样求解器委托至 `crate::handle_drag` 并在本模块保持全量向后兼容重导出。

use t3k_graphics::RectI;

use crate::constants::{MAGNIFIER_MAX_RADIUS, MAGNIFIER_MIN_RADIUS};
use crate::curved_text::{
    build_curved_path_lut, compute_curved_text_bounds, resolve_curved_text_control_points,
};
use crate::expand_canvas::SelectionHandle;
use crate::geometry::{build_line_or_curve_path, compute_rotate_handle_geometry};
pub use crate::handle_drag::{
    ElementDragOptions, RotationSnapResult, append_freehand_sample_point, apply_corner_radius_drag,
    apply_element_drag_handle, apply_element_drag_handle_with_options, apply_element_rotation_drag,
    apply_magnifier_drag_clamped, reset_element_rotation, reset_text_box_auto_size,
    resolve_snapped_rotation_angle, toggle_element_corner_radius,
};
use crate::rasterizer::{
    build_cubic_ribbon_arrow_mesh, build_sweep_fade_arrow_mesh, build_tapered_arrow_mesh,
    resolve_cubic_ribbon_points, resolve_sweep_fade_points,
};
use crate::types::{
    ArrowStyle, MarkupElement, MarkupTool, NumberBadgeShape, PointI, TextMarkupMode,
    is_freehand_path_element,
};

/// 标注图元命中结果（SPEC §2.2.5 跨轨道公开契约）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkupHitResult {
    pub element_id: u64,
    pub handle: SelectionHandle,
}

/// 命中测试扩展上下文（可选传入画布高度供顶部旋转柄下翻计算、文本框编辑态标识等）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HitTestContext {
    /// 画布高度（`<= 0` 表示无下界限制，顶部贴边仍自动下翻旋转柄）。
    pub canvas_height: i32,
    /// 当前被测图元是否处于内联文本编辑态（开放顶边微晶抓手与外围拖移环带 `TextMoveBorder`）。
    pub is_editing_text: bool,
}

/// 矩形/圆角矩形/聚光灯内角圆角拖拽手柄坐标描述符（供渲染与命中 100% 共享 SSOT）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRadiusHandlePoint {
    pub x: f32,
    pub y: f32,
    pub in_dir_x: f32,
    pub in_dir_y: f32,
    /// `0=LT, 1=RT, 2=RB, 3=LB`
    pub corner_index: u8,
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

/// 计算序号徽章的半宽与半高 `(half_w, half_h)`（与 D2D 渲染 100% 共享 SSOT，D-15）。
pub fn compute_number_badge_half_extents(elem: &MarkupElement) -> (f32, f32) {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let base_r = (15.0 * eff_dpi * elem.effective_number_scale()).max(2.0);
    let label = if elem.hide_number_label {
        String::new()
    } else {
        elem.number_format.format_value(elem.number_value)
    };
    let char_cnt = label.chars().count();
    let half_w = if char_cnt <= 1 {
        base_r
    } else {
        (base_r + (char_cnt as f32 - 1.0) * base_r * 0.42).min(base_r * 2.6)
    };
    (half_w, base_r)
}

/// 计算序号徽章外环单缩放控制柄坐标（右上 45°，遇右上引出箭头自动镜像左上，绝不在圆心遮挡数字，D-15）。
pub fn compute_number_scale_handle_pt(elem: &MarkupElement) -> PointI {
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let (half_w, half_h) = compute_number_badge_half_extents(elem);
    let pad = 3.0 * eff_dpi;
    let sign_x: f32 = if elem.has_leader_arrow {
        let adx = (elem.end_pt.x - elem.start_pt.x) as f32;
        let ady = (elem.end_pt.y - elem.start_pt.y) as f32;
        if adx > 0.0 && ady < 0.0 { -1.0 } else { 1.0 }
    } else {
        1.0
    };
    if elem.number_shape == NumberBadgeShape::RoundedSquare || (half_w - half_h).abs() > 0.5 {
        return PointI::new(
            (elem.start_pt.x as f32 + sign_x * (half_w + pad - 1.0)).round() as i32,
            (elem.start_pt.y as f32 - (half_h + pad - 1.0)).round() as i32,
        );
    }
    let halo_r = half_h + pad;
    let diag = std::f32::consts::FRAC_1_SQRT_2;
    PointI::new(
        (elem.start_pt.x as f32 + sign_x * halo_r * diag).round() as i32,
        (elem.start_pt.y as f32 - halo_r * diag).round() as i32,
    )
}

/// 计算局部放大镜青翠双层靶心手柄坐标（1:1 移植 `main:MarkupEngineEffects.cpp:2308-2320`，D-03）。
///
/// - 分离引出态 (`is_magnifier_offset_callout() == true`)：位于被放大源中心 `start_pt`；
/// - 同心原位态：位于镜面右上弧线 `-55°` 处，主动错开 `T` (`-90°`) 与 `RT` (`-45°`) 手柄，
///   拖拽该靶心即自动切入引出模式将大镜面 `end_pt` 拉离原位。
pub fn compute_magnifier_focus_handle_pt(elem: &MarkupElement, dpi: f32) -> PointI {
    if elem.is_magnifier_offset_callout() {
        return elem.start_pt;
    }
    let lc = elem.magnifier_lens_center();
    let eff_dpi = if dpi > 0.0 {
        dpi.clamp(1.0, 4.0)
    } else {
        elem.dpi_scale.clamp(1.0, 4.0)
    };
    let rx = ((elem
        .magnifier_radius
        .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS) as f32)
        * eff_dpi)
        .round()
        .clamp(20.0, 500.0);
    let ry = if elem.magnifier_radius_y > 0 {
        ((elem
            .magnifier_radius_y
            .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS) as f32)
            * eff_dpi)
            .round()
            .clamp(20.0, 500.0)
    } else {
        rx
    };
    let angle = (-55.0_f32).to_radians();
    PointI::new(
        (lc.x as f32 + rx * angle.cos()).round() as i32,
        (lc.y as f32 + ry * angle.sin()).round() as i32,
    )
}

/// 计算直线/普通箭头/`SweepFade` 曲线箭头的中点弯曲绿柄坐标（与 D2D 渲染 100% 共享 SSOT，D-10）。
pub fn compute_arrow_or_line_curve_handle(elem: &MarkupElement) -> PointI {
    if matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
        && elem.arrow_style == ArrowStyle::SweepFade
    {
        let [p0, c, p2] = resolve_sweep_fade_points(elem);
        return PointI::new(
            (0.25 * p0.0 + 0.5 * c.0 + 0.25 * p2.0).round() as i32,
            (0.25 * p0.1 + 0.5 * c.1 + 0.25 * p2.1).round() as i32,
        );
    }
    if elem.pen_points.len() == 3 && !elem.is_multi_point {
        let p0 = elem.start_pt;
        let c = elem.pen_points[1];
        let p2 = elem.end_pt;
        return PointI::new(
            (0.25 * p0.x as f32 + 0.5 * c.x as f32 + 0.25 * p2.x as f32).round() as i32,
            (0.25 * p0.y as f32 + 0.5 * c.y as f32 + 0.25 * p2.y as f32).round() as i32,
        );
    }
    if elem.smooth_curve || elem.tool == MarkupTool::CurvedArrow {
        let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
        let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
        let dx = p1.0 - p0.0;
        let dy = p1.1 - p0.1;
        let dist = dx.hypot(dy);
        if dist >= 6.0 {
            let mut nx = -dy / dist;
            let mut ny = dx / dist;
            if ny > 0.0 {
                nx = -nx;
                ny = -ny;
            }
            let arch = (dist * 0.18).clamp(8.0, 48.0);
            return PointI::new(
                ((p0.0 + p1.0) * 0.5 + nx * arch).round() as i32,
                ((p0.1 + p1.1) * 0.5 + ny * arch).round() as i32,
            );
        }
    }
    PointI::new(
        (elem.start_pt.x + elem.end_pt.x) / 2,
        (elem.start_pt.y + elem.end_pt.y) / 2,
    )
}

/// 判定矩形/聚光灯包围盒尺寸是否满足展示内角圆角手柄的最小阈值（1:1 对齐 `main:CornerRadiusHelper`）。
#[inline]
pub fn can_show_corner_radius_handles(width: f32, height: f32, dpi_scale: f32) -> bool {
    let s = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let threshold = 40.0 * s;
    width >= threshold && height >= threshold
}

/// 计算矩形/聚光灯局部坐标系下的 4 颗内角圆角拖拽手柄坐标（供渲染与命中共享 SSOT，D-12）。
pub fn compute_corner_radius_handles(
    local_box: RectI,
    actual_radius_px: f32,
    dpi_scale: f32,
) -> Vec<CornerRadiusHandlePoint> {
    let w = local_box.width() as f32;
    let h = local_box.height() as f32;
    if !can_show_corner_radius_handles(w, h, dpi_scale) {
        return Vec::new();
    }
    let s = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let min_dim = w.min(h);
    let max_offset = min_dim * 0.40;
    let min_offset = 16.0 * s;
    let base_offset = (22.0 * s).max(actual_radius_px.max(0.0) + 8.0 * s);
    let offset = if max_offset < min_offset {
        max_offset.max(1.0)
    } else {
        base_offset.clamp(min_offset, max_offset)
    };
    let l = local_box.left as f32;
    let t = local_box.top as f32;
    let r = local_box.right as f32;
    let b = local_box.bottom as f32;
    const DIAG: f32 = std::f32::consts::FRAC_1_SQRT_2;
    vec![
        CornerRadiusHandlePoint {
            x: l + offset,
            y: t + offset,
            in_dir_x: DIAG,
            in_dir_y: DIAG,
            corner_index: 0,
        },
        CornerRadiusHandlePoint {
            x: r - offset,
            y: t + offset,
            in_dir_x: -DIAG,
            in_dir_y: DIAG,
            corner_index: 1,
        },
        CornerRadiusHandlePoint {
            x: r - offset,
            y: b - offset,
            in_dir_x: -DIAG,
            in_dir_y: -DIAG,
            corner_index: 2,
        },
        CornerRadiusHandlePoint {
            x: l + offset,
            y: b - offset,
            in_dir_x: DIAG,
            in_dir_y: -DIAG,
            corner_index: 3,
        },
    ]
}

/// 命中测试矩形/聚光灯内角圆角手柄，命中时返回角索引 (`0=LT, 1=RT, 2=RB, 3=LB`)。
pub fn hit_test_corner_radius_handles(
    local_box: RectI,
    actual_radius_px: f32,
    local_pt: (f32, f32),
    dpi_scale: f32,
    hit_radius: f32,
) -> Option<u8> {
    let handles = compute_corner_radius_handles(local_box, actual_radius_px, dpi_scale);
    if handles.is_empty() {
        return None;
    }
    let s = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let eff_r = (13.0 * s).max(hit_radius);
    let mut best: Option<(u8, f32)> = None;
    for h in handles {
        let d = (local_pt.0 - h.x).hypot(local_pt.1 - h.y);
        if d <= eff_r && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((h.corner_index, d));
        }
    }
    best.map(|(idx, _)| idx)
}

/// 计算文本框顶边左翼精致微晶拖拽抓手胶囊矩形（局部坐标系，1:1 移植 `main:MarkupEngineEffects.cpp:1718-1733`，D-13）。
///
/// 放置于顶边左翼安全区间（位于 `LT` 与 `T`/旋转柄之间居中），绝不与任何缩放或旋转柄冲突。
pub fn compute_text_move_grip_rect(bbox: RectI, dpi_scale: f32) -> Option<RectI> {
    let dpi = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let grip_w = (26.0 * dpi).round() as i32;
    let grip_h = (10.0 * dpi).round() as i32;
    let min_clear_w = (72.0 * dpi).round() as i32;
    if bbox.width() < min_clear_w {
        return None;
    }
    let left_safe = bbox.left + (12.0 * dpi).round() as i32;
    let right_safe = bbox.left + bbox.width() / 2 - (12.0 * dpi).round() as i32;
    if right_safe - left_safe < grip_w {
        return None;
    }
    let gx = left_safe + (right_safe - left_safe - grip_w) / 2;
    let gy = bbox.top - grip_h - (2.0 * dpi).round() as i32;
    Some(RectI::from_xywh(gx, gy, grip_w, grip_h))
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

fn hit_test_8way_handles(
    bbox: RectI,
    local_pt: (f32, f32),
    half_size: f32,
) -> Option<SelectionHandle> {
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
        if (local_pt.0 - center.0).abs() <= half_size && (local_pt.1 - center.1).abs() <= half_size
        {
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
        if (local_pt.0 - center.0).abs() <= half_size && (local_pt.1 - center.1).abs() <= half_size
        {
            return Some(handle);
        }
    }
    None
}

/// 命中测试四角外圈 Figma 隐形旋转环带（局部坐标系，1:1 对齐 `main:MarkupEngine.cpp:1886-1914`）。
fn hit_test_outer_corner_rotation_ring(
    local_box: RectI,
    local_pt: (f32, f32),
    handle_r: f32,
    dpi: f32,
) -> bool {
    if local_box.width() < 8 || local_box.height() < 8 {
        return false;
    }
    let l = local_box.left as f32;
    let t = local_box.top as f32;
    let r = local_box.right as f32;
    let b = local_box.bottom as f32;
    let inside = local_pt.0 >= l && local_pt.0 <= r && local_pt.1 >= t && local_pt.1 <= b;
    if inside {
        return false;
    }
    let min_r = handle_r + 1.0;
    let max_r = handle_r + 13.0 * dpi.sqrt();
    let corners = [
        (l, t, local_pt.0 <= l + 2.0 && local_pt.1 <= t + 2.0),
        (r, t, local_pt.0 >= r - 2.0 && local_pt.1 <= t + 2.0),
        (r, b, local_pt.0 >= r - 2.0 && local_pt.1 >= b - 2.0),
        (l, b, local_pt.0 <= l + 2.0 && local_pt.1 >= b - 2.0),
    ];
    for (cx, cy, outer_zone) in corners {
        if !outer_zone {
            continue;
        }
        let d = (local_pt.0 - cx).hypot(local_pt.1 - cy);
        if d >= min_r && d <= max_r {
            return true;
        }
    }
    false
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
    let in_outer =
        p.0 >= l - eff_tol && p.0 <= r + eff_tol && p.1 >= t - eff_tol && p.1 <= b + eff_tol;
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
    let in_inner =
        p.0 > l + eff_tol && p.0 < r - eff_tol && p.1 > t + eff_tol && p.1 < b - eff_tol;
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

/// 命中测试单个标注图元（带完整上下文），返回命中的控制手柄或 `SelectionHandle::Body`。
pub fn hit_test_element_with_context(
    elem: &MarkupElement,
    pt: PointI,
    tolerance_px: i32,
    check_handles: bool,
    ctx: HitTestContext,
) -> Option<SelectionHandle> {
    // Watermark 与 Eraser 在实时画布中非可交互图元，彻底消除幽灵命中
    if matches!(elem.tool, MarkupTool::Watermark | MarkupTool::Eraser) {
        return None;
    }

    let tol = tolerance_px.max(4) as f32;
    let handle_r = tol.clamp(6.0, 18.0);
    let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let stroke_w = elem.thickness.max(elem.shape_border_width).max(2.0) * eff_dpi;

    let sel_box = element_selection_box(elem);
    let cx = (sel_box.left + sel_box.right) as f32 * 0.5;
    let cy = (sel_box.top + sel_box.bottom) as f32 * 0.5;
    let world_pt = (pt.x as f32, pt.y as f32);
    let local_pt = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        world_to_local(pt, cx, cy, elem.rotation_deg)
    } else {
        world_pt
    };

    // ── 0. 局部放大镜专属双端独立命中模型（D-03 / D-16）──
    // 即使处于未选中态 (`check_handles == false`)，也放行源点 14*dpi 靶心直拖 (`FocusSource`)；
    // 引出态点击镜面内部直接返回 `LensOffset` 独立移动镜面，同心态点中 -55° 靶心拉出引出镜面！
    if elem.tool == MarkupTool::Magnifier {
        let offset_mode = elem.is_magnifier_offset_callout();
        let lens = elem.magnifier_lens_rect();
        if check_handles {
            let focus_pt = compute_magnifier_focus_handle_pt(elem, eff_dpi);
            let focus_hit_r = if offset_mode {
                (16.0 * eff_dpi).max(handle_r)
            } else {
                (11.0 * eff_dpi).max(handle_r)
            };
            if (world_pt.0 - focus_pt.x as f32).hypot(world_pt.1 - focus_pt.y as f32) <= focus_hit_r
            {
                return Some(if offset_mode {
                    SelectionHandle::FocusSource
                } else {
                    SelectionHandle::LensOffset
                });
            }
            let mag_handle_r = handle_r.max(10.0 * eff_dpi);
            if let Some(h) = hit_test_8way_handles(lens, world_pt, mag_handle_r) {
                return Some(h);
            }
        }
        // 未选中态仍放行分离源点 14*dpi 靶心直拖 (`FocusSource`)
        if offset_mode {
            let src_hit_r = (14.0 * eff_dpi).max(tol + 10.0);
            if (world_pt.0 - elem.start_pt.x as f32).hypot(world_pt.1 - elem.start_pt.y as f32)
                <= src_hit_r
            {
                return Some(SelectionHandle::FocusSource);
            }
        }
        let inside_lens = if elem.number_shape == NumberBadgeShape::RoundedSquare {
            point_to_rect_dist_sq(world_pt, lens) <= tol * tol
        } else {
            hit_test_ellipse(world_pt, lens, true, stroke_w, tol)
        };
        if inside_lens {
            return Some(if offset_mode {
                SelectionHandle::LensOffset
            } else {
                SelectionHandle::Body
            });
        }
        let callout_hit = offset_mode
            && point_to_segment_dist_sq(
                world_pt,
                (elem.start_pt.x as f32, elem.start_pt.y as f32),
                (
                    elem.magnifier_lens_center().x as f32,
                    elem.magnifier_lens_center().y as f32,
                ),
            ) <= (tol + 4.0).powi(2);
        return callout_hit.then_some(SelectionHandle::Body);
    }

    // ── 1. 控制手柄精准命中阶段（仅选中态激活，且自由路径类图元严禁进入 8 向方框热区）──
    if check_handles && !is_freehand_path_element(elem) {
        // 1a. 曲面文字 (`CurvedText`)：4 颗三次贝塞尔控制柄（优先翡翠绿 C1/C2，再 P0/P3，绝不落回 8 向方框）
        if elem.tool == MarkupTool::CurvedText || elem.is_curved_text {
            let cp = resolve_curved_text_control_points(elem);
            let ctrl_r = (handle_r + 2.0).max(8.0 * eff_dpi);
            let anchor_r = (handle_r + 1.0).max(8.0 * eff_dpi);
            if dist_sq(world_pt, cp[1]) <= ctrl_r * ctrl_r {
                return Some(SelectionHandle::BezierControl(1));
            }
            if dist_sq(world_pt, cp[2]) <= ctrl_r * ctrl_r {
                return Some(SelectionHandle::BezierControl(2));
            }
            if dist_sq(world_pt, cp[0]) <= anchor_r * anchor_r {
                return Some(SelectionHandle::BezierControl(0));
            }
            if dist_sq(world_pt, cp[3]) <= anchor_r * anchor_r {
                return Some(SelectionHandle::BezierControl(3));
            }
        } else if is_endpoint_handle_tool(elem) {
            // 1b. 直线 / 虚线 / 箭头 / 曲线箭头（D-10：多点折线 / CubicRibbon / SweepFade / 中点弯曲柄）
            if elem.is_multi_point && elem.pen_points.len() >= 2 {
                let last_idx = elem.pen_points.len() - 1;
                // 优先检测中间折点 PolylineVertex(i)，再检测起终点
                for (i, &vp) in elem.pen_points.iter().enumerate().skip(1).take(last_idx - 1) {
                    if (world_pt.0 - vp.x as f32).abs() <= handle_r
                        && (world_pt.1 - vp.y as f32).abs() <= handle_r
                    {
                        return Some(SelectionHandle::PolylineVertex(i));
                    }
                }
                let p_last = elem.pen_points[last_idx];
                if (world_pt.0 - p_last.x as f32).abs() <= handle_r
                    && (world_pt.1 - p_last.y as f32).abs() <= handle_r
                {
                    return Some(SelectionHandle::RightBottom);
                }
                let p_first = elem.pen_points[0];
                if (world_pt.0 - p_first.x as f32).abs() <= handle_r
                    && (world_pt.1 - p_first.y as f32).abs() <= handle_r
                {
                    return Some(SelectionHandle::LeftTop);
                }
            } else if matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
                && elem.arrow_style == ArrowStyle::CubicRibbon
            {
                let pts = resolve_cubic_ribbon_points(elem);
                let ctrl_r = handle_r + 2.0;
                if dist_sq(world_pt, pts[1]) <= ctrl_r * ctrl_r {
                    return Some(SelectionHandle::BezierControl(1));
                }
                if dist_sq(world_pt, pts[2]) <= ctrl_r * ctrl_r {
                    return Some(SelectionHandle::BezierControl(2));
                }
                let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
                let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
                let span = (p1.0 - p0.0).hypot(p1.1 - p0.1);
                if span < 8.0 {
                    let d0_sq = dist_sq(world_pt, p0);
                    let d1_sq = dist_sq(world_pt, p1);
                    let short_r_sq = (handle_r * 0.65).powi(2);
                    if d1_sq <= short_r_sq && d1_sq + 1.5 < d0_sq {
                        return Some(SelectionHandle::RightBottom);
                    }
                    if d0_sq <= short_r_sq && d0_sq + 1.5 < d1_sq {
                        return Some(SelectionHandle::LeftTop);
                    }
                } else {
                    if dist_sq(world_pt, p1) <= (handle_r + 1.0).powi(2) {
                        return Some(SelectionHandle::RightBottom);
                    }
                    if dist_sq(world_pt, p0) <= (handle_r + 1.0).powi(2) {
                        return Some(SelectionHandle::LeftTop);
                    }
                }
            } else {
                let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
                let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
                let span = (p1.0 - p0.0).hypot(p1.1 - p0.1);
                let is_tapered = matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
                    && elem.arrow_style.is_tapered();
                let is_sweep_fade =
                    matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
                        && elem.arrow_style == ArrowStyle::SweepFade;

                // SweepFade 与普通直线/箭头（弦长 >= 28px 或已有 3 点曲线）开放中点弯曲绿柄 MidpointBend
                if !is_tapered && (is_sweep_fade || span >= 28.0 || elem.pen_points.len() == 3) {
                    let mid_h = compute_arrow_or_line_curve_handle(elem);
                    let mid_r = handle_r + 2.0;
                    if dist_sq(world_pt, (mid_h.x as f32, mid_h.y as f32)) <= mid_r * mid_r {
                        return Some(SelectionHandle::MidpointBend);
                    }
                    // 兼容显式 3 点控制柄直接点中 pen_points[1]
                    if elem.pen_points.len() == 3 {
                        let c = elem.pen_points[1];
                        if (world_pt.0 - c.x as f32).abs() <= handle_r
                            && (world_pt.1 - c.y as f32).abs() <= handle_r
                        {
                            return Some(SelectionHandle::MidpointBend);
                        }
                    }
                }

                if span < 8.0 {
                    // 极短箭头 (< 8px) 时避免 p1 吞掉 p0 与主体中段
                    let d0_sq = dist_sq(world_pt, p0);
                    let d1_sq = dist_sq(world_pt, p1);
                    let short_r_sq = (handle_r * 0.65).powi(2);
                    if d1_sq <= short_r_sq && d1_sq + 1.5 < d0_sq {
                        return Some(SelectionHandle::RightBottom);
                    }
                    if d0_sq <= short_r_sq && d0_sq + 1.5 < d1_sq {
                        return Some(SelectionHandle::LeftTop);
                    }
                } else {
                    if (world_pt.0 - p1.0).abs() <= handle_r
                        && (world_pt.1 - p1.1).abs() <= handle_r
                    {
                        return Some(SelectionHandle::RightBottom);
                    }
                    if (world_pt.0 - p0.0).abs() <= handle_r
                        && (world_pt.1 - p0.1).abs() <= handle_r
                    {
                        return Some(SelectionHandle::LeftTop);
                    }
                }
            }
        } else if elem.tool == MarkupTool::Number {
            if elem.has_leader_arrow {
                let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
                if (world_pt.0 - p1.0).abs() <= handle_r && (world_pt.1 - p1.1).abs() <= handle_r {
                    return Some(SelectionHandle::RightBottom);
                }
            }
            let scale_pt = compute_number_scale_handle_pt(elem);
            if (world_pt.0 - scale_pt.x as f32).hypot(world_pt.1 - scale_pt.y as f32) <= handle_r {
                return Some(SelectionHandle::RightTop);
            }
        } else {
            // 1c. 8 类可旋转图元：顶部棒棒糖旋转圆钮最高优先级（D-05）
            let can_rotate = elem.supports_rotation();
            if can_rotate && sel_box.width() >= 4 && sel_box.height() >= 4 {
                let rh = compute_rotate_handle_geometry(
                    sel_box,
                    elem.rotation_deg,
                    eff_dpi,
                    ctx.canvas_height,
                );
                let knob_hit_r = (handle_r + 4.0).max(11.0 * eff_dpi.sqrt());
                if (world_pt.0 - rh.knob_center_world.0)
                    .hypot(world_pt.1 - rh.knob_center_world.1)
                    <= knob_hit_r
                {
                    return Some(SelectionHandle::Rotate);
                }
            }

            // 1d. 局部空间 8 向缩放控制柄
            if let Some(h) = hit_test_8way_handles(sel_box, local_pt, handle_r) {
                return Some(h);
            }

            // 1e. 文本框顶边微晶拖拽抓手胶囊 `TextMoveBorder`（D-13）
            if elem.tool == MarkupTool::Text
                && !elem.is_curved_text
                && let Some(grip) = compute_text_move_grip_rect(sel_box, eff_dpi)
            {
                let gp = (4.0 * eff_dpi).round() as i32;
                let expanded = RectI::new(
                    grip.left - gp,
                    grip.top - gp,
                    grip.right + gp,
                    grip.bottom + gp,
                );
                if local_pt.0 >= expanded.left as f32
                    && local_pt.0 <= expanded.right as f32
                    && local_pt.1 >= expanded.top as f32
                    && local_pt.1 <= expanded.bottom as f32
                {
                    return Some(SelectionHandle::TextMoveBorder);
                }
            }

            // 1f. Figma 四角外圈隐形旋转环带（D-05）
            if can_rotate
                && hit_test_outer_corner_rotation_ring(sel_box, local_pt, handle_r, eff_dpi)
            {
                return Some(SelectionHandle::Rotate);
            }

            // 1g. 矩形 / 圆角矩形 / 矩形聚光灯内角圆角拖拽手柄（D-12）
            if elem.supports_corner_radius_handles()
                && hit_test_corner_radius_handles(
                    sel_box,
                    elem.corner_radius,
                    local_pt,
                    eff_dpi,
                    tol,
                )
                .is_some()
            {
                return Some(SelectionHandle::CornerRadius);
            }
        }
    }

    // ── 2. 文本框编辑态外围拖移环带判定（D-13：内容区定位光标，边界环带直拖文本框）──
    if elem.tool == MarkupTool::Text && !elem.is_curved_text && ctx.is_editing_text {
        if let Some(grip) = compute_text_move_grip_rect(sel_box, eff_dpi) {
            let gp = (4.0 * eff_dpi).round() as i32;
            if local_pt.0 >= (grip.left - gp) as f32
                && local_pt.0 <= (grip.right + gp) as f32
                && local_pt.1 >= (grip.top - gp) as f32
                && local_pt.1 <= (grip.bottom + gp) as f32
            {
                return Some(SelectionHandle::TextMoveBorder);
            }
        }
        let outer_pad = tol.max(10.0 * eff_dpi);
        let in_outer = local_pt.0 >= sel_box.left as f32 - outer_pad
            && local_pt.0 <= sel_box.right as f32 + outer_pad
            && local_pt.1 >= sel_box.top as f32 - outer_pad
            && local_pt.1 <= sel_box.bottom as f32 + outer_pad;
        if !in_outer {
            return None;
        }
        let inset_x = if sel_box.width() as f32 > 26.0 * eff_dpi {
            5.0 * eff_dpi
        } else {
            1.0
        };
        let inset_y = if sel_box.height() as f32 > 22.0 * eff_dpi {
            4.0 * eff_dpi
        } else {
            1.0
        };
        let in_inner = local_pt.0 >= sel_box.left as f32 + inset_x
            && local_pt.0 <= sel_box.right as f32 - inset_x
            && local_pt.1 >= sel_box.top as f32 + inset_y
            && local_pt.1 <= sel_box.bottom as f32 - inset_y;
        return Some(if in_inner {
            SelectionHandle::Body
        } else {
            SelectionHandle::TextMoveBorder
        });
    }

    // ── 3. 图元本体几何精准命中 ──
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
            if elem.spotlight_ellipse {
                hit_test_ellipse(local_pt, sel_box, true, stroke_w, tol)
            } else {
                point_to_rect_dist_sq(local_pt, sel_box) <= tol * tol
            }
        }
        MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => {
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
        MarkupTool::Magnifier | MarkupTool::Watermark | MarkupTool::Eraser => false,
    };

    if hit_body {
        Some(SelectionHandle::Body)
    } else {
        None
    }
}

/// 命中测试单个标注图元（默认上下文向后兼容入口）。
#[inline]
pub fn hit_test_element(
    elem: &MarkupElement,
    pt: PointI,
    tolerance_px: i32,
    check_handles: bool,
) -> Option<SelectionHandle> {
    hit_test_element_with_context(elem, pt, tolerance_px, check_handles, HitTestContext::default())
}

/// 按绘制逆序精准命中全部标注图元（支持扩展上下文与已选中图元控制柄最高优先级）。
pub fn hit_test_elements_with_context(
    elements: &[MarkupElement],
    pt: PointI,
    tolerance_px: i32,
    selected_id: Option<u64>,
    editing_text_id: Option<u64>,
    canvas_height: i32,
) -> Option<MarkupHitResult> {
    // 优先检测当前已选中图元的控制柄（防止上层其他图元遮挡选中手柄）
    if let Some(sel_id) = selected_id
        && let Some(sel) = elements.iter().find(|e| e.id == sel_id)
    {
        let ctx = HitTestContext {
            canvas_height,
            is_editing_text: editing_text_id == Some(sel.id),
        };
        if let Some(handle) = hit_test_element_with_context(sel, pt, tolerance_px, true, ctx)
            && handle != SelectionHandle::Body
        {
            return Some(MarkupHitResult {
                element_id: sel.id,
                handle,
            });
        }
    }
    for elem in elements.iter().rev() {
        let check_handles = selected_id == Some(elem.id);
        let ctx = HitTestContext {
            canvas_height,
            is_editing_text: editing_text_id == Some(elem.id),
        };
        if let Some(handle) =
            hit_test_element_with_context(elem, pt, tolerance_px, check_handles, ctx)
        {
            return Some(MarkupHitResult {
                element_id: elem.id,
                handle,
            });
        }
    }
    None
}

/// 按绘制逆序精准命中全部标注图元（仅对 `selected_id` 对应已选中图元检测控制手柄，未选中图元仅检测本体，
/// 彻底消除悬停未选中空心框角点外直接拖变形，1:1 对齐 `main`）。
#[inline]
pub fn hit_test_elements_with_selection(
    elements: &[MarkupElement],
    pt: PointI,
    tolerance_px: i32,
    selected_id: Option<u64>,
) -> Option<MarkupHitResult> {
    hit_test_elements_with_context(elements, pt, tolerance_px, selected_id, None, 0)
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
            hit_test_elements(&[mag], PointI::new(230, 300), 5),
            Some(MarkupHitResult {
                element_id: 15,
                handle: SelectionHandle::LensOffset,
            })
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

        // 画笔程序化仿射缩放（向后兼容 API）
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

            // 2) 未选中态点击矢身中点必命中 Body；选中态非锥形非 CubicRibbon 点击中点命中 MidpointBend
            let mid_pt = match style {
                ArrowStyle::SweepFade => compute_arrow_or_line_curve_handle(&arrow),
                ArrowStyle::CubicRibbon => {
                    let pts = resolve_cubic_ribbon_points(&arrow);
                    let m = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], 5.0);
                    let mid = m.spine[m.spine.len() / 2];
                    PointI::new(mid.0.round() as i32, mid.1.round() as i32)
                }
                _ => PointI::new(130, 120),
            };
            let hit_unsel = hit_test_elements_with_selection(
                std::slice::from_ref(&arrow),
                mid_pt,
                10,
                None,
            )
            .unwrap_or_else(|| panic!("unselected body missed for {style:?} at {mid_pt:?}"));
            assert_eq!(hit_unsel.handle, SelectionHandle::Body, "style={style:?}");

            let hit_sel_mid = hit_test_elements(std::slice::from_ref(&arrow), mid_pt, 10)
                .unwrap_or_else(|| panic!("selected mid missed for {style:?} at {mid_pt:?}"));
            if style.is_tapered() || style == ArrowStyle::CubicRibbon {
                assert_eq!(hit_sel_mid.handle, SelectionHandle::Body, "style={style:?}");
            } else {
                assert_eq!(
                    hit_sel_mid.handle,
                    SelectionHandle::MidpointBend,
                    "style={style:?}"
                );
            }

            // 3) 选中态点击矢身非中点处 (t=0.25) 命中 Body
            let off_mid_pt = match style {
                ArrowStyle::SweepFade => {
                    let pts = resolve_sweep_fade_points(&arrow);
                    let t = 0.25_f32;
                    let u = 1.0 - t;
                    PointI::new(
                        (u * u * pts[0].0 + 2.0 * u * t * pts[1].0 + t * t * pts[2].0).round()
                            as i32,
                        (u * u * pts[0].1 + 2.0 * u * t * pts[1].1 + t * t * pts[2].1).round()
                            as i32,
                    )
                }
                ArrowStyle::CubicRibbon => {
                    let pts = resolve_cubic_ribbon_points(&arrow);
                    let m = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], 5.0);
                    let q = m.spine[m.spine.len() / 4];
                    PointI::new(q.0.round() as i32, q.1.round() as i32)
                }
                _ => PointI::new(85, 120),
            };
            let hit_sel_body = hit_test_elements(std::slice::from_ref(&arrow), off_mid_pt, 10)
                .unwrap_or_else(|| panic!("selected body missed for {style:?}"));
            assert_eq!(hit_sel_body.handle, SelectionHandle::Body, "style={style:?}");

            // 4) 远离区域不能误命中
            assert_eq!(
                hit_test_elements(std::slice::from_ref(&arrow), PointI::new(130, 300), 10),
                None,
                "far point must miss for {style:?}"
            );

            // 5) 拖动 Body 与 RightBottom 必须正确更新起终点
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

                let mid = PointI::new(100 + len / 2, 100);
                let hit = hit_test_elements(std::slice::from_ref(&arrow), mid, 8);
                assert!(
                    hit.is_some(),
                    "short arrow len={len} style={style:?} should hit at midpoint"
                );
                if len < 8 && style != ArrowStyle::SweepFade {
                    assert_eq!(
                        hit.unwrap().handle,
                        SelectionHandle::Body,
                        "len={len} style={style:?}"
                    );
                    let tip_hit = hit_test_elements(
                        std::slice::from_ref(&arrow),
                        PointI::new(100 + len + 4, 100),
                        8,
                    );
                    assert_eq!(
                        tip_hit.map(|h| h.handle),
                        Some(SelectionHandle::RightBottom),
                        "tip handle missed len={len} style={style:?}"
                    );
                }
            }
        }
    }
}

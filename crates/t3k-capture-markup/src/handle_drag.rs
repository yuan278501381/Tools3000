//! 截图标注图元几何操控拖拽、旋转磁吸、圆角调节与自由轨迹采样求解器 (`handle_drag.rs`)。
//!
//! 从 `hit_test.rs` 拆离，专注所有“状态变换/几何求解”纯逻辑：
//! 1. `append_freehand_sample_point`：自由轨迹最小步长去重 + `Shift` 正交直线锁定（D-17）；
//! 2. 局部放大镜双端独立拖拽（`FocusSource` 仅更新 `start_pt` 并夹紧选区 `[1, sel_w-1]`；
//!    `LensOffset` 仅更新 `end_pt` 并夹紧 `[rx, sel_w-rx]`，同心态拖 `-55°` 自动切引出态；
//!    四边 `L/R/T/B` 自动展开 `magnifier_radius_y == 0` 并严格 `/ dpi_scale` 独立拉伸，D-03 / D-16）；
//! 3. 8 类可旋转图元自由旋转拖拽 + 三档磁吸（`Shift` 15°、主轴 45°、图面斜线、`Alt` 0.1°）+ 双击归零（D-05）；
//! 4. `CurvedText` 4 颗贝塞尔控制柄、`CubicRibbon` 双绿柄、`SweepFade`/直线/普通箭头中点弯曲柄、
//!    多点折线中间顶点独立拖拽（D-10 / D-11）；
//! 5. 矩形/聚光灯内角圆角拖拽与双击切换、文本框顶边抓手平移与自动宽高重置（D-12 / D-13）。

use t3k_graphics::RectI;

use crate::constants::{
    MAGNIFIER_MAX_RADIUS, MAGNIFIER_MIN_RADIUS, ROTATION_SNAP_CARDINAL_STEP_DEG,
    ROTATION_SNAP_CARDINAL_TOL_DEG, ROTATION_SNAP_IMAGE_TOL_DEG, ROTATION_SNAP_SHIFT_STEP_DEG,
};
use crate::curved_text::resolve_curved_text_control_points;
use crate::expand_canvas::SelectionHandle;
use crate::geometry::{
    compute_anchored_rotated_resize, normalize_angle_deg, rotate_vec_2d,
};
use crate::hit_test::{
    compute_arrow_or_line_curve_handle, compute_number_scale_handle_pt, element_selection_box,
    is_endpoint_handle_tool,
};
use crate::rasterizer::resolve_cubic_ribbon_points;
use crate::types::{ArrowStyle, MarkupElement, MarkupTool, PointI};

/// 自由轨迹采样点追加器（1:1 对齐 `main:MarkupPathGeometry.h::appendFreehandSamplePoint`，D-17）。
///
/// - 当 `snap_orthogonal == true`（按住 `Shift`）：以首点为锚自动锁成水平或垂直正交直线（收敛为 2 点）；
/// - 否则按 `min_step_sq` 过滤微小抖动点，显著减少冗余顶点与平滑抖动。
///
/// 返回 `true` 表示轨迹点列发生了有效变更。
pub fn append_freehand_sample_point(
    pts: &mut Vec<PointI>,
    local: PointI,
    snap_orthogonal: bool,
    min_step_sq: i32,
) -> bool {
    if pts.is_empty() {
        pts.push(local);
        return true;
    }
    if snap_orthogonal {
        let origin = pts[0];
        let snapped = if (local.x - origin.x).abs() >= (local.y - origin.y).abs() {
            PointI::new(local.x, origin.y)
        } else {
            PointI::new(origin.x, local.y)
        };
        if pts.len() == 1 {
            pts.push(snapped);
            return true;
        }
        let changed = pts.len() != 2 || pts[1] != snapped;
        pts.truncate(2);
        pts[1] = snapped;
        return changed;
    }
    let last = *pts.last().unwrap();
    let ddx = (local.x as i64) - (last.x as i64);
    let ddy = (local.y as i64) - (last.y as i64);
    let thresh = min_step_sq.max(1) as i64;
    if ddx * ddx + ddy * ddy >= thresh {
        pts.push(local);
        return true;
    }
    false
}

/// 拖拽控制手柄的可选上下文约束。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ElementDragOptions {
    /// 截屏选区边界（用于在放大镜双端拖拽时对 `start_pt` 与 `end_pt` 做精确夹紧）。
    pub selection_bounds: Option<RectI>,
    /// 是否按住 `Shift` 修饰键（放大镜四角等比缩放、贝塞尔切线 0°/90° 磁吸等）。
    pub shift_constrain: bool,
    /// 内角圆角柄索引 (`0=LT, 1=RT, 2=RB, 3=LB`)，缺省时按主左上角 `0` 推拉方向。
    pub corner_index: Option<u8>,
}

/// 旋转磁吸解析结果（1:1 对齐 `main:MarkupTransform2D.h::RotationSnapResult`）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RotationSnapResult {
    pub angle_deg: f32,
    pub snapped_to_cardinal: bool,
    pub snapped_to_image_edge: bool,
}

/// 三档专业旋转磁吸解析（D-05）：
/// - `alt_down`：`0.1°` 无磁吸精密自由微调；
/// - `shift_down`：`15°` 精密刻度锁定；
/// - 默认：主轴 `45°` 倍数轻磁吸 (`±3.0°`) + 图面主导斜线四象限自动对齐 (`±2.8°`)。
pub fn resolve_snapped_rotation_angle(
    raw_deg: f32,
    shift_down: bool,
    alt_down: bool,
    image_snap_angles: &[f32],
) -> RotationSnapResult {
    let norm = normalize_angle_deg(raw_deg);
    if alt_down {
        return RotationSnapResult {
            angle_deg: normalize_angle_deg((norm * 10.0).round() / 10.0),
            snapped_to_cardinal: false,
            snapped_to_image_edge: false,
        };
    }
    if shift_down {
        let snapped = normalize_angle_deg(
            (norm / ROTATION_SNAP_SHIFT_STEP_DEG).round() * ROTATION_SNAP_SHIFT_STEP_DEG,
        );
        return RotationSnapResult {
            angle_deg: snapped,
            snapped_to_cardinal: true,
            snapped_to_image_edge: false,
        };
    }

    let nearest_cardinal = normalize_angle_deg(
        (norm / ROTATION_SNAP_CARDINAL_STEP_DEG).round() * ROTATION_SNAP_CARDINAL_STEP_DEG,
    );
    let cardinal_diff = normalize_angle_deg(norm - nearest_cardinal).abs();
    if cardinal_diff <= ROTATION_SNAP_CARDINAL_TOL_DEG {
        return RotationSnapResult {
            angle_deg: nearest_cardinal,
            snapped_to_cardinal: true,
            snapped_to_image_edge: false,
        };
    }

    let mut best_angle = norm;
    let mut best_diff = ROTATION_SNAP_IMAGE_TOL_DEG + 0.01;
    let mut snapped_img = false;
    for &img_deg in image_snap_angles {
        for cand in [
            normalize_angle_deg(img_deg),
            normalize_angle_deg(img_deg + 90.0),
            normalize_angle_deg(img_deg - 90.0),
            normalize_angle_deg(img_deg + 180.0),
        ] {
            let diff = normalize_angle_deg(norm - cand).abs();
            if diff < best_diff {
                best_diff = diff;
                best_angle = cand;
                snapped_img = true;
            }
        }
    }
    if snapped_img {
        return RotationSnapResult {
            angle_deg: best_angle,
            snapped_to_cardinal: false,
            snapped_to_image_edge: true,
        };
    }

    RotationSnapResult {
        angle_deg: normalize_angle_deg((norm * 10.0).round() / 10.0),
        snapped_to_cardinal: false,
        snapped_to_image_edge: false,
    }
}

/// 基于拖拽起点快照与当前指针坐标执行图元绕中心自由旋转（D-05）。
///
/// - 仅对 `start_elem.supports_rotation() == true` 的 8 类可旋转图元生效；
/// - 支持 `Shift` 15° 吸附、`Alt` 0.1° 无磁吸微调及可选图面斜线磁吸候选角。
pub fn apply_element_rotation_drag(
    start_elem: &MarkupElement,
    drag_start_pt: PointI,
    current_pt: PointI,
    shift_snap_15: bool,
    alt_free_fine: bool,
    image_snap_angles: &[f32],
) -> (MarkupElement, RotationSnapResult) {
    let mut out = start_elem.clone();
    if !start_elem.supports_rotation() {
        return (
            out,
            RotationSnapResult {
                angle_deg: start_elem.rotation_deg,
                snapped_to_cardinal: false,
                snapped_to_image_edge: false,
            },
        );
    }
    let bbox = element_selection_box(start_elem);
    let cx = (bbox.left + bbox.right) as f32 * 0.5;
    let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
    let start_ptr_deg = ((drag_start_pt.y as f32) - cy)
        .atan2((drag_start_pt.x as f32) - cx)
        .to_degrees();
    let cur_ptr_deg = ((current_pt.y as f32) - cy)
        .atan2((current_pt.x as f32) - cx)
        .to_degrees();
    let delta_deg = cur_ptr_deg - start_ptr_deg;
    let snap = resolve_snapped_rotation_angle(
        start_elem.rotation_deg + delta_deg,
        shift_snap_15,
        alt_free_fine,
        image_snap_angles,
    );
    out.rotation_deg = snap.angle_deg;
    (out, snap)
}

/// 双击旋转柄一键归零旋转角度（D-05）。
pub fn reset_element_rotation(elem: &MarkupElement) -> MarkupElement {
    let mut out = elem.clone();
    if out.supports_rotation() {
        out.rotation_deg = 0.0;
    }
    out
}

/// 对矩形/圆角矩形/聚光灯执行内角圆角拖拽更新（自动兼容旋转状态，D-12）。
pub fn apply_corner_radius_drag(
    elem: &MarkupElement,
    dx: i32,
    dy: i32,
    corner_index: u8,
) -> MarkupElement {
    let mut out = elem.clone();
    if !elem.supports_corner_radius_handles() {
        return out;
    }
    let bbox = element_selection_box(elem);
    let w = bbox.width().max(1) as f32;
    let h = bbox.height().max(1) as f32;
    let max_r = (w.min(h) * 0.5).max(0.0);
    let local_delta = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        rotate_vec_2d((dx as f32, dy as f32), -elem.rotation_deg)
    } else {
        (dx as f32, dy as f32)
    };
    let (sign_x, sign_y) = match corner_index {
        1 => (-1.0_f32, 1.0_f32),
        2 => (-1.0_f32, -1.0_f32),
        3 => (1.0_f32, -1.0_f32),
        _ => (1.0_f32, 1.0_f32),
    };
    let delta = (local_delta.0 * sign_x + local_delta.1 * sign_y) * 0.5;
    out.corner_radius = (out.corner_radius + delta).clamp(0.0, max_r).round();
    out
}

/// 双击内角圆角柄在直角 (`0`) 与默认圆角之间一键切换（D-12）。
pub fn toggle_element_corner_radius(
    elem: &MarkupElement,
    default_round_px: f32,
) -> MarkupElement {
    let mut out = elem.clone();
    if !elem.supports_corner_radius_handles() {
        return out;
    }
    let bbox = element_selection_box(elem);
    let max_r = (bbox.width().min(bbox.height()).max(0) as f32 * 0.5).max(0.0);
    if out.corner_radius > 0.5 {
        out.corner_radius = 0.0;
    } else {
        out.corner_radius = default_round_px.max(1.0).clamp(0.0, max_r).round();
    }
    out
}

/// 双击文本框边界一键重置为自动宽高（D-13）。
pub fn reset_text_box_auto_size(elem: &MarkupElement) -> MarkupElement {
    let mut out = elem.clone();
    if matches!(out.tool, MarkupTool::Text) && !out.is_curved_text {
        out.has_custom_text_width = false;
        out.text_max_width = 0.0;
    }
    out
}

/// 局部放大镜双端独立拖拽与四边/四角独立半轴拉伸求解器（支持选区夹紧与严格 `/ dpi_scale`，D-03 / D-16）。
pub fn apply_magnifier_drag_clamped(
    elem: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
    selection_bounds: Option<RectI>,
    shift_constrain: bool,
) -> MarkupElement {
    let mut out = elem.clone();
    if elem.tool != MarkupTool::Magnifier {
        return out;
    }
    if dx == 0 && dy == 0 {
        return out;
    }

    // 1. 源取景中心独立拖拽：仅更新 start_pt，镜面 end_pt 纹丝不动，夹紧在选区 [left+1, right-1]
    if handle == SelectionHandle::FocusSource {
        out.end_pt = elem.magnifier_lens_center();
        out.magnifier_callout_mode = true;
        let mut next_x = out.start_pt.x.saturating_add(dx);
        let mut next_y = out.start_pt.y.saturating_add(dy);
        if let Some(sel) = selection_bounds
            && sel.is_valid()
        {
            let min_x = sel.left.saturating_add(1);
            let max_x = sel.right.saturating_sub(1).max(min_x);
            let min_y = sel.top.saturating_add(1);
            let max_y = sel.bottom.saturating_sub(1).max(min_y);
            next_x = next_x.clamp(min_x, max_x);
            next_y = next_y.clamp(min_y, max_y);
        }
        out.start_pt = PointI::new(next_x, next_y);
        out.has_leader_arrow = out.is_magnifier_offset_callout();
        return out;
    }

    // 2. 镜面端独立拖拽（含同心态拖 -55° 青色靶心自动切引出态）：仅更新 end_pt，源点 start_pt 纹丝不动
    if handle == SelectionHandle::LensOffset {
        let base_lens = elem.magnifier_lens_center();
        out.magnifier_callout_mode = true;
        let mut next_x = base_lens.x.saturating_add(dx);
        let mut next_y = base_lens.y.saturating_add(dy);
        if let Some(sel) = selection_bounds
            && sel.is_valid()
        {
            let (rx, ry) = out.effective_magnifier_radii_px();
            let lo_x = sel.left.saturating_add(rx);
            let hi_x = sel.right.saturating_sub(rx);
            next_x = if lo_x <= hi_x {
                next_x.clamp(lo_x, hi_x)
            } else {
                (sel.left + sel.right) / 2
            };
            let lo_y = sel.top.saturating_add(ry);
            let hi_y = sel.bottom.saturating_sub(ry);
            next_y = if lo_y <= hi_y {
                next_y.clamp(lo_y, hi_y)
            } else {
                (sel.top + sel.bottom) / 2
            };
        }
        out.end_pt = PointI::new(next_x, next_y);
        out.has_leader_arrow = out.is_magnifier_offset_callout();
        return out;
    }

    // 3. 同心原位整体平移（含选区夹紧保护）
    if handle == SelectionHandle::Body {
        if let Some(sel) = selection_bounds
            && sel.is_valid()
        {
            let (rx, ry) = out.effective_magnifier_radii_px();
            let lo_x = sel.left.saturating_add(rx);
            let hi_x = sel.right.saturating_sub(rx);
            let next_x = if lo_x <= hi_x {
                out.start_pt.x.saturating_add(dx).clamp(lo_x, hi_x)
            } else {
                (sel.left + sel.right) / 2
            };
            let lo_y = sel.top.saturating_add(ry);
            let hi_y = sel.bottom.saturating_sub(ry);
            let next_y = if lo_y <= hi_y {
                out.start_pt.y.saturating_add(dy).clamp(lo_y, hi_y)
            } else {
                (sel.top + sel.bottom) / 2
            };
            let eff_dx = next_x - out.start_pt.x;
            let eff_dy = next_y - out.start_pt.y;
            out.translate(eff_dx, eff_dy);
        } else {
            out.translate(dx, dy);
        }
        return out;
    }

    // 4. 镜面四边与四角半轴拉伸：严格除以 dpi_scale 换算逻辑半径，并自动展开 magnifier_radius_y == 0
    let dpi = out.dpi_scale.clamp(1.0, 4.0);
    let ldx = (dx as f32 / dpi).round() as i32;
    let ldy = (dy as f32 / dpi).round() as i32;
    let cur_rx = out
        .magnifier_radius
        .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
    let cur_ry = if out.magnifier_radius_y > 0 {
        out.magnifier_radius_y
            .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS)
    } else {
        cur_rx
    };

    match handle {
        SelectionHandle::Right => {
            out.magnifier_radius = (cur_rx + ldx).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
            out.magnifier_radius_y = cur_ry;
        }
        SelectionHandle::Left => {
            out.magnifier_radius = (cur_rx - ldx).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
            out.magnifier_radius_y = cur_ry;
        }
        SelectionHandle::Bottom => {
            out.magnifier_radius = cur_rx;
            out.magnifier_radius_y =
                (cur_ry + ldy).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
        }
        SelectionHandle::Top => {
            out.magnifier_radius = cur_rx;
            out.magnifier_radius_y =
                (cur_ry - ldy).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
        }
        SelectionHandle::LeftTop
        | SelectionHandle::RightTop
        | SelectionHandle::RightBottom
        | SelectionHandle::LeftBottom => {
            let sign_x = if matches!(
                handle,
                SelectionHandle::RightTop | SelectionHandle::RightBottom
            ) {
                1
            } else {
                -1
            };
            let sign_y = if matches!(
                handle,
                SelectionHandle::LeftBottom | SelectionHandle::RightBottom
            ) {
                1
            } else {
                -1
            };
            if shift_constrain {
                let sx = sign_x * ldx;
                let sy = sign_y * ldy;
                let delta = if sx.abs() >= sy.abs() { sx } else { sy };
                out.magnifier_radius =
                    (cur_rx + delta).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                out.magnifier_radius_y =
                    (cur_ry + delta).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
            } else {
                out.magnifier_radius =
                    (cur_rx + sign_x * ldx).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                out.magnifier_radius_y =
                    (cur_ry + sign_y * ldy).clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
            }
        }
        _ => {}
    }

    out
}

fn apply_rect_handle(rect: RectI, handle: SelectionHandle, dx: i32, dy: i32, min_dim: i32) -> RectI {
    let mut l = rect.left;
    let mut t = rect.top;
    let mut r = rect.right;
    let mut b = rect.bottom;
    match handle {
        SelectionHandle::Body | SelectionHandle::TextMoveBorder => {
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

#[inline]
fn snap_tangent_to_anchor(pt: PointI, anchor: PointI) -> PointI {
    if (pt.x - anchor.x).abs() >= (pt.y - anchor.y).abs() {
        PointI::new(pt.x, anchor.y)
    } else {
        PointI::new(anchor.x, pt.y)
    }
}

/// 根据命中的手柄与增量 `(dx, dy)` 对图元应用无失真平移、端点/贝塞尔/折线/圆角/放大镜双端操控（带完整选项）。
pub fn apply_element_drag_handle_with_options(
    elem: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
    opts: ElementDragOptions,
) -> MarkupElement {
    let mut out = elem.clone();
    if dx == 0 && dy == 0 {
        return out;
    }

    // 0. 局部放大镜（交由双端独立 + 选区夹紧 + DPI 归一化求解器）
    if elem.tool == MarkupTool::Magnifier {
        return apply_magnifier_drag_clamped(
            elem,
            handle,
            dx,
            dy,
            opts.selection_bounds,
            opts.shift_constrain,
        );
    }

    // 1. 整体平移（Body 与文本框顶边抓手 TextMoveBorder）
    if matches!(handle, SelectionHandle::Body | SelectionHandle::TextMoveBorder) {
        out.translate(dx, dy);
        return out;
    }

    // 2. 矩形 / 圆角矩形 / 聚光灯内角圆角拖拽
    if handle == SelectionHandle::CornerRadius {
        return apply_corner_radius_drag(elem, dx, dy, opts.corner_index.unwrap_or(0));
    }

    // 3. 曲面文字 (`CurvedText`) 4 颗贝塞尔控制柄 (`P0/C1/C2/P3`)
    if elem.tool == MarkupTool::CurvedText || elem.is_curved_text {
        let resolved = resolve_curved_text_control_points(elem);
        if out.pen_points.len() != 4 {
            out.pen_points = resolved
                .iter()
                .map(|&(x, y)| PointI::new(x.round() as i32, y.round() as i32))
                .collect();
        }
        match handle {
            SelectionHandle::BezierControl(0) | SelectionHandle::LeftTop => {
                out.pen_points[0] = out.pen_points[0].offset(dx, dy);
                out.pen_points[1] = out.pen_points[1].offset(dx, dy);
                out.start_pt = out.pen_points[0];
            }
            SelectionHandle::BezierControl(3) | SelectionHandle::RightBottom => {
                out.pen_points[3] = out.pen_points[3].offset(dx, dy);
                out.pen_points[2] = out.pen_points[2].offset(dx, dy);
                out.end_pt = out.pen_points[3];
            }
            SelectionHandle::BezierControl(1) => {
                let mut next = out.pen_points[1].offset(dx, dy);
                if opts.shift_constrain {
                    next = snap_tangent_to_anchor(next, out.pen_points[0]);
                }
                out.pen_points[1] = next;
            }
            SelectionHandle::BezierControl(2) => {
                let mut next = out.pen_points[2].offset(dx, dy);
                if opts.shift_constrain {
                    next = snap_tangent_to_anchor(next, out.pen_points[3]);
                }
                out.pen_points[2] = next;
            }
            _ => {
                out.translate(dx, dy);
            }
        }
        return out;
    }

    // 4. 直线 / 虚线 / 箭头 / 曲线箭头（含 CubicRibbon / SweepFade / 折线中间顶点 / 中点弯曲柄）
    if is_endpoint_handle_tool(elem) {
        // 4a. 多点折线任意顶点拖拽
        if let SelectionHandle::PolylineVertex(idx) = handle {
            if idx < out.pen_points.len() {
                out.pen_points[idx] = out.pen_points[idx].offset(dx, dy);
                if idx == 0 {
                    out.start_pt = out.pen_points[0];
                }
                if idx + 1 == out.pen_points.len() {
                    out.end_pt = out.pen_points[idx];
                }
            }
            return out;
        }

        // 4b. 三次丝带箭头 (`CubicRibbon`) 4 点贝塞尔操控（P0/C1/C2/P3）
        if matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
            && elem.arrow_style == ArrowStyle::CubicRibbon
        {
            let resolved = resolve_cubic_ribbon_points(elem);
            if out.pen_points.len() != 4 {
                out.pen_points = resolved
                    .iter()
                    .map(|&(x, y)| PointI::new(x.round() as i32, y.round() as i32))
                    .collect();
            }
            match handle {
                SelectionHandle::BezierControl(1) => {
                    let mut next = out.pen_points[1].offset(dx, dy);
                    if opts.shift_constrain {
                        next = snap_tangent_to_anchor(next, out.start_pt);
                    }
                    out.pen_points[1] = next;
                    out.smooth_curve = true;
                }
                SelectionHandle::BezierControl(2) => {
                    let mut next = out.pen_points[2].offset(dx, dy);
                    if opts.shift_constrain {
                        next = snap_tangent_to_anchor(next, out.end_pt);
                    }
                    out.pen_points[2] = next;
                    out.smooth_curve = true;
                }
                SelectionHandle::BezierControl(0)
                | SelectionHandle::LeftTop
                | SelectionHandle::Left
                | SelectionHandle::LeftBottom => {
                    out.start_pt = out.start_pt.offset(dx, dy);
                    out.pen_points[0] = out.start_pt;
                    out.pen_points[1] = out.pen_points[1].offset(dx, dy);
                }
                SelectionHandle::BezierControl(3)
                | SelectionHandle::RightBottom
                | SelectionHandle::Right
                | SelectionHandle::Bottom
                | SelectionHandle::RightTop => {
                    out.end_pt = out.end_pt.offset(dx, dy);
                    out.pen_points[3] = out.end_pt;
                    out.pen_points[2] = out.pen_points[2].offset(dx, dy);
                }
                _ => {}
            }
            return out;
        }

        // 4c. 中点弯曲绿柄 (`MidpointBend` 及历史兼容 `Top`)：直线/普通箭头/SweepFade 一拖即成优雅弧线
        if matches!(handle, SelectionHandle::MidpointBend | SelectionHandle::Top) {
            let cur_mid = compute_arrow_or_line_curve_handle(elem);
            let new_mid = cur_mid.offset(dx, dy);
            // 二次贝塞尔曲线在 t=0.5 处经过 new_mid 时，控制点 C = 2*new_mid - 0.5*(P0 + P2)
            let ctrl = PointI::new(
                (2.0 * new_mid.x as f32 - 0.5 * (out.start_pt.x + out.end_pt.x) as f32).round()
                    as i32,
                (2.0 * new_mid.y as f32 - 0.5 * (out.start_pt.y + out.end_pt.y) as f32).round()
                    as i32,
            );
            out.smooth_curve = true;
            out.pen_points = vec![out.start_pt, ctrl, out.end_pt];
            return out;
        }

        // 4d. 起终点端点拖拽
        match handle {
            SelectionHandle::LeftTop | SelectionHandle::Left | SelectionHandle::LeftBottom => {
                out.start_pt = out.start_pt.offset(dx, dy);
                if !out.pen_points.is_empty() {
                    out.pen_points[0] = out.start_pt;
                    if out.pen_points.len() == 3 && !out.is_multi_point {
                        out.pen_points[1] = out.pen_points[1].offset(dx / 2, dy / 2);
                    }
                }
            }
            SelectionHandle::RightBottom
            | SelectionHandle::Right
            | SelectionHandle::Bottom
            | SelectionHandle::RightTop => {
                out.end_pt = out.end_pt.offset(dx, dy);
                if let Some(last) = out.pen_points.last_mut() {
                    *last = out.end_pt;
                }
                if out.pen_points.len() == 3 && !out.is_multi_point {
                    out.pen_points[1] = out.pen_points[1].offset(dx / 2, dy / 2);
                }
            }
            _ => {}
        }
        return out;
    }

    // 5. 序号气泡（引出箭头拖拽 + 外环径向单缩放柄缩放，兼容右上/左上镜像）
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
        if handle == SelectionHandle::RightTop {
            let orig_h = compute_number_scale_handle_pt(elem);
            let vx = (orig_h.x - elem.start_pt.x) as f32;
            let vy = (orig_h.y - elem.start_pt.y) as f32;
            let orig_dist = vx.hypot(vy).max(1.0);
            let proj_delta = (dx as f32 * vx + dy as f32 * vy) / orig_dist;
            let cur_scale = if out.number_size_scale > 0.0 {
                out.number_size_scale
            } else {
                out.effective_number_scale()
            };
            let eff_dpi = out.dpi_scale.clamp(1.0, 4.0);
            let delta_scale = proj_delta / (16.0 * eff_dpi);
            out.number_size_scale = (cur_scale + delta_scale).clamp(0.20, 3.00);
            return out;
        }
        let sign_delta = match handle {
            SelectionHandle::Right | SelectionHandle::RightBottom => dx.max(dy),
            SelectionHandle::Bottom | SelectionHandle::LeftBottom => dy.max(-dx),
            SelectionHandle::Left | SelectionHandle::LeftTop => (-dx).max(-dy),
            SelectionHandle::Top => -dy,
            _ => 0,
        };
        let cur_scale = if out.number_size_scale > 0.0 {
            out.number_size_scale
        } else {
            out.effective_number_radius_px() as f32 / (16.0 * out.dpi_scale.clamp(1.0, 4.0))
        };
        out.number_size_scale = (cur_scale + sign_delta as f32 / 24.0).clamp(0.20, 3.00);
        return out;
    }

    // 6. 通用包围盒 8 向手柄无失真缩放（旋转图元走对侧锚点 0px 漂移算法，非旋转走常规仿射映射）
    if !handle.is_box_resize_handle() {
        return out;
    }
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

    // 文本框左右边拉伸同步更新软换行最大宽度（D-13 领域层不变量）
    if out.tool == MarkupTool::Text
        && !out.is_curved_text
        && matches!(handle, SelectionHandle::Left | SelectionHandle::Right)
    {
        out.has_custom_text_width = true;
        out.text_max_width = nw as f32;
    }

    // 矩形/聚光灯缩放后夹紧圆角不超过新短边的一半
    if out.supports_corner_radius_handles() {
        let max_r = (nw.min(nh) as f32 * 0.5).max(0.0);
        if out.corner_radius > max_r {
            out.corner_radius = max_r;
        }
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

/// 根据命中的手柄与增量 `(dx, dy)` 对图元应用无失真平移、端点移动或控制柄缩放（SPEC §2.2.5 向后兼容入口）。
pub fn apply_element_drag_handle(
    elem: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
) -> MarkupElement {
    apply_element_drag_handle_with_options(elem, handle, dx, dy, ElementDragOptions::default())
}

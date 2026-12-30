//! DPI 尺度与纵横比双重不变的轨迹拓扑与方框几何引擎。
//!
//! 严格对照原 C++ `src/gesture/GestureScaleInvariantGeometry.h` 完整移植：
//! - 零 Win32 耦合纯几何原语（`TrackPoint`, `ShapeSamplePoint`, `ScreenRect`）；
//! - 迭代式 Ramer-Douglas-Peucker 折线骨架化与双尺度拓扑度量（兼容负坐标与闭合框）；
//! - 单位方框 `[0,1]x[0,1]` 32 点等弧长重采样与 6 项矩形几何判别（热路径零堆分配）。

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::constants::GESTURE_SHAPE_SAMPLE_COUNT;

/// 物理像素轨迹点（完整支持多屏负坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackPoint {
    pub x: i32,
    pub y: i32,
}

impl TrackPoint {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// 归一化二维形状采样点。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ShapeSamplePoint {
    pub x: f64,
    pub y: f64,
}

impl ShapeSamplePoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// 物理屏幕矩形（兼容负坐标多屏）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    #[inline]
    pub const fn is_valid(&self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    #[inline]
    pub const fn contains(&self, pt: TrackPoint) -> bool {
        pt.x >= self.left && pt.x < self.right && pt.y >= self.top && pt.y < self.bottom
    }
}

/// 单位方框 `[0,1]x[0,1]` 尺度/纵横比双重不变矩形几何分析结果。
#[derive(Debug, Clone, Copy)]
pub struct ScaleInvariantBoxMetrics {
    pub is_valid_box: bool,
    pub unit_norm: [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    pub unit_perimeter: f64,
    pub unit_closure_dist: f64,
    pub mean_border_dist: f64,
    pub min_edge_coverage: f64,
    pub avg_corner_dist: f64,
    pub best_three_corner_dist: f64,
    pub signed_area_abs: f64,
    pub axis_aligned_fraction: f64,
    pub aspect_ratio: f64,
}

impl Default for ScaleInvariantBoxMetrics {
    fn default() -> Self {
        Self {
            is_valid_box: false,
            unit_norm: [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT],
            unit_perimeter: 0.0,
            unit_closure_dist: 1.414,
            mean_border_dist: 1.0,
            min_edge_coverage: 0.0,
            avg_corner_dist: 1.0,
            best_three_corner_dist: 1.0,
            signed_area_abs: 0.0,
            axis_aligned_fraction: 0.0,
            aspect_ratio: 0.0,
        }
    }
}

/// 双尺度路径拓扑度量（全局尺度不变 RDP 骨架 + 尾段 420dp 局部降噪窗口）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PathTopologyMetrics {
    pub total_abs_turn_deg: f64,
    pub significant_turns: usize,
    pub tail_abs_turn_deg: f64,
    pub tail_path_len: f64,
    pub tail_bbox_diag: f64,
    pub coarse_count: usize,
}

/// 钳制手势 DPI 缩放因子至 `[1.0, 4.0]`。
#[inline]
pub fn clamp_gesture_dpi_scale(dpi_scale: f64) -> f64 {
    if !dpi_scale.is_finite() {
        return 1.0;
    }
    dpi_scale.clamp(1.0, 4.0)
}

/// 计算经 DPI 归一化后的物理最小方向段距离（兼顾 4K 缩放与历史大值平滑上限）。
#[inline]
pub fn compute_scaled_gesture_min_segment_px(min_seg_dp: i32, dpi_scale: f64) -> f64 {
    let s = clamp_gesture_dpi_scale(dpi_scale);
    let base = min_seg_dp.max(1) as f64;
    if s <= 1.01 {
        return base;
    }
    if base <= 32.0 {
        return base * s;
    }
    (base * s).min(base.max(32.0 * s + (base - 32.0) * 0.5))
}

#[inline]
pub(crate) fn shape_dist(a: ShapeSamplePoint, b: ShapeSamplePoint) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

#[inline]
pub(crate) fn vector_angle_deg_screen(dx: f64, dy: f64) -> f64 {
    let mut rad = (-dy).atan2(dx);
    if rad < 0.0 {
        rad += 2.0 * PI;
    }
    rad * 180.0 / PI
}

#[inline]
pub(crate) fn unsigned_angle_delta_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b).abs() % 360.0;
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

#[inline]
pub(crate) fn signed_angle_delta_deg(prev_deg: f64, next_deg: f64) -> f64 {
    let mut diff = (next_deg - prev_deg + 180.0) % 360.0;
    if diff < 0.0 {
        diff += 360.0;
    }
    diff - 180.0
}

#[inline]
pub(crate) fn point_to_segment_distance(
    px: f64,
    py: f64,
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
) -> f64 {
    let abx = bx - ax;
    let aby = by - ay;
    let ab2 = abx * abx + aby * aby;
    if ab2 <= 1e-12 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / ab2).clamp(0.0, 1.0);
    (px - (ax + t * abx)).hypot(py - (ay + t * aby))
}

/// 迭代式 Ramer-Douglas-Peucker 折线骨架化（零递归风险，兼容首尾重合闭合框与负坐标）。
pub fn simplify_polyline_rdp(
    pts: &[TrackPoint],
    start_range: usize,
    end_range_inclusive: usize,
    eps: f64,
) -> Vec<TrackPoint> {
    if pts.is_empty() || start_range >= pts.len() {
        return Vec::new();
    }
    let end_idx = end_range_inclusive.min(pts.len() - 1);
    if end_idx <= start_range {
        return vec![pts[start_range]];
    }
    let count = end_idx - start_range + 1;
    if count <= 2 {
        return vec![pts[start_range], pts[end_idx]];
    }

    let mut keep = vec![0u8; count];
    keep[0] = 1;
    keep[count - 1] = 1;

    let mut stack = Vec::with_capacity(32);
    stack.push((0usize, count - 1));

    while let Some((lo, hi)) = stack.pop() {
        if hi <= lo + 1 {
            continue;
        }
        let ax = pts[start_range + lo].x as f64;
        let ay = pts[start_range + lo].y as f64;
        let bx = pts[start_range + hi].x as f64;
        let by = pts[start_range + hi].y as f64;

        let mut max_dist = -1.0f64;
        let mut split_idx = lo;
        for i in (lo + 1)..hi {
            let d = point_to_segment_distance(
                pts[start_range + i].x as f64,
                pts[start_range + i].y as f64,
                ax,
                ay,
                bx,
                by,
            );
            if d > max_dist {
                max_dist = d;
                split_idx = i;
            }
        }
        if max_dist > eps && split_idx > lo && split_idx < hi {
            keep[split_idx] = 1;
            stack.push((lo, split_idx));
            stack.push((split_idx, hi));
        }
    }

    let mut verts = Vec::with_capacity(24);
    for (i, &k) in keep.iter().enumerate() {
        if k != 0 {
            verts.push(pts[start_range + i]);
        }
    }
    verts
}

/// 计算双尺度路径拓扑度量（全局尺度不变 RDP 骨架 + 尾段 420dp 局部降噪窗口）。
pub fn compute_scale_invariant_path_topology(
    raw_points: &[TrackPoint],
    step_min_px: f64,
    dpi_scale: f64,
) -> PathTopologyMetrics {
    let mut m = PathTopologyMetrics::default();
    if raw_points.len() < 3 {
        return m;
    }
    let s = clamp_gesture_dpi_scale(dpi_scale);

    let (mut min_x, mut max_x) = (raw_points[0].x, raw_points[0].x);
    let (mut min_y, mut max_y) = (raw_points[0].y, raw_points[0].y);
    for p in &raw_points[1..] {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let bbox_diag = ((max_x - min_x) as f64).hypot((max_y - min_y) as f64);

    let global_eps = (6.0 * s).max(bbox_diag * 0.024);
    let global_verts = simplify_polyline_rdp(raw_points, 0, raw_points.len() - 1, global_eps);
    m.coarse_count = global_verts.len();

    if global_verts.len() >= 3 {
        let mut angles = Vec::with_capacity(global_verts.len() - 1);
        for w in global_verts.windows(2) {
            let dx = (w[1].x - w[0].x) as f64;
            let dy = (w[1].y - w[0].y) as f64;
            if dx.hypot(dy) >= 1.0 {
                angles.push(vector_angle_deg_screen(dx, dy));
            }
        }
        let mut signed_accum = 0.0f64;
        for w in angles.windows(2) {
            let signed_diff = signed_angle_delta_deg(w[0], w[1]);
            m.total_abs_turn_deg += signed_diff.abs();
            if signed_accum * signed_diff < 0.0 {
                signed_accum = signed_diff;
            } else {
                signed_accum += signed_diff;
            }
            if signed_accum.abs() >= 55.0 {
                m.significant_turns += 1;
                signed_accum = 0.0;
            }
        }
    }

    let eff_step = (step_min_px * s).max(4.0);
    let max_tail_window_px = 420.0 * s;
    let mut tail_coarse = Vec::with_capacity(raw_points.len().min(256));
    tail_coarse.push(*raw_points.last().unwrap());
    let mut tail_accum = 0.0f64;

    for i in (1..raw_points.len()).rev() {
        let cand = raw_points[i - 1];
        let back = *tail_coarse.last().unwrap();
        let d = ((cand.x - back.x) as f64).hypot((cand.y - back.y) as f64);
        if (d >= eff_step || i == 1) && d >= 1.0 {
            tail_coarse.push(cand);
            tail_accum += d;
            if tail_accum >= max_tail_window_px {
                break;
            }
        }
    }

    if tail_coarse.len() >= 3 {
        tail_coarse.reverse();
        let (mut t_min_x, mut t_max_x) = (tail_coarse[0].x, tail_coarse[0].x);
        let (mut t_min_y, mut t_max_y) = (tail_coarse[0].y, tail_coarse[0].y);
        let mut tail_len = 0.0f64;
        for w in tail_coarse.windows(2) {
            tail_len += ((w[1].x - w[0].x) as f64).hypot((w[1].y - w[0].y) as f64);
            t_min_x = t_min_x.min(w[1].x);
            t_max_x = t_max_x.max(w[1].x);
            t_min_y = t_min_y.min(w[1].y);
            t_max_y = t_max_y.max(w[1].y);
        }
        let tail_verts = simplify_polyline_rdp(&tail_coarse, 0, tail_coarse.len() - 1, 6.0 * s);
        let mut tail_turn = 0.0f64;
        let mut prev_ang: Option<f64> = None;
        for w in tail_verts.windows(2) {
            let dx = (w[1].x - w[0].x) as f64;
            let dy = (w[1].y - w[0].y) as f64;
            if dx.hypot(dy) < 1.0 {
                continue;
            }
            let ang = vector_angle_deg_screen(dx, dy);
            if let Some(pa) = prev_ang {
                tail_turn += unsigned_angle_delta_deg(pa, ang);
            }
            prev_ang = Some(ang);
        }
        m.tail_abs_turn_deg = tail_turn;
        m.tail_path_len = tail_len;
        m.tail_bbox_diag = ((t_max_x - t_min_x) as f64).hypot((t_max_y - t_min_y) as f64);
    }

    m
}

/// 对任意物理尺寸与纵横比的原始轨迹执行单位框 `[0,1]x[0,1]` 矩形几何分析（零堆分配）。
pub fn analyze_scale_invariant_box(
    raw_points: &[TrackPoint],
    min_segment_distance: i32,
    dpi_scale: f64,
) -> ScaleInvariantBoxMetrics {
    let mut out = ScaleInvariantBoxMetrics::default();
    if raw_points.len() < 4 {
        return out;
    }

    let s = clamp_gesture_dpi_scale(dpi_scale);
    let (mut min_x, mut max_x) = (raw_points[0].x, raw_points[0].x);
    let (mut min_y, mut max_y) = (raw_points[0].y, raw_points[0].y);
    for p in &raw_points[1..] {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }

    let bbox_w = (max_x - min_x) as f64;
    let bbox_h = (max_y - min_y) as f64;
    let min_dim = bbox_w.min(bbox_h);
    let max_dim = bbox_w.max(bbox_h);
    let min_required_edge =
        (compute_scaled_gesture_min_segment_px(min_segment_distance, s) * 1.1).max(28.0 * s);
    if max_dim < 1.0 || min_dim < min_required_edge {
        return out;
    }
    out.aspect_ratio = min_dim / max_dim;
    if out.aspect_ratio < 0.14 {
        return out;
    }

    let to_unit = |pt: TrackPoint| ShapeSamplePoint {
        x: (pt.x - min_x) as f64 / bbox_w,
        y: (pt.y - min_y) as f64 / bbox_h,
    };

    let mut unit_total_len = 0.0;
    let mut prev_u = to_unit(raw_points[0]);
    for &pt in &raw_points[1..] {
        let curr_u = to_unit(pt);
        unit_total_len += shape_dist(prev_u, curr_u);
        prev_u = curr_u;
    }
    if !unit_total_len.is_finite() || unit_total_len < 1e-4 {
        return out;
    }
    out.unit_perimeter = unit_total_len;

    let mut u32_pts = [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT];
    let step = unit_total_len / (GESTURE_SHAPE_SAMPLE_COUNT - 1) as f64;
    u32_pts[0] = to_unit(raw_points[0]);
    let mut out_idx = 1usize;
    let mut accum = 0.0;
    let mut prev = u32_pts[0];

    for &pt in &raw_points[1..] {
        if out_idx >= GESTURE_SHAPE_SAMPLE_COUNT {
            break;
        }
        let curr = to_unit(pt);
        let mut seg_len = shape_dist(prev, curr);
        while seg_len > 1e-9 && accum + seg_len >= step && out_idx < GESTURE_SHAPE_SAMPLE_COUNT {
            let remain = step - accum;
            let t = remain / seg_len;
            let interp = ShapeSamplePoint {
                x: prev.x + (curr.x - prev.x) * t,
                y: prev.y + (curr.y - prev.y) * t,
            };
            u32_pts[out_idx] = interp;
            out_idx += 1;
            prev = interp;
            seg_len = shape_dist(prev, curr);
            accum = 0.0;
        }
        accum += seg_len;
        prev = curr;
    }
    let last_u = to_unit(*raw_points.last().unwrap());
    while out_idx < GESTURE_SHAPE_SAMPLE_COUNT {
        u32_pts[out_idx] = last_u;
        out_idx += 1;
    }

    out.unit_closure_dist = shape_dist(u32_pts[0], u32_pts[GESTURE_SHAPE_SAMPLE_COUNT - 1]);
    let border_sum: f64 = u32_pts
        .iter()
        .map(|p| p.x.min(1.0 - p.x).min(p.y.min(1.0 - p.y)))
        .sum();
    out.mean_border_dist = border_sum / GESTURE_SHAPE_SAMPLE_COUNT as f64;

    let (mut edge_top, mut edge_bot, mut edge_left, mut edge_right) = (0.0, 0.0, 0.0, 0.0);
    let (mut aligned_segs, mut valid_segs) = (0usize, 0usize);
    let mut area_twice = 0.0;

    for i in 0..(GESTURE_SHAPE_SAMPLE_COUNT - 1) {
        let dx = u32_pts[i + 1].x - u32_pts[i].x;
        let dy = u32_pts[i + 1].y - u32_pts[i].y;
        area_twice += u32_pts[i].x * u32_pts[i + 1].y - u32_pts[i + 1].x * u32_pts[i].y;
        let len = dx.hypot(dy);
        if len <= 1e-6 {
            continue;
        }
        valid_segs += 1;
        let adx = dx.abs();
        let ady = dy.abs();
        if adx.max(ady) / len >= 0.87 {
            aligned_segs += 1;
        }
        let mx = 0.5 * (u32_pts[i].x + u32_pts[i + 1].x);
        let my = 0.5 * (u32_pts[i].y + u32_pts[i + 1].y);
        if adx >= ady {
            if my <= 0.26 {
                edge_top += len;
            } else if my >= 0.74 {
                edge_bot += len;
            }
        } else if mx <= 0.26 {
            edge_left += len;
        } else if mx >= 0.74 {
            edge_right += len;
        }
    }
    let last = u32_pts[GESTURE_SHAPE_SAMPLE_COUNT - 1];
    area_twice += last.x * u32_pts[0].y - u32_pts[0].x * last.y;
    out.signed_area_abs = area_twice.abs() * 0.5;
    out.min_edge_coverage = edge_top.min(edge_bot).min(edge_left.min(edge_right));
    out.axis_aligned_fraction = if valid_segs > 0 {
        aligned_segs as f64 / valid_segs as f64
    } else {
        0.0
    };

    const CORNERS: [ShapeSamplePoint; 4] = [
        ShapeSamplePoint::new(0.0, 0.0),
        ShapeSamplePoint::new(1.0, 0.0),
        ShapeSamplePoint::new(1.0, 1.0),
        ShapeSamplePoint::new(0.0, 1.0),
    ];
    let mut corner_dists = [2.0f64; 4];
    for (ci, &corner) in CORNERS.iter().enumerate() {
        let mut best = 2.0;
        for &p in &u32_pts {
            let d = shape_dist(p, corner);
            if d < best {
                best = d;
            }
        }
        corner_dists[ci] = best;
    }
    corner_dists.sort_by(|a, b| a.total_cmp(b));
    out.avg_corner_dist = 0.25 * (corner_dists[0] + corner_dists[1] + corner_dists[2] + corner_dists[3]);
    out.best_three_corner_dist = (corner_dists[0] + corner_dists[1] + corner_dists[2]) / 3.0;

    let mut cx = 0.0;
    let mut cy = 0.0;
    for p in &u32_pts {
        cx += p.x;
        cy += p.y;
    }
    cx /= GESTURE_SHAPE_SAMPLE_COUNT as f64;
    cy /= GESTURE_SHAPE_SAMPLE_COUNT as f64;
    let mut sq_sum = 0.0;
    for i in 0..GESTURE_SHAPE_SAMPLE_COUNT {
        out.unit_norm[i].x = u32_pts[i].x - cx;
        out.unit_norm[i].y = u32_pts[i].y - cy;
        sq_sum += out.unit_norm[i].x * out.unit_norm[i].x + out.unit_norm[i].y * out.unit_norm[i].y;
    }
    let rms = (sq_sum / GESTURE_SHAPE_SAMPLE_COUNT as f64).sqrt();
    if !rms.is_finite() || rms < 1e-4 {
        return out;
    }
    for p in &mut out.unit_norm {
        p.x /= rms;
        p.y /= rms;
    }

    out.is_valid_box = (3.25..=5.20).contains(&out.unit_perimeter)
        && out.unit_closure_dist <= 0.48
        && out.mean_border_dist <= 0.14
        && out.min_edge_coverage >= 0.42
        && out.avg_corner_dist <= 0.165
        && out.best_three_corner_dist <= 0.145
        && out.signed_area_abs >= 0.62
        && out.axis_aligned_fraction >= 0.65;
    out
}

/// 计算原始轨迹点的精确物理屏幕坐标包围盒。
pub fn compute_track_points_screen_bounds(pts: &[TrackPoint]) -> ScreenRect {
    if pts.len() < 2 {
        return ScreenRect::default();
    }
    let (mut min_x, mut max_x) = (pts[0].x, pts[0].x);
    let (mut min_y, mut max_y) = (pts[0].y, pts[0].y);
    for p in &pts[1..] {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    ScreenRect::new(min_x, min_y, max_x, max_y)
}

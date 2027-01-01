//! 自定义轮廓箭头网格与波浪/三次贝塞尔曲线几何 SSOT (`arrows.rs`)。
//!
//! 供 CPU `tiny-skia` 离线光栅化 (`rasterizer.rs`) 与 GPU Direct2D 实时预览 (`markup_d2d.rs`)
//! 100% 共享轮廓几何，保证所见即所得与松手零跳变。

use std::f32::consts::PI;

use crate::curved_text::resolve_curved_text_points_i;
use crate::types::{MarkupElement, PointI};

/// 6 顶点渐变锥形尖尾箭头几何网格（D2D 预览与 tiny-skia 导出 SSOT）。
#[derive(Debug, Clone, Copy)]
pub struct TaperedArrowMesh {
    pub vertices: [(f32, f32); 6],
    pub valid: bool,
}

/// 构造 6 顶点锥形尖尾箭头精确闭合轮廓（1:1 对齐 C++ `MarkupArrowGeometry.h`）。
pub fn build_tapered_arrow_mesh(
    tail: (f32, f32),
    tip: (f32, f32),
    stroke_width: f32,
) -> TaperedArrowMesh {
    if !tail.0.is_finite() || !tail.1.is_finite() || !tip.0.is_finite() || !tip.1.is_finite() {
        return TaperedArrowMesh {
            vertices: [(0.0, 0.0); 6],
            valid: false,
        };
    }
    let sw = if stroke_width.is_finite() {
        stroke_width.clamp(1.0, 128.0)
    } else {
        2.0
    };
    let dx = tip.0 - tail.0;
    let dy = tip.1 - tail.1;
    let dist = dx.hypot(dy);
    if !dist.is_finite() || dist < 1.5 {
        return TaperedArrowMesh {
            vertices: [tail; 6],
            valid: false,
        };
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let nx = -uy;
    let ny = ux;

    let raw_head_len = (sw * 4.8 + 14.0).max(24.0);
    let min_head_len = (dist * 0.48).min(10.0);
    let max_head_len = dist * 0.56;
    let head_len = if max_head_len > min_head_len {
        raw_head_len.clamp(min_head_len, max_head_len)
    } else {
        dist * 0.52
    };

    let raw_wing_half_w = (head_len * 0.56).max(sw * 2.5 + 6.0);
    let wing_half_w = raw_wing_half_w.min((head_len * 0.58).max(dist * 0.42));

    let min_neck_half_w = (wing_half_w * 0.46).min(sw * 0.85 + 2.0);
    let max_neck_half_w = wing_half_w * 0.52;
    let raw_neck_half_w = (wing_half_w * 0.44).max(sw * 1.35 + 3.2);
    let neck_half_w = if max_neck_half_w > min_neck_half_w {
        raw_neck_half_w.clamp(min_neck_half_w, max_neck_half_w)
    } else {
        wing_half_w * 0.44
    };

    let wing_back = head_len.min(dist * 0.88);
    let neck_back = wing_back * 0.78;
    let neck_base = (tip.0 - ux * neck_back, tip.1 - uy * neck_back);
    let wing_base = (tip.0 - ux * wing_back, tip.1 - uy * wing_back);

    TaperedArrowMesh {
        vertices: [
            tail,
            (neck_base.0 + nx * neck_half_w, neck_base.1 + ny * neck_half_w),
            (wing_base.0 + nx * wing_half_w, wing_base.1 + ny * wing_half_w),
            tip,
            (wing_base.0 - nx * wing_half_w, wing_base.1 - ny * wing_half_w),
            (neck_base.0 - nx * neck_half_w, neck_base.1 - ny * neck_half_w),
        ],
        valid: true,
    }
}

/// 弧形渐隐扫掠箭头网格（`ArrowStyle::SweepFade`）。
#[derive(Debug, Clone)]
pub struct SweepFadeArrowMesh {
    pub outline: Vec<(f32, f32)>,
    pub spine: Vec<(f32, f32)>,
    pub fade_start: (f32, f32),
    pub fade_end: (f32, f32),
    pub opaque_stop: f32,
    pub valid: bool,
}

/// 三次贝塞尔丝带燕尾箭头网格（`ArrowStyle::CubicRibbon`）。
#[derive(Debug, Clone)]
pub struct CubicRibbonArrowMesh {
    pub outline: Vec<(f32, f32)>,
    pub spine: Vec<(f32, f32)>,
    pub valid: bool,
}

/// 解析 `SweepFade` 默认 3 控制点 `[P0, Ctrl, P2]`。
pub fn resolve_sweep_fade_points(elem: &MarkupElement) -> [(f32, f32); 3] {
    let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let p2 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
    if elem.pen_points.len() == 3 {
        let c = elem.pen_points[1];
        return [p0, (c.x as f32, c.y as f32), p2];
    }
    let dx = p2.0 - p0.0;
    let dy = p2.1 - p0.1;
    let dist = dx.hypot(dy);
    if dist < 4.0 {
        return [p0, ((p0.0 + p2.0) * 0.5, (p0.1 + p2.1) * 0.5), p2];
    }
    let mut nx = -dy / dist;
    let mut ny = dx / dist;
    if ny > 0.0 {
        nx = -nx;
        ny = -ny;
    }
    let arch = (dist * 0.24).clamp(12.0, 76.0);
    let mx = (p0.0 + p2.0) * 0.5;
    let my = (p0.1 + p2.1) * 0.5;
    [p0, (mx + nx * arch * 2.0, my + ny * arch * 2.0), p2]
}

/// 解析 `CubicRibbon` 默认 4 控制点 `[P0, C1, C2, P3]`。
pub fn resolve_cubic_ribbon_points(elem: &MarkupElement) -> [(f32, f32); 4] {
    let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let p3 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
    if elem.pen_points.len() >= 4 {
        let c1 = elem.pen_points[1];
        let c2 = elem.pen_points[2];
        return [p0, (c1.x as f32, c1.y as f32), (c2.x as f32, c2.y as f32), p3];
    }
    let dx = p3.0 - p0.0;
    let dy = p3.1 - p0.1;
    let dist = dx.hypot(dy);
    if dist < 4.0 {
        return [
            p0,
            (p0.0 + dx * 0.33, p0.1 + dy * 0.33),
            (p0.0 + dx * 0.67, p0.1 + dy * 0.67),
            p3,
        ];
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let nx = -uy;
    let ny = ux;
    let sway = (dist * 0.32).clamp(18.0, 96.0);
    [
        p0,
        (p0.0 + dx * 0.36 + nx * sway, p0.1 + dy * 0.36 + ny * sway),
        (p0.0 + dx * 0.64 - nx * sway, p0.1 + dy * 0.64 - ny * sway),
        p3,
    ]
}

fn compute_arc_lengths(pts: &[(f32, f32)]) -> Vec<f32> {
    let mut cum = vec![0.0f32; pts.len()];
    for i in 1..pts.len() {
        cum[i] = cum[i - 1] + (pts[i].0 - pts[i - 1].0).hypot(pts[i].1 - pts[i - 1].1);
    }
    cum
}

fn interp_spine(pts: &[(f32, f32)], cum: &[f32], dist: f32) -> (f32, f32) {
    if pts.is_empty() {
        return (0.0, 0.0);
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total <= 1e-5 {
        return pts[0];
    }
    let d = dist.clamp(0.0, total);
    let idx = cum.partition_point(|&v| v < d);
    if idx == 0 {
        return pts[0];
    }
    if idx >= pts.len() {
        return *pts.last().unwrap();
    }
    let seg = cum[idx] - cum[idx - 1];
    let r = if seg > 1e-5 {
        ((d - cum[idx - 1]) / seg).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (
        pts[idx - 1].0 + (pts[idx].0 - pts[idx - 1].0) * r,
        pts[idx - 1].1 + (pts[idx].1 - pts[idx - 1].1) * r,
    )
}

struct SpineFrame {
    pos: (f32, f32),
    tan: (f32, f32),
    norm: (f32, f32),
    kappa: f32,
}

fn sample_spine_frame(pts: &[(f32, f32)], cum: &[f32], s: f32) -> SpineFrame {
    let total = *cum.last().unwrap_or(&0.0);
    if pts.len() < 2 || total <= 1e-4 {
        return SpineFrame {
            pos: (0.0, 0.0),
            tan: (1.0, 0.0),
            norm: (0.0, 1.0),
            kappa: 0.0,
        };
    }
    let ds = (total * 0.06).min(3.5);
    let sc = s.clamp(0.0, total);
    let p_prev = interp_spine(pts, cum, (sc - ds).max(0.0));
    let p_cur = interp_spine(pts, cum, sc);
    let p_next = interp_spine(pts, cum, (sc + ds).min(total));

    let mut tx = p_next.0 - p_prev.0;
    let mut ty = p_next.1 - p_prev.1;
    let tn = tx.hypot(ty);
    if tn > 1e-5 {
        tx /= tn;
        ty /= tn;
    } else {
        tx = 1.0;
        ty = 0.0;
    }
    let mut kappa = 0.0f32;
    if sc > ds * 0.5 && sc < total - ds * 0.5 {
        let v1 = (p_cur.0 - p_prev.0, p_cur.1 - p_prev.1);
        let v2 = (p_next.0 - p_cur.0, p_next.1 - p_cur.1);
        let l1 = v1.0.hypot(v1.1);
        let l2 = v2.0.hypot(v2.1);
        if l1 > 1e-4 && l2 > 1e-4 {
            let (u1x, u1y) = (v1.0 / l1, v1.1 / l1);
            let (u2x, u2y) = (v2.0 / l2, v2.1 / l2);
            let cross = u1x * u2y - u1y * u2x;
            let dot = (u1x * u2x + u1y * u2y).clamp(-1.0, 1.0);
            kappa = cross.atan2(dot) / (0.5 * (l1 + l2));
        }
    }
    SpineFrame {
        pos: p_cur,
        tan: (tx, ty),
        norm: (-ty, tx),
        kappa,
    }
}

fn sanitize_offset_track(track: &mut [(f32, f32)]) {
    if track.len() < 4 {
        return;
    }
    for _ in 0..2 {
        for i in 1..track.len() - 1 {
            let ax = track[i].0 - track[i - 1].0;
            let ay = track[i].1 - track[i - 1].1;
            let bx = track[i + 1].0 - track[i].0;
            let by = track[i + 1].1 - track[i].1;
            let la = ax.hypot(ay);
            let lb = bx.hypot(by);
            if la > 1e-4 && lb > 1e-4 && (ax * bx + ay * by) / (la * lb) < -0.55 {
                track[i].0 = 0.5 * (track[i - 1].0 + track[i + 1].0);
                track[i].1 = 0.5 * (track[i - 1].1 + track[i + 1].1);
            }
        }
    }
}

/// 构造 `ArrowStyle::SweepFade` 弧形渐隐扫掠箭头精确闭合轮廓。
pub fn build_sweep_fade_arrow_mesh(
    p0: (f32, f32),
    ctrl: (f32, f32),
    p2: (f32, f32),
    thickness: f32,
) -> SweepFadeArrowMesh {
    let steps_spine = 44usize;
    let mut spine = Vec::with_capacity(steps_spine + 1);
    for i in 0..=steps_spine {
        let t = i as f32 / steps_spine as f32;
        let u = 1.0 - t;
        spine.push((
            u * u * p0.0 + 2.0 * u * t * ctrl.0 + t * t * p2.0,
            u * u * p0.1 + 2.0 * u * t * ctrl.1 + t * t * p2.1,
        ));
    }
    let cum = compute_arc_lengths(&spine);
    let total_len = *cum.last().unwrap_or(&0.0);
    if total_len < 6.0 {
        return SweepFadeArrowMesh {
            outline: Vec::new(),
            spine,
            fade_start: p0,
            fade_end: p2,
            opaque_stop: 0.68,
            valid: false,
        };
    }

    let t = thickness.max(2.0);
    let head_max = (total_len * 0.44).max(2.0);
    let head_len = (t * 5.2).max(22.0).clamp(14.0f32.min(head_max), head_max);
    let head_wing_half_w = head_len * 0.56;
    let shaft_end_dist = (total_len - head_len * 0.64).max(2.0);
    let tail_max = (total_len * 0.20).max(1.0);
    let tail_half_w = (t * 2.75).max(11.0).clamp(8.0f32.min(tail_max), tail_max);
    let neck_max = (head_wing_half_w * 0.34).max(0.5);
    let neck_half_w = (t * 0.62).max(2.2).clamp(1.8f32.min(neck_max), neck_max);

    let steps = 32usize;
    let mut left_track = Vec::with_capacity(steps + 1);
    let mut right_track = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let SpineFrame { pos, norm, kappa, .. } = sample_spine_frame(&spine, &cum, u * shaft_end_dist);
        let ease = u.powf(0.72);
        let base_hw = tail_half_w * (1.0 - ease) + neck_half_w * ease;
        let (mut lw, mut rw) = (base_hw, base_hw);
        let k_abs = kappa.abs();
        if k_abs > 1e-4 {
            let max_in = 0.82 / k_abs;
            if kappa > 0.0 {
                lw = lw.min(max_in);
            } else {
                rw = rw.min(max_in);
            }
        }
        left_track.push((pos.0 + norm.0 * lw, pos.1 + norm.1 * lw));
        right_track.push((pos.0 - norm.0 * rw, pos.1 - norm.1 * rw));
    }
    sanitize_offset_track(&mut left_track);
    sanitize_offset_track(&mut right_track);

    let tip = *spine.last().unwrap();
    let SpineFrame { pos: ref_pos, tan: ref_tan, .. } = sample_spine_frame(
        &spine,
        &cum,
        (total_len - (head_len * 0.55).min(total_len * 0.26)).max(0.0),
    );
    let (mut etx, mut ety) = (tip.0 - ref_pos.0, tip.1 - ref_pos.1);
    let etn = etx.hypot(ety);
    if etn > 1e-4 {
        etx /= etn;
        ety /= etn;
    } else {
        etx = ref_tan.0;
        ety = ref_tan.1;
    }
    let (enx, eny) = (-ety, etx);
    let wing_base = (tip.0 - etx * head_len, tip.1 - ety * head_len);
    let mut outline = Vec::with_capacity(left_track.len() + right_track.len() + 3);
    outline.extend_from_slice(&left_track);
    outline.push((wing_base.0 + enx * head_wing_half_w, wing_base.1 + eny * head_wing_half_w));
    outline.push(tip);
    outline.push((wing_base.0 - enx * head_wing_half_w, wing_base.1 - eny * head_wing_half_w));
    for p in right_track.iter().rev() {
        outline.push(*p);
    }

    SweepFadeArrowMesh {
        valid: outline.len() >= 6,
        outline,
        spine,
        fade_start: p0,
        fade_end: tip,
        opaque_stop: 0.66,
    }
}

/// 构造 `ArrowStyle::CubicRibbon` 三次贝塞尔 S 形丝带燕尾箭头精确闭合轮廓。
pub fn build_cubic_ribbon_arrow_mesh(
    p0: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    p3: (f32, f32),
    thickness: f32,
) -> CubicRibbonArrowMesh {
    let steps_spine = 56usize;
    let mut spine = Vec::with_capacity(steps_spine + 1);
    for i in 0..=steps_spine {
        let t = i as f32 / steps_spine as f32;
        let u = 1.0 - t;
        let (u2, t2) = (u * u, t * t);
        spine.push((
            u2 * u * p0.0 + 3.0 * u2 * t * c1.0 + 3.0 * u * t2 * c2.0 + t2 * t * p3.0,
            u2 * u * p0.1 + 3.0 * u2 * t * c1.1 + 3.0 * u * t2 * c2.1 + t2 * t * p3.1,
        ));
    }
    let cum = compute_arc_lengths(&spine);
    let total_len = *cum.last().unwrap_or(&0.0);
    if total_len < 6.0 {
        return CubicRibbonArrowMesh {
            outline: Vec::new(),
            spine,
            valid: false,
        };
    }

    let t = thickness.max(2.0);
    let head_max = (total_len * 0.42).max(2.0);
    let head_len = (t * 5.6).max(24.0).clamp(14.0f32.min(head_max), head_max);
    let head_wing_half_w = head_len * 0.56;
    let shaft_end_dist = (total_len - head_len * 0.66).max(2.0);
    let tail_max = (total_len * 0.16).max(1.0);
    let tail_half_w = (t * 2.55).max(10.0).clamp(6.5f32.min(tail_max), tail_max);
    let neck_max = (head_wing_half_w * 0.42).max(0.5);
    let neck_half_w = (t * 1.05).max(3.6).clamp(2.6f32.min(neck_max), neck_max);

    let steps = 40usize;
    let mut left_track = Vec::with_capacity(steps + 1);
    let mut right_track = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let SpineFrame { pos, norm, kappa, .. } = sample_spine_frame(&spine, &cum, u * shaft_end_dist);
        let smooth_u = u * u * (3.0 - 2.0 * u);
        let base_hw = tail_half_w * (1.0 - smooth_u) + neck_half_w * smooth_u;
        let (mut lw, mut rw) = (base_hw, base_hw);
        let k_abs = kappa.abs();
        if k_abs > 1e-4 {
            let max_in = 0.80 / k_abs;
            if kappa > 0.0 {
                lw = lw.min(max_in);
            } else {
                rw = rw.min(max_in);
            }
        }
        left_track.push((pos.0 + norm.0 * lw, pos.1 + norm.1 * lw));
        right_track.push((pos.0 - norm.0 * rw, pos.1 - norm.1 * rw));
    }
    sanitize_offset_track(&mut left_track);
    sanitize_offset_track(&mut right_track);

    let SpineFrame { pos: start_pos, tan: start_tan, .. } = sample_spine_frame(&spine, &cum, 0.0);
    let notch_depth = (shaft_end_dist * 0.24).min((tail_half_w * 1.25).max(6.5));
    let tail_notch = (start_pos.0 + start_tan.0 * notch_depth, start_pos.1 + start_tan.1 * notch_depth);
    let tail_flare = notch_depth * 0.35;
    if !left_track.is_empty() && !right_track.is_empty() {
        left_track[0].0 -= start_tan.0 * tail_flare;
        left_track[0].1 -= start_tan.1 * tail_flare;
        right_track[0].0 -= start_tan.0 * tail_flare;
        right_track[0].1 -= start_tan.1 * tail_flare;
    }

    let tip = *spine.last().unwrap();
    let SpineFrame { pos: ref_pos, tan: ref_tan, .. } = sample_spine_frame(
        &spine,
        &cum,
        (total_len - (head_len * 0.50).min(total_len * 0.24)).max(0.0),
    );
    let (mut etx, mut ety) = (tip.0 - ref_pos.0, tip.1 - ref_pos.1);
    let etn = etx.hypot(ety);
    if etn > 1e-4 {
        etx /= etn;
        ety /= etn;
    } else {
        etx = ref_tan.0;
        ety = ref_tan.1;
    }
    let (enx, eny) = (-ety, etx);
    let wing_base = (tip.0 - etx * head_len, tip.1 - ety * head_len);
    let mut outline = Vec::with_capacity(left_track.len() + right_track.len() + 4);
    outline.extend_from_slice(&left_track);
    outline.push((wing_base.0 + enx * head_wing_half_w, wing_base.1 + eny * head_wing_half_w));
    outline.push(tip);
    outline.push((wing_base.0 - enx * head_wing_half_w, wing_base.1 - eny * head_wing_half_w));
    for p in right_track.iter().rev() {
        outline.push(*p);
    }
    outline.push(tail_notch);

    CubicRibbonArrowMesh {
        valid: outline.len() >= 7,
        outline,
        spine,
    }
}

/// 生成波浪线采样点序列（供 `tiny-skia` 与 Direct2D 共享）。
pub fn eval_wavy_points(
    p0: (f32, f32),
    p1: (f32, f32),
    amplitude: f32,
    wavelength: f32,
) -> Vec<(f32, f32)> {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let len = dx.hypot(dy);
    if len < 1.0 {
        return Vec::new();
    }
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);
    let steps = ((len / 2.0).ceil() as usize).clamp(8, 512);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let dist = t * len;
        let wave = (dist * 2.0 * PI / wavelength.max(4.0)).sin() * amplitude;
        pts.push((p0.0 + ux * dist + nx * wave, p0.1 + uy * dist + ny * wave));
    }
    pts
}

/// 解析曲面文字的三次贝塞尔控制点 `[P0, C1, C2, P3]`（委托 `curved_text` 拱形算法）。
pub fn eval_curved_text_points(elem: &MarkupElement) -> [PointI; 4] {
    resolve_curved_text_points_i(elem)
}

/// 计算三次贝塞尔曲线在参数 `t in [0, 1]` 处的坐标与切线角度（度）。
#[inline]
pub fn eval_cubic_bezier_frame(pts: &[PointI; 4], t: f32) -> (f32, f32, f32) {
    let u = 1.0 - t;
    let x = u * u * u * pts[0].x as f32
        + 3.0 * u * u * t * pts[1].x as f32
        + 3.0 * u * t * t * pts[2].x as f32
        + t * t * t * pts[3].x as f32;
    let y = u * u * u * pts[0].y as f32
        + 3.0 * u * u * t * pts[1].y as f32
        + 3.0 * u * t * t * pts[2].y as f32
        + t * t * t * pts[3].y as f32;
    let dx = 3.0 * u * u * (pts[1].x - pts[0].x) as f32
        + 6.0 * u * t * (pts[2].x - pts[1].x) as f32
        + 3.0 * t * t * (pts[3].x - pts[2].x) as f32;
    let dy = 3.0 * u * u * (pts[1].y - pts[0].y) as f32
        + 6.0 * u * t * (pts[2].y - pts[1].y) as f32
        + 3.0 * t * t * (pts[3].y - pts[2].y) as f32;
    (x, y, dy.atan2(dx).to_degrees())
}

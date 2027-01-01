//! 曲线文字 (`CurvedText`) 等距弧长查找表、防倒立排版与曲率补偿引擎 (SSOT)。
//!
//! 1:1 移植 `main:src/capture/MarkupCurvedText.h`，供 CPU 导出 (`rasterizer.rs`)、
//! 命中测试 (`hit_test.rs`) 与 GPU Direct2D 实时预览 (`markup_d2d.rs`) 100% 共享。

use t3k_graphics::RectI;

use crate::types::{MarkupElement, PointI, TextAlign};

/// 曲线文字等距弧长采样点。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CurvedPathSample {
    pub x: f32,
    pub y: f32,
    /// 单位阅读方向切线。
    pub tx: f32,
    pub ty: f32,
    /// 单位向上法线（始终指向文字顶部方向）。
    pub nx: f32,
    pub ny: f32,
    /// 带符号曲率（向文字顶部内凹时为负值，用于急弯防字顶挤压补偿）。
    pub curvature: f32,
    /// 距起点的阅读弧长（像素）。
    pub s: f32,
}

/// 单个字簇沿曲线排布后的精确几何定位。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CurvedGlyphPlacement {
    /// 字簇视觉中心（已含底线法向抬升）。
    pub cx: f32,
    pub cy: f32,
    /// 顺时针旋转角度（度）。
    pub angle_deg: f32,
    /// 该字簇前进宽（像素）。
    pub advance: f32,
    /// 对应的弧长中心位置。
    pub s_center: f32,
}

/// 曲线文字等距弧长查找表 (LUT)。
#[derive(Debug, Clone)]
pub struct CurvedPathLut {
    pub cp: [(f32, f32); 4],
    pub points: Vec<(f32, f32)>,
    pub arc_lengths: Vec<f32>,
    pub tangents: Vec<(f32, f32)>,
    pub curvatures: Vec<f32>,
    pub total_length: f32,
    /// 若 `P3.x < P0.x` 且横向跨度主导，文字自动反向沿曲线自左向右排布以防倒立。
    pub reversed_for_readability: bool,
}

impl CurvedPathLut {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.points.len() < 2 || self.total_length < 1e-3
    }

    /// 按阅读方向弧长 `s` 采样位置、单位切线、向上法线与带符号曲率（超界沿端切线平滑外推）。
    pub fn sample(&self, s: f32) -> CurvedPathSample {
        if self.points.is_empty() {
            return CurvedPathSample::default();
        }
        if self.points.len() == 1 || self.total_length < 1e-3 {
            return CurvedPathSample {
                x: self.points[0].0,
                y: self.points[0].1,
                tx: 1.0,
                ty: 0.0,
                nx: 0.0,
                ny: -1.0,
                curvature: 0.0,
                s,
            };
        }

        let eff_s = if self.reversed_for_readability {
            self.total_length - s
        } else {
            s
        };

        let finalize = |px: f32, py: f32, raw_tx: f32, raw_ty: f32, raw_k: f32| -> CurvedPathSample {
            let mut tx = if self.reversed_for_readability { -raw_tx } else { raw_tx };
            let mut ty = if self.reversed_for_readability { -raw_ty } else { raw_ty };
            let t_len = tx.hypot(ty);
            if t_len > 1e-5 {
                tx /= t_len;
                ty /= t_len;
            } else {
                tx = 1.0;
                ty = 0.0;
            }
            // 屏幕坐标系 Y 向下：沿阅读切线 (tx, ty) 左侧（屏幕上方）法向为 (ty, -tx)
            CurvedPathSample {
                x: px,
                y: py,
                tx,
                ty,
                nx: ty,
                ny: -tx,
                curvature: if self.reversed_for_readability { -raw_k } else { raw_k },
                s,
            }
        };

        if eff_s <= 0.0 {
            let p = self.points[0];
            let t = self.tangents[0];
            return finalize(p.0 + t.0 * eff_s, p.1 + t.1 * eff_s, t.0, t.1, self.curvatures[0]);
        }
        if eff_s >= self.total_length {
            let delta = eff_s - self.total_length;
            let p = *self.points.last().unwrap();
            let t = *self.tangents.last().unwrap();
            let k = *self.curvatures.last().unwrap();
            return finalize(p.0 + t.0 * delta, p.1 + t.1 * delta, t.0, t.1, k);
        }

        let mut idx = self.arc_lengths.partition_point(|&v| v < eff_s);
        if idx == 0 {
            idx = 1;
        }
        if idx >= self.arc_lengths.len() {
            idx = self.arc_lengths.len() - 1;
        }
        let s0 = self.arc_lengths[idx - 1];
        let s1 = self.arc_lengths[idx];
        let frac = if s1 > s0 + 1e-5 {
            ((eff_s - s0) / (s1 - s0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let px = self.points[idx - 1].0 + (self.points[idx].0 - self.points[idx - 1].0) * frac;
        let py = self.points[idx - 1].1 + (self.points[idx].1 - self.points[idx - 1].1) * frac;
        let rtx = self.tangents[idx - 1].0 + (self.tangents[idx].0 - self.tangents[idx - 1].0) * frac;
        let rty = self.tangents[idx - 1].1 + (self.tangents[idx].1 - self.tangents[idx - 1].1) * frac;
        let rk = self.curvatures[idx - 1] + (self.curvatures[idx] - self.curvatures[idx - 1]) * frac;
        finalize(px, py, rtx, rty, rk)
    }

    /// 计算点 `(qx, qy)` 到曲线的最小欧氏距离（用于精准命中曲线文字与底线）。
    pub fn distance_to_point(&self, qx: f32, qy: f32) -> f32 {
        if self.points.is_empty() {
            return 1e9;
        }
        if self.points.len() == 1 {
            return (qx - self.points[0].0).hypot(qy - self.points[0].1);
        }
        let mut min_d2 = f32::MAX;
        for w in self.points.windows(2) {
            let (ax, ay) = w[0];
            let (bx, by) = w[1];
            let abx = bx - ax;
            let aby = by - ay;
            let len_sq = abx * abx + aby * aby;
            let t = if len_sq > 1e-6 {
                (((qx - ax) * abx + (qy - ay) * aby) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dx = qx - (ax + abx * t);
            let dy = qy - (ay + aby * t);
            min_d2 = min_d2.min(dx * dx + dy * dy);
        }
        min_d2.sqrt()
    }
}

/// 构造默认 4 点三次贝塞尔曲线文字控制点 `[P0, C1, C2, P3]`（1:1 对齐 `main`）。
pub fn build_default_curved_text_points(
    mut p0: (f32, f32),
    mut p3: (f32, f32),
    default_span: f32,
) -> [(f32, f32); 4] {
    let mut dx = p3.0 - p0.0;
    let mut dy = p3.1 - p0.1;
    let mut dist = dx.hypot(dy);
    if dist < 28.0 {
        let half_w = (default_span * 0.5).max(80.0);
        p0 = (p0.0 - half_w, p0.1 + 18.0);
        p3 = (p0.0 + half_w * 2.0, p0.1);
        dx = p3.0 - p0.0;
        dy = p3.1 - p0.1;
        dist = dx.hypot(dy);
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let mut nx = uy;
    let mut ny = -ux;
    if ny > 0.0 || (ny.abs() < 1e-3 && nx > 0.0) {
        nx = -nx;
        ny = -ny;
    }
    let arch = (dist * 0.24).clamp(18.0, 140.0);
    let c1 = (p0.0 + dx * 0.30 + nx * arch, p0.1 + dy * 0.30 + ny * arch);
    let c2 = (p0.0 + dx * 0.70 + nx * arch, p0.1 + dy * 0.70 + ny * arch);
    [p0, c1, c2, p3]
}

/// 从图元解析 4 点曲线文字控制点（已保存 4 点时原样返回，否则用拱形默认控制点）。
pub fn resolve_curved_text_control_points(elem: &MarkupElement) -> [(f32, f32); 4] {
    if elem.pen_points.len() >= 4 {
        [
            (elem.pen_points[0].x as f32, elem.pen_points[0].y as f32),
            (elem.pen_points[1].x as f32, elem.pen_points[1].y as f32),
            (elem.pen_points[2].x as f32, elem.pen_points[2].y as f32),
            (elem.pen_points[3].x as f32, elem.pen_points[3].y as f32),
        ]
    } else {
        build_default_curved_text_points(
            (elem.start_pt.x as f32, elem.start_pt.y as f32),
            (elem.end_pt.x as f32, elem.end_pt.y as f32),
            260.0 * elem.dpi_scale.clamp(1.0, 4.0),
        )
    }
}

/// 将浮点控制点数组转为整数 `PointI`（供向后兼容接口 `eval_curved_text_points` 使用）。
pub fn resolve_curved_text_points_i(elem: &MarkupElement) -> [PointI; 4] {
    let cp = resolve_curved_text_control_points(elem);
    [
        PointI::new(cp[0].0.round() as i32, cp[0].1.round() as i32),
        PointI::new(cp[1].0.round() as i32, cp[1].1.round() as i32),
        PointI::new(cp[2].0.round() as i32, cp[2].1.round() as i32),
        PointI::new(cp[3].0.round() as i32, cp[3].1.round() as i32),
    ]
}

/// 从 4 控制点构建等距弧长查找表（三次贝塞尔高频采样 + 自动防倒立方向判定）。
pub fn build_curved_path_lut(cp: [(f32, f32); 4], segments: usize) -> CurvedPathLut {
    let segs = segments.clamp(24, 256);
    let mut points: Vec<(f32, f32)> = Vec::with_capacity(segs + 1);
    let mut arc_lengths = Vec::with_capacity(segs + 1);
    let mut tangents = Vec::with_capacity(segs + 1);
    let mut curvatures = Vec::with_capacity(segs + 1);

    let [p0, p1, p2, p3] = cp;
    let mut acc_s = 0.0f32;
    for i in 0..=segs {
        let t = i as f32 / segs as f32;
        let mt = 1.0 - t;
        let mt2 = mt * mt;
        let t2 = t * t;

        let bx = mt2 * mt * p0.0 + 3.0 * mt2 * t * p1.0 + 3.0 * mt * t2 * p2.0 + t2 * t * p3.0;
        let by = mt2 * mt * p0.1 + 3.0 * mt2 * t * p1.1 + 3.0 * mt * t2 * p2.1 + t2 * t * p3.1;

        let d1x = 3.0 * mt2 * (p1.0 - p0.0) + 6.0 * mt * t * (p2.0 - p1.0) + 3.0 * t2 * (p3.0 - p2.0);
        let d1y = 3.0 * mt2 * (p1.1 - p0.1) + 6.0 * mt * t * (p2.1 - p1.1) + 3.0 * t2 * (p3.1 - p2.1);

        let d2x = 6.0 * mt * (p2.0 - 2.0 * p1.0 + p0.0) + 6.0 * t * (p3.0 - 2.0 * p2.0 + p1.0);
        let d2y = 6.0 * mt * (p2.1 - 2.0 * p1.1 + p0.1) + 6.0 * t * (p3.1 - 2.0 * p2.1 + p1.1);

        let speed = d1x.hypot(d1y);
        let (tan, kappa) = if speed > 1e-4 {
            (
                (d1x / speed, d1y / speed),
                (d1x * d2y - d1y * d2x) / (speed * speed * speed),
            )
        } else {
            let cx = p3.0 - p0.0;
            let cy = p3.1 - p0.1;
            let cl = cx.hypot(cy);
            if cl > 1e-4 {
                ((cx / cl, cy / cl), 0.0)
            } else {
                ((1.0, 0.0), 0.0)
            }
        };

        if let Some(&prev) = points.last() {
            acc_s += (bx - prev.0).hypot(by - prev.1);
        }
        points.push((bx, by));
        arc_lengths.push(acc_s);
        tangents.push(tan);
        curvatures.push(kappa);
    }

    let chord_dx = p3.0 - p0.0;
    let chord_dy = p3.1 - p0.1;
    let reversed_for_readability = chord_dx < -4.0 && chord_dx.abs() >= chord_dy.abs() * 0.25;

    CurvedPathLut {
        cp,
        points,
        arc_lengths,
        tangents,
        curvatures,
        total_length: acc_s,
        reversed_for_readability,
    }
}

/// 计算每个字符沿曲线的精确视觉中心与顺时针旋转角（支持左/中/右对齐、底线法向抬升与急弯曲率防字肩挤压补偿）。
pub fn layout_curved_glyphs(
    lut: &CurvedPathLut,
    advances: &[f32],
    align: TextAlign,
    font_size: f32,
    show_path: bool,
    path_thickness: f32,
    outline_pad: f32,
) -> Vec<CurvedGlyphPlacement> {
    if lut.is_empty() || advances.is_empty() {
        return Vec::new();
    }
    let safe_font = font_size.max(12.0);
    let normal_lift = if show_path {
        safe_font * 0.56 + path_thickness.max(1.0) * 0.65 + outline_pad.max(0.0) + 4.0
    } else {
        0.0
    };
    let end_margin = if show_path {
        (path_thickness * 3.0).max(12.0)
    } else {
        4.0
    };
    let total_text_adv: f32 = advances.iter().map(|&a| a.max(0.0)).sum();
    let start_s = match align {
        TextAlign::Center => (lut.total_length - total_text_adv) * 0.5,
        TextAlign::Right => lut.total_length - end_margin - total_text_adv,
        TextAlign::Left => end_margin,
    };

    let run_pass = |base_s: f32| -> (Vec<CurvedGlyphPlacement>, f32) {
        let mut out = Vec::with_capacity(advances.len());
        let mut cursor = base_s;
        for (i, &raw_adv) in advances.iter().enumerate() {
            let adv = raw_adv.max(0.0);
            let s_mid = cursor + adv * 0.5;
            let sp = lut.sample(s_mid);
            let mut extra_kerning = 0.0f32;
            let abs_k = sp.curvature.abs();
            if abs_k > 1e-4 {
                let bend_scale = if sp.curvature < 0.0 { 0.52 } else { 0.22 };
                extra_kerning =
                    (abs_k * safe_font * safe_font * bend_scale * 0.35).clamp(0.0, safe_font * 0.32);
            }
            out.push(CurvedGlyphPlacement {
                cx: sp.x + sp.nx * normal_lift,
                cy: sp.y + sp.ny * normal_lift,
                angle_deg: sp.ty.atan2(sp.tx).to_degrees(),
                advance: adv,
                s_center: s_mid,
            });
            cursor += adv + if i + 1 < advances.len() { extra_kerning } else { 0.0 };
        }
        (out, cursor - base_s)
    };

    let (mut out, actual_w) = run_pass(start_s);
    if align == TextAlign::Center && (actual_w - total_text_adv).abs() > 1.0 {
        let (recentered, _) = run_pass((lut.total_length - actual_w) * 0.5);
        out = recentered;
    } else if align == TextAlign::Right && (actual_w - total_text_adv).abs() > 1.0 {
        let (realigned, _) = run_pass(lut.total_length - end_margin - actual_w);
        out = realigned;
    }
    out
}

/// 曲线文字精确外包围盒（同时覆盖曲线本身、两端圆点与所有抬升后的字形）。
pub fn compute_curved_text_bounds(
    lut: &CurvedPathLut,
    font_size: f32,
    show_path: bool,
    path_thickness: f32,
    outline_pad: f32,
) -> RectI {
    if lut.is_empty() {
        return RectI::default();
    }
    let safe_font = font_size.max(12.0);
    let normal_lift = if show_path {
        safe_font * 0.56 + path_thickness.max(1.0) * 0.65 + outline_pad.max(0.0) + 4.0
    } else {
        0.0
    };
    let pad = safe_font * 0.95 + (path_thickness * 2.2).max(2.0) + outline_pad.max(0.0) + 12.0;

    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut expand = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for (i, &pt) in lut.points.iter().enumerate() {
        expand(pt.0, pt.1);
        if normal_lift > 0.5 {
            let (rtx, rty) = lut.tangents[i];
            let (tx, ty) = if lut.reversed_for_readability {
                (-rtx, -rty)
            } else {
                (rtx, rty)
            };
            expand(pt.0 + ty * normal_lift, pt.1 - tx * normal_lift);
        }
    }
    RectI::new(
        (min_x - pad).floor() as i32,
        (min_y - pad).floor() as i32,
        (max_x + pad).ceil() as i32,
        (max_y + pad).ceil() as i32,
    )
}

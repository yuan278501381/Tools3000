//! 截图标注统一几何引擎 (`geometry.rs`，100% renderer-agnostic SSOT)。
//!
//! 供 CPU 光栅化 (`rasterizer.rs`)、命中测试 (`hit_test.rs`) 与 GPU Direct2D 预览 (`markup_d2d.rs`) 共享，
//! 1:1 对齐 `main` 的 `MarkupDashGeometry.h`、`MarkupTransform2D.h`、`CaptureInteractionPolicy.h`
//! 与 `MarkupEngineShapes.cpp`：
//! 1. 自适应相位锁定虚线/点线/点划线（开放路径/闭合平滑环/四角对称矩形/圆角矩形）；
//! 2. 全工具相位锁定波浪线 (`LineStyle::Wavy`)；
//! 3. 10 种端点端帽退让度量 (`CapTrimMetrics`)、有效端帽解析与路径端截 (`trim_polyline_ends`)；
//! 4. Catmull-Rom 平滑样条与多点折线路径构建；
//! 5. 局部放大镜外轮廓精确径向距离与 8 向净空智能引出中心；
//! 6. OBB 2D 旋转变换与对侧锚点 0px 漂移旋转缩放求解。

use std::f32::consts::PI;

use t3k_graphics::RectI;

use crate::constants::{MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_SCALE};
use crate::expand_canvas::SelectionHandle;
use crate::types::{ArrowStyle, LineCapStyle, LineStyle, MarkupElement, MarkupTool, PointI};

/// 自适应相位锁定虚线/点线/点划线求解结果。
#[derive(Debug, Clone, Default)]
pub struct AdaptiveDashResult {
    /// 实线子折线集合（Dashed / DashDot 的长线段或极短路径兜底线段，使用圆帽绘制）。
    pub segments: Vec<Vec<(f32, f32)>>,
    /// 独立正圆点圆心集合（Dotted 的全部点以及 DashDot 的中间圆点）。
    pub dots: Vec<(f32, f32)>,
    /// 求解后的实际周期缩放系数。
    pub scale_factor: f32,
    /// 实际生成的实线段或圆点数量。
    pub dash_count: usize,
}

/// 端帽几何退让度量：确保实线无缝衔接且空心端帽绝不穿心、虚线在端帽外缘留出等宽呼吸间隙。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CapTrimMetrics {
    pub solid_trim: f32,
    pub dashed_visual_edge: f32,
    pub dashed_clean_gap: bool,
}

/// 基准虚线/点线/点划线度量（以中心线弧长表示，已显式计入圆帽两端各 +0.5*thick 墨水延伸）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DashBaseMetrics {
    pub dash_len: f32,
    pub gap_len: f32,
    pub dot_step: f32,
    pub dash_dot_gap: f32,
}

#[inline]
pub fn compute_base_dash_metrics(thickness: f32) -> DashBaseMetrics {
    let w = thickness.max(1.0);
    DashBaseMetrics {
        dash_len: (2.35 * w).max(9.0),
        gap_len: (1.85 * w).max(6.5) + w,
        dot_step: (2.35 * w).max(6.0),
        dash_dot_gap: (1.65 * w).max(5.5) + w,
    }
}

/// 1:1 对齐 `main:MarkupDashGeometry.h::computeCapTrimMetrics`。
pub fn compute_cap_trim_metrics(
    cap: LineCapStyle,
    thickness: f32,
    max_head_len: f32,
) -> CapTrimMetrics {
    if cap == LineCapStyle::None {
        return CapTrimMetrics::default();
    }
    let t = thickness.max(1.0) as f64;
    let max_hl = max_head_len as f64;
    let mut head_len = (t * 3.5).max(12.0);
    if max_hl > 4.0 && head_len > max_hl {
        head_len = max_hl;
    }
    let outline_w = (t * 0.85).max(1.0);

    match cap {
        LineCapStyle::None => CapTrimMetrics::default(),
        LineCapStyle::OpenArrow => CapTrimMetrics {
            solid_trim: 0.0,
            dashed_visual_edge: (t * 0.65) as f32,
            dashed_clean_gap: true,
        },
        LineCapStyle::SolidTriangle => CapTrimMetrics {
            solid_trim: (head_len * 0.88) as f32,
            dashed_visual_edge: head_len as f32,
            dashed_clean_gap: true,
        },
        LineCapStyle::HollowTriangle => {
            let mut tri_len = (t * 3.8).max(15.0);
            if max_hl > 4.0 && tri_len > max_hl {
                tri_len = max_hl;
            }
            CapTrimMetrics {
                solid_trim: (tri_len + t * 0.45) as f32,
                dashed_visual_edge: (tri_len + outline_w * 0.5) as f32,
                dashed_clean_gap: true,
            }
        }
        LineCapStyle::StealthArrow => CapTrimMetrics {
            solid_trim: (head_len * 0.65) as f32,
            dashed_visual_edge: (head_len * 0.72) as f32,
            dashed_clean_gap: true,
        },
        LineCapStyle::SolidCircle => {
            let mut rad = (t * 1.45).max(4.5);
            if max_hl > 4.0 && rad * 1.6 > max_hl {
                rad = (max_hl / 1.6).max(2.5);
            }
            CapTrimMetrics {
                solid_trim: (rad * 0.6) as f32,
                dashed_visual_edge: (rad * 1.6) as f32,
                dashed_clean_gap: true,
            }
        }
        LineCapStyle::HollowCircle => {
            let mut rad = (t * 1.65).max(5.5);
            if max_hl > 4.0 && rad * 2.0 > max_hl {
                rad = (max_hl * 0.5).max(2.5);
            }
            CapTrimMetrics {
                solid_trim: (rad * 2.0 + t * 0.35) as f32,
                dashed_visual_edge: (rad * 2.0 + outline_w * 0.5) as f32,
                dashed_clean_gap: true,
            }
        }
        LineCapStyle::SolidDiamond => {
            let mut d_len = head_len * 0.96;
            if max_hl > 4.0 && d_len > max_hl {
                d_len = max_hl;
            }
            CapTrimMetrics {
                solid_trim: (d_len * 0.85) as f32,
                dashed_visual_edge: d_len as f32,
                dashed_clean_gap: true,
            }
        }
        LineCapStyle::HollowDiamond => {
            let mut d_len = head_len * 1.05;
            if max_hl > 4.0 && d_len > max_hl {
                d_len = max_hl;
            }
            CapTrimMetrics {
                solid_trim: (d_len + t * 0.35) as f32,
                dashed_visual_edge: (d_len + outline_w * 0.5) as f32,
                dashed_clean_gap: true,
            }
        }
        LineCapStyle::BarStop => CapTrimMetrics {
            solid_trim: 0.0,
            dashed_visual_edge: (t * 0.55) as f32,
            dashed_clean_gap: true,
        },
    }
}

/// 解析直线/箭头图元的有效起终点端帽（普通直线受 `has_custom_caps` 门控，默认无端帽；
/// 箭头完整支持全部 10 种自定义端帽并兼容仅设置 `arrow_style` 的旧图元）。
pub fn resolve_effective_line_caps(elem: &MarkupElement) -> (LineCapStyle, LineCapStyle) {
    match elem.tool {
        MarkupTool::Line | MarkupTool::DashedLine => {
            if elem.has_custom_caps {
                (elem.start_cap, elem.end_cap)
            } else {
                (LineCapStyle::None, LineCapStyle::None)
            }
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            if elem.has_custom_caps {
                return (elem.start_cap, elem.end_cap);
            }
            // 向后兼容：若调用方直接修改了 start_cap/end_cap（非默认值）而未设置 has_custom_caps，同样尊重
            let explicit_cap = elem.start_cap != LineCapStyle::None
                || !matches!(elem.end_cap, LineCapStyle::StealthArrow | LineCapStyle::None);
            if explicit_cap {
                return (elem.start_cap, elem.end_cap);
            }
            match elem.arrow_style {
                ArrowStyle::Thin => (LineCapStyle::None, LineCapStyle::OpenArrow),
                ArrowStyle::Standard => (LineCapStyle::None, LineCapStyle::SolidTriangle),
                ArrowStyle::DoubleEnded => (LineCapStyle::SolidTriangle, LineCapStyle::SolidTriangle),
                _ => (LineCapStyle::None, LineCapStyle::StealthArrow),
            }
        }
        _ => (LineCapStyle::None, LineCapStyle::None),
    }
}

fn build_cumulative_lengths(pts: &[(f32, f32)], closed: bool) -> (Vec<(f32, f32)>, Vec<f32>) {
    if pts.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    let mut ring: Vec<(f32, f32)> = Vec::with_capacity(pts.len() + usize::from(closed));
    for &p in pts {
        if let Some(&last) = ring.last() {
            if (p.0 - last.0).hypot(p.1 - last.1) > 1e-4 {
                ring.push(p);
            }
        } else {
            ring.push(p);
        }
    }
    if ring.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    if closed {
        let first = ring[0];
        let last = *ring.last().unwrap();
        if (first.0 - last.0).hypot(first.1 - last.1) > 1e-4 {
            ring.push(first);
        }
    }
    let mut cum = vec![0.0f32; ring.len()];
    for i in 1..ring.len() {
        cum[i] = cum[i - 1] + (ring[i].0 - ring[i - 1].0).hypot(ring[i].1 - ring[i - 1].1);
    }
    (ring, cum)
}

fn sample_along_arc(ring: &[(f32, f32)], cum: &[f32], dist: f32) -> (f32, f32) {
    if ring.is_empty() {
        return (0.0, 0.0);
    }
    let total = *cum.last().unwrap_or(&0.0);
    if ring.len() == 1 || total <= 1e-5 {
        return ring[0];
    }
    let d = dist.clamp(0.0, total);
    let idx = cum.partition_point(|&v| v < d);
    if idx == 0 {
        return ring[0];
    }
    if idx >= ring.len() {
        return *ring.last().unwrap();
    }
    let s0 = cum[idx - 1];
    let s1 = cum[idx];
    let seg = s1 - s0;
    let r = if seg > 1e-5 {
        ((d - s0) / seg).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (
        ring[idx - 1].0 + (ring[idx].0 - ring[idx - 1].0) * r,
        ring[idx - 1].1 + (ring[idx].1 - ring[idx - 1].1) * r,
    )
}

fn extract_arc_slice(ring: &[(f32, f32)], cum: &[f32], s0: f32, s1: f32) -> Vec<(f32, f32)> {
    let total = *cum.last().unwrap_or(&0.0);
    if ring.len() < 2 || total <= 1e-5 {
        return Vec::new();
    }
    let a = s0.clamp(0.0, total);
    let b = s1.clamp(0.0, total);
    if b <= a + 1e-4 {
        return Vec::new();
    }
    let mut out = Vec::new();
    out.push(sample_along_arc(ring, cum, a));
    let start_idx = cum.partition_point(|&v| v <= a + 1e-4);
    for idx in start_idx..cum.len() {
        if cum[idx] >= b - 1e-4 {
            break;
        }
        let p = ring[idx];
        let last = *out.last().unwrap();
        if (p.0 - last.0).hypot(p.1 - last.1) > 1e-3 {
            out.push(p);
        }
    }
    let end_p = sample_along_arc(ring, cum, b);
    let last = *out.last().unwrap();
    if (end_p.0 - last.0).hypot(end_p.1 - last.1) > 1e-4 {
        out.push(end_p);
    }
    out
}

fn sample_wrapped_closed_point(ring: &[(f32, f32)], cum: &[f32], s: f32) -> (f32, f32) {
    let total = *cum.last().unwrap_or(&0.0);
    if total <= 1e-5 {
        return ring.first().copied().unwrap_or((0.0, 0.0));
    }
    let mut a = s % total;
    if a < 0.0 {
        a += total;
    }
    sample_along_arc(ring, cum, a)
}

fn extract_wrapped_closed_arc_slice(
    ring: &[(f32, f32)],
    cum: &[f32],
    s0: f32,
    s1: f32,
) -> Vec<(f32, f32)> {
    let total = *cum.last().unwrap_or(&0.0);
    if total <= 1e-5 {
        return Vec::new();
    }
    let mut a = s0 % total;
    if a < 0.0 {
        a += total;
    }
    let len = s1 - s0;
    if len <= 1e-4 {
        return Vec::new();
    }
    if a + len <= total + 1e-4 {
        return extract_arc_slice(ring, cum, a, (a + len).min(total));
    }
    let mut part1 = extract_arc_slice(ring, cum, a, total);
    let part2 = extract_arc_slice(ring, cum, 0.0, a + len - total);
    if part1.is_empty() {
        return part2;
    }
    for p in part2 {
        let last = *part1.last().unwrap();
        if (p.0 - last.0).hypot(p.1 - last.1) > 1e-3 {
            part1.push(p);
        }
    }
    part1
}

fn compute_unit_tangent(
    ring: &[(f32, f32)],
    cum: &[f32],
    closed: bool,
    s: f32,
    probe: f32,
) -> (f32, f32) {
    let total = *cum.last().unwrap_or(&0.0);
    if total <= 1e-5 {
        return (1.0, 0.0);
    }
    let eps = probe.min(total * 0.25);
    let (pb, pa) = if closed {
        (
            sample_wrapped_closed_point(ring, cum, s - eps),
            sample_wrapped_closed_point(ring, cum, s + eps),
        )
    } else {
        (
            sample_along_arc(ring, cum, (s - eps).max(0.0)),
            sample_along_arc(ring, cum, (s + eps).min(total)),
        )
    };
    let dx = pa.0 - pb.0;
    let dy = pa.1 - pb.1;
    let len = dx.hypot(dy);
    if len <= 1e-5 {
        (1.0, 0.0)
    } else {
        (dx / len, dy / len)
    }
}

/// 按弧长从折线起终点两端精准回缩（彻底消除空心端帽主线穿心）。
pub fn trim_polyline_ends(pts: &[(f32, f32)], start_trim: f32, end_trim: f32) -> Vec<(f32, f32)> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let (ring, cum) = build_cumulative_lengths(pts, false);
    if ring.len() < 2 {
        return Vec::new();
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total <= 1.0 || start_trim + end_trim >= total - 0.5 {
        return Vec::new();
    }
    extract_arc_slice(&ring, &cum, start_trim.max(0.0), total - end_trim.max(0.0))
}

/// 模式 A：开放路径自适应相位锁定虚线/点线/点划线求解。
pub fn solve_open_adaptive_dash(
    polyline: &[(f32, f32)],
    thickness: f32,
    style: LineStyle,
    start_inset: f32,
    end_inset: f32,
    start_has_gap: bool,
    end_has_gap: bool,
) -> AdaptiveDashResult {
    let mut res = AdaptiveDashResult {
        scale_factor: 1.0,
        ..Default::default()
    };
    if polyline.len() < 2 {
        return res;
    }
    let (ring, cum) = build_cumulative_lengths(polyline, false);
    if ring.len() < 2 {
        return res;
    }
    let total_len = *cum.last().unwrap_or(&0.0);
    let s_start = start_inset.clamp(0.0, total_len);
    let s_end = (total_len - end_inset).clamp(s_start, total_len);
    let eff_len = s_end - s_start;
    if eff_len <= 0.5 {
        return res;
    }

    if style == LineStyle::Solid {
        let seg = extract_arc_slice(&ring, &cum, s_start, s_end);
        if seg.len() >= 2 {
            res.segments.push(seg);
            res.dash_count = 1;
        }
        return res;
    }

    let bm = compute_base_dash_metrics(thickness);
    let lead_gap = i32::from(start_has_gap);
    let trail_gap = i32::from(end_has_gap);

    if style == LineStyle::Dotted {
        let mut intervals = (eff_len / bm.dot_step).round().max(1.0) as i32;
        if lead_gap + trail_gap > 0 {
            let min_intervals = (lead_gap + trail_gap).max(1);
            if intervals < min_intervals {
                if eff_len < bm.dot_step * 0.65 {
                    return res;
                }
                intervals = min_intervals;
            }
        }
        let num_dots = intervals + 1 - lead_gap - trail_gap;
        if num_dots <= 0 {
            return res;
        }
        let step = eff_len / intervals as f32;
        res.scale_factor = step / bm.dot_step;
        res.dots.reserve(num_dots as usize);
        for k in 0..num_dots {
            let s = s_start + (k + lead_gap) as f32 * step;
            res.dots.push(sample_along_arc(&ring, &cum, s));
        }
        res.dash_count = res.dots.len();
        return res;
    }

    if style == LineStyle::DashDot {
        let d0 = bm.dash_len;
        let g0 = bm.dash_dot_gap;
        let unit0 = d0 + 2.0 * g0;
        let extra_gaps0 = (lead_gap + trail_gap) as f32 * g0;
        if eff_len < d0 * 0.55 + extra_gaps0 * 0.5 {
            if lead_gap + trail_gap == 0 {
                let seg = extract_arc_slice(&ring, &cum, s_start, s_end);
                if seg.len() >= 2 {
                    res.segments.push(seg);
                    res.dash_count = 1;
                }
            }
            return res;
        }
        let mut best_k = 0i32;
        let mut best_err = f32::MAX;
        let max_k = ((eff_len / (unit0 * 0.45)).ceil() as i32 + 2).max(1);
        for k in 0..=max_k {
            let nom_len = (k + 1) as f32 * d0 + (2 * k + lead_gap + trail_gap) as f32 * g0;
            if nom_len <= 1e-3 {
                continue;
            }
            let err = (eff_len / nom_len).max(0.05).ln().abs();
            if err < best_err {
                best_err = err;
                best_k = k;
            }
        }
        let nom_total =
            (best_k + 1) as f32 * d0 + (2 * best_k + lead_gap + trail_gap) as f32 * g0;
        let cap_vis_comp = 0.5 * thickness.max(1.0);
        let mut alpha = eff_len / nom_total.max(1e-3);
        let mut d = d0 * alpha;
        let mut g = g0 * alpha;
        let mut lead_offset = if lead_gap > 0 { g } else { 0.0 };
        if (lead_gap > 0 || trail_gap > 0) && g > thickness + 2.5 && eff_len > d + g {
            let adj_eff = eff_len + (lead_gap + trail_gap) as f32 * cap_vis_comp;
            let adj_alpha = adj_eff / nom_total.max(1e-3);
            let adj_g = g0 * adj_alpha;
            let adj_lead = if lead_gap > 0 { adj_g - cap_vis_comp } else { 0.0 };
            if adj_lead >= cap_vis_comp + 1.5 || lead_gap == 0 {
                alpha = adj_alpha;
                d = d0 * adj_alpha;
                g = adj_g;
                lead_offset = adj_lead;
            }
        }
        res.scale_factor = alpha;
        let mut cursor = s_start + lead_offset;
        for i in 0..=best_k {
            let seg = extract_arc_slice(&ring, &cum, cursor, cursor + d);
            if seg.len() >= 2 {
                res.segments.push(seg);
            }
            cursor += d;
            if i < best_k {
                cursor += g;
                res.dots.push(sample_along_arc(&ring, &cum, cursor));
                cursor += g;
            }
        }
        res.dash_count = res.segments.len();
        return res;
    }

    // LineStyle::Dashed
    let d0 = bm.dash_len;
    let g0 = bm.gap_len;
    let extra_gaps0 = (lead_gap + trail_gap) as f32 * g0;
    if eff_len < d0 * 0.55 + extra_gaps0 * 0.45 {
        if lead_gap + trail_gap == 0 {
            let seg = extract_arc_slice(&ring, &cum, s_start, s_end);
            if seg.len() >= 2 {
                res.segments.push(seg);
                res.dash_count = 1;
            }
        } else if eff_len > (thickness * 1.4).max(4.0) {
            let margin = eff_len * 0.28;
            let seg = extract_arc_slice(&ring, &cum, s_start + margin, s_end - margin);
            if seg.len() >= 2 {
                res.segments.push(seg);
                res.dash_count = 1;
            }
        }
        return res;
    }

    let gap_bias = lead_gap + trail_gap - 1;
    let mut best_n = 1i32;
    let mut best_err = f32::MAX;
    let raw_n = (eff_len - gap_bias as f32 * g0) / (d0 + g0);
    let cand_lo = ((raw_n.floor() as i32) - 1).max(1);
    let cand_hi = ((raw_n.ceil() as i32) + 1).max(cand_lo + 2);
    for n in cand_lo..=cand_hi {
        let num_gaps = n + gap_bias;
        if num_gaps < 0 {
            continue;
        }
        let nom_len = n as f32 * d0 + num_gaps as f32 * g0;
        if nom_len <= 1e-3 {
            continue;
        }
        let err = (eff_len / nom_len).max(0.05).ln().abs();
        if err < best_err {
            best_err = err;
            best_n = n;
        }
    }
    let nom_total = best_n as f32 * d0 + (best_n + gap_bias) as f32 * g0;
    let mut alpha = eff_len / nom_total.max(1e-3);
    let mut d = d0 * alpha;
    let mut g = g0 * alpha;
    let mut lead_offset = if lead_gap > 0 { g } else { 0.0 };
    let cap_vis_comp = 0.5 * thickness.max(1.0);
    if (lead_gap > 0 || trail_gap > 0) && g > thickness + 2.5 && eff_len > d + g {
        let adj_eff = eff_len + (lead_gap + trail_gap) as f32 * cap_vis_comp;
        let adj_alpha = adj_eff / nom_total.max(1e-3);
        let adj_g = g0 * adj_alpha;
        let adj_lead = if lead_gap > 0 { adj_g - cap_vis_comp } else { 0.0 };
        if adj_lead >= cap_vis_comp + 1.5 || lead_gap == 0 {
            alpha = adj_alpha;
            d = d0 * adj_alpha;
            g = adj_g;
            lead_offset = adj_lead;
        }
    }
    res.scale_factor = alpha;
    let mut cursor = s_start + lead_offset;
    for _ in 0..best_n {
        let seg = extract_arc_slice(&ring, &cum, cursor, cursor + d);
        if seg.len() >= 2 {
            res.segments.push(seg);
        }
        cursor += d + g;
    }
    res.dash_count = res.segments.len();
    res
}

/// 模式 B：闭合平滑环自适应相位锁定（椭圆/圆角矩形/闭合曲线，360° 零接缝）。
pub fn solve_closed_smooth_adaptive_dash(
    closed_polyline: &[(f32, f32)],
    thickness: f32,
    style: LineStyle,
    start_phase_shift: f32,
    enforce_multiple_of: i32,
) -> AdaptiveDashResult {
    let mut res = AdaptiveDashResult {
        scale_factor: 1.0,
        ..Default::default()
    };
    if closed_polyline.len() < 3 {
        return res;
    }
    let (ring, cum) = build_cumulative_lengths(closed_polyline, true);
    if ring.len() < 3 {
        return res;
    }
    let perimeter = *cum.last().unwrap_or(&0.0);
    if perimeter <= 1.0 {
        return res;
    }
    if style == LineStyle::Solid {
        res.segments.push(ring);
        res.dash_count = 1;
        return res;
    }

    let bm = compute_base_dash_metrics(thickness);
    let mult = enforce_multiple_of.max(1);
    let snap_count = |raw: f32, min_cnt: i32| -> i32 {
        let n = (raw / mult as f32).round() as i32 * mult;
        let min_snapped = ((min_cnt + mult - 1) / mult) * mult;
        n.max(min_snapped)
    };

    if style == LineStyle::Dotted {
        let n = snap_count(perimeter / bm.dot_step, mult.max(4));
        let step = perimeter / n as f32;
        res.scale_factor = step / bm.dot_step;
        for i in 0..n {
            res.dots.push(sample_wrapped_closed_point(
                &ring,
                &cum,
                start_phase_shift + i as f32 * step,
            ));
        }
        res.dash_count = res.dots.len();
        return res;
    }

    if style == LineStyle::DashDot {
        let period0 = bm.dash_len + 2.0 * bm.dash_dot_gap;
        let n = snap_count(perimeter / period0, mult.max(2));
        let alpha = perimeter / (n as f32 * period0);
        res.scale_factor = alpha;
        let d = bm.dash_len * alpha;
        let g = bm.dash_dot_gap * alpha;
        let period = d + 2.0 * g;
        let base_off = start_phase_shift - d * 0.5;
        for i in 0..n {
            let s0 = base_off + i as f32 * period;
            let seg = extract_wrapped_closed_arc_slice(&ring, &cum, s0, s0 + d);
            if seg.len() >= 2 {
                res.segments.push(seg);
            }
            res.dots
                .push(sample_wrapped_closed_point(&ring, &cum, s0 + d + g));
        }
        res.dash_count = res.segments.len();
        return res;
    }

    // Dashed
    let period0 = bm.dash_len + bm.gap_len;
    let n = snap_count(perimeter / period0, mult.max(4));
    let alpha = perimeter / (n as f32 * period0);
    res.scale_factor = alpha;
    let d = bm.dash_len * alpha;
    let g = bm.gap_len * alpha;
    let period = d + g;
    let base_off = start_phase_shift - d * 0.5;
    for i in 0..n {
        let s0 = base_off + i as f32 * period;
        let seg = extract_wrapped_closed_arc_slice(&ring, &cum, s0, s0 + d);
        if seg.len() >= 2 {
            res.segments.push(seg);
        }
    }
    res.dash_count = res.segments.len();
    res
}

/// 生成高精度圆角矩形闭合轮廓（起点位于顶边中点，确保左右/上下对称锁相）。
pub fn build_rounded_rect_float_contour(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    corner_radius: f32,
    arc_steps_per_corner: usize,
) -> Vec<(f32, f32)> {
    if w <= 0.1 || h <= 0.1 {
        return Vec::new();
    }
    let r = corner_radius.clamp(0.0, w.min(h) * 0.5);
    if r <= 0.5 {
        return vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    }
    let steps = arc_steps_per_corner.max(4);
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(steps * 4 + 8);
    pts.push((x + w * 0.5, y));
    let mut add_arc = |cx: f32, cy: f32, a0: f32, a1: f32| {
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = a0 + (a1 - a0) * t;
            let (px, py) = (cx + r * a.cos(), cy + r * a.sin());
            if pts.last().is_none_or(|&last| (px - last.0).hypot(py - last.1) > 1e-3) {
                pts.push((px, py));
            }
        }
    };
    add_arc(x + w - r, y + r, -0.5 * PI, 0.0);
    add_arc(x + w - r, y + h - r, 0.0, 0.5 * PI);
    add_arc(x + r, y + h - r, 0.5 * PI, PI);
    add_arc(x + r, y + r, PI, 1.5 * PI);
    pts
}

/// 生成高精度椭圆闭合轮廓（自适应采样密度，支持旋转角度）。
pub fn build_ellipse_float_contour(
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    rotation_deg: f32,
) -> Vec<(f32, f32)> {
    if rx <= 0.2 || ry <= 0.2 {
        return Vec::new();
    }
    let h = ((rx - ry) * (rx - ry)) / ((rx + ry) * (rx + ry) + 1e-6);
    let approx_perim = PI * (rx + ry) * (1.0 + (3.0 * h) / (10.0 + (4.0 - 3.0 * h).max(0.0).sqrt()));
    let num_pts = (approx_perim / 3.0).ceil().clamp(48.0, 288.0) as usize;
    let (sin_r, cos_r) = rotation_deg.to_radians().sin_cos();
    let mut pts = Vec::with_capacity(num_pts);
    for i in 0..num_pts {
        let theta = 2.0 * PI * (i as f32) / (num_pts as f32);
        let lx = rx * theta.cos();
        let ly = ry * theta.sin();
        pts.push((cx + lx * cos_r - ly * sin_r, cy + lx * sin_r + ly * cos_r));
    }
    pts
}

/// 模式 C：矩形 / 圆角矩形自适应锁角虚线求解（四角对称 L 拐角，支持任意旋转）。
#[allow(clippy::too_many_arguments)]
pub fn solve_rect_adaptive_dash(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    corner_radius: f32,
    thickness: f32,
    style: LineStyle,
    rotation_deg: f32,
) -> AdaptiveDashResult {
    let mut res = AdaptiveDashResult {
        scale_factor: 1.0,
        ..Default::default()
    };
    if w <= 0.5 || h <= 0.5 {
        return res;
    }
    let r = corner_radius.clamp(0.0, w.min(h) * 0.5);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let rotated = rotation_deg.abs() > 1e-3;
    let (sin_a, cos_a) = rotation_deg.to_radians().sin_cos();
    let xform = |p: (f32, f32)| -> (f32, f32) {
        if !rotated {
            return p;
        }
        let dx = p.0 - cx;
        let dy = p.1 - cy;
        (cx + dx * cos_a - dy * sin_a, cy + dx * sin_a + dy * cos_a)
    };

    if r <= 0.5 {
        let c0 = xform((x, y));
        let c1 = xform((x + w, y));
        let c2 = xform((x + w, y + h));
        let c3 = xform((x, y + h));
        if style == LineStyle::Solid {
            res.segments.push(vec![c0, c1, c2, c3, c0]);
            res.dash_count = 1;
            return res;
        }
        let edges = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)];
        let mut scale_sum = 0.0f32;
        for (a, b) in edges {
            let edge_res = solve_open_adaptive_dash(&[a, b], thickness, style, 0.0, 0.0, false, false);
            scale_sum += edge_res.scale_factor;
            res.segments.extend(edge_res.segments);
            if style == LineStyle::Dotted {
                if edge_res.dots.len() > 1 {
                    res.dots.extend_from_slice(&edge_res.dots[..edge_res.dots.len() - 1]);
                }
            } else {
                res.dots.extend(edge_res.dots);
            }
        }
        res.scale_factor = scale_sum * 0.25;
        res.dash_count = if style == LineStyle::Dotted {
            res.dots.len()
        } else {
            res.segments.len()
        };
        return res;
    }

    let mut contour = build_rounded_rect_float_contour(x, y, w, h, r, 10);
    if rotated {
        for p in &mut contour {
            *p = xform(*p);
        }
    }
    solve_closed_smooth_adaptive_dash(&contour, thickness, style, 0.0, 2)
}

/// 模式 D：全工具相位锁定波浪线生成器（起终点过零收尾、闭合路径偶数半波 C1 无缝衔接）。
pub fn solve_phase_locked_wavy_polyline(
    polyline: &[(f32, f32)],
    closed: bool,
    thickness: f32,
    amplitude: f32,
    target_half_wave: f32,
) -> Vec<(f32, f32)> {
    if polyline.len() < 2 {
        return polyline.to_vec();
    }
    let (ring, cum) = build_cumulative_lengths(polyline, closed);
    if ring.len() < 2 {
        return polyline.to_vec();
    }
    let total_len = *cum.last().unwrap_or(&0.0);
    if total_len <= 2.0 {
        return ring;
    }
    let sw = (thickness * 1.08).max(2.4);
    let amp = if amplitude > 0.1 {
        amplitude
    } else {
        (sw * 1.15 + 1.4).clamp(2.8, 9.5)
    };
    let hw_target = if target_half_wave > 0.5 {
        target_half_wave
    } else {
        (sw * 3.8 + 7.5).clamp(13.5, 32.0)
    };

    let mut half_waves = (total_len / hw_target).round().max(2.0) as i32;
    if closed && (half_waves % 2 != 0) {
        half_waves += 1;
    }
    let actual_hw = total_len / half_waves as f32;
    let eff_amp = amp.min(actual_hw * 0.48);
    let total_steps = (half_waves as usize * 10).clamp(16, 1600);
    let mut out = Vec::with_capacity(total_steps + 1);

    for i in 0..=total_steps {
        let u = i as f32 / total_steps as f32;
        let s = u * total_len;
        let base_pt = sample_along_arc(&ring, &cum, s);
        let tan_v = compute_unit_tangent(&ring, &cum, closed, s, (actual_hw * 0.25).min(3.5));
        let norm_v = (-tan_v.1, tan_v.0);
        let phase = PI * half_waves as f32 * u;
        let off = eff_amp * phase.sin();
        out.push((base_pt.0 + norm_v.0 * off, base_pt.1 + norm_v.1 * off));
    }
    if closed && let Some(&first) = out.first() && let Some(last) = out.last_mut() {
        *last = first;
    }
    out
}

/// 判定自由画笔是否需要 Catmull-Rom 样条平滑（1:1 对齐 `main:MarkupEngineShapes.cpp:2393`：均段长 `> 4.5px`）。
pub fn needs_catmull_rom_smoothing(pts: &[PointI], smooth_curve: bool) -> bool {
    if !smooth_curve || pts.len() < 3 {
        return false;
    }
    let mut total_len = 0.0f64;
    for w in pts.windows(2) {
        total_len += ((w[1].x - w[0].x) as f64).hypot((w[1].y - w[0].y) as f64);
    }
    let avg = total_len / (pts.len() - 1) as f64;
    avg > 4.5
}

/// 标准 Catmull-Rom 平滑样条插值（1:1 对齐 `main:MarkupEngine.cpp::generateSmoothSpline`）。
pub fn generate_catmull_rom_spline(pts: &[(f32, f32)], steps_per_segment: usize) -> Vec<(f32, f32)> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut clean: Vec<(f32, f32)> = Vec::with_capacity(pts.len());
    for &p in pts {
        if let Some(&last) = clean.last() {
            if (p.0 - last.0).hypot(p.1 - last.1) > 1e-3 {
                clean.push(p);
            }
        } else {
            clean.push(p);
        }
    }
    if clean.len() < 3 {
        return pts.to_vec();
    }
    let steps = steps_per_segment.max(2);
    let mut ext = Vec::with_capacity(clean.len() + 2);
    ext.push((2.0 * clean[0].0 - clean[1].0, 2.0 * clean[0].1 - clean[1].1));
    ext.extend_from_slice(&clean);
    let last = clean[clean.len() - 1];
    let prev = clean[clean.len() - 2];
    ext.push((2.0 * last.0 - prev.0, 2.0 * last.1 - prev.1));

    let mut out = Vec::with_capacity((clean.len() - 1) * steps + 1);
    for i in 1..(ext.len() - 2) {
        let (p0, p1, p2, p3) = (ext[i - 1], ext[i], ext[i + 1], ext[i + 2]);
        let limit = if i == ext.len() - 3 { steps + 1 } else { steps };
        for s in 0..limit {
            let t = s as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.0)
                    + (-p0.0 + p2.0) * t
                    + (2.0 * p0.0 - 5.0 * p1.0 + 4.0 * p2.0 - p3.0) * t2
                    + (-p0.0 + 3.0 * p1.0 - 3.0 * p2.0 + p3.0) * t3);
            let y = 0.5
                * ((2.0 * p1.1)
                    + (-p0.1 + p2.1) * t
                    + (2.0 * p0.1 - 5.0 * p1.1 + 4.0 * p2.1 - p3.1) * t2
                    + (-p0.1 + 3.0 * p1.1 - 3.0 * p2.1 + p3.1) * t3);
            out.push((x, y));
        }
    }
    out
}

/// 构建直线/多点折线/普通曲线箭头的浮点中心线路径（统一消费 `pen_points`）。
pub fn build_line_or_curve_path(elem: &MarkupElement) -> Vec<(f32, f32)> {
    let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);

    // 1. 多点折线或超过 3 个控制点的直线
    if (elem.is_multi_point || matches!(elem.tool, MarkupTool::Line | MarkupTool::DashedLine))
        && elem.pen_points.len() >= 3
        && !(elem.pen_points.len() == 3 && elem.smooth_curve && !elem.is_multi_point)
    {
        let raw: Vec<(f32, f32)> = elem
            .pen_points
            .iter()
            .map(|p| (p.x as f32, p.y as f32))
            .collect();
        return if elem.smooth_curve {
            generate_catmull_rom_spline(&raw, 10)
        } else {
            raw
        };
    }

    // 2. 二次贝塞尔单拱（CurvedArrow 或带 3 点曲线控制的直线/箭头）
    if elem.pen_points.len() == 3
        && matches!(
            elem.tool,
            MarkupTool::Arrow | MarkupTool::CurvedArrow | MarkupTool::Line | MarkupTool::DashedLine
        )
        && (elem.smooth_curve || elem.tool == MarkupTool::CurvedArrow)
    {
        let ctrl = (elem.pen_points[1].x as f32, elem.pen_points[1].y as f32);
        let steps = 36usize;
        let mut out = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            out.push((
                u * u * p0.0 + 2.0 * u * t * ctrl.0 + t * t * p1.0,
                u * u * p0.1 + 2.0 * u * t * ctrl.1 + t * t * p1.1,
            ));
        }
        return out;
    }

    // 3. 开启 smooth_curve 的双端点曲线
    if elem.smooth_curve || elem.tool == MarkupTool::CurvedArrow {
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
            let mid_x = (p0.0 + p1.0) * 0.5 + nx * arch;
            let mid_y = (p0.1 + p1.1) * 0.5 + ny * arch;
            let ctrl = (2.0 * mid_x - 0.5 * (p0.0 + p1.0), 2.0 * mid_y - 0.5 * (p0.1 + p1.1));
            let steps = 32usize;
            let mut out = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let u = 1.0 - t;
                out.push((
                    u * u * p0.0 + 2.0 * u * t * ctrl.0 + t * t * p1.0,
                    u * u * p0.1 + 2.0 * u * t * ctrl.1 + t * t * p1.1,
                ));
            }
            return out;
        }
    }

    if elem.pen_points.len() >= 2 && matches!(elem.tool, MarkupTool::Line | MarkupTool::DashedLine)
    {
        return elem
            .pen_points
            .iter()
            .map(|p| (p.x as f32, p.y as f32))
            .collect();
    }

    vec![p0, p1]
}

/// 解析计算从中心沿单位方向 `(ux, uy)` 到椭圆 `(rx, ry)` 或圆角矩形外轮廓的精确径向距离（引线零穿透接驳）。
pub fn compute_loupe_boundary_distance(
    ux: f32,
    uy: f32,
    rx: f32,
    ry: f32,
    corner_radius: f32,
    is_rounded_square: bool,
) -> f32 {
    let safe_rx = rx.max(1.0);
    let safe_ry = ry.max(1.0);
    let ax = ux.abs();
    let ay = uy.abs();
    if !is_rounded_square {
        let denom = (ax / safe_rx).hypot(ay / safe_ry);
        return if denom > 1e-6 {
            1.0 / denom
        } else {
            safe_rx.min(safe_ry)
        };
    }
    let c = corner_radius.clamp(0.0, safe_rx.min(safe_ry));
    let bx = safe_rx - c;
    let by = safe_ry - c;
    if ax > 1e-5 {
        let tx = safe_rx / ax;
        if tx * ay <= by + 1e-4 {
            return tx;
        }
    }
    if ay > 1e-5 {
        let ty = safe_ry / ay;
        if ty * ax <= bx + 1e-4 {
            return ty;
        }
    }
    let p = bx * ax + by * ay;
    let cross = bx * ay - by * ax;
    let disc = (c * c - cross * cross).max(0.0);
    p + disc.sqrt()
}

/// 8 向净空智能计算零遮挡引出式放大镜的最佳空白区透镜圆心（1:1 对齐 `main:CaptureInteractionPolicy.h:522`）。
pub fn compute_smart_magnifier_callout_center(
    src_pt: PointI,
    lens_radius: i32,
    zoom_scale: f32,
    sel_w: i32,
    sel_h: i32,
    dpi_scale: f32,
) -> PointI {
    let dpi = if dpi_scale > 0.0 { dpi_scale } else { 1.0 };
    let r = lens_radius.max(20);
    let z = zoom_scale.clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
    let src_ring_r = ((r as f32 / z).round() as i32).clamp(8, ((r * 2) / 3).max(10));
    let ideal_dist = (r + src_ring_r) as f64 + 24.0 * dpi as f64;
    let margin = (6.0 * dpi).round() as i32;

    let clamp_x = |x: i32| -> i32 {
        let lo = r + margin;
        let hi = sel_w - r - margin;
        if lo <= hi { x.clamp(lo, hi) } else { sel_w / 2 }
    };
    let clamp_y = |y: i32| -> i32 {
        let lo = r + margin;
        let hi = sel_h - r - margin;
        if lo <= hi { y.clamp(lo, hi) } else { sel_h / 2 }
    };

    const DIRS: &[(f64, f64, f64)] = &[
        (0.78, -0.62, 18.0),
        (0.78, 0.62, 16.0),
        (-0.78, -0.62, 14.0),
        (-0.78, 0.62, 12.0),
        (1.00, 0.00, 6.0),
        (-1.00, 0.00, 4.0),
        (0.00, -1.00, 2.0),
        (0.00, 1.00, 0.0),
    ];

    let mut best_pt = PointI::new(
        clamp_x(src_pt.x + (ideal_dist * 0.78).round() as i32),
        clamp_y(src_pt.y - (ideal_dist * 0.62).round() as i32),
    );
    let mut best_score = f64::NEG_INFINITY;

    for &(ux, uy, bonus) in DIRS {
        let raw_x = src_pt.x + (ux * ideal_dist).round() as i32;
        let raw_y = src_pt.y + (uy * ideal_dist).round() as i32;
        let cx = clamp_x(raw_x);
        let cy = clamp_y(raw_y);
        let actual_dist = ((cx - src_pt.x) as f64).hypot((cy - src_pt.y) as f64);
        let clamp_penalty = ((cx - raw_x) as f64).hypot((cy - raw_y) as f64) * 1.35;
        let non_overlap = if actual_dist >= (r + src_ring_r + 6) as f64 {
            500.0
        } else {
            0.0
        };
        let score = non_overlap + actual_dist - clamp_penalty + bonus;
        if score > best_score {
            best_score = score;
            best_pt = PointI::new(cx, cy);
        }
    }
    best_pt
}

/// 归一化角度至 `(-180, 180]`。
#[inline]
pub fn normalize_angle_deg(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let mut a = deg % 360.0;
    if a <= -180.0 {
        a += 360.0;
    }
    if a > 180.0 {
        a -= 360.0;
    }
    if a.abs() < 1e-4 { 0.0 } else { a }
}

#[inline]
pub fn rotate_vec_2d(v: (f32, f32), deg: f32) -> (f32, f32) {
    if deg.abs() <= 0.05 {
        return v;
    }
    let (s, c) = deg.to_radians().sin_cos();
    (v.0 * c - v.1 * s, v.0 * s + v.1 * c)
}

#[inline]
pub fn local_to_world_2d(local_pt: (f32, f32), center: (f32, f32), deg: f32) -> (f32, f32) {
    if deg.abs() <= 0.05 {
        return local_pt;
    }
    let r = rotate_vec_2d((local_pt.0 - center.0, local_pt.1 - center.1), deg);
    (center.0 + r.0, center.1 + r.1)
}

#[inline]
pub fn world_to_local_2d(world_pt: (f32, f32), center: (f32, f32), deg: f32) -> (f32, f32) {
    if deg.abs() <= 0.05 {
        return world_pt;
    }
    let r = rotate_vec_2d((world_pt.0 - center.0, world_pt.1 - center.1), -deg);
    (center.0 + r.0, center.1 + r.1)
}

/// 获取旋转后矩形的 4 个世界坐标角点 `(LT, RT, RB, LB)`。
#[inline]
pub fn rotated_corners_f(local_box: RectI, deg: f32) -> [(f32, f32); 4] {
    let cx = (local_box.left + local_box.right) as f32 * 0.5;
    let cy = (local_box.top + local_box.bottom) as f32 * 0.5;
    let center = (cx, cy);
    let l = local_box.left as f32;
    let t = local_box.top as f32;
    let r = local_box.right as f32;
    let b = local_box.bottom as f32;
    [
        local_to_world_2d((l, t), center, deg),
        local_to_world_2d((r, t), center, deg),
        local_to_world_2d((r, b), center, deg),
        local_to_world_2d((l, b), center, deg),
    ]
}

/// 计算旋转矩形在世界坐标系下的外接轴对齐包围盒 (AABB)。
pub fn compute_world_aabb(local_box: RectI, deg: f32, pad: i32) -> RectI {
    if deg.abs() <= 0.05 {
        return RectI::new(
            local_box.left.saturating_sub(pad),
            local_box.top.saturating_sub(pad),
            local_box.right.saturating_add(pad),
            local_box.bottom.saturating_add(pad),
        );
    }
    let corners = rotated_corners_f(local_box, deg);
    let mut min_x = corners[0].0;
    let mut max_x = corners[0].0;
    let mut min_y = corners[0].1;
    let mut max_y = corners[0].1;
    for &(x, y) in &corners[1..] {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let ix1 = (min_x.floor() as i32).saturating_sub(pad);
    let iy1 = (min_y.floor() as i32).saturating_sub(pad);
    let ix2 = (max_x.ceil() as i32).saturating_add(pad);
    let iy2 = (max_y.ceil() as i32).saturating_add(pad);
    RectI::new(ix1, iy1, ix2.max(ix1 + 1), iy2.max(iy1 + 1))
}

/// 棒棒糖旋转柄在世界坐标系中的精准锚点（顶部贴边时自动优雅下翻至底边外侧）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotateHandleGeometry {
    pub stem_start_world: (f32, f32),
    pub knob_center_world: (f32, f32),
    pub flipped_to_bottom: bool,
}

/// 1:1 移植 `main:MarkupTransform2D.h::computeRotateHandleGeometry`。
pub fn compute_rotate_handle_geometry(
    local_box: RectI,
    deg: f32,
    dpi_scale: f32,
    canvas_height: i32,
) -> RotateHandleGeometry {
    let dpi = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let sqrt_dpi = dpi.sqrt();
    let stem_len = 26.0 * sqrt_dpi;
    let cx = (local_box.left + local_box.right) as f32 * 0.5;
    let cy = (local_box.top + local_box.bottom) as f32 * 0.5;
    let center = (cx, cy);

    let top_start_w = local_to_world_2d((cx, local_box.top as f32), center, deg);
    let top_knob_w = local_to_world_2d((cx, local_box.top as f32 - stem_len), center, deg);

    let min_top_margin = 14.0 * sqrt_dpi;
    if top_knob_w.1 < min_top_margin {
        let bot_start_w = local_to_world_2d((cx, local_box.bottom as f32), center, deg);
        let bot_knob_w = local_to_world_2d((cx, local_box.bottom as f32 + stem_len), center, deg);
        if canvas_height <= 0
            || bot_knob_w.1 <= canvas_height as f32 - min_top_margin
            || bot_knob_w.1 > top_knob_w.1
        {
            return RotateHandleGeometry {
                stem_start_world: bot_start_w,
                knob_center_world: bot_knob_w,
                flipped_to_bottom: true,
            };
        }
    }
    RotateHandleGeometry {
        stem_start_world: top_start_w,
        knob_center_world: top_knob_w,
        flipped_to_bottom: false,
    }
}

fn opposite_anchor_local(b: RectI, handle: SelectionHandle) -> (f32, f32) {
    let (l, t, r, bot) = (b.left as f32, b.top as f32, b.right as f32, b.bottom as f32);
    let (cx, cy) = ((l + r) * 0.5, (t + bot) * 0.5);
    match handle {
        SelectionHandle::LeftTop => (r, bot),
        SelectionHandle::Top => (cx, bot),
        SelectionHandle::RightTop => (l, bot),
        SelectionHandle::Right => (l, cy),
        SelectionHandle::RightBottom => (l, t),
        SelectionHandle::Bottom => (cx, t),
        SelectionHandle::LeftBottom => (r, t),
        SelectionHandle::Left => (r, cy),
        _ => (cx, cy),
    }
}

/// 对侧锚点绝对固定的旋转矩形无漂移缩放算法（1:1 移植 `main:MarkupTransform2D.h`）。
pub fn compute_anchored_rotated_resize(
    orig_local_box: RectI,
    deg: f32,
    world_dx: i32,
    world_dy: i32,
    handle: SelectionHandle,
    min_w: i32,
    min_h: i32,
) -> RectI {
    let orig_center = (
        (orig_local_box.left + orig_local_box.right) as f32 * 0.5,
        (orig_local_box.top + orig_local_box.bottom) as f32 * 0.5,
    );
    let anchor_world = local_to_world_2d(opposite_anchor_local(orig_local_box, handle), orig_center, deg);
    let local_delta = rotate_vec_2d((world_dx as f32, world_dy as f32), -deg);

    let mut w = orig_local_box.width() as f32;
    let mut h = orig_local_box.height() as f32;
    match handle {
        SelectionHandle::LeftTop => {
            w -= local_delta.0;
            h -= local_delta.1;
        }
        SelectionHandle::Top => h -= local_delta.1,
        SelectionHandle::RightTop => {
            w += local_delta.0;
            h -= local_delta.1;
        }
        SelectionHandle::Right => w += local_delta.0,
        SelectionHandle::RightBottom => {
            w += local_delta.0;
            h += local_delta.1;
        }
        SelectionHandle::Bottom => h += local_delta.1,
        SelectionHandle::LeftBottom => {
            w -= local_delta.0;
            h += local_delta.1;
        }
        SelectionHandle::Left => w -= local_delta.0,
        _ => {}
    }

    let new_w = (w.round() as i32).max(min_w);
    let new_h = (h.round() as i32).max(min_h);
    let origin_box = RectI::new(0, 0, new_w, new_h);
    let origin_center = (new_w as f32 * 0.5, new_h as f32 * 0.5);
    let anc_local = opposite_anchor_local(origin_box, handle);
    let anc_off = (anc_local.0 - origin_center.0, anc_local.1 - origin_center.1);
    let rot_off = rotate_vec_2d(anc_off, deg);
    let new_center = (anchor_world.0 - rot_off.0, anchor_world.1 - rot_off.1);

    let nx = (new_center.0 - new_w as f32 * 0.5).round() as i32;
    let ny = (new_center.1 - new_h as f32 * 0.5).round() as i32;
    RectI::new(nx, ny, nx + new_w, ny + new_h)
}

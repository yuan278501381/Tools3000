//! 全标注智能橡皮擦局部非破坏性劈断与对象移除引擎 (`eraser.rs`)。
//!
//! 1:1 移植 `main:src/capture/MarkupEngine.cpp:1592-1778`：
//! - 自由路径（画笔 `Pen`、自由荧光笔 `Highlight`、自由涂抹 `Mosaic`/`Blur`/`Inpaint`）：
//!   对靠近橡皮擦圆的长线段按 `<= 2.5px` 细分插值，在擦除处无损劈断为独立子路径；
//! - 几何与对象图元（矩形/圆角/椭圆/直线/箭头/文字/序号/聚光灯/放大镜等）：
//!   使用无手柄本体命中测试，命中即整元移除（空心矩形/椭圆中心留白绝不误删）。

use crate::hit_test::hit_test_element;
use crate::types::{MarkupElement, MarkupTool, PointI};

#[inline]
fn is_erasable_freehand(elem: &MarkupElement) -> bool {
    if elem.pen_points.is_empty() {
        return false;
    }
    match elem.tool {
        MarkupTool::Pen => true,
        MarkupTool::Highlight => elem.text_spans.is_empty(),
        MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => elem.effect_freehand_mode,
        _ => false,
    }
}

#[inline]
fn point_to_segment_dist_sq(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        let dx = p.0 - a.0;
        let dy = p.1 - a.1;
        return dx * dx + dy * dy;
    }
    let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len_sq).clamp(0.0, 1.0);
    let dx = p.0 - (a.0 + vx * t);
    let dy = p.1 - (a.1 + vy * t);
    dx * dx + dy * dy
}

fn sync_freehand_bounds(elem: &mut MarkupElement) {
    if elem.pen_points.is_empty() {
        return;
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for p in &elem.pen_points {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    elem.start_pt = PointI::new(min_x, min_y);
    elem.end_pt = PointI::new(max_x, max_y);
}

/// 在点 `pt` 与擦除半径 `radius` 执行强异常安全的局部劈断/整元擦除；
/// 若未命中任何图元返回 `None`（零堆拷贝），否则返回更新后的完整图元列表。
pub fn erase_elements_at_point(
    elements: &[MarkupElement],
    next_id: &mut u64,
    pt: (f32, f32),
    radius: f32,
) -> Option<Vec<MarkupElement>> {
    if radius <= 0.5 || elements.is_empty() {
        return None;
    }

    struct EraseReplacement {
        index: usize,
        pieces: Vec<MarkupElement>,
    }

    let mut replacements: Vec<EraseReplacement> = Vec::new();
    let pt_i = PointI::new(pt.0.round() as i32, pt.1.round() as i32);
    let obj_tol = radius.round().clamp(4.0, 96.0) as i32;

    for (idx, src) in elements.iter().enumerate() {
        if !is_erasable_freehand(src) {
            if matches!(src.tool, MarkupTool::Watermark | MarkupTool::Eraser) {
                continue;
            }
            if hit_test_element(src, pt_i, obj_tol, false).is_some() {
                replacements.push(EraseReplacement {
                    index: idx,
                    pieces: Vec::new(),
                });
            }
            continue;
        }

        let eff_stroke = if src.effect_freehand_mode {
            src.effect_brush_width.max(4) as f32
        } else {
            src.thickness * src.dpi_scale.clamp(1.0, 4.0)
        };
        let eff_radius = radius + (eff_stroke * 0.25).min(3.0);
        let eff_radius_sq = eff_radius * eff_radius;

        // 1. AABB 快排
        let mut min_x = src.pen_points[0].x;
        let mut min_y = src.pen_points[0].y;
        let mut max_x = min_x;
        let mut max_y = min_y;
        for p in &src.pen_points {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        let margin = eff_radius + 4.0;
        if pt.0 < min_x as f32 - margin
            || pt.0 > max_x as f32 + margin
            || pt.1 < min_y as f32 - margin
            || pt.1 > max_y as f32 + margin
        {
            continue;
        }

        // 2. 单点路径快速判定
        if src.pen_points.len() == 1 {
            let dx = src.pen_points[0].x as f32 - pt.0;
            let dy = src.pen_points[0].y as f32 - pt.1;
            if dx * dx + dy * dy <= eff_radius_sq {
                replacements.push(EraseReplacement {
                    index: idx,
                    pieces: Vec::new(),
                });
            }
            continue;
        }

        // 3. 局部细分：对靠近橡皮擦圆的线段按 <= 2.5px 步长插值防跨段跳跃漏擦
        let mut densified = Vec::with_capacity(src.pen_points.len() + 16);
        let mut any_near = false;
        let near_thresh_sq = (eff_radius + 3.0) * (eff_radius + 3.0);
        densified.push(src.pen_points[0]);
        for w in src.pen_points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let af = (a.x as f32, a.y as f32);
            let bf = (b.x as f32, b.y as f32);
            if point_to_segment_dist_sq(pt, af, bf) <= near_thresh_sq {
                any_near = true;
                let seg_len = (bf.0 - af.0).hypot(bf.1 - af.1);
                let steps = (seg_len / 2.5).ceil() as i32;
                if steps > 1 {
                    for s in 1..steps {
                        let t = s as f32 / steps as f32;
                        let mid = PointI::new(
                            (af.0 + (bf.0 - af.0) * t).round() as i32,
                            (af.1 + (bf.1 - af.1) * t).round() as i32,
                        );
                        if densified.last().copied() != Some(mid) {
                            densified.push(mid);
                        }
                    }
                }
            }
            if densified.last().copied() != Some(b) {
                densified.push(b);
            }
        }
        if !any_near {
            continue;
        }

        // 4. 逐点过滤并在断裂处拆分为独立子路径
        let mut erased_any = false;
        let mut segments: Vec<Vec<PointI>> = Vec::new();
        let mut current: Vec<PointI> = Vec::new();
        for p in densified {
            let dx = p.x as f32 - pt.0;
            let dy = p.y as f32 - pt.1;
            if dx * dx + dy * dy <= eff_radius_sq {
                erased_any = true;
                if current.len() >= 2 {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            } else {
                current.push(p);
            }
        }
        if current.len() >= 2 {
            segments.push(current);
        }
        if !erased_any {
            continue;
        }

        let mut pieces = Vec::with_capacity(segments.len());
        for (seg_idx, seg) in segments.into_iter().enumerate() {
            let mut piece = src.clone();
            if seg_idx > 0 {
                piece.id = *next_id;
                *next_id = next_id.saturating_add(1);
            }
            piece.pen_points = seg;
            if piece.effect_freehand_mode {
                sync_freehand_bounds(&mut piece);
            } else {
                piece.start_pt = piece.pen_points[0];
                piece.end_pt = *piece.pen_points.last().unwrap();
            }
            pieces.push(piece);
        }
        replacements.push(EraseReplacement { index: idx, pieces });
    }

    if replacements.is_empty() {
        return None;
    }

    let mut rebuilt = Vec::with_capacity(elements.len() + replacements.len());
    let mut rep_cursor = 0usize;
    for (idx, elem) in elements.iter().enumerate() {
        if rep_cursor < replacements.len() && replacements[rep_cursor].index == idx {
            rebuilt.append(&mut replacements[rep_cursor].pieces);
            rep_cursor += 1;
        } else {
            rebuilt.push(elem.clone());
        }
    }
    Some(rebuilt)
}

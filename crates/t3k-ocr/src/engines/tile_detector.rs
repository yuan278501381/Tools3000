//! `DeepOcrTileDetector` — 长截图纵向滑窗切片规划与跨片检测框去重引擎。
//!
//! 对照 `DeepOcrTileDetector.cpp` 1:1 纯 Rust 实现：
//! 1. 常规尺寸或非细长图返回 `use_tiling = false`（零额外开销直通）；
//! 2. 高纵横比超长图生成重叠滑窗切片计划（确保送入 DBNet 时保持 `>= 0.75x` 清晰分辨率，相邻重叠 160~200px，至多 32 片）；
//! 3. 将各片 DBNet 检测框映射回原图坐标，并执行跨重叠区去重与切缝截断残框抑制。

use crate::engines::deep_postprocess::DET_MIN_BOX_SIDE_PX;
use crate::types::{DbDetectedQuad, Point2f};

/// 默认 DBNet 最长边限制（与 `DeepOcrConstants::kDetMaxSideLen` 一致）。
pub const DEFAULT_DET_MAX_SIDE_LEN: i32 = 1280;
pub const MIN_TILED_OVERLAP_PX: i32 = 160;
pub const MAX_TILED_OVERLAP_PX: i32 = 200;
pub const MAX_VERTICAL_TILES: i32 = 32;
pub const MIN_TALL_ASPECT_RATIO: f32 = 1.8;

/// 单个纵向切片区域描述。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeepOcrVerticalTile {
    /// 原图纵向起点（含）。
    pub y_start: i32,
    /// 原图纵向终点（不含）。
    pub y_end: i32,
    /// 与上一片重叠高度 (px)。
    pub overlap_top: i32,
    /// 与下一片重叠高度 (px)。
    pub overlap_bottom: i32,
}

impl DeepOcrVerticalTile {
    #[inline]
    pub const fn height(&self) -> i32 {
        self.y_end - self.y_start
    }
}

/// 纵向滑窗切片计划。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeepOcrTilePlan {
    pub use_tiling: bool,
    pub tiles: Vec<DeepOcrVerticalTile>,
}

/// 长截图纵向滑窗切片规划器与跨片检测框去重器。
pub struct DeepOcrTileDetector;

#[derive(Debug, Clone)]
struct MappedQuadCandidate {
    quad: DbDetectedQuad,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    width: f32,
    height: f32,
    area: f32,
    tile_index: usize,
    touches_cut_edge: bool,
    suppressed: bool,
}

impl MappedQuadCandidate {
    #[inline]
    fn quality_score(&self) -> f32 {
        let edge_penalty = if self.touches_cut_edge { 0.35 } else { 1.0 };
        self.area * (0.65 + 0.35 * self.quad.score.clamp(0.0, 1.0)) * edge_penalty
    }
}

fn is_same_detection_across_tiles(a: &MappedQuadCandidate, b: &MappedQuadCandidate) -> bool {
    if a.tile_index == b.tile_index {
        return false;
    }

    let ix1 = a.min_x.max(b.min_x);
    let iy1 = a.min_y.max(b.min_y);
    let ix2 = a.max_x.min(b.max_x);
    let iy2 = a.max_y.min(b.max_y);
    let iw = ix2 - ix1;
    let ih = iy2 - iy1;
    if iw <= 0.0 || ih <= 0.0 {
        return false;
    }

    let inter_area = iw * ih;
    let union_area = a.area + b.area - inter_area;
    let min_area = a.area.min(b.area).max(1.0);
    let iou = if union_area > 1e-3 {
        inter_area / union_area
    } else {
        0.0
    };
    if iou >= 0.35 {
        return true;
    }

    let containment = inter_area / min_area;
    if containment >= 0.55 {
        return true;
    }

    let min_h = a.height.min(b.height).max(1.0);
    let min_w = a.width.min(b.width).max(1.0);
    let y_overlap_ratio = ih / min_h;
    let x_overlap_ratio = iw / min_w;
    if y_overlap_ratio >= 0.60 && x_overlap_ratio >= 0.50 {
        return true;
    }

    // 切缝截断残框：若其中一方紧贴切片内部切缝，且横向高度重合、纵向与完整框存在明显重叠，则判定为同一行断裂残框
    if (a.touches_cut_edge || b.touches_cut_edge)
        && y_overlap_ratio >= 0.35
        && x_overlap_ratio >= 0.55
    {
        return true;
    }
    false
}

impl DeepOcrTileDetector {
    /// 规划超长截图纵向滑窗切片方案；常规尺寸或非细长图返回 `use_tiling = false`（零额外开销直通）。
    pub fn plan_vertical_tiles(
        orig_width: i32,
        orig_height: i32,
        det_max_side_len: i32,
    ) -> DeepOcrTilePlan {
        let mut plan = DeepOcrTilePlan::default();
        if orig_width < 64 || orig_height <= 0 || det_max_side_len <= 0 {
            return plan;
        }

        let trigger_height = (det_max_side_len.saturating_mul(3)) / 2;
        let aspect = (orig_height as f32) / (orig_width as f32);
        if orig_height <= trigger_height || aspect < MIN_TALL_ASPECT_RATIO {
            return plan;
        }

        let mut target_tile_h = if orig_width > det_max_side_len {
            orig_width.clamp(det_max_side_len, (det_max_side_len * 4) / 3)
        } else {
            let max_for_scale_75 = ((det_max_side_len as f32) / 0.75).floor() as i32;
            det_max_side_len.min(max_for_scale_75)
        };

        let mut overlap_px = (target_tile_h / 7).clamp(MIN_TILED_OVERLAP_PX, MAX_TILED_OVERLAP_PX);
        if overlap_px >= target_tile_h / 2 {
            overlap_px = target_tile_h / 4;
        }

        // 极端超长截图防护：若按默认窗高会超过最大切片数，平滑放宽窗高以控制总延迟
        let min_step = (target_tile_h - overlap_px).max(64);
        let est_count = 1 + (orig_height - target_tile_h + min_step - 1).max(0) / min_step;
        if est_count > MAX_VERTICAL_TILES {
            let required_step = (orig_height - overlap_px + MAX_VERTICAL_TILES - 1) / MAX_VERTICAL_TILES;
            target_tile_h = target_tile_h.max(required_step + overlap_px);
        }

        let step = (target_tile_h - overlap_px).max(64);
        let mut tiles: Vec<DeepOcrVerticalTile> = Vec::new();
        let mut y = 0i32;
        while y < orig_height {
            let y_end = orig_height.min(y + target_tile_h);
            let mut y_start = y;
            if y_end == orig_height && y_start > 0 && (y_end - y_start) < target_tile_h {
                let pulled_start = (orig_height - target_tile_h).max(0);
                if tiles.is_empty() || pulled_start > tiles.last().map(|t| t.y_start).unwrap_or(-1) {
                    y_start = pulled_start;
                }
            }
            tiles.push(DeepOcrVerticalTile {
                y_start,
                y_end,
                overlap_top: 0,
                overlap_bottom: 0,
            });
            if y_end >= orig_height {
                break;
            }
            y = y_start + step;
        }

        if tiles.len() <= 1 {
            return plan;
        }

        let len = tiles.len();
        for i in 0..len {
            if i > 0 {
                tiles[i].overlap_top = (tiles[i - 1].y_end - tiles[i].y_start).max(0);
            }
            if i + 1 < len {
                tiles[i].overlap_bottom = (tiles[i].y_end - tiles[i + 1].y_start).max(0);
            }
        }

        plan.use_tiling = true;
        plan.tiles = tiles;
        plan
    }

    /// 将各切片的局部 DBNet 检测框映射回原图全局坐标，并执行跨重叠区去重与边界断裂框抑制。
    pub fn merge_tiled_quads(
        per_tile_quads: &[Vec<DbDetectedQuad>],
        plan: &DeepOcrTilePlan,
        orig_width: i32,
        orig_height: i32,
    ) -> Vec<DbDetectedQuad> {
        if plan.tiles.is_empty() || per_tile_quads.is_empty() || orig_width <= 0 || orig_height <= 0
        {
            return Vec::new();
        }

        let tile_count = per_tile_quads.len().min(plan.tiles.len());
        let total_reserve: usize = per_tile_quads[..tile_count].iter().map(Vec::len).sum();
        let mut candidates: Vec<MappedQuadCandidate> = Vec::with_capacity(total_reserve);
        const CUT_EDGE_MARGIN_PX: f32 = 6.0;

        for t in 0..tile_count {
            let tile = plan.tiles[t];
            let tile_h = tile.height() as f32;
            let has_top_seam = t > 0 && tile.overlap_top > 0;
            let has_bottom_seam = t + 1 < tile_count && tile.overlap_bottom > 0;

            for local_quad in &per_tile_quads[t] {
                let mut local_min_y = f32::MAX;
                let mut local_max_y = f32::MIN;
                let mut min_x = f32::MAX;
                let mut min_y = f32::MAX;
                let mut max_x = f32::MIN;
                let mut max_y = f32::MIN;

                let mut global_quad = *local_quad;
                for k in 0..4 {
                    let pt = local_quad.corners[k];
                    local_min_y = local_min_y.min(pt.y);
                    local_max_y = local_max_y.max(pt.y);
                    let gx = pt.x.clamp(0.0, orig_width as f32);
                    let gy = (pt.y + tile.y_start as f32).clamp(0.0, orig_height as f32);
                    global_quad.corners[k] = Point2f::new(gx, gy);
                    min_x = min_x.min(gx);
                    min_y = min_y.min(gy);
                    max_x = max_x.max(gx);
                    max_y = max_y.max(gy);
                }

                let w = max_x - min_x;
                let h = max_y - min_y;
                if w < DET_MIN_BOX_SIDE_PX || h < DET_MIN_BOX_SIDE_PX {
                    continue;
                }

                let touches_top_cut = has_top_seam && local_min_y <= CUT_EDGE_MARGIN_PX;
                let touches_bottom_cut = has_bottom_seam && local_max_y >= tile_h - CUT_EDGE_MARGIN_PX;

                candidates.push(MappedQuadCandidate {
                    quad: global_quad,
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                    width: w,
                    height: h,
                    area: w * h,
                    tile_index: t,
                    touches_cut_edge: touches_top_cut || touches_bottom_cut,
                    suppressed: false,
                });
            }
        }

        dedup_candidates(&mut candidates);

        let mut kept: Vec<&MappedQuadCandidate> =
            candidates.iter().filter(|c| !c.suppressed).collect();
        kept.sort_by(|a, b| {
            let cy_a = 0.5 * (a.min_y + a.max_y);
            let cy_b = 0.5 * (b.min_y + b.max_y);
            let row_tol = 6.0f32.max(a.height.min(b.height) * 0.45);
            if (cy_a - cy_b).abs() > row_tol {
                cy_a.total_cmp(&cy_b)
            } else {
                a.min_x.total_cmp(&b.min_x)
            }
        });

        kept.into_iter().map(|c| c.quad).collect()
    }
}

fn dedup_candidates(candidates: &mut [MappedQuadCandidate]) {
    let n = candidates.len();
    for i in 0..n {
        if candidates[i].suppressed {
            continue;
        }
        for j in (i + 1)..n {
            if candidates[j].suppressed {
                continue;
            }
            if !is_same_detection_across_tiles(&candidates[i], &candidates[j]) {
                continue;
            }
            let keep_i = if candidates[i].touches_cut_edge != candidates[j].touches_cut_edge {
                !candidates[i].touches_cut_edge
            } else {
                candidates[i].quality_score() >= candidates[j].quality_score()
            };
            if keep_i {
                candidates[j].suppressed = true;
            } else {
                candidates[i].suppressed = true;
                break;
            }
        }
    }
}

/// 对已带切片索引及切缝标志的检测框集合或切片结果执行跨片重叠去重（公开便捷接口）。
pub fn dedup_tiled_detections(
    per_tile_quads: &[Vec<DbDetectedQuad>],
    plan: &DeepOcrTilePlan,
    orig_width: i32,
    orig_height: i32,
) -> Vec<DbDetectedQuad> {
    DeepOcrTileDetector::merge_tiled_quads(per_tile_quads, plan, orig_width, orig_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_quad(x1: f32, y1: f32, x2: f32, y2: f32, score: f32) -> DbDetectedQuad {
        DbDetectedQuad {
            corners: [
                Point2f::new(x1, y1),
                Point2f::new(x2, y1),
                Point2f::new(x2, y2),
                Point2f::new(x1, y2),
            ],
            score,
        }
    }

    #[test]
    fn normal_image_bypasses_tiling_and_tall_image_plans_overlapping_tiles() {
        let normal = DeepOcrTileDetector::plan_vertical_tiles(1200, 900, DEFAULT_DET_MAX_SIDE_LEN);
        assert!(!normal.use_tiling);
        assert!(normal.tiles.is_empty());

        let tall = DeepOcrTileDetector::plan_vertical_tiles(800, 4200, DEFAULT_DET_MAX_SIDE_LEN);
        assert!(tall.use_tiling);
        assert!(tall.tiles.len() >= 3);
        assert_eq!(tall.tiles.first().unwrap().y_start, 0);
        assert_eq!(tall.tiles.last().unwrap().y_end, 4200);
        for w in tall.tiles.windows(2) {
            assert!(w[0].y_end > w[1].y_start, "adjacent tiles must overlap");
            assert_eq!(w[1].overlap_top, w[0].y_end - w[1].y_start);
            assert_eq!(w[0].overlap_bottom, w[0].y_end - w[1].y_start);
        }
    }

    #[test]
    fn dedup_tiled_detections_removes_overlapping_and_cut_edge_fragments() {
        let plan = DeepOcrTileDetector::plan_vertical_tiles(800, 2800, DEFAULT_DET_MAX_SIDE_LEN);
        assert!(plan.use_tiling);
        let tile0_h = plan.tiles[0].height() as f32;
        let overlap_y = plan.tiles[1].y_start as f32 + 40.0;

        // 1) 在第 0 片底缘切缝处生成一个被截断的小残框（y_max 接近 tile0_h）
        // 2) 在第 1 片远离顶缝内部生成同一行的完整框
        let tile0_local_cut = rect_quad(100.0, tile0_h - 18.0, 280.0, tile0_h - 2.0, 0.91);
        let tile1_y_in_global = plan.tiles[0].y_start as f32 + tile0_h - 18.0;
        let tile1_local_y = tile1_y_in_global - plan.tiles[1].y_start as f32;
        let tile1_full = rect_quad(100.0, tile1_local_y, 380.0, tile1_local_y + 22.0, 0.89);

        // 重叠区完全重复的框，只保留一份
        let tile0_dup = rect_quad(60.0, overlap_y, 260.0, overlap_y + 26.0, 0.95);
        let tile1_dup = rect_quad(
            60.0,
            overlap_y - plan.tiles[1].y_start as f32,
            260.0,
            overlap_y - plan.tiles[1].y_start as f32 + 26.0,
            0.88,
        );

        let merged = dedup_tiled_detections(
            &[vec![tile0_dup, tile0_local_cut], vec![tile1_dup, tile1_full]],
            &plan,
            800,
            2800,
        );
        // 期望仅保留 2 个非重复完整框
        assert_eq!(merged.len(), 2);
        // 切缝残框已被第 1 片的完整宽框取代
        assert!(merged.iter().any(|q| (q.corners[1].x - 380.0).abs() < 1.0));
    }
}

//! `HudAvoidanceEngine` — 多屏选区外/内浮栏智能几何防重叠避让引擎。
//!
//! 完整移植原 `HudAvoidanceEngine.{h,cpp}` 并原生升级支持：
//! 1. **负坐标副屏与混合 DPI 零假设**：所有边界与钳制均基于任意 `RectF` 工作区边界
//!    （如左副屏 `[-1920, 0, 0, 1080]` 或上副屏 `[0, -1440, 2560, 0]`），严禁假设主屏 `(0, 0)`；
//! 2. **16 候选位综合代价评估**：外侧上下 6 位 + 外侧左右 4 位 + 内侧 6 位，叠加越界位移惩罚、
//!    外侧反向压入选区惩罚、6 类动态障碍物重叠面积积分惩罚与迟滞防抖 `stability_bonus`；
//! 3. **原地防“猫捉老鼠”锁定**：已停稳锚点在仅被自由移动光标安全圈接近、未碰撞实体障碍物时，
//!    自动原地锁定以让用户从容点击胶囊按钮。

use serde::{Deserialize, Serialize};

use crate::types::RectF;

const BASE_COST_TOP_LEFT: f32 = 0.0;
const BASE_COST_TOP_RIGHT: f32 = 12.0;
const BASE_COST_BOTTOM_LEFT: f32 = 24.0;
const BASE_COST_BOTTOM_RIGHT: f32 = 36.0;
const BASE_COST_TOP_CENTER: f32 = 45.0;
const BASE_COST_BOTTOM_CENTER: f32 = 55.0;

const BASE_COST_OUTER_LEFT_TOP: f32 = 60.0;
const BASE_COST_OUTER_LEFT_CENTER: f32 = 70.0;
const BASE_COST_OUTER_RIGHT_TOP: f32 = 65.0;
const BASE_COST_OUTER_RIGHT_CENTER: f32 = 75.0;

const BASE_COST_INSIDE_TOP_LEFT: f32 = 85.0;
const BASE_COST_INSIDE_TOP_RIGHT: f32 = 95.0;
const BASE_COST_INSIDE_BOTTOM_LEFT: f32 = 105.0;
const BASE_COST_INSIDE_BOTTOM_RIGHT: f32 = 115.0;
const BASE_COST_INSIDE_TOP_CENTER: f32 = 125.0;
const BASE_COST_INSIDE_BOTTOM_CENTER: f32 = 135.0;

const MULTIPLIER_PRIMARY_TOOLBAR: f32 = 1000.0;
const MULTIPLIER_SECONDARY_TOOLBAR: f32 = 1000.0;
const MULTIPLIER_CURSOR: f32 = 800.0;
const MULTIPLIER_HANDLE: f32 = 500.0;
const MULTIPLIER_ANNOTATION: f32 = 300.0;
const MULTIPLIER_CUSTOM: f32 = 400.0;

const SHIFT_PENALTY_FACTOR: f32 = 12.0;
const ANCHOR_OVERLAP_PENALTY_FACTOR: f32 = 25.0;

/// 障碍物几何语义分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudObstacleType {
    Cursor,
    PrimaryToolbar,
    SecondaryToolbar,
    SelectionHandle,
    ActiveAnnotation,
    CustomRect,
}

impl HudObstacleType {
    #[inline]
    pub const fn penalty_multiplier(self) -> f32 {
        match self {
            Self::PrimaryToolbar => MULTIPLIER_PRIMARY_TOOLBAR,
            Self::SecondaryToolbar => MULTIPLIER_SECONDARY_TOOLBAR,
            Self::Cursor => MULTIPLIER_CURSOR,
            Self::SelectionHandle => MULTIPLIER_HANDLE,
            Self::ActiveAnnotation => MULTIPLIER_ANNOTATION,
            Self::CustomRect => MULTIPLIER_CUSTOM,
        }
    }
}

/// 障碍物几何描述符。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HudObstacle {
    pub rect: RectF,
    pub obstacle_type: HudObstacleType,
    pub weight: f32,
}

impl HudObstacle {
    #[inline]
    pub const fn new(rect: RectF, obstacle_type: HudObstacleType) -> Self {
        Self {
            rect,
            obstacle_type,
            weight: 1.0,
        }
    }

    #[inline]
    pub const fn with_weight(mut self, weight: f32) -> Self {
        self.weight = weight;
        self
    }
}

/// HUD 16 候选挂载边缘锚点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudAnchorEdge {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    TopCenter,
    BottomCenter,
    InsideTopLeft,
    InsideTopRight,
    InsideBottomLeft,
    InsideBottomRight,
    InsideTopCenter,
    InsideBottomCenter,
    OuterLeftTop,
    OuterLeftCenter,
    OuterRightTop,
    OuterRightCenter,
}

impl HudAnchorEdge {
    pub const ALL: [Self; 16] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::TopCenter,
        Self::BottomCenter,
        Self::InsideTopLeft,
        Self::InsideTopRight,
        Self::InsideBottomLeft,
        Self::InsideBottomRight,
        Self::InsideTopCenter,
        Self::InsideBottomCenter,
        Self::OuterLeftTop,
        Self::OuterLeftCenter,
        Self::OuterRightTop,
        Self::OuterRightCenter,
    ];

    #[inline]
    pub const fn is_inside(self) -> bool {
        matches!(
            self,
            Self::InsideTopLeft
                | Self::InsideTopRight
                | Self::InsideBottomLeft
                | Self::InsideBottomRight
                | Self::InsideTopCenter
                | Self::InsideBottomCenter
        )
    }

    #[inline]
    pub const fn base_cost(self) -> f32 {
        match self {
            Self::TopLeft => BASE_COST_TOP_LEFT,
            Self::TopRight => BASE_COST_TOP_RIGHT,
            Self::BottomLeft => BASE_COST_BOTTOM_LEFT,
            Self::BottomRight => BASE_COST_BOTTOM_RIGHT,
            Self::TopCenter => BASE_COST_TOP_CENTER,
            Self::BottomCenter => BASE_COST_BOTTOM_CENTER,
            Self::InsideTopLeft => BASE_COST_INSIDE_TOP_LEFT,
            Self::InsideTopRight => BASE_COST_INSIDE_TOP_RIGHT,
            Self::InsideBottomLeft => BASE_COST_INSIDE_BOTTOM_LEFT,
            Self::InsideBottomRight => BASE_COST_INSIDE_BOTTOM_RIGHT,
            Self::InsideTopCenter => BASE_COST_INSIDE_TOP_CENTER,
            Self::InsideBottomCenter => BASE_COST_INSIDE_BOTTOM_CENTER,
            Self::OuterLeftTop => BASE_COST_OUTER_LEFT_TOP,
            Self::OuterLeftCenter => BASE_COST_OUTER_LEFT_CENTER,
            Self::OuterRightTop => BASE_COST_OUTER_RIGHT_TOP,
            Self::OuterRightCenter => BASE_COST_OUTER_RIGHT_CENTER,
        }
    }
}

/// 单块物理显示器工作区描述符（含任意负坐标边界与独立混合 DPI 缩放）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MonitorWorkArea {
    pub bounds: RectF,
    pub dpi_scale: f32,
}

impl MonitorWorkArea {
    #[inline]
    pub const fn new(bounds: RectF, dpi_scale: f32) -> Self {
        Self { bounds, dpi_scale }
    }
}

/// 求解引擎配置参数。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HudPlacementConfig {
    pub edge_gap: f32,
    pub screen_margin: f32,
    pub cursor_safe_radius: f32,
    pub stability_bonus: f32,
    pub allow_inside_candidates: bool,
    pub avoid_cursor: bool,
    pub freeze_on_cursor_approach: bool,
}

impl Default for HudPlacementConfig {
    fn default() -> Self {
        Self {
            edge_gap: 6.0,
            screen_margin: 8.0,
            cursor_safe_radius: 26.0,
            stability_bonus: 45.0,
            allow_inside_candidates: true,
            avoid_cursor: true,
            freeze_on_cursor_approach: true,
        }
    }
}

/// 避让求解结果。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HudPlacementResult {
    pub rect: RectF,
    pub edge: HudAnchorEdge,
    pub is_inside: bool,
    pub cost: f32,
    pub applied_scale: f32,
}

/// 通用多屏 HUD 智能几何防重叠避让引擎。
pub struct HudAvoidanceEngine;

impl HudAvoidanceEngine {
    /// 按最大重叠面积（次选最近中心距离）为选区锚定所属物理显示器及其独立 DPI（绝不假设主屏 `(0, 0)`）。
    pub fn select_monitor_for_anchor(
        anchor_rect: RectF,
        monitors: &[MonitorWorkArea],
    ) -> Option<MonitorWorkArea> {
        if monitors.is_empty() {
            return None;
        }
        let mut best_overlap_idx = None;
        let mut best_area = 0.0f32;
        for (i, mon) in monitors.iter().enumerate() {
            let area = anchor_rect.intersection_area(mon.bounds);
            if area > best_area {
                best_area = area;
                best_overlap_idx = Some(i);
            }
        }
        if let Some(idx) = best_overlap_idx {
            return Some(monitors[idx]);
        }

        let center = anchor_rect.center();
        let mut best_idx = 0usize;
        let mut best_dist_sq = f32::MAX;
        for (i, mon) in monitors.iter().enumerate() {
            let clamped_x = center.x.clamp(mon.bounds.left, mon.bounds.right);
            let clamped_y = center.y.clamp(mon.bounds.top, mon.bounds.bottom);
            let dx = center.x - clamped_x;
            let dy = center.y - clamped_y;
            let dist_sq = dx * dx + dy * dy;
            if dist_sq < best_dist_sq {
                best_dist_sq = dist_sq;
                best_idx = i;
            }
        }
        Some(monitors[best_idx])
    }

    /// 将矩形严格钳制在任意视口工作区 `bounds` 内（原生支持负坐标副屏）。
    #[inline]
    pub fn clamp_to_bounds(rect: RectF, bounds: RectF, margin: f32) -> RectF {
        let w = rect.width();
        let h = rect.height();
        let min_x = bounds.left + margin;
        let min_y = bounds.top + margin;
        let max_x = (bounds.right - margin - w).max(min_x);
        let max_y = (bounds.bottom - margin - h).max(min_y);
        let x = rect.left.clamp(min_x, max_x);
        let y = rect.top.clamp(min_y, max_y);
        RectF::new(x, y, x + w, y + h)
    }

    /// 计算给定边缘锚点的原生未裁剪候选矩形。
    pub fn candidate_rect_for_edge(
        anchor_rect: RectF,
        hud_width: f32,
        hud_height: f32,
        edge: HudAnchorEdge,
        gap: f32,
        scale: f32,
    ) -> RectF {
        let scaled_gap = gap * scale;
        let (x, y) = match edge {
            HudAnchorEdge::TopLeft => (anchor_rect.left, anchor_rect.top - hud_height - scaled_gap),
            HudAnchorEdge::TopRight => (
                anchor_rect.right - hud_width,
                anchor_rect.top - hud_height - scaled_gap,
            ),
            HudAnchorEdge::BottomLeft => (anchor_rect.left, anchor_rect.bottom + scaled_gap),
            HudAnchorEdge::BottomRight => (
                anchor_rect.right - hud_width,
                anchor_rect.bottom + scaled_gap,
            ),
            HudAnchorEdge::TopCenter => (
                (anchor_rect.left + anchor_rect.right - hud_width) * 0.5,
                anchor_rect.top - hud_height - scaled_gap,
            ),
            HudAnchorEdge::BottomCenter => (
                (anchor_rect.left + anchor_rect.right - hud_width) * 0.5,
                anchor_rect.bottom + scaled_gap,
            ),
            HudAnchorEdge::InsideTopLeft => {
                (anchor_rect.left + scaled_gap, anchor_rect.top + scaled_gap)
            }
            HudAnchorEdge::InsideTopRight => (
                anchor_rect.right - hud_width - scaled_gap,
                anchor_rect.top + scaled_gap,
            ),
            HudAnchorEdge::InsideBottomLeft => (
                anchor_rect.left + scaled_gap,
                anchor_rect.bottom - hud_height - scaled_gap,
            ),
            HudAnchorEdge::InsideBottomRight => (
                anchor_rect.right - hud_width - scaled_gap,
                anchor_rect.bottom - hud_height - scaled_gap,
            ),
            HudAnchorEdge::InsideTopCenter => (
                (anchor_rect.left + anchor_rect.right - hud_width) * 0.5,
                anchor_rect.top + scaled_gap,
            ),
            HudAnchorEdge::InsideBottomCenter => (
                (anchor_rect.left + anchor_rect.right - hud_width) * 0.5,
                anchor_rect.bottom - hud_height - scaled_gap,
            ),
            HudAnchorEdge::OuterLeftTop => (anchor_rect.left - hud_width - scaled_gap, anchor_rect.top),
            HudAnchorEdge::OuterLeftCenter => (
                anchor_rect.left - hud_width - scaled_gap,
                (anchor_rect.top + anchor_rect.bottom - hud_height) * 0.5,
            ),
            HudAnchorEdge::OuterRightTop => (anchor_rect.right + scaled_gap, anchor_rect.top),
            HudAnchorEdge::OuterRightCenter => (
                anchor_rect.right + scaled_gap,
                (anchor_rect.top + anchor_rect.bottom - hud_height) * 0.5,
            ),
        };
        RectF::new(x, y, x + hud_width, y + hud_height)
    }

    /// 判定障碍物是否为围绕自由移动光标构造的小型安全圈（区别于像素放大镜等大型实体浮层）。
    pub fn is_free_cursor_safety_obstacle(
        obstacle: &HudObstacle,
        cursor_safe_radius: f32,
        scale: f32,
    ) -> bool {
        if obstacle.obstacle_type != HudObstacleType::Cursor {
            return false;
        }
        let w = obstacle.rect.width();
        let h = obstacle.rect.height();
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        let safe_scale = if scale > 0.0 { scale } else { 1.0 };
        if (w - h).abs() > 4.0f32.max(4.0 * safe_scale) {
            return false;
        }
        let base_radius = if cursor_safe_radius > 0.0 {
            cursor_safe_radius.max(28.0)
        } else {
            28.0
        };
        let max_diameter = base_radius * 2.0 * safe_scale + 12.0 * safe_scale;
        w <= max_diameter && h <= max_diameter
    }

    /// 判定已停稳锚点在光标接近时是否应原地冻结防“猫捉老鼠”。
    #[allow(clippy::too_many_arguments)]
    pub fn should_freeze_anchor_on_cursor_approach(
        anchor_rect: RectF,
        hud_width: f32,
        hud_height: f32,
        surface_bounds: RectF,
        obstacles: &[HudObstacle],
        config: &HudPlacementConfig,
        scale: f32,
        previous_edge: Option<HudAnchorEdge>,
    ) -> bool {
        let Some(prev_edge) = previous_edge else {
            return false;
        };
        if !config.freeze_on_cursor_approach || !surface_bounds.is_valid() {
            return false;
        }
        let safe_scale = if scale > 0.0 { scale } else { 1.0 };
        let scaled_margin = config.screen_margin * safe_scale;
        let can_fit_inside = config.allow_inside_candidates
            && anchor_rect.width() >= hud_width + config.edge_gap * 2.0 * safe_scale
            && anchor_rect.height() >= hud_height + config.edge_gap * 2.0 * safe_scale;
        if prev_edge.is_inside() && !can_fit_inside {
            return false;
        }

        let prev_raw = Self::candidate_rect_for_edge(
            anchor_rect,
            hud_width,
            hud_height,
            prev_edge,
            config.edge_gap,
            safe_scale,
        );
        let prev_clamped = Self::clamp_to_bounds(prev_raw, surface_bounds, scaled_margin);

        let mut has_free_cursor_contact = false;
        for obs in obstacles {
            if !obs.rect.is_valid() {
                continue;
            }
            if Self::is_free_cursor_safety_obstacle(obs, config.cursor_safe_radius, safe_scale) {
                if prev_clamped.intersects(obs.rect) {
                    has_free_cursor_contact = true;
                }
                continue;
            }
            if obs.obstacle_type == HudObstacleType::Cursor && !config.avoid_cursor {
                continue;
            }
            if prev_clamped.intersection_area(obs.rect) > 0.0 {
                return false;
            }
        }
        has_free_cursor_contact
    }

    /// 核心多屏避让求解入口（直接在任意 `surface_bounds: RectF` 坐标系下工作，绝不假设 `(0, 0)`）。
    #[allow(clippy::too_many_arguments)]
    pub fn solve_placement(
        anchor_rect: RectF,
        hud_width: f32,
        hud_height: f32,
        surface_bounds: RectF,
        obstacles: &[HudObstacle],
        config: &HudPlacementConfig,
        scale: f32,
        previous_edge: Option<HudAnchorEdge>,
    ) -> HudPlacementResult {
        let safe_scale = if scale > 0.0 { scale } else { 1.0 };
        if !surface_bounds.is_valid() {
            return HudPlacementResult {
                rect: RectF::default(),
                edge: HudAnchorEdge::TopLeft,
                is_inside: false,
                cost: 0.0,
                applied_scale: safe_scale,
            };
        }

        let scaled_margin = config.screen_margin * safe_scale;
        let freeze_free_cursor = config.avoid_cursor
            && Self::should_freeze_anchor_on_cursor_approach(
                anchor_rect,
                hud_width,
                hud_height,
                surface_bounds,
                obstacles,
                config,
                safe_scale,
                previous_edge,
            );

        let can_fit_inside = config.allow_inside_candidates
            && anchor_rect.width() >= hud_width + config.edge_gap * 2.0 * safe_scale
            && anchor_rect.height() >= hud_height + config.edge_gap * 2.0 * safe_scale;

        let mut best = HudPlacementResult {
            rect: Self::clamp_to_bounds(
                Self::candidate_rect_for_edge(
                    anchor_rect,
                    hud_width,
                    hud_height,
                    HudAnchorEdge::TopLeft,
                    config.edge_gap,
                    safe_scale,
                ),
                surface_bounds,
                scaled_margin,
            ),
            edge: HudAnchorEdge::TopLeft,
            is_inside: false,
            cost: f32::MAX,
            applied_scale: safe_scale,
        };

        for edge in HudAnchorEdge::ALL {
            let inside = edge.is_inside();
            if inside && !can_fit_inside {
                continue;
            }

            let raw = Self::candidate_rect_for_edge(
                anchor_rect,
                hud_width,
                hud_height,
                edge,
                config.edge_gap,
                safe_scale,
            );
            let clamped = Self::clamp_to_bounds(raw, surface_bounds, scaled_margin);

            let mut cost = edge.base_cost();

            // 1. 视口边界越界平移惩罚
            let shift_dist = (clamped.left - raw.left).hypot(clamped.top - raw.top);
            cost += shift_dist * SHIFT_PENALTY_FACTOR;

            // 2. 外侧候选若被视口边界反向挤入选区内部，施加重叠惩罚
            if !inside {
                let overlap = clamped.intersection_area(anchor_rect);
                if overlap > 0.0 {
                    cost += overlap * ANCHOR_OVERLAP_PENALTY_FACTOR;
                }
            }

            // 3. 动态障碍物碰撞面积积分惩罚
            for obs in obstacles {
                if !obs.rect.is_valid() {
                    continue;
                }
                if obs.obstacle_type == HudObstacleType::Cursor {
                    if !config.avoid_cursor {
                        continue;
                    }
                    if freeze_free_cursor
                        && Self::is_free_cursor_safety_obstacle(
                            obs,
                            config.cursor_safe_radius,
                            safe_scale,
                        )
                    {
                        continue;
                    }
                }
                let area = clamped.intersection_area(obs.rect);
                if area > 0.0 {
                    cost += area * obs.obstacle_type.penalty_multiplier() * obs.weight;
                }
            }

            // 4. 迟滞稳定性奖励分（防临界抖动）
            if previous_edge == Some(edge) {
                cost -= config.stability_bonus;
            }

            if cost < best.cost {
                best = HudPlacementResult {
                    rect: clamped,
                    edge,
                    is_inside: inside,
                    cost,
                    applied_scale: safe_scale,
                };
            }
        }

        best
    }

    /// 混合 DPI 多屏便捷求解：自动为选区匹配所属物理屏与其独立 DPI（逻辑宽高按显示器 DPI 缩放）。
    pub fn solve_placement_multi_monitor(
        anchor_rect: RectF,
        hud_width_dip: f32,
        hud_height_dip: f32,
        monitors: &[MonitorWorkArea],
        obstacles: &[HudObstacle],
        config: &HudPlacementConfig,
        previous_edge: Option<HudAnchorEdge>,
    ) -> Option<HudPlacementResult> {
        let mon = Self::select_monitor_for_anchor(anchor_rect, monitors)?;
        let scale = mon.dpi_scale.clamp(1.0, 5.0);
        Some(Self::solve_placement(
            anchor_rect,
            hud_width_dip * scale,
            hud_height_dip * scale,
            mon.bounds,
            obstacles,
            config,
            scale,
            previous_edge,
        ))
    }

    /// 计算选区像素取色放大镜 (Loupe HUD) 在任意负坐标物理屏中的安全包围盒（含右/下边缘自动翻转）。
    pub fn compute_selection_loupe_rect(
        cursor_x: f32,
        cursor_y: f32,
        surface_bounds: RectF,
        scale: f32,
    ) -> RectF {
        let s = if scale > 0.0 {
            scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let loupe_w = 216.0 * s;
        let loupe_h = 186.0 * s;
        let offset = 22.0 * s;
        let edge_pad = 12.0 * s;

        let mut lx = cursor_x + offset;
        let mut ly = cursor_y + offset;
        if surface_bounds.is_valid() {
            if lx + loupe_w + edge_pad > surface_bounds.right {
                lx = cursor_x - offset - loupe_w;
            }
            if ly + loupe_h + edge_pad > surface_bounds.bottom {
                ly = cursor_y - offset - loupe_h;
            }
            let min_x = surface_bounds.left + edge_pad;
            let max_x = (surface_bounds.right - loupe_w - edge_pad).max(min_x);
            let min_y = surface_bounds.top + edge_pad;
            let max_y = (surface_bounds.bottom - loupe_h - edge_pad).max(min_y);
            lx = lx.clamp(min_x, max_x);
            ly = ly.clamp(min_y, max_y);
        }
        RectF::new(lx, ly, lx + loupe_w, ly + loupe_h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_coordinate_left_and_top_monitors_never_assume_zero_origin() {
        // 混合 DPI 三联屏：左副屏 100% [-1920..0, 0..1080]，主屏 150% [0..2560, 0..1440]，上副屏 125% [0..1920, -1080..0]
        let monitors = [
            MonitorWorkArea::new(RectF::new(-1920.0, 0.0, 0.0, 1080.0), 1.0),
            MonitorWorkArea::new(RectF::new(0.0, 0.0, 2560.0, 1440.0), 1.5),
            MonitorWorkArea::new(RectF::new(0.0, -1080.0, 1920.0, 0.0), 1.25),
        ];

        // 1. 左副屏贴顶选区（全负 X 坐标）：外部上方越界，自动切到 BottomLeft 且仍留在 [-1920, 0] 内！
        let anchor_left = RectF::new(-1880.0, 4.0, -1400.0, 320.0);
        let res_left = HudAvoidanceEngine::solve_placement_multi_monitor(
            anchor_left,
            240.0,
            40.0,
            &monitors,
            &[],
            &HudPlacementConfig::default(),
            None,
        )
        .unwrap();
        assert!((res_left.applied_scale - 1.0).abs() < 1e-5);
        assert_eq!(res_left.edge, HudAnchorEdge::BottomLeft);
        assert!(res_left.rect.left >= -1920.0 + 8.0 - 0.1);
        assert!(res_left.rect.right <= 0.0 - 8.0 + 0.1);

        // 2. 上副屏选区（全负 Y 坐标，1.25x DPI）：优先 TopLeft 并应用 1.25x 缩放
        let anchor_top = RectF::new(400.0, -700.0, 900.0, -300.0);
        let res_top = HudAvoidanceEngine::solve_placement_multi_monitor(
            anchor_top,
            200.0,
            36.0,
            &monitors,
            &[],
            &HudPlacementConfig::default(),
            None,
        )
        .unwrap();
        assert!((res_top.applied_scale - 1.25).abs() < 1e-5);
        assert_eq!(res_top.edge, HudAnchorEdge::TopLeft);
        assert!(res_top.rect.top >= -1080.0 && res_top.rect.bottom <= 0.0);
        assert!((res_top.rect.width() - 250.0).abs() < 1e-3);

        // 3. 负坐标副屏边缘的 Loupe 放大镜翻转不跑出副屏边界
        let loupe = HudAvoidanceEngine::compute_selection_loupe_rect(
            -30.0,
            1060.0,
            monitors[0].bounds,
            1.0,
        );
        assert!(loupe.left >= -1920.0 && loupe.right <= 0.0);
        assert!(loupe.top >= 0.0 && loupe.bottom <= 1080.0);
    }

    #[test]
    fn avoids_primary_toolbar_and_freezes_on_free_cursor_approach() {
        let bounds = RectF::new(-2560.0, 0.0, 0.0, 1440.0);
        let anchor = RectF::new(-1800.0, 300.0, -1000.0, 900.0);
        let cfg = HudPlacementConfig::default();

        // TopLeft 被主工具栏阻挡 -> 自动让位至 TopRight
        let toolbar_blocking_tl = HudObstacle::new(
            RectF::new(-1820.0, 240.0, -1500.0, 298.0),
            HudObstacleType::PrimaryToolbar,
        );
        let res = HudAvoidanceEngine::solve_placement(
            anchor,
            180.0,
            34.0,
            bounds,
            &[toolbar_blocking_tl],
            &cfg,
            1.0,
            None,
        );
        assert_eq!(res.edge, HudAnchorEdge::TopRight);
        assert_eq!(res.rect.intersection_area(toolbar_blocking_tl.rect), 0.0);

        // 当用户将鼠标移向已停稳的 TopRight 胶囊准备点击时，自由光标安全圈触发原地锁定（不逃跑）
        let free_cursor = HudObstacle::new(
            RectF::new(
                res.rect.left + 10.0,
                res.rect.top - 10.0,
                res.rect.left + 62.0,
                res.rect.top + 42.0,
            ),
            HudObstacleType::Cursor,
        );
        let hovered = HudAvoidanceEngine::solve_placement(
            anchor,
            180.0,
            34.0,
            bounds,
            &[toolbar_blocking_tl, free_cursor],
            &cfg,
            1.0,
            Some(HudAnchorEdge::TopRight),
        );
        assert_eq!(hovered.edge, HudAnchorEdge::TopRight);
    }

    #[test]
    fn falls_back_inside_when_selection_fills_entire_monitor() {
        let bounds = RectF::new(-1920.0, 0.0, 0.0, 1080.0);
        let full_anchor = RectF::new(-1916.0, 4.0, -4.0, 1076.0);
        let res = HudAvoidanceEngine::solve_placement(
            full_anchor,
            220.0,
            36.0,
            bounds,
            &[],
            &HudPlacementConfig::default(),
            1.0,
            None,
        );
        assert!(res.is_inside);
        assert_eq!(res.edge, HudAnchorEdge::InsideTopLeft);
    }
}

//! 智能吸附候选框解析器（施密特滞回防边界抖动）。

use crate::geometry::{ScreenPoint, ScreenRect};

/// 智能吸附候选框类型（优先级：历史/控件 -> 客户区 -> 窗口外框 -> 边缘轮廓）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SnapCandidateKind {
    WindowFrame,
    WindowClient,
    UiElement,
    EdgeContour,
    LastRegion,
}

/// 智能吸附候选矩形。
#[derive(Debug, Clone, PartialEq)]
pub struct SnapCandidate {
    pub id: u64,
    pub kind: SnapCandidateKind,
    pub bounds: ScreenRect,
    pub z_order: u32,
    pub confidence: f32,
    pub label: String,
}

/// 智能吸附策略参数（含 `#488` 施密特滞回死区配置）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapPolicyConfig {
    pub enabled: bool,
    pub edge_hysteresis_enter_px: i32,
    pub edge_hysteresis_exit_px: i32,
    pub prefer_window_frame: bool,
    pub min_candidate_area: i64,
}

impl Default for SnapPolicyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            edge_hysteresis_enter_px: 10,
            edge_hysteresis_exit_px: 16,
            prefer_window_frame: true,
            min_candidate_area: 16 * 16,
        }
    }
}

/// 带滞回记忆的智能吸附裁决器。
#[derive(Debug, Clone, Default)]
pub struct SmartSnapResolver {
    policy: SnapPolicyConfig,
    last_locked_id: Option<u64>,
    last_locked_rect: Option<ScreenRect>,
    last_locked_kind: Option<SnapCandidateKind>,
}

impl SmartSnapResolver {
    pub fn new(policy: SnapPolicyConfig) -> Self {
        Self {
            policy,
            last_locked_id: None,
            last_locked_rect: None,
            last_locked_kind: None,
        }
    }

    pub fn policy(&self) -> SnapPolicyConfig {
        self.policy
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.policy.enabled = enabled;
        if !enabled {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.last_locked_id = None;
        self.last_locked_rect = None;
        self.last_locked_kind = None;
    }

    /// 结合当前光标坐标与候选框集合裁决最稳定的吸附目标（带窗口边缘施密特滞回防闪烁）。
    pub fn resolve_at_cursor<'a>(
        &mut self,
        cursor: ScreenPoint,
        candidates: &'a [SnapCandidate],
    ) -> Option<&'a SnapCandidate> {
        if !self.policy.enabled || candidates.is_empty() {
            self.reset();
            return None;
        }

        // 1. 施密特滞回：若上次已锁定窗口外框且光标仍在退出滞回带内，优先维持上次窗口框防止边缘抖动
        if let (Some(prev_id), Some(prev_rect), Some(SnapCandidateKind::WindowFrame)) = (
            self.last_locked_id,
            self.last_locked_rect,
            self.last_locked_kind,
        ) && is_point_within_exit_band(
            cursor,
            prev_rect,
            self.policy.edge_hysteresis_exit_px,
        ) && let Some(prev) = candidates
            .iter()
            .find(|c| c.id == prev_id && !c.bounds.is_empty())
        {
            return Some(prev);
        }

        // 2. 在命中光标的候选集中按窗口边缘磁吸/面积精细度排序挑选最佳候选
        let mut best: Option<&SnapCandidate> = None;
        let mut best_score = f64::MIN;

        for cand in candidates {
            if cand.bounds.is_empty() || cand.bounds.area() < self.policy.min_candidate_area {
                continue;
            }
            if !cand.bounds.contains_point(cursor) {
                continue;
            }

            let in_enter_edge_band = is_point_near_rect_inner_edge(
                cursor,
                cand.bounds,
                self.policy.edge_hysteresis_enter_px,
            );
            let mut score = 0.0_f64;

            // 顶层窗口 z_order 适度加权（避免背景窗穿透），同时保证同窗口内精细控件可命中
            score += 1_200.0 / (f64::from(cand.z_order) + 1.0);
            score += f64::from(cand.confidence) * 400.0;

            match cand.kind {
                SnapCandidateKind::WindowFrame => {
                    if self.policy.prefer_window_frame && in_enter_edge_band {
                        score += 8_000.0;
                    } else {
                        score += 1_500.0;
                    }
                }
                SnapCandidateKind::UiElement => {
                    // 非窗口边缘区时优先更紧凑精细的 UI 控件
                    let area = cand.bounds.area().max(1) as f64;
                    score += 4_500.0 + (2_000_000.0 / area).min(2_500.0);
                }
                SnapCandidateKind::EdgeContour => {
                    let area = cand.bounds.area().max(1) as f64;
                    score += 3_200.0 + (1_500_000.0 / area).min(1_800.0);
                }
                SnapCandidateKind::WindowClient => {
                    score += 2_000.0;
                }
                SnapCandidateKind::LastRegion => {
                    score += 500.0;
                }
            }

            if score > best_score {
                best_score = score;
                best = Some(cand);
            }
        }

        if let Some(chosen) = best {
            self.last_locked_id = Some(chosen.id);
            self.last_locked_rect = Some(chosen.bounds);
            self.last_locked_kind = Some(chosen.kind);
        } else {
            self.reset();
        }
        best
    }
}

fn is_point_near_rect_inner_edge(pt: ScreenPoint, rect: ScreenRect, band_px: i32) -> bool {
    if !rect.contains_point(pt) {
        return false;
    }
    let band = band_px.max(1);
    (pt.x - rect.x) <= band
        || (rect.right() - 1 - pt.x) <= band
        || (pt.y - rect.y) <= band
        || (rect.bottom() - 1 - pt.y) <= band
}

fn is_point_within_exit_band(pt: ScreenPoint, rect: ScreenRect, exit_band_px: i32) -> bool {
    if !rect.contains_point(pt) {
        return false;
    }
    let band = exit_band_px.max(1);
    (pt.x - rect.x) <= band
        && (rect.right() - 1 - pt.x) >= 0
        && ((pt.x - rect.x) <= band
            || (rect.right() - 1 - pt.x) <= band
            || (pt.y - rect.y) <= band
            || (rect.bottom() - 1 - pt.y) <= band)
}

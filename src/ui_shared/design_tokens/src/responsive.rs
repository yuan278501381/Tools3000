// ─────────────────────────────────────────────────────────────────────────────
// responsive.rs — 桌面端容器级响应式断点与双栏几何求解单一事实源 (SSOT)
//
// 设计原则（零 UI 引擎耦合、零业务反向依赖、杜绝过度包装）：
//   - 对应 CSS `@container` 语义：所有布局分级始终以「宿主容器逻辑宽 / effective_ui_scale」
//     为准，而非全局屏幕分辨率，确保同一组件在侧边栏、悬浮面板、独立大窗中均自适应；
//   - 仅提供纯数学断点分级 (`ContainerSizeClass`)、容器度量 (`ContainerMetrics`) 与
//     单/双栏自适应求解 (`resolve_split_pane_layout`)，具体业务排版决策仍留在业务视图层。
// ─────────────────────────────────────────────────────────────────────────────

use serde::{Deserialize, Serialize};

/// 桌面端容器有效逻辑宽度分级（以 `effective_width = container_width / effective_ui_scale` 划分）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ContainerSizeClass {
    /// `< 360 DIP`：极窄悬浮态（隐藏次要文案、压缩内边距与按钮尺寸）
    UltraCompact = 0,
    /// `360..520 DIP`：紧凑单栏态（折叠副面板、宽操作组折行或图标化）
    Compact = 1,
    /// `520..760 DIP`：常规中窗态（可承载轻量主从双栏或双列栅格）
    Medium = 2,
    /// `760..1080 DIP`：舒展工作区态（完整主从双栏、展开工具文案）
    Expanded = 3,
    /// `>= 1080 DIP`：超宽/全屏态（启用阅读最大行宽护栏，避免表单与长文拉成超长面条）
    Wide = 4,
}

impl ContainerSizeClass {
    pub const ULTRA_COMPACT_MAX_DIP: f32 = 360.0;
    pub const COMPACT_MAX_DIP: f32 = 520.0;
    pub const MEDIUM_MAX_DIP: f32 = 760.0;
    pub const EXPANDED_MAX_DIP: f32 = 1080.0;

    #[inline]
    pub fn from_effective_width(effective_width_dip: f32) -> Self {
        let w = if effective_width_dip.is_finite() {
            effective_width_dip.max(0.0)
        } else {
            0.0
        };
        if w < Self::ULTRA_COMPACT_MAX_DIP {
            Self::UltraCompact
        } else if w < Self::COMPACT_MAX_DIP {
            Self::Compact
        } else if w < Self::MEDIUM_MAX_DIP {
            Self::Medium
        } else if w < Self::EXPANDED_MAX_DIP {
            Self::Expanded
        } else {
            Self::Wide
        }
    }
}

/// 宿主容器响应式度量快照（`@container` 语义值对象，零堆分配）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerMetrics {
    pub raw_width: f32,
    pub effective_ui_scale: f32,
    pub effective_width: f32,
    pub class: ContainerSizeClass,
}

impl ContainerMetrics {
    /// 由当前容器逻辑宽与有效 UI 缩放倍率构建容器度量快照。
    #[inline]
    pub fn from_logical(container_width: f32, effective_ui_scale: f32) -> Self {
        let scale = if effective_ui_scale.is_finite() && effective_ui_scale > 0.0 {
            effective_ui_scale.max(0.5)
        } else {
            1.0
        };
        let raw_w = if container_width.is_finite() {
            container_width.max(0.0)
        } else {
            0.0
        };
        let eff_w = raw_w / scale;
        Self {
            raw_width: raw_w,
            effective_ui_scale: scale,
            effective_width: eff_w,
            class: ContainerSizeClass::from_effective_width(eff_w),
        }
    }

    #[inline]
    pub const fn is_ultra_compact(self) -> bool {
        matches!(self.class, ContainerSizeClass::UltraCompact)
    }

    #[inline]
    pub const fn is_compact_or_narrower(self) -> bool {
        matches!(
            self.class,
            ContainerSizeClass::UltraCompact | ContainerSizeClass::Compact
        )
    }

    #[inline]
    pub const fn is_at_least(self, min_class: ContainerSizeClass) -> bool {
        (self.class as u8) >= (min_class as u8)
    }

    /// 按最小卡片逻辑宽求解建议列数（始终在 `1..=max_cols.max(1)` 内）。
    #[inline]
    pub fn suggest_columns(self, min_card_width_dip: f32, max_cols: usize) -> usize {
        let cap = max_cols.max(1);
        if !min_card_width_dip.is_finite() || min_card_width_dip <= 0.0 {
            return 1;
        }
        let cols = (self.effective_width / min_card_width_dip).floor() as usize;
        cols.clamp(1, cap)
    }

    /// 按容器分级返回标准水平内边距（已乘 `effective_ui_scale`）。
    #[inline]
    pub fn content_pad_x(self) -> f32 {
        let base = match self.class {
            ContainerSizeClass::UltraCompact => 8.0,
            ContainerSizeClass::Compact => 12.0,
            ContainerSizeClass::Medium => 16.0,
            ContainerSizeClass::Expanded => 20.0,
            ContainerSizeClass::Wide => 24.0,
        };
        (base * self.effective_ui_scale).round()
    }
}

/// 主从双栏容器求解结果（供剪贴板、搜索、待办、设置等任意主从面板共用）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitPaneLayout {
    pub show_secondary: bool,
    pub primary_width: f32,
    pub secondary_width: f32,
    pub effective_ratio: f32,
}

/// 纯函数：按宿主容器宽、用户期望比例与双栏最小保护宽度，求解安全的单/双栏布局。
/// - 当 `want_secondary == false` 或容器宽不足以同时容纳两栏最小宽度时，自动平滑回落为单栏；
/// - 当满足双栏条件时，严格保证左右两栏均 `>= min_*_dip * scale`，防止拖拽窗口缩窄时挤碎任一栏。
#[allow(clippy::too_many_arguments)]
pub fn resolve_split_pane_layout(
    container_width: f32,
    effective_ui_scale: f32,
    requested_ratio: f32,
    want_secondary: bool,
    min_primary_dip: f32,
    min_secondary_dip: f32,
    divider_px: f32,
) -> SplitPaneLayout {
    let total_w = if container_width.is_finite() {
        container_width.max(0.0)
    } else {
        0.0
    };
    let scale = if effective_ui_scale.is_finite() && effective_ui_scale > 0.0 {
        effective_ui_scale.max(0.5)
    } else {
        1.0
    };
    let div_w = if divider_px.is_finite() {
        divider_px.max(0.0)
    } else {
        0.0
    };
    let min_pri = (min_primary_dip.max(0.0) * scale).round();
    let min_sec = (min_secondary_dip.max(0.0) * scale).round();

    if !want_secondary || total_w < min_pri + min_sec + div_w {
        return SplitPaneLayout {
            show_secondary: false,
            primary_width: total_w,
            secondary_width: 0.0,
            effective_ratio: 1.0,
        };
    }

    let usable = (total_w - div_w).max(1.0);
    let safe_ratio = if requested_ratio.is_finite() {
        requested_ratio.clamp(0.25, 0.78)
    } else {
        0.5
    };
    let max_pri = (usable - min_sec).max(min_pri);
    let primary_w = (total_w * safe_ratio).round().clamp(min_pri, max_pri);
    let secondary_w = (usable - primary_w).max(min_sec);
    SplitPaneLayout {
        show_secondary: true,
        primary_width: primary_w,
        secondary_width: secondary_w,
        effective_ratio: (primary_w / total_w.max(1.0)).clamp(0.1, 0.9),
    }
}

/// 通用预览舞台与检查器栏布局模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageLayoutMode {
    /// 三栏居中舞台 + 右侧检查器（不堆叠且左侧保留对称留白）
    ThreeColumnCentered,
    /// 双栏舞台 + 右侧检查器（取消左侧对称 spacer 避免左推右侧挤压/重叠）
    TwoColumnSplit,
    /// 上下堆叠（舞台居上，检查器居下全宽）
    Stacked,
}

/// 通用预览舞台与侧边检查器几何求解输入（所有尺寸均为 GPUI 当前窗口逻辑像素 `px`）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageInspectorSpec {
    pub container_width: f32,
    pub effective_ui_scale: f32,
    pub aspect_ratio: f32,
    pub max_stage_width: f32,
    pub min_stage_width: f32,
    pub max_stage_height: f32,
    pub bezel_chrome_width: f32,
    pub inspector_width: f32,
    pub min_inspector_width: f32,
    pub column_gap: f32,
    pub min_side_balance: f32,
}

/// 通用预览舞台与检查器栏几何求解输出（恒保证 `total_row_width <= container_width + 0.01`）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageInspectorLayout {
    pub mode: StageLayoutMode,
    pub stage_inner_width: f32,
    pub stage_inner_height: f32,
    pub stage_outer_width: f32,
    pub inspector_width: f32,
    pub side_balance_width: f32,
    pub total_row_width: f32,
}

#[inline]
fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

/// 纯数学求解器：依据真实宿主容器净宽、有效 UI 缩放、显示比例及检查器栏约束，
/// 求解三栏居中 / 双栏紧贴 / 垂直堆叠模式及严格等比舞台尺寸，彻底消除重叠与边框截断。
pub fn resolve_stage_inspector_layout(spec: StageInspectorSpec) -> StageInspectorLayout {
    let raw_container = sanitize_nonneg(spec.container_width);
    let w_avail = raw_container.max(120.0);
    let bezel = sanitize_nonneg(spec.bezel_chrome_width);
    let gap = sanitize_nonneg(spec.column_gap);
    let insp_w = sanitize_nonneg(spec.inspector_width);
    let scale = if spec.effective_ui_scale.is_finite() {
        spec.effective_ui_scale.max(1.0)
    } else {
        1.0
    };
    let ar = if spec.aspect_ratio.is_finite() {
        spec.aspect_ratio.clamp(0.35, 3.5)
    } else {
        16.0 / 9.0
    };
    let max_stage_w = sanitize_nonneg(spec.max_stage_width).max(1.0);
    let min_stage_w = sanitize_nonneg(spec.min_stage_width);
    let max_stage_h = sanitize_nonneg(spec.max_stage_height).max(1.0);
    let min_insp_w = sanitize_nonneg(spec.min_inspector_width);
    let min_balance = sanitize_nonneg(spec.min_side_balance);
    let metrics = ContainerMetrics::from_logical(w_avail, scale);

    let clamp_stage = |max_inner_w: f32| -> (f32, f32) {
        let safe_max_inner = max_inner_w.max(1.0);
        let inner_w = safe_max_inner
            .min(max_stage_w)
            .min(max_stage_h * ar)
            .max(1.0);
        let inner_h = (inner_w / ar).min(max_stage_h).max(1.0);
        let inner_w = (inner_h * ar).min(inner_w).max(1.0);
        (inner_w, inner_h)
    };

    if insp_w <= 0.0 {
        let max_inner_w = (w_avail - bezel).max(1.0);
        let (inner_w, inner_h) = clamp_stage(max_inner_w);
        let outer_w = inner_w + bezel;
        return StageInspectorLayout {
            mode: StageLayoutMode::TwoColumnSplit,
            stage_inner_width: inner_w,
            stage_inner_height: inner_h,
            stage_outer_width: outer_w,
            inspector_width: 0.0,
            side_balance_width: 0.0,
            total_row_width: outer_w,
        };
    }

    let center_wing = insp_w.max(min_balance);
    let three_col_threshold = min_stage_w + bezel + 2.0 * (center_wing + gap);
    let two_col_threshold = min_stage_w + bezel + insp_w + gap;

    if w_avail >= three_col_threshold && !metrics.is_compact_or_narrower() {
        let side_balance_width = center_wing;
        let max_inner_w = (w_avail - bezel - center_wing - insp_w - 2.0 * gap).max(1.0);
        let (inner_w, inner_h) = clamp_stage(max_inner_w);
        let outer_w = inner_w + bezel;
        let total_row_width = side_balance_width + gap + outer_w + gap + insp_w;
        StageInspectorLayout {
            mode: StageLayoutMode::ThreeColumnCentered,
            stage_inner_width: inner_w,
            stage_inner_height: inner_h,
            stage_outer_width: outer_w,
            inspector_width: insp_w,
            side_balance_width,
            total_row_width,
        }
    } else if w_avail >= two_col_threshold && !metrics.is_ultra_compact() {
        let max_inner_w = (w_avail - bezel - insp_w - gap).max(1.0);
        let (inner_w, inner_h) = clamp_stage(max_inner_w);
        let outer_w = inner_w + bezel;
        let total_row_width = outer_w + gap + insp_w;
        StageInspectorLayout {
            mode: StageLayoutMode::TwoColumnSplit,
            stage_inner_width: inner_w,
            stage_inner_height: inner_h,
            stage_outer_width: outer_w,
            inspector_width: insp_w,
            side_balance_width: 0.0,
            total_row_width,
        }
    } else {
        let max_inner_w = (w_avail - bezel).max(1.0);
        let (inner_w, inner_h) = clamp_stage(max_inner_w);
        let outer_w = inner_w + bezel;
        let stacked_insp_w = w_avail.max(min_insp_w.min(w_avail));
        let total_row_width = outer_w.max(stacked_insp_w);
        StageInspectorLayout {
            mode: StageLayoutMode::Stacked,
            stage_inner_width: inner_w,
            stage_inner_height: inner_h,
            stage_outer_width: outer_w,
            inspector_width: stacked_insp_w,
            side_balance_width: 0.0,
            total_row_width,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_size_classes_scale_by_effective_ui_scale() {
        // 510px @ 1.5x -> 等效 340 DIP -> UltraCompact
        let m_scaled = ContainerMetrics::from_logical(510.0, 1.5);
        assert_eq!(m_scaled.class, ContainerSizeClass::UltraCompact);
        assert!(m_scaled.is_ultra_compact());
        assert!(m_scaled.is_compact_or_narrower());

        // 480px @ 1.0x -> Compact；700px -> Medium；960px -> Expanded；1280px -> Wide
        assert_eq!(
            ContainerMetrics::from_logical(480.0, 1.0).class,
            ContainerSizeClass::Compact
        );
        assert_eq!(
            ContainerMetrics::from_logical(700.0, 1.0).class,
            ContainerSizeClass::Medium
        );
        assert_eq!(
            ContainerMetrics::from_logical(960.0, 1.0).class,
            ContainerSizeClass::Expanded
        );
        let wide = ContainerMetrics::from_logical(1280.0, 1.0);
        assert_eq!(wide.class, ContainerSizeClass::Wide);
        assert!(wide.is_at_least(ContainerSizeClass::Expanded));
        assert_eq!(wide.suggest_columns(320.0, 3), 3);
        assert_eq!(ContainerMetrics::from_logical(380.0, 1.0).suggest_columns(280.0, 3), 1);
    }

    #[test]
    fn split_pane_layout_guards_minimums_and_collapses_cleanly() {
        // 极窄 460px 不足双栏最低 240+240+5=485 -> 自动折叠为单栏
        let collapsed = resolve_split_pane_layout(460.0, 1.0, 0.52, true, 240.0, 240.0, 5.0);
        assert!(!collapsed.show_secondary);
        assert_eq!(collapsed.primary_width, 460.0);
        assert_eq!(collapsed.secondary_width, 0.0);

        // 760px 双栏按 0.56 比例精确分配并满足双边最小值
        let dual = resolve_split_pane_layout(760.0, 1.0, 0.56, true, 240.0, 240.0, 5.0);
        assert!(dual.show_secondary);
        assert!((dual.primary_width - 426.0).abs() <= 1.0);
        assert!(dual.secondary_width >= 240.0);

        // 极端比例 0.90 也会被右栏最小宽度护栏安全钳住，绝不挤爆右栏
        let clamped = resolve_split_pane_layout(600.0, 1.0, 0.90, true, 240.0, 240.0, 5.0);
        assert!(clamped.show_secondary);
        assert!(clamped.secondary_width >= 240.0);
        assert!(clamped.primary_width >= 240.0);
    }

    #[test]
    fn stage_inspector_solver_matrix_guarantees_monotonic_modes_and_zero_overlap() {
        let widths = [480.0_f32, 680.0, 820.0, 980.0, 1150.0, 1440.0];
        let scales = [1.0_f32, 1.25, 1.5];
        let ratios = [16.0_f32 / 9.0, 21.0 / 9.0, 9.0 / 16.0];

        // 1. 基准 SnapZones 三态边界精确单调性 (1.0x)
        assert_eq!(
            resolve_stage_inspector_layout(StageInspectorSpec {
                container_width: 505.0,
                effective_ui_scale: 1.0,
                aspect_ratio: 16.0 / 9.0,
                max_stage_width: 600.0,
                min_stage_width: 240.0,
                max_stage_height: 350.0,
                bezel_chrome_width: 10.0,
                inspector_width: 236.0,
                min_inspector_width: 210.0,
                column_gap: 20.0,
                min_side_balance: 48.0,
            })
            .mode,
            StageLayoutMode::Stacked
        );
        assert_eq!(
            resolve_stage_inspector_layout(StageInspectorSpec {
                container_width: 506.0,
                effective_ui_scale: 1.0,
                aspect_ratio: 16.0 / 9.0,
                max_stage_width: 600.0,
                min_stage_width: 240.0,
                max_stage_height: 350.0,
                bezel_chrome_width: 10.0,
                inspector_width: 236.0,
                min_inspector_width: 210.0,
                column_gap: 20.0,
                min_side_balance: 48.0,
            })
            .mode,
            StageLayoutMode::TwoColumnSplit
        );
        assert_eq!(
            resolve_stage_inspector_layout(StageInspectorSpec {
                container_width: 761.0,
                effective_ui_scale: 1.0,
                aspect_ratio: 16.0 / 9.0,
                max_stage_width: 600.0,
                min_stage_width: 240.0,
                max_stage_height: 350.0,
                bezel_chrome_width: 10.0,
                inspector_width: 236.0,
                min_inspector_width: 210.0,
                column_gap: 20.0,
                min_side_balance: 48.0,
            })
            .mode,
            StageLayoutMode::TwoColumnSplit
        );
        assert_eq!(
            resolve_stage_inspector_layout(StageInspectorSpec {
                container_width: 762.0,
                effective_ui_scale: 1.0,
                aspect_ratio: 16.0 / 9.0,
                max_stage_width: 600.0,
                min_stage_width: 240.0,
                max_stage_height: 350.0,
                bezel_chrome_width: 10.0,
                inspector_width: 236.0,
                min_inspector_width: 210.0,
                column_gap: 20.0,
                min_side_balance: 48.0,
            })
            .mode,
            StageLayoutMode::ThreeColumnCentered
        );

        // 2. 全矩阵：widths x scales x aspect ratios -> 零重叠、等比锁、无 NaN/负值
        for &w in &widths {
            for &scale in &scales {
                for &ar in &ratios {
                    let res = resolve_stage_inspector_layout(StageInspectorSpec {
                        container_width: w,
                        effective_ui_scale: scale,
                        aspect_ratio: ar,
                        max_stage_width: 600.0,
                        min_stage_width: 240.0,
                        max_stage_height: 350.0,
                        bezel_chrome_width: 10.0,
                        inspector_width: 236.0,
                        min_inspector_width: 210.0,
                        column_gap: 20.0,
                        min_side_balance: 48.0,
                    });
                    assert!(res.stage_inner_width.is_finite() && res.stage_inner_width > 0.0);
                    assert!(res.stage_inner_height.is_finite() && res.stage_inner_height > 0.0);
                    assert!(
                        res.total_row_width <= w + 1e-3,
                        "w={w} scale={scale} ar={ar} overflowed: total={}",
                        res.total_row_width
                    );
                    assert!(res.stage_inner_width <= 600.0 + 1e-3);
                    assert!(res.stage_inner_height <= 350.0 + 1e-3);
                    let got_ar = res.stage_inner_width / res.stage_inner_height;
                    assert!(
                        (got_ar - ar).abs() <= 1e-2,
                        "aspect mismatch: expected={ar}, got={got_ar}"
                    );
                    if w < 506.0 {
                        assert_eq!(res.mode, StageLayoutMode::Stacked);
                        assert_eq!(res.side_balance_width, 0.0);
                    } else if w < 762.0 {
                        assert_eq!(res.mode, StageLayoutMode::TwoColumnSplit);
                        assert_eq!(res.side_balance_width, 0.0);
                    } else {
                        assert_eq!(res.mode, StageLayoutMode::ThreeColumnCentered);
                        assert_eq!(res.side_balance_width, 236.0);
                    }

                    // 3. 无独立检查器单舞台 (insp_w = 0.0)
                    let solo = resolve_stage_inspector_layout(StageInspectorSpec {
                        container_width: w,
                        effective_ui_scale: scale,
                        aspect_ratio: ar,
                        max_stage_width: 560.0,
                        min_stage_width: 220.0,
                        max_stage_height: 336.0,
                        bezel_chrome_width: 10.0,
                        inspector_width: 0.0,
                        min_inspector_width: 0.0,
                        column_gap: 0.0,
                        min_side_balance: 0.0,
                    });
                    assert!(solo.total_row_width <= w + 1e-3);
                    assert_eq!(solo.inspector_width, 0.0);
                    assert_eq!(solo.side_balance_width, 0.0);
                }
            }
        }

        // 4. min_side_balance 大于 inspector_width 时生效
        let balanced = resolve_stage_inspector_layout(StageInspectorSpec {
            container_width: 900.0,
            effective_ui_scale: 1.0,
            aspect_ratio: 16.0 / 9.0,
            max_stage_width: 600.0,
            min_stage_width: 240.0,
            max_stage_height: 350.0,
            bezel_chrome_width: 10.0,
            inspector_width: 120.0,
            min_inspector_width: 120.0,
            column_gap: 16.0,
            min_side_balance: 180.0,
        });
        assert_eq!(balanced.mode, StageLayoutMode::ThreeColumnCentered);
        assert_eq!(balanced.side_balance_width, 180.0);
        assert!(balanced.total_row_width <= 900.0 + 1e-3);
    }
}

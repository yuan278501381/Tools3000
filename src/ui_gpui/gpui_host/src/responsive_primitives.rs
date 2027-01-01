// ─────────────────────────────────────────────────────────────────────────────
// responsive_primitives.rs — GPUI 轻量无状态容器级响应式原语（零过度包装）
//
// 职责严守：
//   - 仅封装 2 个高频无状态布局壳：`readable_content_frame`（超宽屏阅读护栏）与
//     `responsive_row`（窄容器自动折列），并透传 `tools3000_design_tokens::responsive`
//     的纯数学容器度量与双栏求解器；
//   - 严禁反向依赖任何具体业务视图，严禁包装冗长状态机。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::{div, Div, Styled as _};
pub use tools3000_design_tokens::responsive::{
    resolve_split_pane_layout, resolve_stage_inspector_layout, ContainerMetrics, ContainerSizeClass,
    SplitPaneLayout, StageInspectorLayout, StageInspectorSpec, StageLayoutMode,
};

use crate::i18n::h_dir;
use crate::typography::{current_ui_scale_factor, spx};

/// 针对 16:9 / 21:9 / 9:16 等真实显示器比例与当前卡片净宽，快捷构造 `StageInspectorLayout`。
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn solve_monitor_stage_layout(
    card_container_w: f32,
    phys_w: u32,
    phys_h: u32,
    max_stage_width: f32,
    min_stage_width: f32,
    max_stage_height: f32,
    bezel_chrome_width: f32,
    inspector_width: f32,
    column_gap: f32,
    min_side_balance: f32,
) -> StageInspectorLayout {
    let ar = if phys_w > 0 && phys_h > 0 {
        phys_w as f32 / phys_h as f32
    } else {
        16.0 / 9.0
    };
    resolve_stage_inspector_layout(StageInspectorSpec {
        container_width: card_container_w,
        effective_ui_scale: current_ui_scale_factor(),
        aspect_ratio: ar,
        max_stage_width,
        min_stage_width,
        max_stage_height,
        bezel_chrome_width,
        inspector_width,
        min_inspector_width: 210.0,
        column_gap,
        min_side_balance,
    })
}

/// 超宽屏阅读护栏容器：在任意大窗/最大化态下限制正文或表单最大可读宽度并水平居中，
/// 在常规及窄容器内自动 `w_full()` 贴合宿主边界，杜绝 2K/4K 拉宽成超长面条行。
#[inline]
#[allow(dead_code)]
pub fn readable_content_frame(max_width_dip: f32) -> Div {
    div()
        .w_full()
        .max_w(spx(max_width_dip.max(240.0)))
        .mx_auto()
        .min_w_0()
}

/// 窄容器自动折列行原语：
/// - 容器达到 `wrap_below` 及以上分级时保持方向感知水平行（`h_dir()`，兼容阿语 RTL）；
/// - 低于 `wrap_below` 分级时自动切换为纵向堆叠（`flex_col()`），防止长按钮/标签互相挤压裁切。
#[inline]
#[allow(dead_code)]
pub fn responsive_row(metrics: ContainerMetrics, wrap_below: ContainerSizeClass) -> Div {
    if metrics.is_at_least(wrap_below) {
        h_dir().w_full().min_w_0()
    } else {
        div().flex().flex_col().w_full().min_w_0()
    }
}

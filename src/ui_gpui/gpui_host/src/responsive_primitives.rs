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
    resolve_split_pane_layout, ContainerMetrics, ContainerSizeClass, SplitPaneLayout,
};

use crate::i18n::h_dir;
use crate::typography::spx;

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

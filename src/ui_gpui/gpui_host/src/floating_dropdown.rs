// ─────────────────────────────────────────────────────────────────────────────
// floating_dropdown.rs — 全站统一顶层浮层下拉菜单几何引擎与滚动体原语 (SSOT)
//
// 设计基准（对标 WinUI 3 ComboBox / macOS NSPopUpButton / Radix Select / Linear）：
//   1. 彻底脱离文档流：所有下拉菜单挂载于窗口根级 Portal Overlay，0 布局抖动、0 卡片裁切、0 大片空白；
//   2. 严格整行高度对齐（Integer-Row Height Snapping）：面板视口高度恒为精确整数行高 + 行距 + 内边距，
//      绝不在任意 DPI（100% / 125% / 150% / 200%）或窗口尺寸下把最后一行文字腰斩为半行；
//   3. 智能边界碰撞翻转（Flip & Clamp）：优先向下展开，底边空间不足且上方更充裕时自动向上翻转，
//      永不遮挡自定义标题栏，且在极小窗口内动态收缩整数可见行数并保持完全可滚动；
//   4. 显式常驻纤细滚动条：超出可见行数时强制 `ScrollbarMode::Always` + 14px 尾侧安全沟槽，
//      LTR/RTL 自动镜像贴边，让用户一眼可见滚动提示且永不遮盖勾选图标；
//   5. 选中项居中定位与键盘导航跟随：打开即自动滚至当前选中项居中，方向键/Home/End 精准跟随。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode, ScrollbarPlacement};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _,
};

/// 浮层下拉列表默认最大可见行数（8 行完整呈现，不压迫主视口且零半行裁切）
pub const DEFAULT_MAX_VISIBLE_ROWS: usize = 8;
/// 极窄视口下保底尝试展示的最小行数
pub const DEFAULT_MIN_VISIBLE_ROWS: usize = 3;
/// 常驻垂直滚动条预留的尾侧安全沟槽宽度 (DIP)
pub const SCROLLBAR_GUTTER_PX: f32 = 14.0;

/// 顶层浮层下拉框几何求解输入参数（逻辑 DIP 坐标，已由 GPUI 统一缩放）
#[derive(Debug, Clone, Copy)]
pub struct FloatingDropdownInput {
    pub trigger_x: f32,
    pub trigger_y: f32,
    pub trigger_w: f32,
    pub trigger_h: f32,
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub top_safe_inset: f32,
    pub bottom_safe_inset: f32,
    pub edge_margin: f32,
    pub trigger_gap: f32,
    pub min_panel_w: f32,
    pub max_panel_w: f32,
    pub item_count: usize,
    pub row_h: f32,
    pub row_gap: f32,
    /// 列表上下内边距之和（如 `pt(4) + pb(4) = 8.0`）
    pub list_pad_y: f32,
    /// 面板上下边框之和（`border_1() = 2.0`）
    pub border_y: f32,
    pub max_visible_rows: usize,
    pub rtl: bool,
}

/// 顶层浮层下拉框求解后的精确像素几何
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatingDropdownLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub panel_h: f32,
    pub list_h: f32,
    pub visible_rows: usize,
    pub scrollable: bool,
    pub opened_above: bool,
}

/// 计算 `rows` 整行对应的列表视口高度与外框总高度（严格整行对齐，杜绝半行腰斩）
#[inline]
pub fn exact_rows_heights(
    rows: usize,
    row_h: f32,
    row_gap: f32,
    list_pad_y: f32,
    border_y: f32,
) -> (f32, f32) {
    let r = rows.max(1);
    let list_h = (r as f32 * row_h + (r.saturating_sub(1) as f32) * row_gap + list_pad_y).ceil();
    let panel_h = list_h + border_y;
    (panel_h, list_h)
}

/// 在给定可用高度内最多能完整容纳的整数行数
#[inline]
fn max_complete_rows_for_height(
    avail_h: f32,
    row_h: f32,
    row_gap: f32,
    list_pad_y: f32,
    border_y: f32,
) -> usize {
    let inner = avail_h - border_y - list_pad_y;
    if inner + 0.01 < row_h || row_h <= 0.0 {
        return 0;
    }
    (((inner + row_gap) / (row_h + row_gap)).floor() as usize).max(1)
}

/// 为固定锚点弹出列表（如独立翻译工作台语种下拉）求解精确整行高度与是否需常驻滚动条
pub fn snap_popover_list_height(
    item_count: usize,
    row_h: f32,
    row_gap: f32,
    list_pad_y: f32,
    border_y: f32,
    max_visible_rows: usize,
) -> (f32, f32, usize, bool) {
    let cap = max_visible_rows.max(1);
    let visible_rows = item_count.clamp(1, cap);
    let (panel_h, list_h) = exact_rows_heights(visible_rows, row_h, row_gap, list_pad_y, border_y);
    let scrollable = visible_rows < item_count;
    (panel_h, list_h, visible_rows, scrollable)
}

/// 顶层浮层下拉框智能定位、翻转与整行高度求解器（纯函数，100% 单测覆盖）
pub fn compute_floating_dropdown_layout(input: &FloatingDropdownInput) -> FloatingDropdownLayout {
    let margin = input.edge_margin.max(4.0);
    let avail_w = (input.viewport_w - margin * 2.0).max(120.0);
    let width = input
        .trigger_w
        .max(input.min_panel_w)
        .min(input.max_panel_w)
        .min(avail_w)
        .round();

    // 水平对齐：LTR 与触发器尾侧（右缘）齐平，RTL 镜像与触发器左缘齐平，再做视口安全夹紧
    let raw_x = if input.rtl {
        input.trigger_x
    } else {
        input.trigger_x + input.trigger_w - width
    };
    let max_x = (input.viewport_w - margin - width).max(margin);
    let x = raw_x.clamp(margin, max_x).round();

    let desired_rows = input.item_count.clamp(1, input.max_visible_rows.max(1));
    let below_top = input.trigger_y + input.trigger_h + input.trigger_gap;
    let avail_below = (input.viewport_h - input.bottom_safe_inset - below_top).max(0.0);
    let avail_above = (input.trigger_y - input.trigger_gap - input.top_safe_inset).max(0.0);

    let rows_below = max_complete_rows_for_height(
        avail_below,
        input.row_h,
        input.row_gap,
        input.list_pad_y,
        input.border_y,
    )
    .min(desired_rows);
    let rows_above = max_complete_rows_for_height(
        avail_above,
        input.row_h,
        input.row_gap,
        input.list_pad_y,
        input.border_y,
    )
    .min(desired_rows);

    // 优先向下展开；仅当下方装不下全部期望行数且上方可容纳更多完整行（或同为 0 行但上方空间更大）时向上翻转
    let opened_above = rows_below < desired_rows
        && (rows_above > rows_below || (rows_above == rows_below && avail_above > avail_below + 8.0));

    let chosen_rows = if opened_above { rows_above } else { rows_below };
    let visible_rows = if chosen_rows > 0 {
        chosen_rows.min(desired_rows)
    } else {
        // 极端矮窗口兜底：在总安全区高度内尽量展示至少 1..=min_rows 整行并安全夹紧
        let total_safe_h = (input.viewport_h - input.top_safe_inset - input.bottom_safe_inset).max(0.0);
        let fallback_fit = max_complete_rows_for_height(
            total_safe_h,
            input.row_h,
            input.row_gap,
            input.list_pad_y,
            input.border_y,
        );
        let floor_rows = input.item_count.min(DEFAULT_MIN_VISIBLE_ROWS).max(1);
        if fallback_fit > 0 {
            fallback_fit.min(desired_rows)
        } else {
            floor_rows.min(desired_rows)
        }
    };

    let (panel_h, list_h) = exact_rows_heights(
        visible_rows,
        input.row_h,
        input.row_gap,
        input.list_pad_y,
        input.border_y,
    );

    let raw_y = if opened_above {
        input.trigger_y - input.trigger_gap - panel_h
    } else {
        below_top
    };
    let max_y = (input.viewport_h - input.bottom_safe_inset - panel_h).max(input.top_safe_inset);
    let y = raw_y.clamp(input.top_safe_inset, max_y).round();
    let scrollable = visible_rows < input.item_count;

    FloatingDropdownLayout {
        x,
        y,
        width,
        panel_h,
        list_h,
        visible_rows,
        scrollable,
        opened_above,
    }
}

/// 计算下拉列表全部选项的逻辑内容总高度
#[inline]
pub fn compute_dropdown_content_height(
    item_count: usize,
    row_h: f32,
    row_gap: f32,
    list_pad_y: f32,
) -> f32 {
    if item_count == 0 {
        return list_pad_y;
    }
    item_count as f32 * row_h + (item_count - 1) as f32 * row_gap + list_pad_y
}

/// 打开下拉框时计算使当前选中项自动居中的 GPUI 垂直滚动偏移（`<= 0.0`）
pub fn compute_dropdown_scroll_offset(
    selected_idx: usize,
    item_count: usize,
    row_h: f32,
    row_gap: f32,
    list_pad_y: f32,
    list_h: f32,
) -> f32 {
    if item_count == 0 {
        return 0.0;
    }
    let content_h = compute_dropdown_content_height(item_count, row_h, row_gap, list_pad_y);
    let max_scroll = (content_h - list_h).max(0.0);
    if max_scroll <= 0.5 {
        return 0.0;
    }
    let idx = selected_idx.min(item_count - 1);
    let pad_top = list_pad_y * 0.5;
    let item_top = pad_top + idx as f32 * (row_h + row_gap);
    let item_center = item_top + row_h * 0.5;
    let scroll_top = (item_center - list_h * 0.5).clamp(0.0, max_scroll);
    -scroll_top.round()
}

/// 键盘上下移动高亮行时，以最小位移保证目标行完整落入可见视口内（返回 GPUI `offset.y <= 0.0`）
pub fn compute_dropdown_ensure_visible_offset(
    current_offset_y: f32,
    target_idx: usize,
    item_count: usize,
    row_h: f32,
    row_gap: f32,
    list_pad_y: f32,
    list_h: f32,
) -> f32 {
    if item_count == 0 {
        return 0.0;
    }
    let content_h = compute_dropdown_content_height(item_count, row_h, row_gap, list_pad_y);
    let max_scroll = (content_h - list_h).max(0.0);
    if max_scroll <= 0.5 {
        return 0.0;
    }
    let idx = target_idx.min(item_count - 1);
    let pad_top = list_pad_y * 0.5;
    let pad_bottom = list_pad_y * 0.5;
    let item_top = pad_top + idx as f32 * (row_h + row_gap);
    let item_bottom = item_top + row_h;

    let mut scroll_top = (-current_offset_y).clamp(0.0, max_scroll);
    if item_top - pad_top < scroll_top {
        scroll_top = (item_top - pad_top).max(0.0);
    } else if item_bottom + pad_bottom > scroll_top + list_h {
        scroll_top = (item_bottom + pad_bottom - list_h).min(max_scroll);
    }
    -scroll_top.clamp(0.0, max_scroll).round()
}

/// 统一构建顶层浮层下拉菜单的内层定高滚动体 + 条件常驻纤细垂直滚动条：
/// - 严格满足 Rule 5（物理分层，永不在 `.absolute()` 节点上链式调用 `.overflow_*_scrollbar()`）；
/// - 超出视口行数时挂载 `Scrollbar::vertical(handle).mode(ScrollbarMode::Always)` 并预留 14px 尾侧沟槽；
/// - 无需滚动时零滚动条、零冗余留白。
#[allow(clippy::too_many_arguments)]
pub fn render_floating_menu_scroll_body(
    scroll_id: impl Into<ElementId>,
    scrollbar_id: impl Into<ElementId>,
    scroll_handle: &ScrollHandle,
    list_h: f32,
    scrollable: bool,
    pad_x: f32,
    pad_y_each: f32,
    row_gap: f32,
    rtl: bool,
    items: impl IntoIterator<Item = AnyElement>,
) -> AnyElement {
    let trailing_pad = if scrollable {
        pad_x + SCROLLBAR_GUTTER_PX
    } else {
        pad_x
    };
    let scroll_viewport = v_flex()
        .id(scroll_id)
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(
            v_flex()
                .w_full()
                .pt(px(pad_y_each))
                .pb(px(pad_y_each))
                .when(!rtl, |c| c.pl(px(pad_x)).pr(px(trailing_pad)))
                .when(rtl, |c| c.pr(px(pad_x)).pl(px(trailing_pad)))
                .gap(px(row_gap))
                .children(items),
        );

    div()
        .relative()
        .w_full()
        .h(px(list_h))
        .overflow_hidden()
        .child(scroll_viewport)
        .when(scrollable, |container| {
            container.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(
                        Scrollbar::vertical(scroll_handle)
                            .id(scrollbar_id)
                            .mode(ScrollbarMode::Always)
                            .placement(if rtl {
                                ScrollbarPlacement::BottomLeft
                            } else {
                                ScrollbarPlacement::BottomRight
                            })
                            .viewport_from_layout(),
                    ),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_input(item_count: usize, trigger_y: f32, viewport_h: f32) -> FloatingDropdownInput {
        FloatingDropdownInput {
            trigger_x: 780.0,
            trigger_y,
            trigger_w: 220.0,
            trigger_h: 32.0,
            viewport_w: 1080.0,
            viewport_h,
            top_safe_inset: 42.0,
            bottom_safe_inset: 34.0,
            edge_margin: 8.0,
            trigger_gap: 4.0,
            min_panel_w: 220.0,
            max_panel_w: 320.0,
            item_count,
            row_h: 30.0,
            row_gap: 2.0,
            list_pad_y: 8.0,
            border_y: 2.0,
            max_visible_rows: DEFAULT_MAX_VISIBLE_ROWS,
            rtl: false,
        }
    }

    #[test]
    fn exact_integer_row_snapping_eliminates_half_sliced_rows_across_all_dpi_scales() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let row_h = (30.0 * scale).round();
            let mut input = sample_input(17, 220.0, 900.0 * scale);
            input.row_h = row_h;
            input.trigger_h = (32.0 * scale).round();
            let layout = compute_floating_dropdown_layout(&input);
            assert_eq!(layout.visible_rows, 8);
            assert!(layout.scrollable);
            assert!(!layout.opened_above);
            let expected_list_h = 8.0 * row_h + 7.0 * 2.0 + 8.0;
            assert!(
                (layout.list_h - expected_list_h).abs() < 0.01,
                "scale={scale}: list_h={} must equal exact 8 rows {expected_list_h}",
                layout.list_h
            );
            assert!((layout.panel_h - (expected_list_h + 2.0)).abs() < 0.01);
        }
    }

    #[test]
    fn short_list_fits_tightly_without_scrollbar() {
        let input = sample_input(7, 200.0, 800.0);
        let layout = compute_floating_dropdown_layout(&input);
        assert_eq!(layout.visible_rows, 7);
        assert!(!layout.scrollable);
        assert!(!layout.opened_above);
        assert!((layout.list_h - (7.0 * 30.0 + 6.0 * 2.0 + 8.0)).abs() < 0.01);
    }

    #[test]
    fn flips_above_when_trigger_is_near_bottom_edge_and_never_overlaps_titlebar() {
        let input = sample_input(17, 680.0, 760.0);
        let layout = compute_floating_dropdown_layout(&input);
        assert!(layout.opened_above, "should auto-flip above near bottom edge");
        assert_eq!(layout.visible_rows, 8);
        assert!(layout.y >= input.top_safe_inset);
        assert!((layout.y + layout.panel_h - (input.trigger_y - input.trigger_gap)).abs() <= 1.0);
    }

    #[test]
    fn clamps_integer_visible_rows_cleanly_on_small_viewport() {
        // 触发器在中间，上下均放不下 8 行，必须按较大一侧收缩为精确整数行且不越界
        let input = sample_input(17, 170.0, 380.0);
        let layout = compute_floating_dropdown_layout(&input);
        assert!(layout.visible_rows >= 3 && layout.visible_rows < 8);
        assert!(layout.scrollable);
        assert!(layout.y >= input.top_safe_inset);
        assert!(layout.y + layout.panel_h <= input.viewport_h - input.bottom_safe_inset + 1.0);
        let expected_list_h =
            layout.visible_rows as f32 * 30.0 + (layout.visible_rows - 1) as f32 * 2.0 + 8.0;
        assert!((layout.list_h - expected_list_h).abs() < 0.01);
    }

    #[test]
    fn horizontal_alignment_supports_ltr_rtl_and_viewport_edge_clamping() {
        let mut ltr = sample_input(12, 200.0, 800.0);
        ltr.trigger_x = 820.0;
        ltr.trigger_w = 200.0;
        ltr.min_panel_w = 260.0;
        let lay_ltr = compute_floating_dropdown_layout(&ltr);
        // LTR 尾侧对齐：820 + 200 - 260 = 760
        assert!((lay_ltr.x - 760.0).abs() < 0.5);

        let mut rtl = ltr;
        rtl.rtl = true;
        rtl.trigger_x = 40.0;
        let lay_rtl = compute_floating_dropdown_layout(&rtl);
        // RTL 左缘对齐：40
        assert!((lay_rtl.x - 40.0).abs() < 0.5);

        // 触发器靠最右导致溢出时必须安全夹紧在右边界内
        let mut clamp_right = rtl;
        clamp_right.trigger_x = 950.0;
        let lay_clamped = compute_floating_dropdown_layout(&clamp_right);
        assert!(lay_clamped.x + lay_clamped.width <= clamp_right.viewport_w - clamp_right.edge_margin);
    }

    #[test]
    fn scroll_offset_centers_selected_item_and_tracks_keyboard_navigation() {
        let (_, list_h, vis, scrollable) = snap_popover_list_height(17, 30.0, 2.0, 8.0, 2.0, 8);
        assert_eq!(vis, 8);
        assert!(scrollable);

        // 第 0 项位于顶部无需滚动
        assert_eq!(compute_dropdown_scroll_offset(0, 17, 30.0, 2.0, 8.0, list_h), 0.0);

        // 中间第 10 项自动居中（负偏移）
        let mid_off = compute_dropdown_scroll_offset(10, 17, 30.0, 2.0, 8.0, list_h);
        assert!(mid_off < -100.0);

        // 末项夹紧在最大滚动量
        let end_off = compute_dropdown_scroll_offset(16, 17, 30.0, 2.0, 8.0, list_h);
        let max_scroll = compute_dropdown_content_height(17, 30.0, 2.0, 8.0) - list_h;
        assert!((end_off + max_scroll).abs() <= 1.0);

        // 键盘从 0 往下按到第 8 项时刚好滚动 1 行露出第 8 项
        let step_down = compute_dropdown_ensure_visible_offset(0.0, 8, 17, 30.0, 2.0, 8.0, list_h);
        assert!((step_down + 32.0).abs() <= 1.0);

        // 键盘回到 0 时滚回顶部 0
        let back_top = compute_dropdown_ensure_visible_offset(step_down, 0, 17, 30.0, 2.0, 8.0, list_h);
        assert_eq!(back_top, 0.0);
    }
}

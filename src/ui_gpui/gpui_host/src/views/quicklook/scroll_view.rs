// ─────────────────────────────────────────────────────────────────────────────
// quicklook/scroll_view.rs — QuickLook 统一常驻可拖拽滚动条原语与键盘/长图导航纯策略
//
// 设计目标（#391 世界级 QuickLook 浏览体验单一事实源）：
//   1. 彻底突破全局 `ScrollbarMode::Scrolling` 隐身模式限制：QuickLook 所有可滚动视图
//      统一采用 `ScrollbarMode::Always`（内容溢出时立即可见、无溢出时自动不绘制），
//      支持高对比度微晶滑块、悬停加粗、主题强调色拖拽与点击轨道跳转，且严格遵循 LTR/RTL 逻辑侧；
//   2. 收敛单轴 (`Vertical`) 与双轴 (`Both`) 滚动壳为单一事实源，零样板重复；
//   3. 将键盘滚动 (`↑/↓/←/→/PageUp/PageDown/Home/End`)、`Ctrl+F` 命中定位滚动、
//      以及长图（纵横比 >= 2.2）智能顶对齐滚动阅读全部沉淀为无副作用纯函数，100% 可单测守护。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::{
    div, point, px, AnyElement, Div, IntoElement, ParentElement as _, ScrollHandle, SharedString,
    Styled as _,
};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarMode, ScrollbarPlacement};

use crate::i18n::is_rtl;
use crate::theme_bridge::{hex_alpha, GpuiPalette};

/// 键盘单步垂直滚动像素（↑/↓）
pub const QL_SCROLL_STEP_Y_PX: f32 = 64.0;
/// 键盘单步水平滚动像素（←/→）
pub const QL_SCROLL_STEP_X_PX: f32 = 76.0;
/// 键盘整屏翻页占当前视口高度比例（PageUp / PageDown）
pub const QL_SCROLL_PAGE_RATIO: f32 = 0.85;
/// 长图智能滚动阅读判定阈值：高度至少 1200px 且 高/宽 >= 2.2（精准覆盖长截图，不误伤 16:9 竖屏图）
pub const QL_TALL_IMAGE_MIN_HEIGHT: u32 = 1200;
pub const QL_TALL_IMAGE_MIN_ASPECT: f32 = 2.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollNavCommand {
    StepUp,
    StepDown,
    StepLeft,
    StepRight,
    PageUp,
    PageDown,
    Home,
    End,
}

/// 纯函数：将 GPUI 垂直滚动位移钳制到有效区间 `[-max_offset_y, 0.0]`
#[inline]
pub fn clamp_scroll_offset_y(raw_y: f32, max_offset_y: f32) -> f32 {
    let max_y = max_offset_y.max(0.0);
    raw_y.clamp(-max_y, 0.0)
}

/// 纯函数：将 GPUI 水平滚动位移钳制到有效区间 `[-max_offset_x, 0.0]`
#[inline]
pub fn clamp_scroll_offset_x(raw_x: f32, max_offset_x: f32) -> f32 {
    let max_x = max_offset_x.max(0.0);
    raw_x.clamp(-max_x, 0.0)
}

/// 纯函数：计算键盘上下翻滚 / Home / End 后的目标垂直滚动位移
pub fn compute_keyboard_scroll_target_y(
    current_y: f32,
    viewport_h: f32,
    max_offset_y: f32,
    cmd: ScrollNavCommand,
) -> f32 {
    let page_step = (viewport_h.max(0.0) * QL_SCROLL_PAGE_RATIO).max(QL_SCROLL_STEP_Y_PX);
    let raw = match cmd {
        ScrollNavCommand::StepUp => current_y + QL_SCROLL_STEP_Y_PX,
        ScrollNavCommand::StepDown => current_y - QL_SCROLL_STEP_Y_PX,
        ScrollNavCommand::PageUp => current_y + page_step,
        ScrollNavCommand::PageDown => current_y - page_step,
        ScrollNavCommand::Home => 0.0,
        ScrollNavCommand::End => -max_offset_y.max(0.0),
        ScrollNavCommand::StepLeft | ScrollNavCommand::StepRight => current_y,
    };
    clamp_scroll_offset_y(raw, max_offset_y)
}

/// 纯函数：计算键盘左右滚动后的目标水平滚动位移
pub fn compute_keyboard_scroll_target_x(
    current_x: f32,
    max_offset_x: f32,
    cmd: ScrollNavCommand,
) -> f32 {
    let raw = match cmd {
        ScrollNavCommand::StepLeft => current_x + QL_SCROLL_STEP_X_PX,
        ScrollNavCommand::StepRight => current_x - QL_SCROLL_STEP_X_PX,
        _ => current_x,
    };
    clamp_scroll_offset_x(raw, max_offset_x)
}

/// 纯函数：计算 `Ctrl+F` 命中行自动居中偏上（视口 32% 黄金阅读线）的目标垂直滚动位移
pub fn compute_find_match_scroll_offset_y(
    line_idx: usize,
    line_height: f32,
    top_padding: f32,
    viewport_h: f32,
    max_offset_y: f32,
) -> f32 {
    let row_top = top_padding.max(0.0) + (line_idx as f32) * line_height.max(1.0);
    let anchor = (viewport_h.max(0.0) * 0.32).max(0.0);
    let desired_down = (row_top - anchor).max(0.0);
    clamp_scroll_offset_y(-desired_down, max_offset_y)
}

/// 纯函数：判断图像是否属于长截图 / 长海报（默认进入顶对齐滚动阅读模式）
#[inline]
pub fn is_tall_scroll_image(width: u32, height: u32) -> bool {
    width > 0
        && height >= QL_TALL_IMAGE_MIN_HEIGHT
        && (height as f32 / width as f32) >= QL_TALL_IMAGE_MIN_ASPECT
}

/// 纯函数：计算长图顶对齐滚动阅读模式下的展示尺寸（适应视口宽度，不强行过度放大窄图）
pub fn compute_tall_image_display_size(
    img_w: u32,
    img_h: u32,
    stage_w: f32,
    scale: f32,
) -> (f32, f32) {
    let avail_w = (stage_w - 52.0).max(240.0);
    let iw = (img_w.max(1)) as f32;
    let ih = (img_h.max(1)) as f32;
    let base_w = iw.min(avail_w);
    let base_h = base_w * (ih / iw);
    let safe_scale = scale.clamp(0.25, 4.0);
    ((base_w * safe_scale).max(48.0), (base_h * safe_scale).max(48.0))
}

/// 将指定 `ScrollHandle` 重置回顶部起点 `(0, 0)`
#[inline]
pub fn reset_scroll_handle(handle: &ScrollHandle) {
    handle.set_offset(point(px(0.0), px(0.0)));
}

/// 仅将指定 `ScrollHandle` 的水平滚动偏移归零（保留当前纵向滚动位置）
#[inline]
pub fn reset_scroll_x(handle: &ScrollHandle) {
    let cur_y = handle.offset().y;
    handle.set_offset(point(px(0.0), cur_y));
}

/// 将指定 `ScrollHandle` 安全设置并钳制到有效 `(x, y)` 区间
#[inline]
pub fn set_scroll_offset_xy(handle: &ScrollHandle, x: f32, y: f32) {
    handle.set_offset(point(px(x.min(0.0)), px(y.min(0.0))));
}

/// 对 `ScrollHandle` 应用键盘导航指令；返回是否产生了滚动偏移
pub fn apply_keyboard_scroll(handle: &ScrollHandle, cmd: ScrollNavCommand) -> bool {
    let max_off = handle.max_offset();
    let max_x: f32 = max_off.x.into();
    let max_y: f32 = max_off.y.into();
    let cur = handle.offset();
    let cur_x: f32 = cur.x.into();
    let cur_y: f32 = cur.y.into();
    let vp_h: f32 = handle.bounds().size.height.into();

    match cmd {
        ScrollNavCommand::StepLeft | ScrollNavCommand::StepRight => {
            if max_x <= 0.5 {
                return false;
            }
            let next_x = compute_keyboard_scroll_target_x(cur_x, max_x, cmd);
            handle.set_offset(point(px(next_x), px(cur_y)));
            true
        }
        _ => {
            if max_y <= 0.5 {
                return false;
            }
            let next_y = compute_keyboard_scroll_target_y(cur_y, vp_h, max_y, cmd);
            handle.set_offset(point(px(cur_x), px(next_y)));
            true
        }
    }
}

/// 构建 QuickLook 专属高辨识度常驻微晶滚动条覆层元素
pub fn ql_overlay_scrollbar(
    bar_id: impl Into<SharedString>,
    handle: &ScrollHandle,
    axis: ScrollbarAxis,
    pal: GpuiPalette,
) -> impl IntoElement {
    let placement = if is_rtl() {
        ScrollbarPlacement::BottomLeft
    } else {
        ScrollbarPlacement::BottomRight
    };
    let track_bg = if pal.dark {
        hex_alpha(0xFFFFFF, 0x0A)
    } else {
        hex_alpha(0x0F172A, 0x09)
    };
    let track_hover_bg = if pal.dark {
        hex_alpha(0xFFFFFF, 0x16)
    } else {
        hex_alpha(0x0F172A, 0x14)
    };
    let thumb_bg = if pal.dark {
        hex_alpha(0xE2E8F0, 0x54)
    } else {
        hex_alpha(0x334155, 0x4D)
    };
    let thumb_hover_bg = if pal.dark {
        hex_alpha(0xF8FAFC, 0x8A)
    } else {
        hex_alpha(0x1E293B, 0x7E)
    };
    let thumb_active_bg = pal.accent;

    div()
        .absolute()
        .inset_0()
        .child(
            Scrollbar::new(handle)
                .id(bar_id.into())
                .axis(axis)
                .mode(ScrollbarMode::Always)
                .placement(placement)
                .viewport_from_layout()
                .styles(move |styles| {
                    styles
                        .track(|t| t.bg(track_bg).width(px(12.0)))
                        .track_hover(|t| t.bg(track_hover_bg).width(px(12.0)))
                        .track_active(|t| t.bg(track_hover_bg).width(px(12.0)))
                        .thumb(|t| {
                            t.bg(thumb_bg)
                                .width(px(6.0))
                                .inset(px(3.0))
                                .radius(px(4.0))
                                .min_length(px(42.0))
                        })
                        .thumb_hover(|t| {
                            t.bg(thumb_hover_bg)
                                .width(px(8.0))
                                .inset(px(2.0))
                                .radius(px(4.0))
                                .min_length(px(42.0))
                        })
                        .thumb_active(|t| {
                            t.bg(thumb_active_bg)
                                .width(px(8.0))
                                .inset(px(2.0))
                                .radius(px(4.0))
                                .min_length(px(42.0))
                        })
                }),
        )
}

/// 将任意已挂载 `.track_scroll(handle)` 与 `.overflow_*scroll()` 的主视图包裹进
/// 带常驻可拖拽滚动条的弹性满高外壳（适用于 QuickLook 绝大多数主舞台区域）
pub fn ql_scroll_frame(
    bar_id: impl Into<SharedString>,
    handle: &ScrollHandle,
    axis: ScrollbarAxis,
    pal: GpuiPalette,
    scrollable_child: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .size_full()
        .overflow_hidden()
        .child(scrollable_child)
        .child(ql_overlay_scrollbar(bar_id, handle, axis, pal))
}

/// 保留外层自定义尺寸（如定宽侧边栏 / 绝对定位图层浮层）的滚动条包装器
pub fn ql_scroll_overlay_box(
    bar_id: impl Into<SharedString>,
    handle: &ScrollHandle,
    axis: ScrollbarAxis,
    pal: GpuiPalette,
    scrollable_child: AnyElement,
) -> Div {
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(scrollable_child)
        .child(ql_overlay_scrollbar(bar_id, handle, axis, pal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_and_keyboard_scroll_y_stay_within_bounds() {
        // 向下滚动为负位移，最大不超过 -max_offset_y
        assert_eq!(
            compute_keyboard_scroll_target_y(0.0, 600.0, 1000.0, ScrollNavCommand::StepDown),
            -QL_SCROLL_STEP_Y_PX
        );
        // 顶部继续向上滚被钳制在 0.0
        assert_eq!(
            compute_keyboard_scroll_target_y(-20.0, 600.0, 1000.0, ScrollNavCommand::StepUp),
            0.0
        );
        // PageDown 按 85% 视口步进
        assert_eq!(
            compute_keyboard_scroll_target_y(0.0, 600.0, 1000.0, ScrollNavCommand::PageDown),
            -510.0
        );
        // 底部钳制不越界
        assert_eq!(
            compute_keyboard_scroll_target_y(-800.0, 600.0, 1000.0, ScrollNavCommand::PageDown),
            -1000.0
        );
        // Home / End 直达首尾
        assert_eq!(
            compute_keyboard_scroll_target_y(-450.0, 600.0, 1000.0, ScrollNavCommand::Home),
            0.0
        );
        assert_eq!(
            compute_keyboard_scroll_target_y(-120.0, 600.0, 1000.0, ScrollNavCommand::End),
            -1000.0
        );
        // 内容未溢出时一切滚动归零
        assert_eq!(
            compute_keyboard_scroll_target_y(0.0, 600.0, 0.0, ScrollNavCommand::End),
            0.0
        );
    }

    #[test]
    fn keyboard_scroll_x_clamps_within_horizontal_bounds() {
        assert_eq!(
            compute_keyboard_scroll_target_x(0.0, 400.0, ScrollNavCommand::StepRight),
            -QL_SCROLL_STEP_X_PX
        );
        assert_eq!(
            compute_keyboard_scroll_target_x(-30.0, 400.0, ScrollNavCommand::StepLeft),
            0.0
        );
        assert_eq!(
            compute_keyboard_scroll_target_x(-380.0, 400.0, ScrollNavCommand::StepRight),
            -400.0
        );
    }

    #[test]
    fn find_match_scroll_centers_target_row_comfortably() {
        // 第 0 行仍在顶部
        assert_eq!(
            compute_find_match_scroll_offset_y(0, 22.0, 8.0, 600.0, 2000.0),
            0.0
        );
        // 第 50 行：top = 8 + 1100 = 1108，视口 32% = 192 -> 目标下滚 916 -> -916
        let y = compute_find_match_scroll_offset_y(50, 22.0, 8.0, 600.0, 2000.0);
        assert!((y - (-916.0)).abs() < 0.01);
        // 超出最大可滚距离时安全钳制
        assert_eq!(
            compute_find_match_scroll_offset_y(200, 22.0, 8.0, 600.0, 2000.0),
            -2000.0
        );
    }

    #[test]
    fn tall_scroll_image_detection_and_sizing() {
        // 典型手机 16:9 竖图 (1080x1920, ratio=1.78) 不应误判为长图
        assert!(!is_tall_scroll_image(1080, 1920));
        // 普通横图与方图不触发
        assert!(!is_tall_scroll_image(1920, 1080));
        assert!(!is_tall_scroll_image(1200, 1200));
        // 过小的细长条图标 (< 1200px 高) 不触发
        assert!(!is_tall_scroll_image(100, 800));
        // 网页/聊天长截图 (800x4800, ratio=6.0) 精准触发长图阅读
        assert!(is_tall_scroll_image(800, 4800));

        // 宽度适应：宽图缩至可用视口宽 (900 - 52 = 848)，保持等比
        let (dw, dh) = compute_tall_image_display_size(1200, 3600, 900.0, 1.0);
        assert!((dw - 848.0).abs() < 0.1);
        assert!((dh - 2544.0).abs() < 0.5);

        // 窄长图 (500x2000) 在 900px 视口下不强行放大失真
        let (dw2, dh2) = compute_tall_image_display_size(500, 2000, 900.0, 1.0);
        assert!((dw2 - 500.0).abs() < 0.1);
        assert!((dh2 - 2000.0).abs() < 0.5);
    }
}

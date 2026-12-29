//! 截图工具栏二级弹出菜单「悬停即展 · 安全走廊 · 延迟收起」状态机 (`hover_menu.rs`)。
//!
//! 1:1 对照 `main:src/capture/CaptureHoverMenuPolicy.h` 与 `CaptureInputBeautyAndPopovers.cpp`：
//! - 首次悬停触发按钮：`HOVER_OPEN_DELAY_MS = 95ms` 后自动展开；
//! - 已有菜单处于展开态且滑到同栏另一项悬停触发按钮：**0ms 瞬时平滑切换**；
//! - 鼠标从触发按钮斜向滑入弹出菜单：经过矩形安全桥接带或斜向三角走廊，期间绝不闪烁关闭；
//! - 鼠标彻底离开锚点、弹窗主体、级联子菜单及安全走廊：`HOVER_CLOSE_DELAY_MS = 180ms` 后优雅自动收起；
//! - 用户主动左键点击打开某菜单：`CLICK_PROTECT_MS = 450ms` 内受保护，防止点击抖动或误移出立刻闪关。

use t3k_capture_markup::{DropdownType, SliderPopupType, StylePopoverType, SubmenuKind};
use t3k_graphics::{PointF, RectF};

/// 首次悬停展开延迟（毫秒，对应 `CaptureHoverMenuPolicy::kHoverOpenDelayMs`）。
pub const HOVER_OPEN_DELAY_MS: u64 = 95;
/// 离开锚点与安全走廊后的延迟收起时间（毫秒，对应 `CaptureHoverMenuPolicy::kHoverCloseDelayMs`）。
pub const HOVER_CLOSE_DELAY_MS: u64 = 180;
/// 主动左键点击打开后的防闪关保护期（毫秒，对应 `CaptureHoverMenuPolicy::kClickProtectMs`）。
pub const CLICK_PROTECT_MS: u64 = 450;
/// Win32 悬停菜单计时器 ID。
pub const HOVER_MENU_TIMER_ID: usize = 0x5101;
/// Win32 Toast / 文本光标闪烁渲染计时器 ID。
pub const OVERLAY_ANIM_TIMER_ID: usize = 0x5102;

/// 可由悬停自动展开的次级菜单目标（与 `ActiveCapturePopup` 一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoverMenuTarget {
    StylePopover(StylePopoverType),
    Dropdown(DropdownType),
    Submenu(SubmenuKind),
    Slider(SliderPopupType),
}

/// 悬停菜单运行时状态机（1:1 复刻 `CaptureState::HoverMenuState`）。
#[derive(Debug, Clone, Default)]
pub struct HoverMenuState {
    pub active: bool,
    pub opened_by_hover: bool,
    pub target: Option<HoverMenuTarget>,
    pub anchor_rect: RectF,
    pub pending_open: bool,
    pub pending_target: Option<HoverMenuTarget>,
    pub pending_anchor_rect: RectF,
    pub pending_open_at_ms: u64,
    pub pending_close: bool,
    pub pending_close_at_ms: u64,
    pub click_protect_until_ms: u64,
}

/// 悬停菜单状态机向消息循环返回的执行动作。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoverMenuDecision {
    NoChange,
    ArmTimerMs(u32),
    CancelTimer,
    OpenNow {
        target: HoverMenuTarget,
        anchor_rect: RectF,
        opened_by_hover: bool,
    },
    CloseNow,
}

impl HoverMenuState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// 标记当前弹层已由主动点击打开（赋予 450ms 防闪关保护）。
    pub fn mark_opened_by_click(
        &mut self,
        target: HoverMenuTarget,
        anchor_rect: RectF,
        now_ms: u64,
    ) {
        self.active = true;
        self.opened_by_hover = false;
        self.target = Some(target);
        self.anchor_rect = anchor_rect;
        self.pending_open = false;
        self.pending_target = None;
        self.pending_close = false;
        self.click_protect_until_ms = now_ms.saturating_add(CLICK_PROTECT_MS);
    }

    /// 标记当前弹层已由悬停打开。
    pub fn mark_opened_by_hover(&mut self, target: HoverMenuTarget, anchor_rect: RectF) {
        self.active = true;
        self.opened_by_hover = true;
        self.target = Some(target);
        self.anchor_rect = anchor_rect;
        self.pending_open = false;
        self.pending_target = None;
        self.pending_close = false;
        self.click_protect_until_ms = 0;
    }

    /// 根据当前鼠标移动位置、命中的悬停目标按钮与当前展开的弹窗矩形计算下一步动作。
    #[allow(clippy::too_many_arguments)]
    pub fn on_pointer_move(
        &mut self,
        cursor: PointF,
        hovered_trigger: Option<(HoverMenuTarget, RectF)>,
        popup_main_rect: RectF,
        popup_child_rect: Option<RectF>,
        is_popup_actually_open: bool,
        is_dragging_or_busy: bool,
        dpi_scale: f32,
        now_ms: u64,
    ) -> HoverMenuDecision {
        if !is_popup_actually_open {
            self.active = false;
            self.target = None;
            self.pending_close = false;
        }
        if is_dragging_or_busy {
            self.pending_open = false;
            self.pending_close = false;
            return HoverMenuDecision::CancelTimer;
        }

        // 1. 鼠标正悬停在某个支持悬停展开的按钮上
        if let Some((hit_target, hit_anchor)) = hovered_trigger {
            self.pending_close = false;
            if self.active && self.target == Some(hit_target) {
                self.anchor_rect = hit_anchor;
                self.pending_open = false;
                return HoverMenuDecision::CancelTimer;
            }
            if self.active && is_popup_actually_open {
                // 已有其他悬停/次级菜单打开 -> 0ms 瞬切，行云流水
                self.mark_opened_by_hover(hit_target, hit_anchor);
                return HoverMenuDecision::OpenNow {
                    target: hit_target,
                    anchor_rect: hit_anchor,
                    opened_by_hover: true,
                };
            }
            // 首次进入触发按钮 -> 95ms 防误触展开
            if self.pending_open && self.pending_target == Some(hit_target) {
                self.pending_anchor_rect = hit_anchor;
                if now_ms >= self.pending_open_at_ms {
                    self.mark_opened_by_hover(hit_target, hit_anchor);
                    return HoverMenuDecision::OpenNow {
                        target: hit_target,
                        anchor_rect: hit_anchor,
                        opened_by_hover: true,
                    };
                }
                return HoverMenuDecision::NoChange;
            }
            self.pending_open = true;
            self.pending_target = Some(hit_target);
            self.pending_anchor_rect = hit_anchor;
            self.pending_open_at_ms = now_ms.saturating_add(HOVER_OPEN_DELAY_MS);
            return HoverMenuDecision::ArmTimerMs(HOVER_OPEN_DELAY_MS as u32);
        }

        // 离开触发按钮时取消尚未触发的 pending_open
        let cancelled_pending_open = self.pending_open;
        self.pending_open = false;
        self.pending_target = None;

        // 2. 若当前由悬停展开的菜单仍开着（或点击展开但已过 450ms 保护期且鼠标不在安全区）
        if self.active && is_popup_actually_open {
            let safe = is_point_in_hover_safe_zone(
                cursor,
                self.anchor_rect,
                popup_main_rect,
                popup_child_rect,
                dpi_scale,
            );
            if safe {
                self.pending_close = false;
                return if cancelled_pending_open {
                    HoverMenuDecision::CancelTimer
                } else {
                    HoverMenuDecision::NoChange
                };
            }

            // 仅对悬停打开的菜单自动延迟收起；主动左键点击打开的菜单除非用户滑到另一个按钮（上面已 0ms 瞬切）或点击外部，否则保持稳定等待选择
            if !self.opened_by_hover {
                return if cancelled_pending_open {
                    HoverMenuDecision::CancelTimer
                } else {
                    HoverMenuDecision::NoChange
                };
            }
            if now_ms < self.click_protect_until_ms {
                return HoverMenuDecision::NoChange;
            }
            if !self.pending_close {
                self.pending_close = true;
                self.pending_close_at_ms = now_ms.saturating_add(HOVER_CLOSE_DELAY_MS);
                return HoverMenuDecision::ArmTimerMs(HOVER_CLOSE_DELAY_MS as u32);
            }
            if now_ms >= self.pending_close_at_ms {
                self.reset();
                return HoverMenuDecision::CloseNow;
            }
            return HoverMenuDecision::NoChange;
        }

        if cancelled_pending_open {
            HoverMenuDecision::CancelTimer
        } else {
            HoverMenuDecision::NoChange
        }
    }

    /// `WM_TIMER(HOVER_MENU_TIMER_ID)` 触发回调。
    pub fn on_timer_tick(
        &mut self,
        cursor: PointF,
        popup_main_rect: RectF,
        popup_child_rect: Option<RectF>,
        is_popup_actually_open: bool,
        dpi_scale: f32,
        now_ms: u64,
    ) -> HoverMenuDecision {
        if self.pending_open
            && let Some(target) = self.pending_target
        {
            if now_ms < self.pending_open_at_ms {
                let rem = (self.pending_open_at_ms - now_ms).clamp(15, HOVER_OPEN_DELAY_MS);
                return HoverMenuDecision::ArmTimerMs(rem as u32);
            }
            // 校验鼠标此刻仍在目标按钮内（容差 4px）
            let pad = 4.0 * dpi_scale.clamp(1.0, 5.0);
            let expanded = expand_rect(self.pending_anchor_rect, pad);
            if expanded.contains_point(cursor) {
                let anchor = self.pending_anchor_rect;
                self.mark_opened_by_hover(target, anchor);
                return HoverMenuDecision::OpenNow {
                    target,
                    anchor_rect: anchor,
                    opened_by_hover: true,
                };
            }
            self.pending_open = false;
            self.pending_target = None;
            return HoverMenuDecision::CancelTimer;
        }

        if self.pending_close && self.active && is_popup_actually_open {
            if is_point_in_hover_safe_zone(
                cursor,
                self.anchor_rect,
                popup_main_rect,
                popup_child_rect,
                dpi_scale,
            ) {
                self.pending_close = false;
                return HoverMenuDecision::CancelTimer;
            }
            if now_ms < self.pending_close_at_ms {
                let rem = (self.pending_close_at_ms - now_ms).clamp(15, HOVER_CLOSE_DELAY_MS);
                return HoverMenuDecision::ArmTimerMs(rem as u32);
            }
            self.reset();
            return HoverMenuDecision::CloseNow;
        }

        HoverMenuDecision::CancelTimer
    }
}

#[inline]
fn expand_rect(r: RectF, pad: f32) -> RectF {
    if !r.is_valid() {
        return RectF::default();
    }
    RectF::new(r.left - pad, r.top - pad, r.right + pad, r.bottom + pad)
}

/// 判断点是否处于悬停菜单安全区（锚点按钮 / 主弹窗 / 级联子菜单 / 两者间的斜向桥接走廊）。
pub fn is_point_in_hover_safe_zone(
    cursor: PointF,
    anchor: RectF,
    popup: RectF,
    child_popup: Option<RectF>,
    dpi_scale: f32,
) -> bool {
    let s = dpi_scale.clamp(1.0, 5.0);
    let pad = 6.0 * s;

    if expand_rect(anchor, 4.0 * s).contains_point(cursor) {
        return true;
    }
    if expand_rect(popup, pad).contains_point(cursor) {
        return true;
    }
    if let Some(child) = child_popup
        && child.is_valid()
    {
        if expand_rect(child, pad).contains_point(cursor) {
            return true;
        }
        // 主下拉菜单与级联子菜单之间的水平桥接带
        if popup.is_valid() {
            let bridge = RectF::new(
                popup.left.min(child.left) - pad,
                popup.top.min(child.top) - pad,
                popup.right.max(child.right) + pad,
                popup.bottom.max(child.bottom) + pad,
            );
            let between_x = (cursor.x >= popup.right - pad && cursor.x <= child.left + pad)
                || (cursor.x >= child.right - pad && cursor.x <= popup.left + pad);
            if between_x && bridge.contains_point(cursor) {
                return true;
            }
        }
    }

    // 锚点按钮与弹出主面板之间的垂直/斜向安全走廊（允许鼠标斜着切进弹窗而不中断）
    if anchor.is_valid() && popup.is_valid() {
        let gap_x = 14.0 * s;
        if popup.top >= anchor.bottom - 2.0 * s {
            // 弹窗在按钮下方
            let corridor_top = anchor.bottom - 2.0 * s;
            let corridor_bottom = popup.top + 4.0 * s;
            if cursor.y >= corridor_top && cursor.y <= corridor_bottom {
                let t = if corridor_bottom > corridor_top + 0.5 {
                    ((cursor.y - corridor_top) / (corridor_bottom - corridor_top)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let left_edge = (anchor.left - gap_x) * (1.0 - t) + (popup.left - pad) * t;
                let right_edge = (anchor.right + gap_x) * (1.0 - t) + (popup.right + pad) * t;
                if cursor.x >= left_edge.min(anchor.left - pad)
                    && cursor.x <= right_edge.max(anchor.right + pad)
                {
                    return true;
                }
            }
        } else if popup.bottom <= anchor.top + 2.0 * s {
            // 弹窗在按钮上方
            let corridor_top = popup.bottom - 4.0 * s;
            let corridor_bottom = anchor.top + 2.0 * s;
            if cursor.y >= corridor_top && cursor.y <= corridor_bottom {
                let t = if corridor_bottom > corridor_top + 0.5 {
                    ((corridor_bottom - cursor.y) / (corridor_bottom - corridor_top))
                        .clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let left_edge = (anchor.left - gap_x) * (1.0 - t) + (popup.left - pad) * t;
                let right_edge = (anchor.right + gap_x) * (1.0 - t) + (popup.right + pad) * t;
                if cursor.x >= left_edge.min(anchor.left - pad)
                    && cursor.x <= right_edge.max(anchor.right + pad)
                {
                    return true;
                }
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_menu_opens_after_95ms_switches_in_0ms_and_keeps_bridge_corridor_alive() {
        let mut hm = HoverMenuState::default();
        let anchor_a = RectF::new(100.0, 500.0, 136.0, 530.0);
        let anchor_b = RectF::new(142.0, 500.0, 178.0, 530.0);
        let popup_a = RectF::new(90.0, 538.0, 310.0, 720.0);

        // 1. 首次悬停按钮 A -> 武装 95ms 计时器
        let d1 = hm.on_pointer_move(
            PointF::new(118.0, 515.0),
            Some((HoverMenuTarget::StylePopover(StylePopoverType::ShapeBorder), anchor_a)),
            RectF::default(),
            None,
            false,
            false,
            1.0,
            1000,
        );
        assert_eq!(d1, HoverMenuDecision::ArmTimerMs(95));

        // 2. 95ms 到期 -> 立即展开
        let d2 = hm.on_timer_tick(
            PointF::new(118.0, 515.0),
            RectF::default(),
            None,
            false,
            1.0,
            1095,
        );
        assert_eq!(
            d2,
            HoverMenuDecision::OpenNow {
                target: HoverMenuTarget::StylePopover(StylePopoverType::ShapeBorder),
                anchor_rect: anchor_a,
                opened_by_hover: true,
            }
        );

        // 3. 鼠标经过按钮与弹窗之间的斜向桥接走廊 -> 绝不安排关闭
        let d3 = hm.on_pointer_move(
            PointF::new(160.0, 534.0),
            None,
            popup_a,
            None,
            true,
            false,
            1.0,
            1150,
        );
        assert_eq!(d3, HoverMenuDecision::NoChange);

        // 4. 滑到相邻按钮 B -> 0ms 瞬切
        let d4 = hm.on_pointer_move(
            PointF::new(160.0, 515.0),
            Some((HoverMenuTarget::StylePopover(StylePopoverType::ShapeFill), anchor_b)),
            popup_a,
            None,
            true,
            false,
            1.0,
            1180,
        );
        assert_eq!(
            d4,
            HoverMenuDecision::OpenNow {
                target: HoverMenuTarget::StylePopover(StylePopoverType::ShapeFill),
                anchor_rect: anchor_b,
                opened_by_hover: true,
            }
        );

        // 5. 彻底移出安全区 -> 武装 180ms 收起
        let d5 = hm.on_pointer_move(
            PointF::new(800.0, 100.0),
            None,
            popup_a,
            None,
            true,
            false,
            1.0,
            1200,
        );
        assert_eq!(d5, HoverMenuDecision::ArmTimerMs(180));

        // 6. 180ms 后关闭
        let d6 = hm.on_timer_tick(
            PointF::new(800.0, 100.0),
            popup_a,
            None,
            true,
            1.0,
            1380,
        );
        assert_eq!(d6, HoverMenuDecision::CloseNow);
    }

    #[test]
    fn click_opened_menu_does_not_auto_close_on_leave() {
        let mut hm = HoverMenuState::default();
        let anchor = RectF::new(100.0, 500.0, 136.0, 530.0);
        let popup = RectF::new(90.0, 538.0, 310.0, 720.0);
        hm.mark_opened_by_click(
            HoverMenuTarget::Dropdown(DropdownType::TextStylePanel),
            anchor,
            2000,
        );
        let d = hm.on_pointer_move(
            PointF::new(700.0, 100.0),
            None,
            popup,
            None,
            true,
            false,
            1.0,
            3000,
        );
        assert_eq!(d, HoverMenuDecision::NoChange);
    }
}

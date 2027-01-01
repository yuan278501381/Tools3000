// ─────────────────────────────────────────────────────────────────────────────
// hover_preview.rs — 剪贴板卡片窗外悬停放大预览纯状态机与代际防抖策略 (#160 / #567)
//
// 零 UI 定时器绑定：通过单调递增 `open_timer_gen` / `hide_timer_gen` 驱动任意异步调度器
// （GPUI Timer / Win32 Timer / Tokio sleep），取消旧定时器仅需推进代际号，彻底消灭回调竞态。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

use serde_json::json;

use crate::protocol::{ClipboardItemDto, SettingsPayload};

pub const HOVER_PREVIEW_OPEN_DELAY_MS: u64 = 280;
pub const HOVER_PREVIEW_HIDE_GRACE_MS: u64 = 70;
/// 原生 OLE 拖拽结束后的极短悬停抑制窗（ms）：阻断 DoDragDrop 吞掉 WM_MOUSELEAVE 后
/// 残留 hover 态瞬间重派幽灵悬停预览，同时小于 HOVER_PREVIEW_OPEN_DELAY_MS 不伤正常悬停体验。
pub const HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS: u64 = 250;

/// 判定当前剪贴板有效分栏状态下是否允许卡片悬停窗外放大预览 (#160)。
/// 当右侧预览栏因窗口宽度 `<= 540px` 自动收起时，即便设置开启 `show_preview_pane`，
/// 也应自动放行窗外悬停放大预览，避免出现「既无右侧预览栏又无悬停大图」的真空区。
pub fn hover_preview_allowed_for_effective_pane(
    settings: &SettingsPayload,
    preview_pane_effectively_visible: bool,
) -> bool {
    match settings.hover_preview_mode.trim() {
        "off" => false,
        "always" => true,
        _ => !preview_pane_effectively_visible || settings.minimal_mode,
    }
}

/// 判定当前剪贴板设置下是否允许卡片悬停窗外放大预览 (#160)
pub fn hover_preview_allowed_for_settings(settings: &SettingsPayload) -> bool {
    hover_preview_allowed_for_effective_pane(
        settings,
        settings.show_preview_pane && !settings.minimal_mode,
    )
}

/// 唯一事实源：判定当前是否存在模态/上下文浮层遮挡卡片列表，应当暂时静默悬停放大预览。
/// 严禁复用 `ctx_menu_row >= 0`（其承载右键归组/动作目标行号且跨关闭期保留）作为遮挡标志，
/// 否则右键菜单关闭后悬停预览会被永久锁死直到关窗重开。
pub fn is_hover_preview_blocked_by_overlay(
    ctx_menu_open: bool,
    group_picker_mode: i32,
    editing_note_active: bool,
) -> bool {
    ctx_menu_open || group_picker_mode != 0 || editing_note_active
}

/// 判断单条剪贴板条目是否值得展示窗外悬停放大预览（短词/纯色不喧宾夺主）
pub fn is_item_eligible_for_hover_preview(item: &ClipboardItemDto) -> bool {
    match item.kind.as_str() {
        "image" => item.image_width > 0 || item.image_height > 0 || !item.image_file.is_empty(),
        "files" => true,
        "text" => {
            item.char_count > 120
                || item.line_count >= 3
                || item.preview.len() > 120
                || item.preview.matches('\n').count() >= 2
        }
        _ => false,
    }
}

/// 悬停预览纯状态机（通过单调 `open_timer_gen` / `hide_timer_gen` 取代框架 Timer，隐藏/滚轮/拖拽/右键 0ms 瞬清）
#[derive(Debug, Default, Clone)]
pub struct HoverPreviewState {
    pub active_id: u64,
    pub pending_id: u64,
    pub open_timer_gen: u64,
    pub hide_timer_gen: u64,
    pub suppress_until: Option<Instant>,
}

impl HoverPreviewState {
    #[inline]
    pub fn cancel_open_timer(&mut self) -> u64 {
        self.open_timer_gen = self.open_timer_gen.wrapping_add(1);
        self.open_timer_gen
    }

    #[inline]
    pub fn cancel_hide_timer(&mut self) -> u64 {
        self.hide_timer_gen = self.hide_timer_gen.wrapping_add(1);
        self.hide_timer_gen
    }

    /// 立即重置全部展示/挂起态并作废所有在途打开/隐藏定时器，返回此前是否正打开悬停预览
    pub fn reset_and_take_was_open(&mut self) -> bool {
        self.cancel_open_timer();
        self.cancel_hide_timer();
        self.pending_id = 0;
        let was_open = self.active_id != 0;
        self.active_id = 0;
        was_open
    }

    /// 拖拽进入或结束时强制清空所有待显示/已显示态，并武装极短拖放后抑制窗 (#567)
    pub fn arm_post_drag_suppression(&mut self, now: Instant) -> bool {
        let was_open = self.reset_and_take_was_open();
        self.suppress_until =
            Some(now + Duration::from_millis(HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS));
        was_open
    }

    pub fn is_suppressed_at(&self, now: Instant) -> bool {
        self.suppress_until.is_some_and(|until| now < until)
    }

    /// 延迟预约定时器触发时的统一二次核验（显式传入实时右侧预览栏可见性，支持窄窗自动放行悬停预览）
    #[allow(clippy::too_many_arguments)]
    pub fn try_commit_scheduled_open_effective_with_gen(
        &mut self,
        timer_gen: u64,
        id: u64,
        settings: &SettingsPayload,
        preview_pane_effectively_visible: bool,
        overlay_blocking: bool,
        dragging: bool,
        cursor_inside_window: bool,
        runtime_visible: bool,
        now: Instant,
    ) -> bool {
        if timer_gen != self.open_timer_gen {
            return false;
        }
        self.try_commit_scheduled_open_effective(
            id,
            settings,
            preview_pane_effectively_visible,
            overlay_blocking,
            dragging,
            cursor_inside_window,
            runtime_visible,
            now,
        )
    }

    /// 延迟预约定时器触发时的统一二次核验（校验单调 `timer_gen` 与全部实时边界，防陈旧定时器/拖拽/离窗幽灵弹框）
    #[allow(clippy::too_many_arguments)]
    pub fn try_commit_scheduled_open_with_gen(
        &mut self,
        timer_gen: u64,
        id: u64,
        settings: &SettingsPayload,
        overlay_blocking: bool,
        dragging: bool,
        cursor_inside_window: bool,
        runtime_visible: bool,
        now: Instant,
    ) -> bool {
        self.try_commit_scheduled_open_effective_with_gen(
            timer_gen,
            id,
            settings,
            settings.show_preview_pane && !settings.minimal_mode,
            overlay_blocking,
            dragging,
            cursor_inside_window,
            runtime_visible,
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_commit_scheduled_open_effective(
        &mut self,
        id: u64,
        settings: &SettingsPayload,
        preview_pane_effectively_visible: bool,
        overlay_blocking: bool,
        dragging: bool,
        cursor_inside_window: bool,
        runtime_visible: bool,
        now: Instant,
    ) -> bool {
        self.cancel_open_timer();
        if self.pending_id == id
            && !overlay_blocking
            && !dragging
            && cursor_inside_window
            && !self.is_suppressed_at(now)
            && hover_preview_allowed_for_effective_pane(settings, preview_pane_effectively_visible)
            && runtime_visible
        {
            self.active_id = id;
            true
        } else {
            if self.pending_id == id {
                self.pending_id = 0;
            }
            false
        }
    }

    /// 延迟预约定时器触发时的统一二次核验（不带外部代际号，兼容直接状态推进）
    #[allow(clippy::too_many_arguments)]
    pub fn try_commit_scheduled_open(
        &mut self,
        id: u64,
        settings: &SettingsPayload,
        overlay_blocking: bool,
        dragging: bool,
        cursor_inside_window: bool,
        runtime_visible: bool,
        now: Instant,
    ) -> bool {
        self.try_commit_scheduled_open_effective(
            id,
            settings,
            settings.show_preview_pane && !settings.minimal_mode,
            overlay_blocking,
            dragging,
            cursor_inside_window,
            runtime_visible,
            now,
        )
    }

    /// 预约宽限隐藏定时器：返回新的单调 `hide_timer_gen`，到期后回传给 `try_commit_scheduled_hide`
    pub fn arm_hide_grace_timer(&mut self) -> u64 {
        self.cancel_hide_timer()
    }

    /// 宽限隐藏定时器到期核验：仅当 `timer_gen` 仍为最新且当前有活跃预览时才关闭并返回 `true`
    pub fn try_commit_scheduled_hide(&mut self, timer_gen: u64) -> bool {
        if timer_gen != self.hide_timer_gen || self.active_id == 0 {
            return false;
        }
        self.active_id = 0;
        self.pending_id = 0;
        self.cancel_hide_timer();
        true
    }

    pub fn plan_hover_enter(
        &mut self,
        settings: &SettingsPayload,
        overlay_blocking: bool,
        dragging: bool,
        item: Option<&ClipboardItemDto>,
    ) -> HoverEnterDecision {
        self.plan_hover_enter_at(
            settings,
            overlay_blocking,
            dragging,
            true,
            Instant::now(),
            item,
        )
    }

    pub fn plan_hover_enter_at(
        &mut self,
        settings: &SettingsPayload,
        overlay_blocking: bool,
        dragging: bool,
        cursor_inside_window: bool,
        now: Instant,
        item: Option<&ClipboardItemDto>,
    ) -> HoverEnterDecision {
        self.plan_hover_enter_effective_at(
            settings,
            settings.show_preview_pane && !settings.minimal_mode,
            overlay_blocking,
            dragging,
            cursor_inside_window,
            now,
            item,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn plan_hover_enter_effective_at(
        &mut self,
        settings: &SettingsPayload,
        preview_pane_effectively_visible: bool,
        overlay_blocking: bool,
        dragging: bool,
        cursor_inside_window: bool,
        now: Instant,
        item: Option<&ClipboardItemDto>,
    ) -> HoverEnterDecision {
        if !hover_preview_allowed_for_effective_pane(settings, preview_pane_effectively_visible)
            || overlay_blocking
            || dragging
            || !cursor_inside_window
            || self.is_suppressed_at(now)
        {
            self.cancel_open_timer();
            self.cancel_hide_timer();
            self.pending_id = 0;
            if (!cursor_inside_window || dragging || self.is_suppressed_at(now))
                && self.active_id != 0
            {
                self.active_id = 0;
                return HoverEnterDecision::HideExisting;
            }
            return HoverEnterDecision::Ignore;
        }
        let Some(it) = item else {
            return HoverEnterDecision::Ignore;
        };
        let item_id = it.id;
        let already_open = self.active_id != 0;
        self.cancel_hide_timer();
        let next_open_gen = self.cancel_open_timer();
        if !is_item_eligible_for_hover_preview(it) {
            self.pending_id = 0;
            let was_open = self.active_id != 0;
            self.active_id = 0;
            return if was_open {
                HoverEnterDecision::HideExisting
            } else {
                HoverEnterDecision::Ignore
            };
        }
        self.pending_id = item_id;
        if already_open {
            self.active_id = item_id;
            HoverEnterDecision::ShowNow(item_id)
        } else {
            HoverEnterDecision::ScheduleOpen {
                item_id,
                timer_gen: next_open_gen,
            }
        }
    }

    pub fn plan_hover_leave(&mut self, item_id: u64) -> bool {
        if item_id == 0 {
            self.pending_id = 0;
            self.cancel_open_timer();
            return self.active_id != 0;
        }
        if self.pending_id == item_id {
            self.pending_id = 0;
            self.cancel_open_timer();
        }
        self.active_id == item_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverEnterDecision {
    Ignore,
    HideExisting,
    ShowNow(u64),
    ScheduleOpen { item_id: u64, timer_gen: u64 },
}

pub fn build_hover_show_payload(item_id: u64, anchor_y_dip: f32) -> serde_json::Value {
    json!({
        "action": "hoverPreviewShow",
        "id": item_id,
        "anchorYDip": anchor_y_dip,
    })
}

pub fn build_hover_hide_payload() -> serde_json::Value {
    json!({"action": "hoverPreviewHide"})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_preview_mode_and_item_eligibility_enforce_zero_noise_contract() {
        let mut s = SettingsPayload {
            show_preview_pane: true,
            minimal_mode: false,
            ..Default::default()
        };
        assert!(!hover_preview_allowed_for_settings(&s));

        s.show_preview_pane = false;
        assert!(hover_preview_allowed_for_settings(&s));

        s.show_preview_pane = true;
        s.minimal_mode = true;
        assert!(hover_preview_allowed_for_settings(&s));

        s.hover_preview_mode = "always".to_string();
        s.minimal_mode = false;
        assert!(hover_preview_allowed_for_settings(&s));

        s.hover_preview_mode = "off".to_string();
        s.show_preview_pane = false;
        assert!(!hover_preview_allowed_for_settings(&s));

        let img = ClipboardItemDto {
            id: 11,
            kind: "image".to_string(),
            image_width: 1920,
            image_height: 1080,
            ..Default::default()
        };
        assert!(is_item_eligible_for_hover_preview(&img));

        let files = ClipboardItemDto {
            id: 12,
            kind: "files".to_string(),
            ..Default::default()
        };
        assert!(is_item_eligible_for_hover_preview(&files));

        let short_txt = ClipboardItemDto {
            id: 13,
            kind: "text".to_string(),
            char_count: 24,
            line_count: 1,
            preview: "short snippet".to_string(),
            ..Default::default()
        };
        assert!(!is_item_eligible_for_hover_preview(&short_txt));

        let long_txt = ClipboardItemDto {
            id: 14,
            kind: "text".to_string(),
            char_count: 260,
            line_count: 5,
            ..Default::default()
        };
        assert!(is_item_eligible_for_hover_preview(&long_txt));

        let color_item = ClipboardItemDto {
            id: 15,
            kind: "color".to_string(),
            ..Default::default()
        };
        assert!(!is_item_eligible_for_hover_preview(&color_item));

        s.hover_preview_mode = "single_only".to_string();
        s.show_preview_pane = false;
        let mut st = HoverPreviewState::default();
        assert!(matches!(
            st.plan_hover_enter(&s, false, false, Some(&img)),
            HoverEnterDecision::ScheduleOpen { item_id: 11, .. }
        ));
        st.active_id = 11;
        assert_eq!(
            st.plan_hover_enter(&s, false, false, Some(&long_txt)),
            HoverEnterDecision::ShowNow(14)
        );
        assert_eq!(
            st.plan_hover_enter(&s, false, false, Some(&short_txt)),
            HoverEnterDecision::HideExisting
        );
        assert!(!st.reset_and_take_was_open());
    }

    #[test]
    fn hover_preview_recovers_after_context_menu_or_overlay_closes_and_handles_empty_slot_leave() {
        assert!(is_hover_preview_blocked_by_overlay(true, 0, false));
        assert!(is_hover_preview_blocked_by_overlay(false, 3, false));
        assert!(is_hover_preview_blocked_by_overlay(false, 0, true));
        assert!(!is_hover_preview_blocked_by_overlay(false, 0, false));

        let s = SettingsPayload {
            hover_preview_mode: "always".to_string(),
            ..Default::default()
        };
        let img1 = ClipboardItemDto {
            id: 201,
            kind: "image".to_string(),
            image_width: 800,
            image_height: 600,
            ..Default::default()
        };
        let img2 = ClipboardItemDto {
            id: 202,
            kind: "image".to_string(),
            image_width: 1200,
            image_height: 900,
            ..Default::default()
        };

        let mut st = HoverPreviewState::default();
        assert_eq!(
            st.plan_hover_enter(
                &s,
                is_hover_preview_blocked_by_overlay(true, 0, false),
                false,
                Some(&img1),
            ),
            HoverEnterDecision::Ignore
        );
        assert!(matches!(
            st.plan_hover_enter(
                &s,
                is_hover_preview_blocked_by_overlay(false, 0, false),
                false,
                Some(&img1),
            ),
            HoverEnterDecision::ScheduleOpen { item_id: 201, .. }
        ));
        st.active_id = 201;
        assert_eq!(
            st.plan_hover_enter(&s, false, false, Some(&img2)),
            HoverEnterDecision::ShowNow(202)
        );
        assert!(st.plan_hover_leave(0));
        assert_eq!(st.pending_id, 0);
        assert!(st.reset_and_take_was_open());
        assert!(!st.plan_hover_leave(0));
    }

    #[test]
    fn hover_preview_blocks_post_drag_ghost_resurrection_and_outside_cursor() {
        let s = SettingsPayload {
            hover_preview_mode: "always".to_string(),
            ..Default::default()
        };
        let img = ClipboardItemDto {
            id: 301,
            kind: "image".to_string(),
            image_width: 1280,
            image_height: 720,
            ..Default::default()
        };

        let t0 = Instant::now();
        let mut st = HoverPreviewState {
            active_id: 301,
            ..Default::default()
        };

        assert!(st.arm_post_drag_suppression(t0));
        assert_eq!(st.active_id, 0);
        assert_eq!(st.pending_id, 0);
        assert!(st.is_suppressed_at(t0));
        assert!(
            st.is_suppressed_at(t0 + Duration::from_millis(HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS - 1))
        );

        assert_eq!(
            st.plan_hover_enter_at(
                &s,
                false,
                false,
                true,
                t0 + Duration::from_millis(50),
                Some(&img),
            ),
            HoverEnterDecision::Ignore
        );

        let after_cooldown = t0 + Duration::from_millis(HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS + 10);
        assert!(!st.is_suppressed_at(after_cooldown));
        assert_eq!(
            st.plan_hover_enter_at(&s, false, false, false, after_cooldown, Some(&img)),
            HoverEnterDecision::Ignore
        );
        st.active_id = 301;
        assert_eq!(
            st.plan_hover_enter_at(&s, false, false, false, after_cooldown, Some(&img)),
            HoverEnterDecision::HideExisting
        );
        assert_eq!(st.active_id, 0);

        let scheduled = st.plan_hover_enter_at(&s, false, false, true, after_cooldown, Some(&img));
        let gen1 = match scheduled {
            HoverEnterDecision::ScheduleOpen {
                item_id: 301,
                timer_gen,
            } => timer_gen,
            other => panic!("expected ScheduleOpen(301), got {other:?}"),
        };

        assert!(!st.try_commit_scheduled_open(301, &s, false, true, true, true, after_cooldown));
        assert_eq!(st.pending_id, 0);
        assert_eq!(st.active_id, 0);

        // 旧 timer_gen 必须被单调代际门禁拦截，绝不误弹
        assert!(!st.try_commit_scheduled_open_with_gen(
            gen1,
            301,
            &s,
            false,
            false,
            true,
            true,
            after_cooldown,
        ));

        st.pending_id = 301;
        assert!(!st.try_commit_scheduled_open(301, &s, false, false, false, true, after_cooldown));
        assert_eq!(st.pending_id, 0);

        let gen2 = match st.plan_hover_enter_at(&s, false, false, true, after_cooldown, Some(&img))
        {
            HoverEnterDecision::ScheduleOpen {
                item_id: 301,
                timer_gen,
            } => timer_gen,
            other => panic!("expected ScheduleOpen(301), got {other:?}"),
        };
        assert!(gen2 > gen1);
        assert!(st.try_commit_scheduled_open_with_gen(
            gen2,
            301,
            &s,
            false,
            false,
            true,
            true,
            after_cooldown,
        ));
        assert_eq!(st.active_id, 301);

        // 宽限隐藏定时器：先预约 hide_gen1，重新移入后 hide_gen1 作废，只有新 hide_gen2 生效
        let hide_gen1 = st.arm_hide_grace_timer();
        assert_eq!(
            st.plan_hover_enter_at(&s, false, false, true, after_cooldown, Some(&img)),
            HoverEnterDecision::ShowNow(301)
        );
        assert!(!st.try_commit_scheduled_hide(hide_gen1));
        assert_eq!(st.active_id, 301);

        let hide_gen2 = st.arm_hide_grace_timer();
        assert!(hide_gen2 > hide_gen1);
        assert!(st.try_commit_scheduled_hide(hide_gen2));
        assert_eq!(st.active_id, 0);
        assert!(!st.try_commit_scheduled_hide(hide_gen2));
    }

    #[test]
    fn narrow_window_collapsed_preview_pane_enables_hover_preview_in_single_only_mode() {
        let mut s = SettingsPayload {
            show_preview_pane: true,
            minimal_mode: false,
            hover_preview_mode: "single_only".to_string(),
            ..Default::default()
        };

        // 宽窗双栏可见时 single_only 禁止悬停浮窗；窄窗自动收起右侧栏（effective=false）时立即放行
        assert!(!hover_preview_allowed_for_effective_pane(&s, true));
        assert!(hover_preview_allowed_for_effective_pane(&s, false));

        let img = ClipboardItemDto {
            id: 501,
            kind: "image".to_string(),
            image_width: 640,
            image_height: 480,
            image_file: "narrow.png".to_string(),
            ..Default::default()
        };
        let mut st = HoverPreviewState::default();
        let now = Instant::now();
        let open_gen = match st.plan_hover_enter_effective_at(&s, false, false, false, true, now, Some(&img)) {
            HoverEnterDecision::ScheduleOpen { item_id: 501, timer_gen } => timer_gen,
            other => panic!("expected ScheduleOpen(501) when narrow pane collapsed, got {other:?}"),
        };
        assert!(st.try_commit_scheduled_open_effective_with_gen(
            open_gen, 501, &s, false, false, false, true, true, now
        ));
        assert_eq!(st.active_id, 501);

        // 显式关闭 hover_preview_mode="off" 时即使窄窗也绝不弹出
        s.hover_preview_mode = "off".to_string();
        assert!(!hover_preview_allowed_for_effective_pane(&s, false));
    }
}

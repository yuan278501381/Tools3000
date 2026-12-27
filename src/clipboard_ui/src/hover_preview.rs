// ─────────────────────────────────────────────────────────────────────────────
// hover_preview.rs — 剪贴板卡片窗外悬停放大预览 Hover Intent 状态机与纯策略 (#160)
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

use serde_json::json;
use slint::{Timer, TimerMode};

use crate::protocol::{ClipboardItemDto, SettingsPayload};

pub const HOVER_PREVIEW_OPEN_DELAY_MS: u64 = 280;
pub const HOVER_PREVIEW_HIDE_GRACE_MS: u64 = 70;
/// 原生 OLE 拖拽结束后的极短悬停抑制窗（ms）：阻断 DoDragDrop 吞掉 WM_MOUSELEAVE 后
/// Slint 残留 has-hover 瞬间重派幽灵悬停预览，同时小于 HOVER_PREVIEW_OPEN_DELAY_MS 不伤正常悬停体验。
pub const HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS: u64 = 250;

/// 判定当前剪贴板设置下是否允许卡片悬停窗外放大预览 (#160)
pub fn hover_preview_allowed_for_settings(settings: &SettingsPayload) -> bool {
    match settings.hover_preview_mode.trim() {
        "off" => false,
        "always" => true,
        _ => !settings.show_preview_pane || settings.minimal_mode,
    }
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

/// 悬停预览控制器状态（持有轻量单次 Timer，隐藏/滚轮/拖拽/右键时 0ms 瞬清）
#[derive(Default)]
pub struct HoverPreviewState {
    pub open_timer: Option<Timer>,
    pub hide_timer: Option<Timer>,
    pub active_id: u64,
    pub pending_id: u64,
    pub suppress_until: Option<Instant>,
}

impl HoverPreviewState {
    pub fn reset_and_take_was_open(&mut self) -> bool {
        self.open_timer = None;
        self.hide_timer = None;
        self.pending_id = 0;
        let was_open = self.active_id != 0;
        self.active_id = 0;
        was_open
    }

    /// 拖拽进入或结束时强制清空所有待显示/已显示态，并武装极短拖放后抑制窗 (#567)
    pub fn arm_post_drag_suppression(&mut self, now: Instant) -> bool {
        let was_open = self.reset_and_take_was_open();
        self.suppress_until = Some(now + Duration::from_millis(HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS));
        was_open
    }

    pub fn is_suppressed_at(&self, now: Instant) -> bool {
        self.suppress_until.is_some_and(|until| now < until)
    }

    /// 延迟预约定时器触发时的统一二次核验（下沉至 hover_preview 模块，防拖拽/离窗后幽灵弹框）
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
        self.open_timer = None;
        if self.pending_id == id
            && !overlay_blocking
            && !dragging
            && cursor_inside_window
            && !self.is_suppressed_at(now)
            && hover_preview_allowed_for_settings(settings)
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
        if !hover_preview_allowed_for_settings(settings)
            || overlay_blocking
            || dragging
            || !cursor_inside_window
            || self.is_suppressed_at(now)
        {
            self.open_timer = None;
            self.hide_timer = None;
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
        self.hide_timer = None;
        self.open_timer = None;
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
            HoverEnterDecision::ScheduleOpen(item_id)
        }
    }

    pub fn plan_hover_leave(&mut self, item_id: u64) -> bool {
        if item_id == 0 {
            self.pending_id = 0;
            self.open_timer = None;
            return self.active_id != 0;
        }
        if self.pending_id == item_id {
            self.pending_id = 0;
            self.open_timer = None;
        }
        self.active_id == item_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverEnterDecision {
    Ignore,
    HideExisting,
    ShowNow(u64),
    ScheduleOpen(u64),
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

pub fn start_single_shot_timer<F: FnMut() + 'static>(delay_ms: u64, cb: F) -> Timer {
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, Duration::from_millis(delay_ms), cb);
    timer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_preview_mode_and_item_eligibility_enforce_zero_noise_contract() {
        let mut s = SettingsPayload::default();
        s.show_preview_pane = true;
        s.minimal_mode = false;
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

        let mut img = ClipboardItemDto::default();
        img.id = 11;
        img.kind = "image".to_string();
        img.image_width = 1920;
        img.image_height = 1080;
        assert!(is_item_eligible_for_hover_preview(&img));

        let mut files = ClipboardItemDto::default();
        files.id = 12;
        files.kind = "files".to_string();
        assert!(is_item_eligible_for_hover_preview(&files));

        let mut short_txt = ClipboardItemDto::default();
        short_txt.id = 13;
        short_txt.kind = "text".to_string();
        short_txt.char_count = 24;
        short_txt.line_count = 1;
        short_txt.preview = "short snippet".to_string();
        assert!(!is_item_eligible_for_hover_preview(&short_txt));

        let mut long_txt = ClipboardItemDto::default();
        long_txt.id = 14;
        long_txt.kind = "text".to_string();
        long_txt.char_count = 260;
        long_txt.line_count = 5;
        assert!(is_item_eligible_for_hover_preview(&long_txt));

        let mut color_item = ClipboardItemDto::default();
        color_item.id = 15;
        color_item.kind = "color".to_string();
        assert!(!is_item_eligible_for_hover_preview(&color_item));

        // 状态机防抖与连续无缝切换
        s.hover_preview_mode = "single_only".to_string();
        s.show_preview_pane = false;
        let mut st = HoverPreviewState::default();
        assert_eq!(
            st.plan_hover_enter(&s, false, false, Some(&img)),
            HoverEnterDecision::ScheduleOpen(11)
        );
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
        // 唯一事实源：右键菜单/分组选择器/备注编辑弹窗打开时阻断，全部关闭后立即恢复
        assert!(is_hover_preview_blocked_by_overlay(true, 0, false));
        assert!(is_hover_preview_blocked_by_overlay(false, 3, false));
        assert!(is_hover_preview_blocked_by_overlay(false, 0, true));
        assert!(!is_hover_preview_blocked_by_overlay(false, 0, false));

        let mut s = SettingsPayload::default();
        s.hover_preview_mode = "always".to_string();
        let mut img1 = ClipboardItemDto::default();
        img1.id = 201;
        img1.kind = "image".to_string();
        img1.image_width = 800;
        img1.image_height = 600;

        let mut img2 = ClipboardItemDto::default();
        img2.id = 202;
        img2.kind = "image".to_string();
        img2.image_width = 1200;
        img2.image_height = 900;

        let mut st = HoverPreviewState::default();
        // 1. 右键菜单打开期间移入图片：必须被阻断
        assert_eq!(
            st.plan_hover_enter(
                &s,
                is_hover_preview_blocked_by_overlay(true, 0, false),
                false,
                Some(&img1),
            ),
            HoverEnterDecision::Ignore
        );
        // 2. 右键菜单关闭（即便历史 ctx_menu_row 仍保留用于归组）后移入图片：立即恢复预约预览
        assert_eq!(
            st.plan_hover_enter(
                &s,
                is_hover_preview_blocked_by_overlay(false, 0, false),
                false,
                Some(&img1),
            ),
            HoverEnterDecision::ScheduleOpen(201)
        );
        st.active_id = 201;
        // 3. 虚拟池同槽位刷新为新条目 img2：无缝立即切换预览至 202
        assert_eq!(
            st.plan_hover_enter(&s, false, false, Some(&img2)),
            HoverEnterDecision::ShowNow(202)
        );
        // 4. 条目被删除或槽位变空 (item_id == 0) 离开：必须要求隐藏旧预览并清空挂起态
        assert!(st.plan_hover_leave(0));
        assert_eq!(st.pending_id, 0);
        assert!(st.reset_and_take_was_open());
        assert!(!st.plan_hover_leave(0));
    }

    #[test]
    fn hover_preview_blocks_post_drag_ghost_resurrection_and_outside_cursor() {
        let mut s = SettingsPayload::default();
        s.hover_preview_mode = "always".to_string();
        let mut img = ClipboardItemDto::default();
        img.id = 301;
        img.kind = "image".to_string();
        img.image_width = 1280;
        img.image_height = 720;

        let t0 = Instant::now();
        let mut st = HoverPreviewState::default();
        st.active_id = 301;

        // 1. 原生拖拽开始/结束武装冷却抑制窗：立即清空 active/pending 并报告先前打开过
        assert!(st.arm_post_drag_suppression(t0));
        assert_eq!(st.active_id, 0);
        assert_eq!(st.pending_id, 0);
        assert!(st.is_suppressed_at(t0));
        assert!(st.is_suppressed_at(t0 + Duration::from_millis(HOVER_PREVIEW_POST_DRAG_SUPPRESS_MS - 1)));

        // 2. 冷却期内即便 Slint 残留 has-hover 触发 hover enter，也必须被完全忽略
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

        // 3. 冷却期已过，但实时光标在剪贴板窗外（如刚拖图到反馈窗口松手）-> 仍阻断且若已有残留预览则立即 HideExisting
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

        // 4. 冷却期已过且光标确实回到剪贴板窗内 -> 正常恢复预约预览
        assert_eq!(
            st.plan_hover_enter_at(&s, false, false, true, after_cooldown, Some(&img)),
            HoverEnterDecision::ScheduleOpen(301)
        );

        // 5. 延迟预约定时器触发时的二次核验：若中途进入拖拽、光标离窗或被抑制，必须取消挂起并拒绝弹出
        assert!(!st.try_commit_scheduled_open(301, &s, false, true, true, true, after_cooldown));
        assert_eq!(st.pending_id, 0);
        assert_eq!(st.active_id, 0);

        st.pending_id = 301;
        assert!(!st.try_commit_scheduled_open(301, &s, false, false, false, true, after_cooldown));
        assert_eq!(st.pending_id, 0);

        st.pending_id = 301;
        assert!(st.try_commit_scheduled_open(301, &s, false, false, true, true, after_cooldown));
        assert_eq!(st.active_id, 301);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// hover_preview.rs — 剪贴板卡片窗外悬停放大预览 Hover Intent 状态机与纯策略 (#160)
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Duration;

use serde_json::json;
use slint::{Timer, TimerMode};

use crate::protocol::{ClipboardItemDto, SettingsPayload};

pub const HOVER_PREVIEW_OPEN_DELAY_MS: u64 = 280;
pub const HOVER_PREVIEW_HIDE_GRACE_MS: u64 = 70;

/// 判定当前剪贴板设置下是否允许卡片悬停窗外放大预览 (#160)
pub fn hover_preview_allowed_for_settings(settings: &SettingsPayload) -> bool {
    match settings.hover_preview_mode.trim() {
        "off" => false,
        "always" => true,
        _ => !settings.show_preview_pane || settings.minimal_mode,
    }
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

    pub fn plan_hover_enter(
        &mut self,
        settings: &SettingsPayload,
        ctx_menu_open: bool,
        dragging: bool,
        item: Option<&ClipboardItemDto>,
    ) -> HoverEnterDecision {
        if !hover_preview_allowed_for_settings(settings) || ctx_menu_open || dragging {
            self.open_timer = None;
            self.hide_timer = None;
            self.pending_id = 0;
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
        if self.pending_id == item_id {
            self.pending_id = 0;
            self.open_timer = None;
        }
        self.active_id == item_id && item_id != 0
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
}

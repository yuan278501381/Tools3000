// ─────────────────────────────────────────────────────────────────────────────
// protocol.rs — C++ 宿主与 Tools3000_ClipboardUi.dll 之间的类型安全协议契约
// ─────────────────────────────────────────────────────────────────────────────

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RectSpec {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectSpec {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(1)
    }
    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(1)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShowPayload {
    pub rect: RectSpec,
    pub dpi: u32,
    pub preserve_focus: bool,
    pub auto_focus_search: bool,
    pub pinned: bool,
    pub maximized: bool,
    pub position_mode: String,
    pub fixed_locked: bool,
    pub lock_bounds: bool,
    pub split_ratio: f32,
    pub show_epoch: u64,
    pub ui_scale: Option<f32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearancePayload {
    pub dark: bool,
    pub accent_color: String, // "blue" | "violet" | "cyan" | "amber" | "mint" | "coral" | "#RRGGBB"
    pub font_family: String,  // "auto" | "system" | "yahei" | "noto-sans-sc"
    pub language_tag: String,
    pub is_rtl: Option<bool>,
    pub ui_scale: Option<f32>,
    pub custom_overrides: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowStatePayload {
    pub pinned: bool,
    pub maximized: bool,
    pub position_mode: String,
    pub fixed_locked: bool,
    pub lock_bounds: bool,
}

fn default_true() -> bool {
    true
}

fn default_hover_preview_mode() -> String {
    "single_only".to_string()
}

fn default_trash_retention_days() -> u32 {
    7
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsPayload {
    pub auto_paste: bool,
    pub plain_text_by_default: bool,
    pub hide_pinned_in_other_categories: bool,
    pub hide_on_blur: bool,
    pub hide_on_paste: bool,
    pub keep_open_after_drag: bool,
    pub single_click_paste: bool,
    pub list_density: String, // "comfortable" | "standard" | "compact"
    #[serde(default = "default_true")]
    pub show_preview_pane: bool,
    pub minimal_mode: bool,
    #[serde(default = "default_hover_preview_mode")]
    pub hover_preview_mode: String,
    pub window_position_mode: String,
    pub lock_window_bounds: bool,
    pub paste_queue_paste_hotkey: String,
    pub paste_queue_record_hotkey: String,
    pub paste_queue_hijack_ctrl_v: bool,
    pub pin_paste_hotkey: String,
    #[serde(default = "default_trash_retention_days")]
    pub trash_retention_days: u32,
}

impl Default for SettingsPayload {
    fn default() -> Self {
        Self {
            auto_paste: false,
            plain_text_by_default: false,
            hide_pinned_in_other_categories: false,
            hide_on_blur: false,
            hide_on_paste: false,
            keep_open_after_drag: false,
            single_click_paste: false,
            list_density: String::new(),
            show_preview_pane: true,
            minimal_mode: false,
            hover_preview_mode: "single_only".to_string(),
            window_position_mode: String::new(),
            lock_window_bounds: false,
            paste_queue_paste_hotkey: String::new(),
            paste_queue_record_hotkey: String::new(),
            paste_queue_hijack_ctrl_v: false,
            pin_paste_hotkey: String::new(),
            trash_retention_days: 7,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipboardItemDto {
    pub id: u64,
    pub kind: String, // "text" | "image" | "files" | "color"
    pub preview: String,
    pub text: Option<String>,
    pub has_rich_text: bool,
    pub group_id: String,
    pub note: String,
    pub char_count: u64,
    pub line_count: u64,
    pub image_file: String,
    pub image_width: u32,
    pub image_height: u32,
    pub source_app: String,
    pub color_hex: String,
    pub byte_size: u64,
    pub created_at: u64,
    pub updated_at: u64,
    pub pinned: bool,
    pub pin_order: i64,
    pub copy_count: u32,
    pub deleted_at_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuerySnapshotDto {
    pub total: u64,
    pub matched: u64,
    pub pinned_count: u64,
    pub hidden_pinned_count: u64,
    pub trash_count: u64,
    pub items: Vec<ClipboardItemDto>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrashSnapshotDto {
    pub total: u64,
    pub matched: u64,
    pub trash_count: u64,
    pub retention_days: u32,
    pub max_items: u64,
    pub items: Vec<ClipboardItemDto>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UndoToastPayload {
    pub ids: Vec<u64>,
    pub count: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupDto {
    pub id: String,
    pub name: String,
    pub count: u64,
    pub created_at: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupsSnapshotDto {
    pub groups: Vec<GroupDto>,
    pub active_group_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppMetaDto {
    pub name: String,
    pub exe_path: String,
    pub icon_data_url: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueueItemDto {
    pub queue_item_id: u64,
    pub history_id: u64,
    pub kind: String,
    pub preview: String,
    pub color_hex: String,
    pub image_width: u32,
    pub image_height: u32,
    pub is_inline_text: bool,
    pub index: usize,
    pub is_current: bool,
    pub is_done: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueueStateDto {
    pub active: bool,
    pub recording: bool,
    pub loop_mode: bool,
    pub auto_filling: bool,
    pub current_index: usize,
    pub consumed_count: usize,
    pub total_count: usize,
    pub remaining_count: usize,
    pub has_pending: bool,
    pub items: Vec<QueueItemDto>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NavKeyPayload {
    pub key: String, // "ArrowUp"|"ArrowDown"|"PageUp"|"PageDown"|"Enter"|"Escape"|"FocusSearch"|"AltDigit"
    pub shift: bool,
    pub digit: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSnapshot {
    pub last_show_us: u64,
    pub cold_init_us: u64,
    pub font_decode_us: u64,
    pub noto_sc_loaded: bool,
    pub thumb_cache_entries: usize,
    pub max_thumb_entries: usize,
    pub skipped_stale_thumbs: u64,
    pub icon_cache_entries: usize,
    pub native_drag_triggers: u64,
    pub visible: bool,
    pub hwnd: isize,
}

#[cfg(test)]
mod tests {
    use super::ShowPayload;

    #[test]
    fn show_payload_defaults_auto_focus_search_to_false() {
        let parsed: ShowPayload = serde_json::from_str(r#"{"preserveFocus":true,"dpi":144}"#)
            .expect("valid show payload");
        assert!(parsed.preserve_focus);
        assert!(!parsed.auto_focus_search);
        assert_eq!(parsed.dpi, 144);
    }

    #[test]
    fn show_payload_parses_auto_focus_search_flag() {
        let parsed: ShowPayload =
            serde_json::from_str(r#"{"preserveFocus":false,"autoFocusSearch":true,"showEpoch":7}"#)
                .expect("valid show payload");
        assert!(!parsed.preserve_focus);
        assert!(parsed.auto_focus_search);
        assert_eq!(parsed.show_epoch, 7);
    }
}

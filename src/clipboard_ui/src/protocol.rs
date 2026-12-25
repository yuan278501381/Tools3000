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
    pub size_locked: bool,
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
    pub size_locked: bool,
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
    #[serde(default)]
    pub remember_density_per_category: bool,
    #[serde(default)]
    pub density_scope_hint_dismissed: bool,
    #[serde(default)]
    pub list_density_by_category: HashMap<String, String>,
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
            remember_density_per_category: false,
            density_scope_hint_dismissed: false,
            list_density_by_category: HashMap::new(),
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

/// 规范化剪贴板列表显示密度（合法值: "comfortable" | "standard" | "compact"，未知输入兜底 "comfortable"）
pub(crate) fn normalize_list_density(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "standard" => "standard",
        "compact" => "compact",
        _ => "comfortable",
    }
}

/// 三档列表密度循环切换：comfortable (116px) -> standard (68px) -> compact (34px) -> comfortable
pub(crate) fn next_list_density(current: &str) -> &'static str {
    match normalize_list_density(current) {
        "comfortable" => "standard",
        "standard" => "compact",
        _ => "comfortable",
    }
}

/// 按当前列表密度返回键盘 PageUp / PageDown 翻页步长，确保三档密度手感一致顺滑
pub(crate) fn page_step_for_density(density: &str) -> i32 {
    match normalize_list_density(density) {
        "compact" => 14,
        "standard" => 8,
        _ => 5,
    }
}

/// 规范化按分类独立记忆列表密度的合法分类白名单键（all/pinned/text/image/files/color）
pub(crate) fn normalize_density_category(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => Some("all"),
        "pinned" => Some("pinned"),
        "text" => Some("text"),
        "image" => Some("image"),
        "files" => Some("files"),
        "color" => Some("color"),
        _ => None,
    }
}

/// 清洗并规范化按分类覆盖密度映射：过滤非法分类键并将值统一规范化为三档之一
pub(crate) fn sanitize_density_by_category(
    raw: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in raw {
        if let Some(canon_k) = normalize_density_category(k) {
            out.insert(canon_k.to_string(), normalize_list_density(v).to_string());
        }
    }
    out
}

/// 单一事实源纯函数：按当前设置与分类解析生效列表密度（#450 方案 B）
pub(crate) fn resolve_effective_list_density(
    settings: &SettingsPayload,
    filter_kind: &str,
) -> &'static str {
    let fallback = normalize_list_density(&settings.list_density);
    if !settings.remember_density_per_category {
        return fallback;
    }
    let Some(canon_cat) = normalize_density_category(filter_kind) else {
        return fallback;
    };
    if let Some(val) = settings.list_density_by_category.get(canon_cat) {
        return normalize_list_density(val);
    }
    for (k, v) in &settings.list_density_by_category {
        if normalize_density_category(k) == Some(canon_cat) {
            return normalize_list_density(v);
        }
    }
    fallback
}

/// 按当前设置与分类轮转至下一档列表密度，返回 `(下一档密度, 按分类模式时需上报的分类键)`
pub(crate) fn cycle_list_density_for_state(
    settings: &mut SettingsPayload,
    filter_kind: &str,
) -> (&'static str, Option<&'static str>) {
    let current = resolve_effective_list_density(settings, filter_kind);
    let next = next_list_density(current);
    if settings.remember_density_per_category {
        if let Some(canon_cat) = normalize_density_category(filter_kind) {
            settings
                .list_density_by_category
                .insert(canon_cat.to_string(), next.to_string());
            return (next, Some(canon_cat));
        }
    }
    settings.list_density = next.to_string();
    (next, None)
}

/// 判定首次切换列表密度时是否应弹出非阻塞「按分类记住密度」微引导条
pub(crate) fn should_show_density_scope_hint(settings: &SettingsPayload) -> bool {
    !settings.remember_density_per_category && !settings.density_scope_hint_dismissed
}

/// 执行微引导决策：返回 `(enable_per_category, 开启分栏记忆时需落盘的 (category, density))`
pub(crate) fn apply_density_scope_hint_decision(
    settings: &mut SettingsPayload,
    filter_kind: &str,
    enable_per_category: bool,
) -> (bool, Option<(&'static str, &'static str)>) {
    settings.density_scope_hint_dismissed = true;
    if enable_per_category {
        let current = resolve_effective_list_density(settings, filter_kind);
        settings.remember_density_per_category = true;
        if let Some(canon_cat) = normalize_density_category(filter_kind) {
            settings
                .list_density_by_category
                .insert(canon_cat.to_string(), current.to_string());
            return (true, Some((canon_cat, current)));
        }
        return (true, None);
    }
    settings.remember_density_per_category = false;
    (false, None)
}

/// 将多行摘要文本折叠为紧凑单行（把换行/制表/连续空白压缩为单空格，防止标准/紧凑单行卡片垂直裁切错位）
pub(crate) fn collapse_preview_single_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(256));
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
            if out.len() >= 240 {
                break;
            }
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// 分组栏可见性判定（常规模式与简洁模式共用单一事实源）
pub(crate) fn should_show_group_bar(
    group_count: usize,
    creating_group: bool,
    active_group_id: &str,
) -> bool {
    group_count > 0 || creating_group || !active_group_id.trim().is_empty()
}

/// 计算当前激活分组在逻辑槽位序列 `["", grp_0.id, grp_1.id, ...]` 中的下标（`0` = 全部；非法 ID 安全回退 `0`）。
pub(crate) fn resolve_group_slot_index(groups: &[GroupDto], active_group_id: &str) -> usize {
    if active_group_id.is_empty() {
        return 0;
    }
    groups
        .iter()
        .position(|g| g.id == active_group_id)
        .map(|pos| pos + 1)
        .unwrap_or(0)
}

/// 纯函数：按逻辑序列 `["", grp_0.id, grp_1.id, ...]` 执行首尾循环（wrap-around）切分组。
pub(crate) fn resolve_next_group_id(
    groups: &[GroupDto],
    current_group_id: &str,
    step: i32,
) -> Option<String> {
    if groups.is_empty() || step == 0 {
        return None;
    }
    let total = groups.len() + 1;
    let cur_idx = resolve_group_slot_index(groups, current_group_id);
    let next_idx = (cur_idx as isize + step as isize).rem_euclid(total as isize) as usize;
    if next_idx == 0 {
        Some(String::new())
    } else {
        Some(groups[next_idx - 1].id.clone())
    }
}

/// 纯函数：键盘切分组的焦点隔离与防误触策略
pub(crate) fn should_trigger_group_switch_key(
    is_typing_in_editor: bool,
    has_groups: bool,
    search_focused: bool,
    search_query_empty: bool,
    is_chord_shortcut: bool,
) -> bool {
    if is_typing_in_editor || !has_groups {
        return false;
    }
    if is_chord_shortcut {
        return true;
    }
    !search_focused || search_query_empty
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
    pub has_sidecar: bool,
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
    use super::{ShowPayload, WindowStatePayload};

    #[test]
    fn show_payload_defaults_auto_focus_search_to_false() {
        let parsed: ShowPayload = serde_json::from_str(r#"{"preserveFocus":true,"dpi":144}"#)
            .expect("valid show payload");
        assert!(parsed.preserve_focus);
        assert!(!parsed.auto_focus_search);
        assert!(!parsed.size_locked);
        assert_eq!(parsed.dpi, 144);
    }

    #[test]
    fn show_payload_parses_auto_focus_search_flag() {
        let parsed: ShowPayload =
            serde_json::from_str(r#"{"preserveFocus":false,"autoFocusSearch":true,"showEpoch":7,"sizeLocked":true,"lockBounds":false}"#)
                .expect("valid show payload");
        assert!(!parsed.preserve_focus);
        assert!(parsed.auto_focus_search);
        assert!(parsed.size_locked);
        assert!(!parsed.lock_bounds);
        assert_eq!(parsed.show_epoch, 7);

        let ws: WindowStatePayload =
            serde_json::from_str(r#"{"positionMode":"follow_mouse","fixedLocked":false,"lockBounds":false,"sizeLocked":true}"#)
                .expect("valid window state payload");
        assert_eq!(ws.position_mode, "follow_mouse");
        assert!(!ws.lock_bounds);
        assert!(ws.size_locked);
    }
}

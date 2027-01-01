//! 按键胶囊合批防抖状态机（连续同键连击计数 `xN`、组合键格式化、超时渐隐与队列上限）。

use serde::{Deserialize, Serialize};

use crate::constants::{
    DEFAULT_PREVIEW_DURATION_MS, DEFAULT_PREVIEW_SAMPLE_COMBO, HARD_MAX_ROWS, MAX_ACTIVE_ROWS,
    MAX_ANIM_DT_SEC, MAX_DISPLAY_DURATION_MS, MAX_MERGE_TIMEOUT_MS, MAX_PREVIEW_DURATION_MS,
    MIN_ANIM_DT_SEC, MIN_DISPLAY_DURATION_MS, MIN_DOCK_REGION_HEIGHT, MIN_DOCK_REGION_WIDTH,
    MIN_MERGE_TIMEOUT_MS, MIN_PREVIEW_DURATION_MS, ROW_VISIBLE_OPACITY_THRESHOLD,
};
use crate::privacy::{KeycastForegroundContext, PrivacyMuteDecision, evaluate_privacy_mute};
use crate::style::{
    KeycastAnchor, KeycastRect, KeycastSettings, KeycastVerticalAlign, compute_capsule_metrics,
    sanitize_settings,
};

/// 单条输入按键事件描述符。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycastKeyEvent {
    pub tokens: Vec<String>,
    pub raw_key: String,
    pub is_shortcut: bool,
    pub is_single_modifier: bool,
    pub is_function_key: bool,
}

impl KeycastKeyEvent {
    /// 从组合键字符串（如 `"Ctrl + Shift + K"`）构造按键事件。
    pub fn from_combo_str(raw: &str) -> Self {
        let tokens = split_combo_tokens(raw);
        let normalized_raw = format_combo_tokens(&tokens);
        let has_modifier = tokens.iter().any(|t| is_modifier_token(t));
        let is_single_modifier = tokens.len() == 1 && has_modifier;
        let is_shortcut = tokens.len() > 1 && has_modifier;
        let is_function_key = tokens.iter().any(|t| is_function_key_token(t));
        Self {
            tokens,
            raw_key: normalized_raw,
            is_shortcut,
            is_single_modifier,
            is_function_key,
        }
    }
}

/// 单个按键胶囊渲染项（含连击计数与二阶弹簧动力学状态）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycastItem {
    pub raw_key: String,
    pub tokens: Vec<String>,
    pub repeat_count: u32,
    pub push_time_ms: u64,
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale: f32,
    pub scale_vel: f32,
    pub opacity: f32,
    pub is_first_in_row: bool,
    pub badge_scale: f32,
    pub badge_scale_vel: f32,
    pub badge_opacity: f32,
    pub badge_width_progress: f32,
}

impl KeycastItem {
    /// 格式化连击角标文本（单次按下返回空串，连击 2 次及以上返回 `x2`、`x3` 等 ASCII 标签）。
    pub fn repeat_badge_label(&self) -> String {
        format_repeat_badge(self.repeat_count)
    }

    /// 格式化展示摘要（例如 `Ctrl + C x3`）。
    pub fn display_summary(&self) -> String {
        let base = format_display_combo(&self.tokens);
        if self.repeat_count > 1 {
            format!("{base} x{}", self.repeat_count)
        } else {
            base
        }
    }
}

/// 单排按键胶囊行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycastRow {
    pub items: Vec<KeycastItem>,
    pub last_active_time_ms: u64,
    pub custom_hold_ms: u64,
    pub is_preview: bool,
    pub offset_y: f32,
    pub target_offset_y: f32,
    pub opacity: f32,
    pub is_exiting: bool,
}

/// `push_key` 推入结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushKeyOutcome {
    Muted(PrivacyMuteDecision),
    FilteredOut,
    Repeated { repeat_count: u32 },
    AppendedToRow { row_items: usize },
    StartedNewRow { total_rows: usize },
}

/// 拆分组合键字符串（按 `" + "` 或 `'+'` 规范分割并修剪空白）。
pub fn split_combo_tokens(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let delim = if trimmed.contains(" + ") { " + " } else { "+" };
    let mut tokens: Vec<String> = trimmed
        .split(delim)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    if tokens.is_empty() {
        tokens.push(trimmed.to_string());
    }
    tokens
}

/// 将键帽令牌列表规范格式化为 `"Ctrl + Shift + K"` 形式。
pub fn format_combo_tokens(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" + ")
}

/// 单个键帽展示短标签归一化（与原 C++ `formatKeycastDisplayLabel` 1:1 对齐）。
pub fn format_display_label(tok: &str) -> &str {
    match tok {
        "Escape" => "Esc",
        "Delete" => "Del",
        "Insert" => "Ins",
        "PageUp" => "PgUp",
        "PageDown" => "PgDn",
        "PrintScreen" | "PrtScn" => "PrtSc",
        "CapsLock" => "Caps",
        "ScrollLock" => "ScrLk",
        "Return" => "Enter",
        "Control" => "Ctrl",
        "Command" => "Cmd",
        other => other,
    }
}

/// 格式化用于界面呈现的短组合键标签（如 `["Control", "Return"] -> "Ctrl + Enter"`）。
pub fn format_display_combo(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|t| format_display_label(t.trim()))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" + ")
}

/// 格式化连击计数角标（纯 ASCII `xN`，杜绝 Emoji）。
pub fn format_repeat_badge(repeat_count: u32) -> String {
    if repeat_count > 1 {
        format!("x{repeat_count}")
    } else {
        String::new()
    }
}

/// 判断令牌是否为修饰键。
pub fn is_modifier_token(tok: &str) -> bool {
    matches!(
        tok,
        "Ctrl" | "Control" | "Alt" | "Shift" | "Win" | "Cmd" | "Command" | "Meta" | "Option" | "Super"
    )
}

/// 判断令牌是否为功能键 `F1..=F24` 或媒体/导航功能键。
pub fn is_function_key_token(tok: &str) -> bool {
    if let Some(rest) = tok.strip_prefix('F')
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    matches!(
        tok,
        "Escape"
            | "Esc"
            | "Tab"
            | "Enter"
            | "Return"
            | "Backspace"
            | "Delete"
            | "Del"
            | "Insert"
            | "Ins"
            | "Home"
            | "End"
            | "PageUp"
            | "PgUp"
            | "PageDown"
            | "PgDn"
            | "PrintScreen"
            | "PrtSc"
            | "PrtScn"
            | "ScrollLock"
            | "ScrLk"
            | "Pause"
            | "NumLock"
            | "CapsLock"
            | "Caps"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Menu"
            | "Sleep"
            | "PlayPause"
    ) || tok.starts_with("Volume")
        || tok.starts_with("Media")
        || tok.starts_with("Browser")
        || tok.starts_with("Launch")
}

/// 按当前字号与 DPI 估算单胶囊排版宽度（用于合批换行判定，无需 DirectWrite 依赖）。
pub fn estimate_item_width_px(item: &KeycastItem, settings: &KeycastSettings, dpi_scale: f32) -> f32 {
    let metrics = compute_capsule_metrics(settings.font_size, dpi_scale);
    let mut total_w = metrics.padding_x;
    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let char_count = disp.chars().count().max(1) as f32;
        let tok_w = if tok == "Win" {
            metrics.win_width
        } else if is_modifier_token(tok) {
            (char_count * metrics.keycap_font_size * 0.58 + metrics.scaled_font_size * 0.85)
                .max(metrics.win_width)
        } else if is_function_key_token(tok) || tok == "Space" {
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            (char_count * metrics.char_width + metrics.scaled_font_size * 0.70).max(min_w)
        } else {
            (char_count * metrics.char_width + metrics.scaled_font_size * 0.40)
                .max(metrics.scaled_font_size * 0.85)
        };
        total_w += tok_w;
        if idx + 1 < item.tokens.len() {
            total_w += metrics.scaled_font_size * 0.40 + metrics.plus_width;
        }
    }
    if item.repeat_count > 1 {
        let badge = format_repeat_badge(item.repeat_count);
        let badge_w =
            metrics.scaled_font_size * 0.18 + (badge.len() as f32) * metrics.scaled_font_size * 0.45;
        let progress = if item.badge_width_progress > 0.05 {
            item.badge_width_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        total_w += badge_w * progress;
    }
    total_w += metrics.padding_x;
    total_w.ceil()
}

/// 纯内存按键回显合批防抖状态机（零 Win32 句柄依赖，支持确定性离线单元测试）。
#[derive(Debug, Clone)]
pub struct KeycastStateMachine {
    settings: KeycastSettings,
    rows: Vec<KeycastRow>,
    last_raw_key: String,
    last_global_push_ms: u64,
    overlay_width_px: i32,
    dpi_scale: f32,
    docking_region: Option<KeycastRect>,
}

impl Default for KeycastStateMachine {
    fn default() -> Self {
        Self::new(KeycastSettings::default())
    }
}

impl KeycastStateMachine {
    pub fn new(settings: KeycastSettings) -> Self {
        Self {
            settings: sanitize_settings(settings),
            rows: Vec::new(),
            last_raw_key: String::new(),
            last_global_push_ms: 0,
            overlay_width_px: 720,
            dpi_scale: 1.0,
            docking_region: None,
        }
    }

    pub fn settings(&self) -> &KeycastSettings {
        &self.settings
    }

    pub fn update_settings(&mut self, settings: KeycastSettings) {
        self.settings = sanitize_settings(settings);
    }

    pub fn reset_defaults(&mut self) {
        self.settings = KeycastSettings::default();
    }

    pub fn set_viewport(&mut self, overlay_width_px: i32, dpi_scale: f32) {
        self.overlay_width_px = overlay_width_px.max(88);
        self.dpi_scale = if dpi_scale > 0.1 { dpi_scale } else { 1.0 };
    }

    pub fn set_docking_region(&mut self, region: Option<KeycastRect>) {
        match region {
            Some(r)
                if r.width() >= MIN_DOCK_REGION_WIDTH && r.height() >= MIN_DOCK_REGION_HEIGHT =>
            {
                self.docking_region = Some(r);
            }
            _ => {
                self.docking_region = None;
                self.rows.clear();
                self.last_raw_key.clear();
            }
        }
    }

    pub fn is_docked(&self) -> bool {
        self.docking_region.is_some()
    }

    pub fn docking_region(&self) -> Option<KeycastRect> {
        self.docking_region
    }

    pub fn rows(&self) -> &[KeycastRow] {
        &self.rows
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.last_raw_key.clear();
    }

    /// `Alt + 左键` 拖拽定位期间刷新所有活跃行的时间戳并冻结退场，松手后平稳继续停留。
    pub fn hold_rows_during_drag(&mut self, now_ms: u64) {
        for row in &mut self.rows {
            row.last_active_time_ms = now_ms;
            row.is_exiting = false;
            row.opacity = 1.0;
        }
    }

    fn passes_filter(&self, event: &KeycastKeyEvent) -> bool {
        if event.tokens.is_empty() && event.raw_key.is_empty() {
            return false;
        }
        match self.settings.filter_mode.as_str() {
            "all_keys" => true,
            "shortcuts_only" => event.is_shortcut,
            "with_single_modifiers" => {
                event.is_shortcut
                    || event.is_single_modifier
                    || (self.settings.include_function_keys && event.is_function_key)
            }
            // "smart_shortcuts" 默认策略：快捷键 +（可选功能键），静默普通拼音/密码打字流
            _ => {
                event.is_shortcut
                    || (self.settings.include_function_keys && event.is_function_key)
            }
        }
    }

    /// 推入一条按键事件，返回静音/过滤/连击合批/同排追加/换行裁决结果。
    pub fn push_key(
        &mut self,
        event: &KeycastKeyEvent,
        now_ms: u64,
        fg_ctx: &KeycastForegroundContext,
    ) -> PushKeyOutcome {
        self.push_key_inner(event, now_ms, fg_ctx, false)
    }

    /// 推入已由 P1 权威过滤完成的按键事件（跳过二次 `passes_filter`，杜绝 P1/P3 双状态机冲突误吞；
    /// 仍严格执行密码框/隐私进程安全静音护盾与 `show_keyboard` 子开关检查）。
    pub fn push_key_pre_filtered(
        &mut self,
        event: &KeycastKeyEvent,
        now_ms: u64,
        fg_ctx: &KeycastForegroundContext,
    ) -> PushKeyOutcome {
        self.push_key_inner(event, now_ms, fg_ctx, true)
    }

    fn push_key_inner(
        &mut self,
        event: &KeycastKeyEvent,
        now_ms: u64,
        fg_ctx: &KeycastForegroundContext,
        skip_filter: bool,
    ) -> PushKeyOutcome {
        let docked = self.is_docked();
        let privacy = evaluate_privacy_mute(&self.settings, fg_ctx, docked);
        if !privacy.is_allowed() {
            if privacy == PrivacyMuteDecision::CaptureOverlayVisible {
                self.clear();
            }
            return PushKeyOutcome::Muted(privacy);
        }

        if !self.settings.show_keyboard {
            return PushKeyOutcome::FilteredOut;
        }

        if !skip_filter && !self.passes_filter(event) {
            return PushKeyOutcome::FilteredOut;
        }

        let tokens = if event.tokens.is_empty() {
            split_combo_tokens(&event.raw_key)
        } else {
            event.tokens.clone()
        };
        let raw_key = if event.raw_key.is_empty() {
            format_combo_tokens(&tokens)
        } else {
            event.raw_key.clone()
        };

        // 真实击键到来时立刻清除定位预览脉冲防混排
        if self.rows.last().is_some_and(|r| r.is_preview) {
            self.rows.clear();
            self.last_raw_key.clear();
        }

        let merge_timeout = self
            .settings
            .merge_timeout_ms
            .clamp(MIN_MERGE_TIMEOUT_MS, MAX_MERGE_TIMEOUT_MS);
        let is_recent = self.last_global_push_ms > 0
            && now_ms >= self.last_global_push_ms
            && (now_ms - self.last_global_push_ms) <= merge_timeout;

        let metrics = compute_capsule_metrics(self.settings.font_size, self.dpi_scale);
        let effective_w = match self.docking_region {
            Some(r) => ((r.width() as f32) - 16.0 * self.dpi_scale).max(88.0),
            None => self.overlay_width_px as f32,
        };
        let max_row_width = (effective_w - 24.0 * self.dpi_scale).max(80.0 * self.dpi_scale);

        let mut new_item = KeycastItem {
            raw_key: raw_key.clone(),
            tokens,
            repeat_count: 1,
            push_time_ms: now_ms,
            offset_x: 0.0,
            offset_y: 0.0,
            scale: 1.0,
            scale_vel: 0.0,
            opacity: 0.0,
            is_first_in_row: true,
            badge_scale: 0.0,
            badge_scale_vel: 0.0,
            badge_opacity: 0.0,
            badge_width_progress: 0.0,
        };

        let cur_row_width: f32 = self.rows.last().map_or(0.0, |row| {
            row.items
                .iter()
                .map(|it| {
                    estimate_item_width_px(it, &self.settings, self.dpi_scale)
                        + metrics.scaled_font_size * 0.45
                })
                .sum()
        });
        let new_item_width = estimate_item_width_px(&new_item, &self.settings, self.dpi_scale);
        let is_same_key_repeat = self
            .rows
            .last()
            .and_then(|row| row.items.last())
            .is_some_and(|it| it.raw_key == raw_key);
        let would_exceed = !is_same_key_repeat && (cur_row_width + new_item_width > max_row_width);

        let outcome =
            if self.settings.merge_recent_keys && is_recent && !self.rows.is_empty() && !would_exceed
            {
                let current_row = self.rows.last_mut().expect("non-empty rows");
                if let Some(last_item) = current_row.items.last_mut()
                    && last_item.raw_key == raw_key
                {
                    last_item.repeat_count = last_item.repeat_count.saturating_add(1);
                    last_item.push_time_ms = now_ms;
                    last_item.scale_vel += 0.08;
                    if last_item.repeat_count == 2 {
                        last_item.badge_scale = 0.5;
                        last_item.badge_scale_vel = 0.15;
                        last_item.badge_opacity = 0.1;
                        // 首帧起手值必须跨过 0.05 稳态阈值，防止第 0 帧按 1.0 全宽、第 1 帧缩回 27% 跳闪
                        last_item.badge_width_progress = 0.08;
                    } else {
                        last_item.badge_scale_vel += 0.18;
                    }
                    current_row.last_active_time_ms = now_ms;
                    current_row.is_exiting = false;
                    PushKeyOutcome::Repeated {
                        repeat_count: last_item.repeat_count,
                    }
                } else {
                    new_item.is_first_in_row = false;
                    apply_subsequent_entry_anim(&mut new_item, &self.settings.subsequent_key_anim);
                    current_row.items.push(new_item);
                    current_row.last_active_time_ms = now_ms;
                    current_row.is_exiting = false;
                    PushKeyOutcome::AppendedToRow {
                        row_items: current_row.items.len(),
                    }
                }
            } else {
                let v_align = KeycastAnchor::parse_or_default(&self.settings.position).vertical_align();
                let is_bottom = docked || v_align == KeycastVerticalAlign::Bottom;
                if !self.rows.is_empty() && self.settings.row_cascade_anim && is_bottom {
                    for row in &mut self.rows {
                        row.offset_y += 12.0;
                        row.target_offset_y = 0.0;
                    }
                }

                new_item.is_first_in_row = true;
                apply_first_entry_anim(&mut new_item, &self.settings.first_key_anim, docked);

                let init_row_offset = if self.settings.row_cascade_anim {
                    if is_bottom {
                        10.0
                    } else if self.rows.is_empty() {
                        6.0
                    } else {
                        -6.0
                    }
                } else {
                    0.0
                };

                self.rows.push(KeycastRow {
                    items: vec![new_item],
                    last_active_time_ms: now_ms,
                    custom_hold_ms: 0,
                    is_preview: false,
                    offset_y: init_row_offset,
                    target_offset_y: 0.0,
                    opacity: 1.0,
                    is_exiting: false,
                });

                // 活跃行上限：超过 4 行强制剔除首行防止无限堆积；超过 3 行将当前首行转入消融退场
                while self.rows.len() > HARD_MAX_ROWS {
                    self.rows.remove(0);
                    if !is_bottom && self.settings.row_cascade_anim {
                        for row in &mut self.rows {
                            row.offset_y += 12.0;
                            row.target_offset_y = 0.0;
                        }
                    }
                }
                if self.rows.len() > MAX_ACTIVE_ROWS {
                    self.rows[0].is_exiting = true;
                }

                PushKeyOutcome::StartedNewRow {
                    total_rows: self.rows.len(),
                }
            };

        self.last_raw_key = raw_key;
        self.last_global_push_ms = now_ms;
        outcome
    }

    /// 触发定位实时预览脉冲（连续点击九宫格时原子替换，防旧位置残影堆积）。
    pub fn show_position_preview(
        &mut self,
        sample_combo: &str,
        preview_duration_ms: u64,
        force_if_disabled: bool,
        now_ms: u64,
    ) -> bool {
        if !force_if_disabled && !self.is_docked() && !self.settings.enabled {
            return false;
        }
        let effective = if sample_combo.trim().is_empty() {
            DEFAULT_PREVIEW_SAMPLE_COMBO
        } else {
            sample_combo.trim()
        };
        let tokens = split_combo_tokens(effective);
        if tokens.is_empty() {
            return false;
        }
        let duration = preview_duration_ms.clamp(MIN_PREVIEW_DURATION_MS, MAX_PREVIEW_DURATION_MS);

        let preview_item = KeycastItem {
            raw_key: effective.to_string(),
            tokens,
            repeat_count: 1,
            push_time_ms: now_ms,
            offset_x: 0.0,
            offset_y: 0.0,
            scale: 0.90,
            scale_vel: 0.055,
            opacity: 0.22,
            is_first_in_row: true,
            badge_scale: 0.0,
            badge_scale_vel: 0.0,
            badge_opacity: 0.0,
            badge_width_progress: 0.0,
        };
        self.rows.clear();
        self.rows.push(KeycastRow {
            items: vec![preview_item],
            last_active_time_ms: now_ms,
            custom_hold_ms: duration,
            is_preview: true,
            offset_y: 0.0,
            target_offset_y: 0.0,
            opacity: 1.0,
            is_exiting: false,
        });
        self.last_raw_key = effective.to_string();
        self.last_global_push_ms = now_ms;
        true
    }

    /// 帧率无关物理步进与超时渐隐回收（返回当前是否仍有活跃可见行）。
    pub fn tick(&mut self, now_ms: u64, dt_sec: f32) -> bool {
        let clamped_dt = dt_sec.clamp(MIN_ANIM_DT_SEC, MAX_ANIM_DT_SEC);
        let dt60 = clamped_dt * 60.0;
        let exp_factor = |rate60: f32| -> f32 { 1.0 - (1.0 - rate60).powf(dt60) };
        let default_hold = self
            .settings
            .display_duration_ms
            .clamp(MIN_DISPLAY_DURATION_MS, MAX_DISPLAY_DURATION_MS);
        let is_top_placement = !self.is_docked()
            && KeycastAnchor::parse_or_default(&self.settings.position).vertical_align()
                == KeycastVerticalAlign::Top;

        for row in &mut self.rows {
            let elapsed = now_ms.saturating_sub(row.last_active_time_ms);
            row.offset_y += (row.target_offset_y - row.offset_y) * exp_factor(0.28);

            for item in &mut row.items {
                if item.repeat_count > 1 {
                    item.badge_width_progress += (1.0 - item.badge_width_progress) * exp_factor(0.28);
                    if (1.0 - item.badge_width_progress).abs() < 0.005 {
                        item.badge_width_progress = 1.0;
                    }
                    let b_damping = 0.62_f32.powf(dt60);
                    let b_force = 0.40 * (1.0 - item.badge_scale) * dt60;
                    item.badge_scale_vel = (item.badge_scale_vel + b_force) * b_damping;
                    item.badge_scale += item.badge_scale_vel * dt60;
                    item.badge_opacity += (1.0 - item.badge_opacity) * exp_factor(0.35);
                    if item.badge_opacity > 0.99 {
                        item.badge_opacity = 1.0;
                    }
                }

                if (item.scale - 1.0).abs() > 0.005 || item.scale_vel.abs() > 0.005 {
                    let damping = 0.65_f32.powf(dt60);
                    let force = 0.36 * (1.0 - item.scale) * dt60;
                    item.scale_vel = (item.scale_vel + force) * damping;
                    item.scale += item.scale_vel * dt60;
                } else {
                    item.scale = 1.0;
                    item.scale_vel = 0.0;
                }

                if item.is_first_in_row {
                    item.offset_x += (0.0 - item.offset_x) * exp_factor(0.18);
                    if item.offset_x.abs() < 0.25 {
                        item.offset_x = 0.0;
                    }
                    item.opacity += (1.0 - item.opacity) * exp_factor(0.22);
                } else {
                    match self.settings.subsequent_key_anim.as_str() {
                        "slide" => {
                            item.offset_x += (0.0 - item.offset_x) * exp_factor(0.20);
                            if item.offset_x.abs() < 0.25 {
                                item.offset_x = 0.0;
                            }
                            item.opacity += (1.0 - item.opacity) * exp_factor(0.25);
                        }
                        "pop" => {
                            item.offset_y += (0.0 - item.offset_y) * exp_factor(0.32);
                            item.opacity += (1.0 - item.opacity) * exp_factor(0.42);
                        }
                        _ => {
                            item.opacity += (1.0 - item.opacity) * exp_factor(0.35);
                        }
                    }
                }
            }

            let row_hold = if row.custom_hold_ms > 0 {
                row.custom_hold_ms
                    .clamp(MIN_DISPLAY_DURATION_MS, MAX_DISPLAY_DURATION_MS)
            } else {
                default_hold
            };
            if elapsed > row_hold || row.is_exiting {
                let fade_speed = (if row.is_exiting { 0.08 } else { 0.045 }) * dt60;
                row.opacity = (row.opacity - fade_speed).max(0.0);
                if self.settings.exit_drift_anim {
                    if is_top_placement {
                        row.target_offset_y = (row.target_offset_y + 0.45 * dt60).min(6.0);
                    } else {
                        row.target_offset_y = (row.target_offset_y - 0.60 * dt60).max(-8.0);
                    }
                }
            }
        }

        self.rows
            .retain(|row| row.opacity > ROW_VISIBLE_OPACITY_THRESHOLD);
        !self.rows.is_empty()
    }
}

fn apply_first_entry_anim(item: &mut KeycastItem, anim: &str, docked: bool) {
    match anim {
        "slide" => {
            item.offset_x = if docked { 24.0 } else { 100.0 };
            item.opacity = 0.05;
        }
        "pop" => {
            item.offset_y = 3.0;
            item.scale = 0.58;
            item.scale_vel = 0.09;
            item.opacity = 0.10;
        }
        "fade" => {
            item.opacity = 0.10;
        }
        _ => {
            item.opacity = 1.0;
        }
    }
}

fn apply_subsequent_entry_anim(item: &mut KeycastItem, anim: &str) {
    match anim {
        "pop" => {
            item.offset_y = 3.0;
            item.scale = 0.58;
            item.scale_vel = 0.09;
            item.opacity = 0.10;
        }
        "slide" => {
            item.offset_x = 60.0;
            item.opacity = 0.08;
        }
        "fade" => {
            item.opacity = 0.10;
        }
        _ => {
            item.opacity = 1.0;
        }
    }
}

/// 生成默认定位预览时长常量便捷访问。
#[inline]
pub const fn default_preview_duration_ms() -> u64 {
    DEFAULT_PREVIEW_DURATION_MS
}

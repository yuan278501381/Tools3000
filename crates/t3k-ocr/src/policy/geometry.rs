//! 结果窗几何稳定与跨屏记忆策略 (`OcrResultGeometryPolicy`)、
//! `#555` 无痕浮层关闭/快捷贴图策略 (`TransientClosePolicy`) 与呈现策略 (`OcrPresentationPolicy`)（SSOT）。

use serde::{Deserialize, Serialize};
use t3k_config::ConfigStore;

use crate::policy::paragraph_merge::{
    LINE_BREAK_MODE_CONFIG_KEY, LINE_BREAK_MODE_PRESERVE, OcrLineBreakMode, OcrTextSource,
    format_ocr_text_for_clipboard,
};
use crate::types::{OcrResult, PixelRect};

// ── 1. OcrResultGeometryPolicy ───────────────────────────────────────────────

pub const KEY_REMEMBER_SIZE: &str = "/ocr/rememberResultWindowSize";
pub const KEY_SAVED_WIDTH_DIP: &str = "/ocr/resultWindowWidthDip";
pub const KEY_SAVED_HEIGHT_DIP: &str = "/ocr/resultWindowHeightDip";
pub const KEY_PLACEMENT_MODE: &str = "/ocr/resultWindowPlacementMode";
pub const KEY_SAVED_POS_VALID: &str = "/ocr/resultWindowPosValid";
pub const KEY_SAVED_POS_X_RATIO: &str = "/ocr/resultWindowPosXRatio";
pub const KEY_SAVED_POS_Y_RATIO: &str = "/ocr/resultWindowPosYRatio";
pub const KEY_SAVED_MONITOR: &str = "/ocr/resultWindowMonitor";

pub const MIN_SAVED_DIP_W: i32 = 420;
pub const MIN_SAVED_DIP_H: i32 = 300;
pub const MAX_SAVED_DIP_W: i32 = 2800;
pub const MAX_SAVED_DIP_H: i32 = 2000;
pub const SPLIT_MIN_COMFORTABLE_DIP_W: i32 = 680;
pub const RESIZE_PERSIST_DELTA_PX: i32 = 4;
pub const MOVE_PERSIST_DELTA_PX: i32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrResultPlacementMode {
    #[default]
    Remember,
    Center,
    NearAnchor,
}

impl OcrResultPlacementMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "center" => Self::Center,
            "near_anchor" => Self::NearAnchor,
            _ => Self::Remember,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Remember => "remember",
            Self::Center => "center",
            Self::NearAnchor => "near_anchor",
        }
    }
}

/// 用户拖放/调整窗口大小后的待落盘几何增量。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OcrGeometryDelta {
    pub has_size: bool,
    pub width_dip: i32,
    pub height_dip: i32,
    pub has_position: bool,
    pub pos_x_ratio: f64,
    pub pos_y_ratio: f64,
    pub monitor_device: String,
}

impl OcrGeometryDelta {
    #[inline]
    pub const fn is_empty(&self) -> bool {
        !self.has_size && !self.has_position
    }
}

/// 结果窗口首次弹出几何入参。
#[derive(Debug, Clone, Copy)]
pub struct InitialWindowRectInput {
    pub work_area: PixelRect,
    pub scale: f32,
    pub margin_px: i32,
    pub anchor_rect: Option<PixelRect>,
    pub remember_size: bool,
    pub saved_width_dip: i32,
    pub saved_height_dip: i32,
    pub adaptive_width_px: i32,
    pub adaptive_height_px: i32,
    pub dock_beside_anchor: bool,
    pub placement_mode: OcrResultPlacementMode,
    pub saved_pos_valid: bool,
    pub saved_pos_x_ratio: f64,
    pub saved_pos_y_ratio: f64,
}

pub struct OcrResultGeometryPolicy;

impl OcrResultGeometryPolicy {
    #[inline]
    pub const fn has_valid_saved_dip_size(width_dip: i32, height_dip: i32) -> bool {
        width_dip >= MIN_SAVED_DIP_W
            && height_dip >= MIN_SAVED_DIP_H
            && width_dip <= MAX_SAVED_DIP_W
            && height_dip <= MAX_SAVED_DIP_H
    }

    #[inline]
    pub const fn clamp_saved_dip_size(width_dip: i32, height_dip: i32) -> (i32, i32) {
        let w = if width_dip < MIN_SAVED_DIP_W {
            MIN_SAVED_DIP_W
        } else if width_dip > MAX_SAVED_DIP_W {
            MAX_SAVED_DIP_W
        } else {
            width_dip
        };
        let h = if height_dip < MIN_SAVED_DIP_H {
            MIN_SAVED_DIP_H
        } else if height_dip > MAX_SAVED_DIP_H {
            MAX_SAVED_DIP_H
        } else {
            height_dip
        };
        (w, h)
    }

    /// 完整首次弹出窗口矩形解析（支持 `Remember` / `Center` / `NearAnchor`）。
    pub fn resolve_initial_window_rect(input: &InitialWindowRectInput) -> PixelRect {
        let safe_scale = if input.scale > 0.25 { input.scale } else { 1.0 };
        let safe_margin = input.margin_px.max(0);
        let work_w = input.work_area.width.max(1);
        let work_h = input.work_area.height.max(1);
        let avail_w = (work_w - safe_margin * 2).max(1);
        let avail_h = (work_h - safe_margin * 2).max(1);

        let (mut w, mut h) = if input.remember_size
            && Self::has_valid_saved_dip_size(input.saved_width_dip, input.saved_height_dip)
        {
            (
                ((input.saved_width_dip as f32) * safe_scale).round() as i32,
                ((input.saved_height_dip as f32) * safe_scale).round() as i32,
            )
        } else {
            (input.adaptive_width_px, input.adaptive_height_px)
        };

        let min_w = avail_w.min(((MIN_SAVED_DIP_W as f32) * safe_scale).round() as i32);
        let min_h = avail_h.min(((MIN_SAVED_DIP_H as f32) * safe_scale).round() as i32);
        w = w.clamp(min_w.max(1), avail_w);
        h = h.clamp(min_h.max(1), avail_h);

        let min_x = input.work_area.left() + safe_margin;
        let max_x = min_x.max(input.work_area.right() - safe_margin - w);
        let min_y = input.work_area.top() + safe_margin;
        let max_y = min_y.max(input.work_area.bottom() - safe_margin - h);

        let mut x = (input.work_area.left() + (work_w - w) / 2).clamp(min_x, max_x);
        let mut y = (input.work_area.top() + (work_h - h) / 2).clamp(min_y, max_y);

        match input.placement_mode {
            OcrResultPlacementMode::Remember => {
                if input.saved_pos_valid
                    && input.saved_pos_x_ratio.is_finite()
                    && input.saved_pos_y_ratio.is_finite()
                {
                    let rx = input.saved_pos_x_ratio.clamp(0.0, 1.0);
                    let ry = input.saved_pos_y_ratio.clamp(0.0, 1.0);
                    let span_x = (max_x - min_x).max(0) as f64;
                    let span_y = (max_y - min_y).max(0) as f64;
                    x = (min_x + (span_x * rx).round() as i32).clamp(min_x, max_x);
                    y = (min_y + (span_y * ry).round() as i32).clamp(min_y, max_y);
                }
            }
            OcrResultPlacementMode::Center => {}
            OcrResultPlacementMode::NearAnchor => {
                if let Some(anchor) = input.anchor_rect
                    && !anchor.is_empty()
                {
                    if input.dock_beside_anchor {
                        let gap = (14.0 * safe_scale).round().max(1.0) as i32;
                        let right_space = input.work_area.right() - safe_margin - anchor.right();
                        let left_space = anchor.left() - min_x;
                        if right_space >= w + gap {
                            x = anchor.right() + gap;
                            y = anchor.top().clamp(min_y, max_y);
                        } else if left_space >= w + gap {
                            x = anchor.left() - gap - w;
                            y = anchor.top().clamp(min_y, max_y);
                        } else {
                            x = max_x;
                            y = (anchor.top() + gap).clamp(min_y, max_y);
                        }
                    } else {
                        let acx = ((anchor.left() as i64 + anchor.right() as i64) / 2) as i32;
                        let acy = ((anchor.top() as i64 + anchor.bottom() as i64) / 2) as i32;
                        x = (acx - w / 2).clamp(min_x, max_x);
                        y = (acy - h / 2).clamp(min_y, max_y);
                    }
                }
            }
        }
        PixelRect::new(x, y, w, h)
    }

    /// 窗内切换「原位 / 对照 / 文本」Tab 原地锁位：仅在切入「对照」且窗宽 `< 680 DIP` 时就地温和微扩。
    pub fn resolve_tab_switch_rect(
        current: PixelRect,
        work_area: PixelRect,
        scale: f32,
        margin_px: i32,
        is_split_target: bool,
    ) -> PixelRect {
        if current.is_empty() || !is_split_target {
            return current;
        }
        let safe_scale = if scale > 0.25 { scale } else { 1.0 };
        let safe_margin = margin_px.max(0);
        let avail_w = (work_area.width - safe_margin * 2).max(1);
        let min_split_w = avail_w.min(((SPLIT_MIN_COMFORTABLE_DIP_W as f32) * safe_scale).round() as i32);
        if current.width >= min_split_w {
            return current;
        }
        let min_x = work_area.left() + safe_margin;
        let max_x = min_x.max(work_area.right() - safe_margin - min_split_w);
        let new_x = current.x.clamp(min_x, max_x);
        PixelRect::new(new_x, current.y, min_split_w, current.height)
    }

    /// 仅当用户真实调整了窗口宽高（变化 `>= 4px`）时返回归一化 DIP。
    pub fn compute_user_resized_dip_size(
        prev_w: i32,
        prev_h: i32,
        cur_w: i32,
        cur_h: i32,
        scale: f32,
    ) -> Option<(i32, i32)> {
        if cur_w <= 0 || cur_h <= 0 || scale <= 0.25 {
            return None;
        }
        if (cur_w - prev_w).abs() < RESIZE_PERSIST_DELTA_PX
            && (cur_h - prev_h).abs() < RESIZE_PERSIST_DELTA_PX
        {
            return None;
        }
        Some(Self::clamp_saved_dip_size(
            ((cur_w as f32) / scale).round() as i32,
            ((cur_h as f32) / scale).round() as i32,
        ))
    }

    /// 仅当用户真实移动了窗口位置（变化 `>= 4px`）时返回工作区 `[0.0, 1.0]` 相对比例。
    pub fn compute_user_moved_position_ratio(
        prev_x: i32,
        prev_y: i32,
        cur_rect: PixelRect,
        work_area: PixelRect,
        margin_px: i32,
    ) -> Option<(f64, f64)> {
        if cur_rect.is_empty() {
            return None;
        }
        if (cur_rect.x - prev_x).abs() < MOVE_PERSIST_DELTA_PX
            && (cur_rect.y - prev_y).abs() < MOVE_PERSIST_DELTA_PX
        {
            return None;
        }
        let safe_margin = margin_px.max(0);
        let min_x = work_area.left() + safe_margin;
        let max_x = min_x.max(work_area.right() - safe_margin - cur_rect.width);
        let min_y = work_area.top() + safe_margin;
        let max_y = min_y.max(work_area.bottom() - safe_margin - cur_rect.height);
        let span_x = max_x - min_x;
        let span_y = max_y - min_y;
        let rx = if span_x > 0 {
            (((cur_rect.x - min_x) as f64) / (span_x as f64)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let ry = if span_y > 0 {
            (((cur_rect.y - min_y) as f64) / (span_y as f64)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        Some((rx, ry))
    }
}

// ── 2. TransientClosePolicy (#555 继承贴图双击/中键关闭策略) ────────────────────

pub const KEY_PIN_DOUBLE_CLICK_ACTION: &str = "/capture/pinDoubleClickAction";
pub const KEY_PIN_MIDDLE_CLICK_ACTION: &str = "/capture/pinMiddleClickAction";
pub const KEY_PIN_MIDDLE_CLICK_CLOSE: &str = "/capture/pinMiddleClickClose";
pub const KEY_SHORTCUT_PIN: &str = "/capture/shortcutPin";

pub const VK_MBUTTON_CODE: u16 = 0x04;
pub const VK_XBUTTON1_CODE: u16 = 0x05;
pub const VK_XBUTTON2_CODE: u16 = 0x06;
pub const VK_ESCAPE_CODE: u16 = 0x1B;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransientDoubleClickMode {
    #[default]
    Edit,
    Fold,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransientMiddleClickMode {
    #[default]
    ResetScale,
    Close,
    Fold,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransientCloseConfig {
    pub double_click_action: TransientDoubleClickMode,
    pub middle_click_action: TransientMiddleClickMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientDoubleClickOutcome {
    None,
    CopyOcrLine,
    CloseOverlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientMiddleClickOutcome {
    None,
    ResetZoom,
    CloseOverlay,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransientShortcutBinding {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u16,
    pub display_label: String,
}

impl TransientShortcutBinding {
    #[inline]
    pub const fn is_bound(&self) -> bool {
        self.vk != 0
    }

    #[inline]
    pub const fn is_mouse_button(&self) -> bool {
        matches!(self.vk, VK_MBUTTON_CODE | VK_XBUTTON1_CODE | VK_XBUTTON2_CODE)
    }

    #[inline]
    pub const fn matches_key(
        &self,
        key_vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
        win: bool,
    ) -> bool {
        self.vk != 0
            && !self.is_mouse_button()
            && self.vk == key_vk
            && self.ctrl == ctrl
            && self.shift == shift
            && self.alt == alt
            && self.win == win
    }

    #[inline]
    pub const fn matches_mouse_button(
        &self,
        button_vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
        win: bool,
    ) -> bool {
        self.is_mouse_button()
            && self.vk == button_vk
            && self.ctrl == ctrl
            && self.shift == shift
            && self.alt == alt
            && self.win == win
    }
}

pub struct TransientClosePolicy;

impl TransientClosePolicy {
    pub fn parse_pin_double_click_action(value: &str) -> TransientDoubleClickMode {
        match value.trim() {
            "close" => TransientDoubleClickMode::Close,
            "fold" => TransientDoubleClickMode::Fold,
            _ => TransientDoubleClickMode::Edit,
        }
    }

    pub fn parse_pin_middle_click_action(
        value: &str,
        legacy_middle_click_close: bool,
    ) -> TransientMiddleClickMode {
        if legacy_middle_click_close {
            return TransientMiddleClickMode::Close;
        }
        match value.trim() {
            "close" => TransientMiddleClickMode::Close,
            "fold" => TransientMiddleClickMode::Fold,
            _ => TransientMiddleClickMode::ResetScale,
        }
    }

    pub const fn resolve_double_click_outcome(
        cfg: &TransientCloseConfig,
        hit_bar_area: bool,
        hit_image_area: bool,
        is_showing_translation: bool,
        hit_ocr_line: bool,
    ) -> TransientDoubleClickOutcome {
        if hit_bar_area || !hit_image_area {
            return TransientDoubleClickOutcome::None;
        }
        if matches!(cfg.double_click_action, TransientDoubleClickMode::Close) {
            return TransientDoubleClickOutcome::CloseOverlay;
        }
        if !is_showing_translation && hit_ocr_line {
            return TransientDoubleClickOutcome::CopyOcrLine;
        }
        TransientDoubleClickOutcome::None
    }

    pub const fn resolve_middle_click_outcome(
        cfg: &TransientCloseConfig,
        hit_bar_area: bool,
    ) -> TransientMiddleClickOutcome {
        if hit_bar_area {
            return TransientMiddleClickOutcome::None;
        }
        if matches!(cfg.middle_click_action, TransientMiddleClickMode::Close) {
            TransientMiddleClickOutcome::CloseOverlay
        } else {
            TransientMiddleClickOutcome::ResetZoom
        }
    }

    /// 若贴图已设为「双击关闭」或「中键关闭」，右键单击不再误关浮层。
    pub const fn should_close_on_right_click(
        cfg: &TransientCloseConfig,
        hit_bar_area: bool,
    ) -> bool {
        if hit_bar_area {
            return false;
        }
        !matches!(cfg.double_click_action, TransientDoubleClickMode::Close)
            && !matches!(cfg.middle_click_action, TransientMiddleClickMode::Close)
    }

    #[allow(clippy::too_many_arguments)]
    pub const fn matches_promote_to_pin_key(
        binding: &TransientShortcutBinding,
        resolved_vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
        win: bool,
        is_auto_repeat: bool,
        can_promote_to_pin: bool,
    ) -> bool {
        if !can_promote_to_pin
            || is_auto_repeat
            || resolved_vk == 0
            || resolved_vk == VK_ESCAPE_CODE
        {
            return false;
        }
        binding.matches_key(resolved_vk, ctrl, shift, alt, win)
    }

    pub fn format_pin_button_label(base_label: &str, shortcut_display: &str) -> String {
        if shortcut_display.is_empty() || shortcut_display.chars().count() > 3 {
            base_label.to_string()
        } else {
            format!("{base_label}\u{00B7}{shortcut_display}")
        }
    }

    pub fn format_button_tooltip_with_shortcut(base_title: &str, shortcut_display: &str) -> String {
        if shortcut_display.is_empty() {
            base_title.to_string()
        } else {
            format!("{base_title} ({shortcut_display})")
        }
    }
}

// ── 3. OcrPresentationPolicy ─────────────────────────────────────────────────

pub const KEY_OCR_PRESENTATION: &str = "/ocr/capturePresentation";
pub const KEY_TRANSLATE_PRESENTATION: &str = "/translate/capturePresentation";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrCapturePresentation {
    #[default]
    Workbench,
    Ephemeral,
    Pin,
    SilentCopy,
}

impl OcrCapturePresentation {
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "ephemeral" => Self::Ephemeral,
            "pin" => Self::Pin,
            "silent_copy" => Self::SilentCopy,
            _ => Self::Workbench,
        }
    }

    pub fn is_valid_str(value: &str) -> bool {
        matches!(value, "workbench" | "ephemeral" | "pin" | "silent_copy")
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workbench => "workbench",
            Self::Ephemeral => "ephemeral",
            Self::Pin => "pin",
            Self::SilentCopy => "silent_copy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslateCapturePresentation {
    #[default]
    Ephemeral,
    Workbench,
    Pin,
}

impl TranslateCapturePresentation {
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "workbench" => Self::Workbench,
            "pin" => Self::Pin,
            _ => Self::Ephemeral,
        }
    }

    pub fn is_valid_str(value: &str) -> bool {
        matches!(value, "ephemeral" | "workbench" | "pin")
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ephemeral => "ephemeral",
            Self::Workbench => "workbench",
            Self::Pin => "pin",
        }
    }
}

pub struct OcrPresentationPolicy;

impl OcrPresentationPolicy {
    /// 结合新键 `/ocr/capturePresentation` 与历史键 `/ocr/showResultWindow` & `/ocr/pinLiveTextOnCapture` 解析 OCR 呈现模式。
    pub fn resolve_ocr_presentation(
        explicit_presentation: Option<&str>,
        legacy_show_result_window: Option<bool>,
        legacy_pin_live_text: Option<bool>,
    ) -> OcrCapturePresentation {
        if let Some(raw) = explicit_presentation
            && OcrCapturePresentation::is_valid_str(raw)
        {
            return OcrCapturePresentation::parse(raw);
        }
        if legacy_show_result_window == Some(false) {
            if legacy_pin_live_text == Some(true) {
                return OcrCapturePresentation::Pin;
            }
            return OcrCapturePresentation::SilentCopy;
        }
        OcrCapturePresentation::Workbench
    }

    pub fn resolve_translate_presentation(
        explicit_presentation: Option<&str>,
    ) -> TranslateCapturePresentation {
        if let Some(raw) = explicit_presentation
            && TranslateCapturePresentation::is_valid_str(raw)
        {
            return TranslateCapturePresentation::parse(raw);
        }
        TranslateCapturePresentation::Ephemeral
    }

    /// `SilentCopy` 模式下强制写入剪贴板，杜绝既不弹窗又不复制的黑洞。
    #[inline]
    pub const fn should_copy_ocr_result_to_clipboard(
        presentation: OcrCapturePresentation,
        configured_copy_result: bool,
    ) -> bool {
        matches!(presentation, OcrCapturePresentation::SilentCopy) || configured_copy_result
    }

    pub fn format_clipboard_text(
        raw_utf8: &str,
        mode: OcrLineBreakMode,
        source: OcrTextSource,
        layout_lines: Option<&[OcrResult]>,
    ) -> String {
        format_ocr_text_for_clipboard(raw_utf8, source, mode, layout_lines)
    }

    /// 从 `t3k_config::ConfigStore` 直接加载生效的 OCR 呈现模式（完整兼容历史键）。
    pub fn load_ocr_presentation_from_config(config: &ConfigStore) -> OcrCapturePresentation {
        let explicit = if config.has(KEY_OCR_PRESENTATION) {
            Some(config.get_or(KEY_OCR_PRESENTATION, "workbench".to_string()))
        } else {
            None
        };
        let legacy_show = if config.has("/ocr/showResultWindow") {
            Some(config.get_or("/ocr/showResultWindow", true))
        } else {
            None
        };
        let legacy_pin = if config.has("/ocr/pinLiveTextOnCapture") {
            Some(config.get_or("/ocr/pinLiveTextOnCapture", false))
        } else {
            None
        };
        Self::resolve_ocr_presentation(explicit.as_deref(), legacy_show, legacy_pin)
    }

    /// 从 `t3k_config::ConfigStore` 加载生效的截图翻译呈现模式。
    pub fn load_translate_presentation_from_config(
        config: &ConfigStore,
    ) -> TranslateCapturePresentation {
        let explicit = if config.has(KEY_TRANSLATE_PRESENTATION) {
            Some(config.get_or(KEY_TRANSLATE_PRESENTATION, "ephemeral".to_string()))
        } else {
            None
        };
        Self::resolve_translate_presentation(explicit.as_deref())
    }

    /// 从 `t3k_config::ConfigStore` 加载生效的 OCR 换行处理模式。
    pub fn load_line_break_mode_from_config(config: &ConfigStore) -> OcrLineBreakMode {
        let raw = config.get_or(
            LINE_BREAK_MODE_CONFIG_KEY,
            LINE_BREAK_MODE_PRESERVE.to_string(),
        );
        OcrLineBreakMode::parse(&raw)
    }

    /// 从 `t3k_config::ConfigStore` 加载 `#555` 继承自贴图偏好的无痕浮层关闭配置快照。
    pub fn load_transient_close_config_from_config(config: &ConfigStore) -> TransientCloseConfig {
        let dbl = config.get_or(KEY_PIN_DOUBLE_CLICK_ACTION, "edit".to_string());
        let mid = config.get_or(KEY_PIN_MIDDLE_CLICK_ACTION, "reset_scale".to_string());
        let legacy_mid_close = config.get_or(KEY_PIN_MIDDLE_CLICK_CLOSE, false);
        TransientCloseConfig {
            double_click_action: TransientClosePolicy::parse_pin_double_click_action(&dbl),
            middle_click_action: TransientClosePolicy::parse_pin_middle_click_action(
                &mid,
                legacy_mid_close,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_555_transient_close_policy_inherits_pin_gestures_without_right_click_misfire() {
        let default_cfg = TransientCloseConfig::default();
        assert!(TransientClosePolicy::should_close_on_right_click(
            &default_cfg,
            false
        ));
        assert!(!TransientClosePolicy::should_close_on_right_click(
            &default_cfg,
            true
        ));
        assert_eq!(
            TransientClosePolicy::resolve_double_click_outcome(
                &default_cfg,
                false,
                true,
                false,
                true
            ),
            TransientDoubleClickOutcome::CopyOcrLine
        );

        let dbl_close = TransientCloseConfig {
            double_click_action: TransientDoubleClickMode::Close,
            middle_click_action: TransientMiddleClickMode::ResetScale,
        };
        assert_eq!(
            TransientClosePolicy::resolve_double_click_outcome(&dbl_close, false, true, true, false),
            TransientDoubleClickOutcome::CloseOverlay
        );
        // 配置了双击关闭后，右键单击绝不误关浮层
        assert!(!TransientClosePolicy::should_close_on_right_click(
            &dbl_close, false
        ));

        let mid_close = TransientCloseConfig {
            double_click_action: TransientDoubleClickMode::Edit,
            middle_click_action: TransientClosePolicy::parse_pin_middle_click_action("reset_scale", true),
        };
        assert_eq!(
            TransientClosePolicy::resolve_middle_click_outcome(&mid_close, false),
            TransientMiddleClickOutcome::CloseOverlay
        );
        assert!(!TransientClosePolicy::should_close_on_right_click(
            &mid_close, false
        ));
    }

    #[test]
    fn geometry_tab_switch_locks_origin_and_expands_split_only_when_narrow() {
        let work = PixelRect::new(0, 0, 1920, 1040);
        let narrow = PixelRect::new(100, 120, 520, 480);
        // 切到文本或原位：完全原地不动
        assert_eq!(
            OcrResultGeometryPolicy::resolve_tab_switch_rect(narrow, work, 1.0, 12, false),
            narrow
        );
        // 切入对照双栏且窗宽 < 680 DIP：原地温和扩至 680 DIP，Y 与高度严格不变
        let split = OcrResultGeometryPolicy::resolve_tab_switch_rect(narrow, work, 1.0, 12, true);
        assert_eq!(split.x, 100);
        assert_eq!(split.y, 120);
        assert_eq!(split.width, SPLIT_MIN_COMFORTABLE_DIP_W);
        assert_eq!(split.height, 480);
    }

    #[test]
    fn presentation_policy_compat_and_silent_copy_guard() {
        assert_eq!(
            OcrPresentationPolicy::resolve_ocr_presentation(None, Some(false), Some(false)),
            OcrCapturePresentation::SilentCopy
        );
        assert_eq!(
            OcrPresentationPolicy::resolve_ocr_presentation(None, Some(false), Some(true)),
            OcrCapturePresentation::Pin
        );
        assert!(OcrPresentationPolicy::should_copy_ocr_result_to_clipboard(
            OcrCapturePresentation::SilentCopy,
            false
        ));

        // 结合 t3k-config ConfigStore 加载验证
        let store = ConfigStore::from_value(serde_json::json!({
            "ocr": {
                "capturePresentation": "ephemeral",
                "lineBreakMode": "smart_merge"
            },
            "translate": {
                "capturePresentation": "workbench"
            },
            "capture": {
                "pinDoubleClickAction": "close",
                "pinMiddleClickAction": "close"
            }
        }));
        assert_eq!(
            OcrPresentationPolicy::load_ocr_presentation_from_config(&store),
            OcrCapturePresentation::Ephemeral
        );
        assert_eq!(
            OcrPresentationPolicy::load_translate_presentation_from_config(&store),
            TranslateCapturePresentation::Workbench
        );
        assert_eq!(
            OcrPresentationPolicy::load_line_break_mode_from_config(&store),
            OcrLineBreakMode::SmartMerge
        );
        let close_cfg = OcrPresentationPolicy::load_transient_close_config_from_config(&store);
        assert_eq!(close_cfg.double_click_action, TransientDoubleClickMode::Close);
        assert_eq!(close_cfg.middle_click_action, TransientMiddleClickMode::Close);
    }
}

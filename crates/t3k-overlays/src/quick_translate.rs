//! 划词自动翻译门控 (`SelectionTranslatePolicy`)、三连空格触发 (`SelectionTranslateTrigger`)、
//! 轻量翻译浮窗 (`QuickTranslatePopup`) 与 5 道护栏静默原位替换 (`InPlaceTextReplacer`) 策略引擎。

use serde::{Deserialize, Serialize};
use t3k_graphics::RectI;

/// L2 文本选区探针三态结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSelectionProbeState {
    SupportedWithNonEmptySelection,
    SupportedButEmpty,
    #[default]
    Unavailable,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionTriggerKind {
    #[default]
    Drag,
    DoubleClick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionGateRejectReason {
    Allowed,
    NonClientArea,
    FileManagerNonEditSurface,
    NativeEditEmptySelection,
    TextPatternEmptySelection,
    DoubleClickWithoutIBeam,
    DragVerticalScrollbarOrList,
    DragExcessiveSpan,
    DragWithoutTextCue,
    ContextDrifted,
    InvalidGesture,
}

impl SelectionGateRejectReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::NonClientArea => "non_client_area",
            Self::FileManagerNonEditSurface => "file_manager_non_edit",
            Self::NativeEditEmptySelection => "native_edit_empty",
            Self::TextPatternEmptySelection => "text_pattern_empty",
            Self::DoubleClickWithoutIBeam => "double_click_without_ibeam",
            Self::DragVerticalScrollbarOrList => "drag_vertical_scrollbar",
            Self::DragExcessiveSpan => "drag_excessive_span",
            Self::DragWithoutTextCue => "drag_without_text_cue",
            Self::ContextDrifted => "context_drifted",
            Self::InvalidGesture => "invalid_gesture",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionContextSnapshot {
    pub foreground_hwnd_token: u64,
    pub title_hash: u64,
    pub focus_hwnd_token: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionGateDecision {
    pub allow: bool,
    pub reason: SelectionGateRejectReason,
}

#[derive(Debug, Clone, Default)]
pub struct SelectionGateInput {
    pub trigger_kind: SelectionTriggerKind,
    pub drag_dx: i32,
    pub drag_dy: i32,
    pub monitor_width_px: i32,
    pub monitor_height_px: i32,
    pub has_nc_hit_test: bool,
    pub nc_hit_test_code: i32,
    pub root_window_class: String,
    pub point_window_class: String,
    pub focus_control_class: String,
    pub is_native_edit_control: bool,
    pub native_edit_probe_succeeded: bool,
    pub native_edit_has_selection: bool,
    pub text_probe_state: TextSelectionProbeState,
    pub is_i_beam_cursor: bool,
    pub is_arrow_or_hand_cursor: bool,
    pub uia_control_type_id: i32,
    pub uia_hit_non_text_interactive_control: bool,
}

/// 划词自动翻译四层零剪贴板污染真实选区门控策略（100% 对齐 `SelectionTranslatePolicy.h`）。
pub struct SelectionTranslatePolicy;

impl SelectionTranslatePolicy {
    pub const CONFIRM_DELAY_MS: u32 = 110;
    pub const WIN32_PROBE_TIMEOUT_MS: u32 = 40;
    pub const UIA_PROBE_TIMEOUT_MS: u32 = 120;

    pub const VERTICAL_SCROLL_DRAG_MAX_DX_PX: i32 = 6;
    pub const VERTICAL_SCROLL_DRAG_MIN_DY_PX: i32 = 40;
    pub const EXCESSIVE_DRAG_SCREEN_PERCENT: i32 = 65;
    pub const MIN_MONITOR_EXTENT_PX: i32 = 640;

    pub const HT_TRANSPARENT: i32 = -1;
    pub const HT_CLIENT: i32 = 1;
    pub const HT_CAPTION: i32 = 2;
    pub const HT_VSCROLL: i32 = 7;

    pub const UIA_BUTTON: i32 = 50000;
    pub const UIA_CHECKBOX: i32 = 50002;
    pub const UIA_EDIT: i32 = 50004;
    pub const UIA_HYPERLINK: i32 = 50005;
    pub const UIA_IMAGE: i32 = 50006;
    pub const UIA_LIST_ITEM: i32 = 50007;
    pub const UIA_LIST: i32 = 50008;
    pub const UIA_MENU: i32 = 50009;
    pub const UIA_MENU_BAR: i32 = 50010;
    pub const UIA_MENU_ITEM: i32 = 50011;
    pub const UIA_RADIO_BUTTON: i32 = 50013;
    pub const UIA_SCROLL_BAR: i32 = 50014;
    pub const UIA_SLIDER: i32 = 50015;
    pub const UIA_STATUS_BAR: i32 = 50017;
    pub const UIA_TAB: i32 = 50018;
    pub const UIA_TAB_ITEM: i32 = 50019;
    pub const UIA_TEXT: i32 = 50020;
    pub const UIA_TOOL_BAR: i32 = 50021;
    pub const UIA_TREE: i32 = 50023;
    pub const UIA_TREE_ITEM: i32 = 50024;
    pub const UIA_THUMB: i32 = 50027;
    pub const UIA_DATA_GRID: i32 = 50028;
    pub const UIA_DATA_ITEM: i32 = 50029;
    pub const UIA_DOCUMENT: i32 = 50030;
    pub const UIA_SPLIT_BUTTON: i32 = 50031;
    pub const UIA_HEADER: i32 = 50034;
    pub const UIA_HEADER_ITEM: i32 = 50035;
    pub const UIA_TITLE_BAR: i32 = 50037;

    #[inline]
    pub const fn is_non_client_hit_test(hit_code: i32) -> bool {
        hit_code != Self::HT_CLIENT && hit_code != Self::HT_TRANSPARENT
    }

    pub fn is_native_edit_class_name(class_name: &str) -> bool {
        let low = class_name.to_ascii_lowercase();
        low == "edit" || low == "richedit" || low.contains("richedit")
    }

    pub fn is_classic_native_edit_class_name(class_name: &str) -> bool {
        Self::is_native_edit_class_name(class_name)
            && !class_name.eq_ignore_ascii_case("RichEditD2DPT")
    }

    pub fn is_file_manager_container_class(class_name: &str) -> bool {
        const CONTAINERS: &[&str] = &[
            "CabinetWClass",
            "ExploreWClass",
            "#32770",
            "Progman",
            "WorkerW",
            "dopus.lister",
            "TTOTAL_CMD",
        ];
        CONTAINERS
            .iter()
            .any(|c| class_name.eq_ignore_ascii_case(c))
    }

    pub fn is_file_list_control_class(class_name: &str) -> bool {
        const LISTS: &[&str] = &[
            "DirectUIHWND",
            "SysListView32",
            "SysTreeView32",
            "ShellTabWindowClass",
            "ItemsView",
            "SHELLDLL_DefView",
            "UIItemsView",
            "DUIViewWndClassName",
            "DUIListView",
            "FolderView",
        ];
        LISTS.iter().any(|c| class_name.eq_ignore_ascii_case(c))
    }

    #[inline]
    pub const fn is_text_semantic_control_type(control_type_id: i32) -> bool {
        matches!(
            control_type_id,
            Self::UIA_TEXT | Self::UIA_DOCUMENT | Self::UIA_EDIT
        )
    }

    #[inline]
    pub const fn is_non_text_interactive_control_type(control_type_id: i32) -> bool {
        matches!(
            control_type_id,
            Self::UIA_BUTTON
                | Self::UIA_CHECKBOX
                | Self::UIA_IMAGE
                | Self::UIA_LIST_ITEM
                | Self::UIA_LIST
                | Self::UIA_MENU
                | Self::UIA_MENU_BAR
                | Self::UIA_MENU_ITEM
                | Self::UIA_RADIO_BUTTON
                | Self::UIA_SCROLL_BAR
                | Self::UIA_SLIDER
                | Self::UIA_TAB
                | Self::UIA_TAB_ITEM
                | Self::UIA_TOOL_BAR
                | Self::UIA_TREE
                | Self::UIA_TREE_ITEM
                | Self::UIA_THUMB
                | Self::UIA_DATA_GRID
                | Self::UIA_DATA_ITEM
                | Self::UIA_SPLIT_BUTTON
                | Self::UIA_HEADER
                | Self::UIA_HEADER_ITEM
                | Self::UIA_TITLE_BAR
        )
    }

    /// 校验选区文本是否含真实可见字符（剔除空白、零宽字符与 `U+FFFC` 嵌入式对象占位符）。
    pub fn has_meaningful_selection_text(text: &str) -> bool {
        for ch in text.chars() {
            let cp = ch as u32;
            if cp <= 0x0020
                || matches!(cp, 0x007F | 0x00A0 | 0x1680 | 0x3000 | 0x2060 | 0xFEFF | 0xFFFC)
                || (0x2000..=0x200F).contains(&cp)
                || (0x2028..=0x202F).contains(&cp)
            {
                continue;
            }
            return true;
        }
        false
    }

    /// L4: FNV-1a 64-bit 标题哈希。
    pub fn hash_title(title: &str) -> u64 {
        let mut h: u64 = 14_695_981_039_346_656_037;
        for u in title.encode_utf16() {
            h ^= u as u64;
            h = h.wrapping_mul(1_099_511_628_211);
        }
        h
    }

    #[inline]
    pub const fn has_context_drifted(
        before: &SelectionContextSnapshot,
        after: &SelectionContextSnapshot,
    ) -> bool {
        before.foreground_hwnd_token == 0
            || after.foreground_hwnd_token == 0
            || before.foreground_hwnd_token != after.foreground_hwnd_token
            || before.title_hash != after.title_hash
    }

    #[inline]
    pub const fn is_vertical_scrollbar_like_drag(dx: i32, dy: i32) -> bool {
        dx.unsigned_abs() < (Self::VERTICAL_SCROLL_DRAG_MAX_DX_PX as u32)
            && dy.unsigned_abs() > (Self::VERTICAL_SCROLL_DRAG_MIN_DY_PX as u32)
    }

    #[inline]
    pub const fn is_excessive_span_drag(
        dx: i32,
        dy: i32,
        monitor_width_px: i32,
        monitor_height_px: i32,
    ) -> bool {
        let abs_dx = dx.unsigned_abs() as u64;
        let abs_dy = dy.unsigned_abs() as u64;
        let safe_w = if monitor_width_px >= Self::MIN_MONITOR_EXTENT_PX {
            monitor_width_px as u64
        } else {
            Self::MIN_MONITOR_EXTENT_PX as u64
        };
        let safe_h = if monitor_height_px >= Self::MIN_MONITOR_EXTENT_PX {
            monitor_height_px as u64
        } else {
            Self::MIN_MONITOR_EXTENT_PX as u64
        };
        let pct = Self::EXCESSIVE_DRAG_SCREEN_PERCENT as u64;
        abs_dx * 100 >= safe_w * pct || abs_dy * 100 >= safe_h * pct
    }

    /// 四层核心统一裁决引擎（L1 -> L2 -> L3）。
    pub fn evaluate(input: &SelectionGateInput) -> SelectionGateDecision {
        if input.has_nc_hit_test && Self::is_non_client_hit_test(input.nc_hit_test_code) {
            return SelectionGateDecision {
                allow: false,
                reason: SelectionGateRejectReason::NonClientArea,
            };
        }

        let is_edit = input.is_native_edit_control
            || Self::is_native_edit_class_name(&input.focus_control_class)
            || input.uia_control_type_id == Self::UIA_EDIT;
        let has_confirmed_sel = (input.native_edit_probe_succeeded && input.native_edit_has_selection)
            || input.text_probe_state == TextSelectionProbeState::SupportedWithNonEmptySelection;

        let in_file_manager = Self::is_file_manager_container_class(&input.root_window_class)
            || Self::is_file_list_control_class(&input.point_window_class)
            || Self::is_file_list_control_class(&input.focus_control_class);
        if in_file_manager {
            return if is_edit && has_confirmed_sel {
                SelectionGateDecision {
                    allow: true,
                    reason: SelectionGateRejectReason::Allowed,
                }
            } else {
                SelectionGateDecision {
                    allow: false,
                    reason: SelectionGateRejectReason::FileManagerNonEditSurface,
                }
            };
        }

        if input.is_native_edit_control && input.native_edit_probe_succeeded {
            return if has_confirmed_sel {
                SelectionGateDecision {
                    allow: true,
                    reason: SelectionGateRejectReason::Allowed,
                }
            } else {
                SelectionGateDecision {
                    allow: false,
                    reason: SelectionGateRejectReason::NativeEditEmptySelection,
                }
            };
        }

        match input.text_probe_state {
            TextSelectionProbeState::SupportedWithNonEmptySelection => {
                return SelectionGateDecision {
                    allow: true,
                    reason: SelectionGateRejectReason::Allowed,
                };
            }
            TextSelectionProbeState::SupportedButEmpty => {
                return SelectionGateDecision {
                    allow: false,
                    reason: SelectionGateRejectReason::TextPatternEmptySelection,
                };
            }
            TextSelectionProbeState::Unavailable => {}
        }

        if input.trigger_kind == SelectionTriggerKind::DoubleClick {
            return if input.is_i_beam_cursor && !input.uia_hit_non_text_interactive_control {
                SelectionGateDecision {
                    allow: true,
                    reason: SelectionGateRejectReason::Allowed,
                }
            } else {
                SelectionGateDecision {
                    allow: false,
                    reason: SelectionGateRejectReason::DoubleClickWithoutIBeam,
                }
            };
        }

        if Self::is_vertical_scrollbar_like_drag(input.drag_dx, input.drag_dy) {
            return SelectionGateDecision {
                allow: false,
                reason: SelectionGateRejectReason::DragVerticalScrollbarOrList,
            };
        }
        if Self::is_excessive_span_drag(
            input.drag_dx,
            input.drag_dy,
            input.monitor_width_px,
            input.monitor_height_px,
        ) {
            return SelectionGateDecision {
                allow: false,
                reason: SelectionGateRejectReason::DragExcessiveSpan,
            };
        }
        if !input.uia_hit_non_text_interactive_control
            && (input.is_i_beam_cursor
                || Self::is_text_semantic_control_type(input.uia_control_type_id))
        {
            SelectionGateDecision {
                allow: true,
                reason: SelectionGateRejectReason::Allowed,
            }
        } else {
            SelectionGateDecision {
                allow: false,
                reason: SelectionGateRejectReason::DragWithoutTextCue,
            }
        }
    }
}

// ── SelectionTranslateTrigger（划词浮标与三连空格检测器） ──────────────────────

pub const VK_SPACE_CODE: u32 = 0x20;

#[derive(Debug, Clone)]
pub struct SelectionTranslateTrigger {
    selection_icon_enabled: bool,
    triple_space_enabled: bool,
    blacklist_csv: String,
    space_times: [u64; 3],
    space_count: usize,
    space_currently_down: bool,
    last_triple_trigger_ms: u64,
}

impl Default for SelectionTranslateTrigger {
    fn default() -> Self {
        Self::new()
    }
}

impl SelectionTranslateTrigger {
    pub const ICON_SIZE_DIP: i32 = 28;
    pub const ICON_OFFSET_DIP: i32 = 12;
    pub const DRAG_THRESHOLD_PX: i32 = 14;
    pub const AUTO_HIDE_DELAY_MS: u32 = 2_800;
    pub const AUTO_HIDE_AFTER_LEAVE_MS: u32 = 1_400;
    pub const DEFAULT_TRIPLE_SPACE_MAX_SPAN_MS: u32 = 650;
    pub const TRIPLE_SPACE_DEBOUNCE_MS: u64 = 400;

    pub fn new() -> Self {
        Self {
            selection_icon_enabled: false,
            triple_space_enabled: false,
            blacklist_csv: String::new(),
            space_times: [0; 3],
            space_count: 0,
            space_currently_down: false,
            last_triple_trigger_ms: 0,
        }
    }

    pub fn configure(
        &mut self,
        selection_icon_enabled: bool,
        blacklist_csv: &str,
        triple_space_enabled: bool,
    ) {
        self.selection_icon_enabled = selection_icon_enabled;
        self.triple_space_enabled = triple_space_enabled;
        self.blacklist_csv = blacklist_csv.to_string();
        if !triple_space_enabled {
            self.space_count = 0;
            self.space_currently_down = false;
        }
    }

    pub fn is_selection_icon_enabled(&self) -> bool {
        self.selection_icon_enabled
    }

    pub fn is_triple_space_enabled(&self) -> bool {
        self.triple_space_enabled
    }

    pub fn is_process_blacklisted(process_exe_name: &str, blacklist_csv: &str) -> bool {
        fn norm_stem(raw: &str) -> (String, String) {
            let trimmed = raw.trim();
            let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
            let low = base.to_ascii_lowercase();
            let stem = low.strip_suffix(".exe").unwrap_or(&low).to_string();
            (low, stem)
        }
        let (proc_low, proc_stem) = norm_stem(process_exe_name);
        if proc_low.is_empty() || blacklist_csv.trim().is_empty() {
            return false;
        }
        for tok in blacklist_csv.split([',', ';', '\r', '\n']) {
            let (item_low, item_stem) = norm_stem(tok);
            if !item_low.is_empty() && (item_low == proc_low || item_stem == proc_stem) {
                return true;
            }
        }
        false
    }

    pub const fn is_triple_space_detected(timestamps_ms: [u64; 3], max_span_ms: u32) -> bool {
        if timestamps_ms[0] == 0 {
            return false;
        }
        if timestamps_ms[1] < timestamps_ms[0] || timestamps_ms[2] < timestamps_ms[1] {
            return false;
        }
        (timestamps_ms[2] - timestamps_ms[0]) <= max_span_ms as u64
    }

    /// 喂入键盘事件，返回 `true` 表示命中有效无修饰键三连空格。
    pub fn on_key_event(
        &mut self,
        vk_code: u32,
        is_key_down: bool,
        has_modifier: bool,
        now_ms: u64,
    ) -> bool {
        if !self.triple_space_enabled {
            return false;
        }
        if !is_key_down {
            if vk_code == VK_SPACE_CODE {
                self.space_currently_down = false;
            }
            return false;
        }
        if has_modifier || vk_code != VK_SPACE_CODE {
            self.space_count = 0;
            self.space_currently_down = false;
            return false;
        }
        if self.space_currently_down {
            return false;
        }
        self.space_currently_down = true;

        if self.last_triple_trigger_ms > 0
            && now_ms.saturating_sub(self.last_triple_trigger_ms) < Self::TRIPLE_SPACE_DEBOUNCE_MS
        {
            self.space_count = 0;
            return false;
        }
        if self.space_count < 3 {
            self.space_times[self.space_count] = now_ms;
            self.space_count += 1;
        } else {
            self.space_times[0] = self.space_times[1];
            self.space_times[1] = self.space_times[2];
            self.space_times[2] = now_ms;
        }
        if self.space_count == 3
            && Self::is_triple_space_detected(
                self.space_times,
                Self::DEFAULT_TRIPLE_SPACE_MAX_SPAN_MS,
            )
        {
            self.space_count = 0;
            self.last_triple_trigger_ms = now_ms;
            return true;
        }
        false
    }
}

// ── QuickTranslatePopup（轻量原生翻译浮窗策略与布局） ─────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickTranslatePopupState {
    #[default]
    Hidden,
    Loading,
    Ready,
    Error,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickTranslateHitButton {
    #[default]
    None,
    Pin,
    Close,
    Copy,
    Retry,
    SourceLang,
    SwapLang,
    TargetLang,
    ProviderBadge,
    Speak,
    ToggleVocab,
    OpenFullWindow,
    ReplaceText,
}

/// 划词翻译 10 语种单一事实源目录项（1:1 对齐 `main:QuickTranslatePopupWindow.cpp:74-85`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupportedTranslateLang {
    pub code: &'static str,
    pub zh_short: &'static str,
    pub zh_menu: &'static str,
    pub en_short: &'static str,
    pub en_menu: &'static str,
}

pub const SUPPORTED_TRANSLATE_LANGUAGES: [SupportedTranslateLang; 10] = [
    SupportedTranslateLang { code: "zh-CN", zh_short: "简中", zh_menu: "简体中文", en_short: "ZH-CN", en_menu: "Chinese (Simplified)" },
    SupportedTranslateLang { code: "zh-TW", zh_short: "繁中", zh_menu: "繁體中文", en_short: "ZH-TW", en_menu: "Chinese (Traditional)" },
    SupportedTranslateLang { code: "en", zh_short: "英语", zh_menu: "英语 (English)", en_short: "EN", en_menu: "English" },
    SupportedTranslateLang { code: "ja", zh_short: "日语", zh_menu: "日语 (日本語)", en_short: "JA", en_menu: "Japanese (日本語)" },
    SupportedTranslateLang { code: "ko", zh_short: "韩语", zh_menu: "韩语 (한국어)", en_short: "KO", en_menu: "Korean (한국어)" },
    SupportedTranslateLang { code: "fr", zh_short: "法语", zh_menu: "法语 (Français)", en_short: "FR", en_menu: "French (Français)" },
    SupportedTranslateLang { code: "de", zh_short: "德语", zh_menu: "德语 (Deutsch)", en_short: "DE", en_menu: "German (Deutsch)" },
    SupportedTranslateLang { code: "es", zh_short: "西语", zh_menu: "西班牙语 (Español)", en_short: "ES", en_menu: "Spanish (Español)" },
    SupportedTranslateLang { code: "ru", zh_short: "俄语", zh_menu: "俄语 (Русский)", en_short: "RU", en_menu: "Russian (Русский)" },
    SupportedTranslateLang { code: "pt-BR", zh_short: "葡语", zh_menu: "葡萄牙语 (Português)", en_short: "PT", en_menu: "Portuguese (Português)" },
];

pub const ZH_CONVERT_TARGET_AUTO: &str = "zh-convert:auto";
pub const ZH_CONVERT_TARGET_TRAD: &str = "zh-convert:trad";
pub const ZH_CONVERT_TARGET_SIMP: &str = "zh-convert:simp";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguagePair {
    pub source_lang: String,
    pub target_lang: String,
}

pub struct QuickTranslatePopup;

impl QuickTranslatePopup {
    pub const CURSOR_OFFSET_PX: i32 = 16;
    pub const WORK_AREA_MARGIN_PX: i32 = 12;

    /// 清理首尾空白、归一化 `\r\n` -> `\n` 并按字符安全截断（绝不劈裂 UTF-8 字符）。
    pub fn sanitize_and_trim_input(raw: &str, max_code_points: usize) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let mut normalized = String::with_capacity(trimmed.len());
        let mut chars = trimmed.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                normalized.push('\n');
            } else {
                normalized.push(ch);
            }
        }
        if max_code_points == 0 {
            return normalized;
        }
        normalized.chars().take(max_code_points).collect()
    }

    /// 光标附近多屏工作区安全定位（自动翻转避开任务栏与屏幕边缘，原生支持负坐标副屏）。
    pub fn compute_popup_placement(
        anchor_pt: (i32, i32),
        popup_w: i32,
        popup_h: i32,
        work_area: RectI,
    ) -> RectI {
        let w = popup_w.max(1);
        let h = popup_h.max(1);
        let margin = Self::WORK_AREA_MARGIN_PX;
        let offset = Self::CURSOR_OFFSET_PX;

        let mut x = anchor_pt.0 + offset;
        if x + w > work_area.right - margin {
            x = anchor_pt.0 - offset - w;
        }
        let mut y = anchor_pt.1 + offset;
        if y + h > work_area.bottom - margin {
            y = anchor_pt.1 - offset - h;
        }

        let min_x = work_area.left + margin;
        let max_x = (work_area.right - margin - w).max(min_x);
        let min_y = work_area.top + margin;
        let max_y = (work_area.bottom - margin - h).max(min_y);
        RectI::from_xywh(x.clamp(min_x, max_x), y.clamp(min_y, max_y), w, h)
    }

    pub fn format_direction_badge(detected_lang: &str, target_lang: &str) -> String {
        fn short(code: &str) -> String {
            let trimmed = code.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                return "AUTO".to_string();
            }
            if trimmed.eq_ignore_ascii_case("zh-CN") {
                return "ZH".to_string();
            }
            if trimmed.eq_ignore_ascii_case("zh-TW") {
                return "ZH-TW".to_string();
            }
            if trimmed.eq_ignore_ascii_case("pt-BR") {
                return "PT".to_string();
            }
            trimmed
                .split('-')
                .next()
                .unwrap_or(trimmed)
                .to_ascii_uppercase()
        }
        format!("{} -> {}", short(detected_lang), short(target_lang))
    }

    pub fn next_quick_target_language(current_override: &str) -> &'static str {
        match current_override.trim() {
            "" | "auto" => "zh-CN",
            "zh-CN" => "en",
            "en" => "ja",
            _ => "",
        }
    }

    #[inline]
    pub const fn is_actionable_button(btn: QuickTranslateHitButton) -> bool {
        !matches!(
            btn,
            QuickTranslateHitButton::None | QuickTranslateHitButton::ProviderBadge
        )
    }

    pub fn is_zh_convert_target_code(code: &str) -> bool {
        matches!(
            code.trim(),
            ZH_CONVERT_TARGET_AUTO | ZH_CONVERT_TARGET_TRAD | ZH_CONVERT_TARGET_SIMP
        )
    }

    pub fn find_supported_language(code: &str) -> Option<&'static SupportedTranslateLang> {
        let trimmed = code.trim();
        SUPPORTED_TRANSLATE_LANGUAGES.iter().find(|entry| {
            entry.code.eq_ignore_ascii_case(trimmed)
                || (trimmed.eq_ignore_ascii_case("zh") && entry.code == "zh-CN")
                || (trimmed.eq_ignore_ascii_case("pt") && entry.code == "pt-BR")
        })
    }
}

// ── InPlaceTextReplacer（5 道护栏无弹窗静默原位替换纯策略） ───────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FocusFingerprint {
    pub foreground_hwnd_token: u64,
    pub focus_control_hwnd_token: u64,
    pub gui_thread_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InPlaceReplaceOutcome {
    PasteInPlace,
    FallbackPopup,
    FallbackClipboardToast,
    AbortEmpty,
}

pub struct InPlaceTextReplacer;

impl InPlaceTextReplacer {
    pub const IM_PASTE_HOLD_MS: u32 = 1_000;
    pub const NORMAL_PASTE_HOLD_MS: u32 = 200;

    /// 护栏 1 延迟策略：IM 客户端（微信/企微/QQ/钉钉/飞书）需保持剪贴板 1000ms，普通进程 200ms。
    pub fn paste_hold_ms_for_process(exe_file_name: &str) -> u32 {
        let base = exe_file_name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(exe_file_name)
            .trim()
            .to_ascii_lowercase();
        const SLOW_IM_APPS: &[&str] = &[
            "wechat.exe",
            "weixin.exe",
            "wxwork.exe",
            "qq.exe",
            "tim.exe",
            "dingtalk.exe",
            "feishu.exe",
            "lark.exe",
        ];
        if SLOW_IM_APPS.iter().any(|p| base == *p) {
            Self::IM_PASTE_HOLD_MS
        } else {
            Self::NORMAL_PASTE_HOLD_MS
        }
    }

    /// 护栏 2：严格比对翻译前后前景窗口与焦点控件指纹（防失焦误贴）。
    #[inline]
    pub const fn verify_focus_fingerprint(
        before: &FocusFingerprint,
        after: &FocusFingerprint,
    ) -> bool {
        if before.foreground_hwnd_token == 0 || after.foreground_hwnd_token == 0 {
            return false;
        }
        if before.foreground_hwnd_token != after.foreground_hwnd_token {
            return false;
        }
        if before.focus_control_hwnd_token != 0
            && after.focus_control_hwnd_token != 0
            && before.focus_control_hwnd_token != after.focus_control_hwnd_token
        {
            return false;
        }
        true
    }

    /// 护栏 2+3 联合决策：只读或失焦绝不发送 Ctrl+V，按配置优雅降级浮窗或剪贴板轻提示。
    #[inline]
    pub const fn decide_replace_outcome(
        has_transformed_text: bool,
        confirmed_read_only: bool,
        focus_still_matches: bool,
        fallback_popup_on_read_only: bool,
    ) -> InPlaceReplaceOutcome {
        if !has_transformed_text {
            return InPlaceReplaceOutcome::AbortEmpty;
        }
        if confirmed_read_only {
            return if fallback_popup_on_read_only {
                InPlaceReplaceOutcome::FallbackPopup
            } else {
                InPlaceReplaceOutcome::FallbackClipboardToast
            };
        }
        if !focus_still_matches {
            return InPlaceReplaceOutcome::FallbackClipboardToast;
        }
        InPlaceReplaceOutcome::PasteInPlace
    }

    #[inline]
    pub const fn is_likely_read_only_control_type(control_type_id: i32) -> bool {
        matches!(
            control_type_id,
            SelectionTranslatePolicy::UIA_TEXT
                | SelectionTranslatePolicy::UIA_HYPERLINK
                | SelectionTranslatePolicy::UIA_IMAGE
                | SelectionTranslatePolicy::UIA_BUTTON
                | SelectionTranslatePolicy::UIA_LIST_ITEM
                | SelectionTranslatePolicy::UIA_TREE_ITEM
                | SelectionTranslatePolicy::UIA_MENU_ITEM
                | SelectionTranslatePolicy::UIA_TAB_ITEM
                | SelectionTranslatePolicy::UIA_HEADER_ITEM
                | SelectionTranslatePolicy::UIA_STATUS_BAR
        )
    }

    /// 粘贴前复核选区内容是否仍然匹配（归一化 `\r\n` 与首尾空白）。
    pub fn selection_still_matches(expected_utf8: &str, recaptured_utf8: &str) -> bool {
        let a = QuickTranslatePopup::sanitize_and_trim_input(expected_utf8, 0);
        let b = QuickTranslatePopup::sanitize_and_trim_input(recaptured_utf8, 0);
        !a.is_empty() && a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_policy_blocks_file_manager_and_allows_edit_with_selection() {
        let mut input = SelectionGateInput {
            root_window_class: "CabinetWClass".into(),
            point_window_class: "DirectUIHWND".into(),
            trigger_kind: SelectionTriggerKind::DoubleClick,
            is_i_beam_cursor: false,
            ..Default::default()
        };
        let r1 = SelectionTranslatePolicy::evaluate(&input);
        assert!(!r1.allow);
        assert_eq!(r1.reason, SelectionGateRejectReason::FileManagerNonEditSurface);

        // 重命名 Edit 且有确认非空选区 -> 放行
        input.focus_control_class = "Edit".into();
        input.is_native_edit_control = true;
        input.native_edit_probe_succeeded = true;
        input.native_edit_has_selection = true;
        assert!(SelectionTranslatePolicy::evaluate(&input).allow);

        // 仅含 U+FFFC 图片占位符与零宽字符 -> 非有效文本
        assert!(!SelectionTranslatePolicy::has_meaningful_selection_text(" \u{200B}\u{FFFC}\t "));
        assert!(SelectionTranslatePolicy::has_meaningful_selection_text("Hello"));
    }

    #[test]
    fn triple_space_trigger_and_in_place_guardrails() {
        let mut trig = SelectionTranslateTrigger::new();
        trig.configure(true, "LeagueClient.exe, Code", true);
        assert!(SelectionTranslateTrigger::is_process_blacklisted(
            r"C:\Tools\code.exe",
            "LeagueClient.exe, Code"
        ));
        assert!(!trig.on_key_event(VK_SPACE_CODE, true, false, 100));
        assert!(!trig.on_key_event(VK_SPACE_CODE, true, false, 120)); // auto-repeat ignored
        assert!(!trig.on_key_event(VK_SPACE_CODE, false, false, 140));
        assert!(!trig.on_key_event(VK_SPACE_CODE, true, false, 260));
        assert!(!trig.on_key_event(VK_SPACE_CODE, false, false, 300));
        assert!(trig.on_key_event(VK_SPACE_CODE, true, false, 450));

        assert_eq!(
            InPlaceTextReplacer::paste_hold_ms_for_process(r"C:\WeChat\WeChat.exe"),
            1_000
        );
        assert_eq!(
            InPlaceTextReplacer::decide_replace_outcome(true, true, true, true),
            InPlaceReplaceOutcome::FallbackPopup
        );
        assert_eq!(
            InPlaceTextReplacer::decide_replace_outcome(true, false, false, true),
            InPlaceReplaceOutcome::FallbackClipboardToast
        );
    }
}

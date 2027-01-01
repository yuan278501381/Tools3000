//! 托盘左键单击策略、35ms Tooltip 气泡消散护栏与孪生点击防抖状态机。

use serde::{Deserialize, Serialize};

use crate::constants::{
    DEFAULT_LEFT_CLICK_ACTION, DEFAULT_LEFT_CLICK_FEATURE, LEFT_CLICK_FEATURE_DEBOUNCE_MS,
    LEFT_CLICK_OPEN_DEBOUNCE_MS, LEFT_CLICK_TWIN_DEDUP_MS, NIN_KEYSELECT, NIN_SELECT,
    RIGHT_CLICK_TWIN_DEDUP_MS, SYNTHETIC_DBLCLICK_MAX_SYS_MS, SYNTHETIC_DBLCLICK_MIN_GAP_MS,
    SYNTHETIC_DBLCLICK_MIN_SYS_MS, TRAY_TOOLTIP_CLEAR_DELAY_MS, WM_CONTEXTMENU_MSG,
    WM_LBUTTONDBLCLK_MSG, WM_LBUTTONUP_MSG, WM_MBUTTONUP_MSG, WM_MOUSEMOVE_MSG, WM_RBUTTONUP_MSG,
};
use crate::placement::ScreenPoint;

/// 托盘原生右键菜单项枚举 ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum TrayMenuId {
    OpenSettings = 1001,
    Screenshot = 1002,
    Recording = 1003,
    PauseGesture = 1004,
    Search = 1005,
    RestartElevated = 1006,
    Clipboard = 1007,
    Exit = 1099,
}

/// 托盘左键单击行为枚举（与 `TrayClickPolicy.h` 单一事实源 1:1 对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayLeftClickAction {
    #[default]
    DoubleClick,
    OpenSettings,
    OpenMenu,
    TriggerFeature,
}

impl TrayLeftClickAction {
    pub fn parse_or_default(raw: &str) -> Self {
        match raw.trim() {
            "open_settings" => Self::OpenSettings,
            "open_menu" => Self::OpenMenu,
            "trigger_feature" => Self::TriggerFeature,
            "double_click" => Self::DoubleClick,
            _ => Self::DoubleClick,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DoubleClick => DEFAULT_LEFT_CLICK_ACTION,
            Self::OpenSettings => "open_settings",
            Self::OpenMenu => "open_menu",
            Self::TriggerFeature => "trigger_feature",
        }
    }
}

/// 托盘左键「单击触发功能」有序注册表（8 项，与 `TrayClickPolicy.h` 1:1 对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayLeftClickFeature {
    #[default]
    Screenshot,
    Recording,
    Ocr,
    PinPaste,
    Clipboard,
    Search,
    Translate,
    PauseGesture,
}

impl TrayLeftClickFeature {
    pub const ALL: [Self; 8] = [
        Self::Screenshot,
        Self::Recording,
        Self::Ocr,
        Self::PinPaste,
        Self::Clipboard,
        Self::Search,
        Self::Translate,
        Self::PauseGesture,
    ];

    pub fn parse_or_default(raw: &str) -> Self {
        match raw.trim() {
            "screenshot" => Self::Screenshot,
            "recording" => Self::Recording,
            "ocr" => Self::Ocr,
            "pin_paste" => Self::PinPaste,
            "clipboard" => Self::Clipboard,
            "search" => Self::Search,
            "translate" => Self::Translate,
            "pause_gesture" => Self::PauseGesture,
            _ => Self::Screenshot,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Screenshot => DEFAULT_LEFT_CLICK_FEATURE,
            Self::Recording => "recording",
            Self::Ocr => "ocr",
            Self::PinPaste => "pin_paste",
            Self::Clipboard => "clipboard",
            Self::Search => "search",
            Self::Translate => "translate",
            Self::PauseGesture => "pause_gesture",
        }
    }

    /// 判定该功能在托盘左键单击触发前是否需要预留 `35ms` 清除系统托盘 Tooltip 气泡，
    /// 彻底杜绝黑色悬浮提示框被冻结进截图 / 录屏 / OCR 桌面底图。
    #[inline]
    pub const fn needs_tooltip_clear_delay(self) -> bool {
        matches!(self, Self::Screenshot | Self::Recording | Self::Ocr)
    }

    /// 计算该功能触发前应让出的 Tooltip 消散延时（毫秒）：截图/录屏/OCR 为 `35ms`，其余为 `0ms`。
    #[inline]
    pub const fn tooltip_clear_delay_ms(self) -> u32 {
        if self.needs_tooltip_clear_delay() {
            TRAY_TOOLTIP_CLEAR_DELAY_MS
        } else {
            0
        }
    }
}

/// 便捷字符串版判定：与原 C++ `trayFeatureNeedsTooltipClearDelay` 同构。
pub fn tray_feature_needs_tooltip_clear_delay(feature: &str) -> bool {
    matches!(feature.trim(), "screenshot" | "recording" | "ocr")
}

/// 托盘快捷功能派发计划（显式暴露 35ms Tooltip 清除延迟策略，便于宿主异步调度与离线单测验证）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickFeatureDispatchPlan {
    pub feature: TrayLeftClickFeature,
    pub delay_ms: u32,
    pub dismiss_tooltip_before_capture: bool,
}

impl QuickFeatureDispatchPlan {
    pub const fn for_feature(feature: TrayLeftClickFeature) -> Self {
        let needs_delay = feature.needs_tooltip_clear_delay();
        Self {
            feature,
            delay_ms: if needs_delay {
                TRAY_TOOLTIP_CLEAR_DELAY_MS
            } else {
                0
            },
            dismiss_tooltip_before_capture: needs_delay,
        }
    }
}

/// 托盘图标消息裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayClickOutcome {
    None,
    RefreshTheme,
    OpenContextMenu {
        requested_pt: Option<ScreenPoint>,
    },
    OpenSettings,
    HideTrayCardOnly,
    TriggerQuickFeature(QuickFeatureDispatchPlan),
}

/// 托盘图标点击消息去重与交互状态机（零 Win32 副作用，支持确定性离线单测）。
#[derive(Debug, Clone, Default)]
pub struct TrayClickDispatcher {
    last_right_click_msg: u32,
    last_right_click_tick: u64,
    last_left_click_msg: u32,
    last_left_click_tick: u64,
    last_left_click_action_tick: u64,
    last_theme_refresh_tick: u64,
}

impl TrayClickDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset_right_click_dedup(&mut self) {
        self.last_right_click_msg = 0;
        self.last_right_click_tick = 0;
    }

    /// 处理单条 `WM_TRAYICON` 回调子消息，输出标准化交互裁决。
    pub fn handle_tray_callback(
        &mut self,
        sub_msg: u32,
        wparam_coords: Option<ScreenPoint>,
        now_ms: u64,
        left_action: TrayLeftClickAction,
        left_feature: TrayLeftClickFeature,
        system_double_click_ms: u32,
    ) -> TrayClickOutcome {
        match sub_msg {
            WM_MOUSEMOVE_MSG => {
                if now_ms.saturating_sub(self.last_theme_refresh_tick) >= 2000 {
                    self.last_theme_refresh_tick = now_ms;
                    return TrayClickOutcome::RefreshTheme;
                }
                TrayClickOutcome::None
            }
            WM_CONTEXTMENU_MSG => {
                if self.last_right_click_msg == WM_RBUTTONUP_MSG
                    && now_ms.saturating_sub(self.last_right_click_tick)
                        <= RIGHT_CLICK_TWIN_DEDUP_MS
                {
                    self.last_right_click_tick = now_ms;
                    return TrayClickOutcome::None;
                }
                self.last_right_click_msg = WM_CONTEXTMENU_MSG;
                self.last_right_click_tick = now_ms;
                TrayClickOutcome::OpenContextMenu {
                    requested_pt: wparam_coords,
                }
            }
            WM_RBUTTONUP_MSG => {
                if self.last_right_click_msg == WM_CONTEXTMENU_MSG
                    && now_ms.saturating_sub(self.last_right_click_tick)
                        <= RIGHT_CLICK_TWIN_DEDUP_MS
                {
                    self.last_right_click_tick = now_ms;
                    return TrayClickOutcome::None;
                }
                self.last_right_click_msg = WM_RBUTTONUP_MSG;
                self.last_right_click_tick = now_ms;
                TrayClickOutcome::OpenContextMenu { requested_pt: None }
            }
            NIN_SELECT | WM_LBUTTONUP_MSG => {
                self.reset_right_click_dedup();
                let is_twin_left = self.last_left_click_msg != 0
                    && self.last_left_click_msg != sub_msg
                    && now_ms.saturating_sub(self.last_left_click_tick) <= LEFT_CLICK_TWIN_DEDUP_MS;
                if is_twin_left {
                    return TrayClickOutcome::None;
                }

                match left_action {
                    TrayLeftClickAction::OpenSettings => {
                        if now_ms.saturating_sub(self.last_left_click_action_tick)
                            <= LEFT_CLICK_OPEN_DEBOUNCE_MS
                        {
                            return TrayClickOutcome::None;
                        }
                        self.last_left_click_msg = sub_msg;
                        self.last_left_click_tick = now_ms;
                        self.last_left_click_action_tick = now_ms;
                        TrayClickOutcome::OpenSettings
                    }
                    TrayLeftClickAction::OpenMenu => {
                        if now_ms.saturating_sub(self.last_left_click_action_tick)
                            <= LEFT_CLICK_OPEN_DEBOUNCE_MS
                        {
                            return TrayClickOutcome::None;
                        }
                        self.last_left_click_msg = sub_msg;
                        self.last_left_click_tick = now_ms;
                        self.last_left_click_action_tick = now_ms;
                        let pt = if sub_msg == NIN_SELECT {
                            wparam_coords
                        } else {
                            None
                        };
                        TrayClickOutcome::OpenContextMenu { requested_pt: pt }
                    }
                    TrayLeftClickAction::TriggerFeature => {
                        if now_ms.saturating_sub(self.last_left_click_action_tick)
                            <= LEFT_CLICK_FEATURE_DEBOUNCE_MS
                        {
                            return TrayClickOutcome::None;
                        }
                        self.last_left_click_msg = sub_msg;
                        self.last_left_click_tick = now_ms;
                        self.last_left_click_action_tick = now_ms;
                        TrayClickOutcome::TriggerQuickFeature(QuickFeatureDispatchPlan::for_feature(
                            left_feature,
                        ))
                    }
                    TrayLeftClickAction::DoubleClick => {
                        let max_dbl_gap = u64::from(system_double_click_ms.clamp(
                            SYNTHETIC_DBLCLICK_MIN_SYS_MS,
                            SYNTHETIC_DBLCLICK_MAX_SYS_MS,
                        ));
                        let gap = if self.last_left_click_tick > 0
                            && now_ms >= self.last_left_click_tick
                        {
                            now_ms - self.last_left_click_tick
                        } else {
                            0
                        };
                        if self.last_left_click_msg == sub_msg
                            && gap >= SYNTHETIC_DBLCLICK_MIN_GAP_MS
                            && gap <= max_dbl_gap
                        {
                            self.last_left_click_msg = 0;
                            self.last_left_click_tick = 0;
                            self.last_left_click_action_tick = now_ms;
                            return TrayClickOutcome::OpenSettings;
                        }
                        self.last_left_click_msg = sub_msg;
                        self.last_left_click_tick = now_ms;
                        TrayClickOutcome::HideTrayCardOnly
                    }
                }
            }
            NIN_KEYSELECT | WM_LBUTTONDBLCLK_MSG => {
                self.reset_right_click_dedup();
                self.last_left_click_msg = 0;
                self.last_left_click_tick = 0;
                self.last_left_click_action_tick = now_ms;
                // 左键单击绑定「触发功能」时忽略紧随的双击消息，防止误弹设置页打断刚进入的截图/录屏
                if sub_msg == WM_LBUTTONDBLCLK_MSG
                    && left_action == TrayLeftClickAction::TriggerFeature
                {
                    return TrayClickOutcome::None;
                }
                TrayClickOutcome::OpenSettings
            }
            WM_MBUTTONUP_MSG => TrayClickOutcome::OpenSettings,
            _ => TrayClickOutcome::None,
        }
    }
}

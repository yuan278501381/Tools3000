//! 手势动作抽象、内置命令静态注册表与多态动作执行契约。
//!
//! 严格对照原 C++ `src/gesture/GestureAction.{h,cpp}` & `BuiltinCommands.{h,cpp}`：
//! - 消灭冗长 if-else/switch，提供 `ActionExecutor` 多态策略分发 trait；
//! - 严格使用 `MOUSE_MOD_*` 自定义掩码常量，杜绝 Windows `MOD_*` 宏冲突。

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::constants::{MOUSE_MOD_ALT, MOUSE_MOD_CTRL, MOUSE_MOD_SHIFT, MOUSE_MOD_WIN};
use crate::recognizer::GestureSpatialContext;

/// 手势动作类型（与 C++ `ActionType` 数值 1:1 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ActionType {
    #[default]
    SendKeys = 0,
    LuaScript = 1,
    BuiltinCommand = 2,
    RunProgram = 3,
    ShellCommand = 4,
    None = 5,
    SendText = 6,
}

impl ActionType {
    pub const fn from_index(idx: i32) -> Option<Self> {
        match idx {
            0 => Some(Self::SendKeys),
            1 => Some(Self::LuaScript),
            2 => Some(Self::BuiltinCommand),
            3 => Some(Self::RunProgram),
            4 => Some(Self::ShellCommand),
            5 => Some(Self::None),
            6 => Some(Self::SendText),
            _ => None,
        }
    }

    pub const fn needs_input_thread(self) -> bool {
        matches!(self, Self::SendKeys | Self::BuiltinCommand | Self::SendText)
    }
}

/// 跨模块核心内置命令枚举（对齐 `BuiltinCommandBus.h`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u16)]
pub enum BuiltinCommand {
    #[default]
    CloseWindow = 0,
    MinimizeWindow = 1,
    MaximizeRestoreWindow = 2,
    ToggleAlwaysOnTop = 3,
    ShowDesktop = 4,
    TaskView = 5,
    NextVirtualDesktop = 6,
    PrevVirtualDesktop = 7,
    NavigateBack = 8,
    NavigateForward = 9,
    CloseTab = 10,
    ReopenClosedTab = 11,
    VolumeUp = 12,
    VolumeDown = 13,
    VolumeMute = 14,
    MediaPlayPause = 15,
    TakeScreenshot = 16,
    TakeScreenshotFromGestureBounds = 17,
    StartRecording = 18,
    OcrCapture = 19,
    ToggleSearch = 20,
    QuickTranslate = 21,
    OpenClipboardHistory = 22,
    LockScreen = 23,
    OpenTaskManager = 24,
}

impl BuiltinCommand {
    pub const MAX_INDEX: i32 = 24;

    pub const fn from_index(idx: i32) -> Option<Self> {
        match idx {
            0 => Some(Self::CloseWindow),
            1 => Some(Self::MinimizeWindow),
            2 => Some(Self::MaximizeRestoreWindow),
            3 => Some(Self::ToggleAlwaysOnTop),
            4 => Some(Self::ShowDesktop),
            5 => Some(Self::TaskView),
            6 => Some(Self::NextVirtualDesktop),
            7 => Some(Self::PrevVirtualDesktop),
            8 => Some(Self::NavigateBack),
            9 => Some(Self::NavigateForward),
            10 => Some(Self::CloseTab),
            11 => Some(Self::ReopenClosedTab),
            12 => Some(Self::VolumeUp),
            13 => Some(Self::VolumeDown),
            14 => Some(Self::VolumeMute),
            15 => Some(Self::MediaPlayPause),
            16 => Some(Self::TakeScreenshot),
            17 => Some(Self::TakeScreenshotFromGestureBounds),
            18 => Some(Self::StartRecording),
            19 => Some(Self::OcrCapture),
            20 => Some(Self::ToggleSearch),
            21 => Some(Self::QuickTranslate),
            22 => Some(Self::OpenClipboardHistory),
            23 => Some(Self::LockScreen),
            24 => Some(Self::OpenTaskManager),
            _ => None,
        }
    }

    pub const fn as_code(self) -> &'static str {
        match self {
            Self::CloseWindow => "close_window",
            Self::MinimizeWindow => "minimize_window",
            Self::MaximizeRestoreWindow => "maximize_restore_window",
            Self::ToggleAlwaysOnTop => "toggle_always_on_top",
            Self::ShowDesktop => "show_desktop",
            Self::TaskView => "task_view",
            Self::NextVirtualDesktop => "next_virtual_desktop",
            Self::PrevVirtualDesktop => "prev_virtual_desktop",
            Self::NavigateBack => "navigate_back",
            Self::NavigateForward => "navigate_forward",
            Self::CloseTab => "close_tab",
            Self::ReopenClosedTab => "reopen_closed_tab",
            Self::VolumeUp => "volume_up",
            Self::VolumeDown => "volume_down",
            Self::VolumeMute => "volume_mute",
            Self::MediaPlayPause => "media_play_pause",
            Self::TakeScreenshot => "take_screenshot",
            Self::TakeScreenshotFromGestureBounds => "take_screenshot_from_gesture_bounds",
            Self::StartRecording => "start_recording",
            Self::OcrCapture => "ocr_capture",
            Self::ToggleSearch => "toggle_search",
            Self::QuickTranslate => "quick_translate",
            Self::OpenClipboardHistory => "open_clipboard_history",
            Self::LockScreen => "lock_screen",
            Self::OpenTaskManager => "open_task_manager",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if let Ok(idx) = trimmed.parse::<i32>() {
            return Self::from_index(idx);
        }
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "capture" | "take_screenshot" | "takescreenshot" => Some(Self::TakeScreenshot),
            "search" | "toggle_search" | "togglesearch" => Some(Self::ToggleSearch),
            "translate" | "quick_translate" | "quicktranslate" => Some(Self::QuickTranslate),
            "close_window" | "closewindow" => Some(Self::CloseWindow),
            "minimize_window" | "minimizewindow" => Some(Self::MinimizeWindow),
            "maximize_restore_window" | "maximizerestorewindow" => {
                Some(Self::MaximizeRestoreWindow)
            }
            "toggle_always_on_top" | "togglealwaysontop" => Some(Self::ToggleAlwaysOnTop),
            "show_desktop" | "showdesktop" => Some(Self::ShowDesktop),
            "task_view" | "taskview" => Some(Self::TaskView),
            "next_virtual_desktop" => Some(Self::NextVirtualDesktop),
            "prev_virtual_desktop" => Some(Self::PrevVirtualDesktop),
            "navigate_back" => Some(Self::NavigateBack),
            "navigate_forward" => Some(Self::NavigateForward),
            "close_tab" | "closetab" => Some(Self::CloseTab),
            "reopen_closed_tab" => Some(Self::ReopenClosedTab),
            "volume_up" => Some(Self::VolumeUp),
            "volume_down" => Some(Self::VolumeDown),
            "volume_mute" => Some(Self::VolumeMute),
            "media_play_pause" => Some(Self::MediaPlayPause),
            "take_screenshot_from_gesture_bounds" => Some(Self::TakeScreenshotFromGestureBounds),
            "start_recording" => Some(Self::StartRecording),
            "ocr_capture" => Some(Self::OcrCapture),
            "open_clipboard_history" => Some(Self::OpenClipboardHistory),
            "lock_screen" => Some(Self::LockScreen),
            "open_task_manager" => Some(Self::OpenTaskManager),
            _ => None,
        }
    }

    /// 命中屏幕捕获/录屏/OCR 命令时，松手须跳过淡出并同步清屏防止轨迹残影污染底图。
    pub const fn is_screen_capture_command(self) -> bool {
        matches!(
            self,
            Self::TakeScreenshot
                | Self::TakeScreenshotFromGestureBounds
                | Self::StartRecording
                | Self::OcrCapture
        )
    }
}

/// 快捷键组合定义（使用 `MOUSE_MOD_*` 位掩码）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStroke {
    pub modifiers: u8,
    pub virtual_key: u16,
}

impl KeyStroke {
    pub fn parse_str(raw: &str) -> Self {
        let mut ks = Self::default();
        for part in raw.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            let up = part.to_ascii_uppercase();
            match up.as_str() {
                "CTRL" | "CONTROL" => ks.modifiers |= MOUSE_MOD_CTRL,
                "ALT" | "MENU" => ks.modifiers |= MOUSE_MOD_ALT,
                "SHIFT" => ks.modifiers |= MOUSE_MOD_SHIFT,
                "WIN" | "SUPER" | "META" => ks.modifiers |= MOUSE_MOD_WIN,
                "ESC" | "ESCAPE" => ks.virtual_key = 0x1B,
                "TAB" => ks.virtual_key = 0x09,
                "ENTER" | "RETURN" => ks.virtual_key = 0x0D,
                "SPACE" => ks.virtual_key = 0x20,
                "BACKSPACE" | "BACK" => ks.virtual_key = 0x08,
                "DELETE" | "DEL" => ks.virtual_key = 0x2E,
                "LEFT" => ks.virtual_key = 0x25,
                "UP" => ks.virtual_key = 0x26,
                "RIGHT" => ks.virtual_key = 0x27,
                "DOWN" => ks.virtual_key = 0x28,
                "HOME" => ks.virtual_key = 0x24,
                "END" => ks.virtual_key = 0x23,
                "PGUP" | "PAGEUP" => ks.virtual_key = 0x21,
                "PGDN" | "PAGEDOWN" => ks.virtual_key = 0x22,
                _ => {
                    if up.len() == 1 {
                        let b = up.as_bytes()[0];
                        if b.is_ascii_alphanumeric() {
                            ks.virtual_key = b as u16;
                        }
                    } else if let Some(rest) = up.strip_prefix('F')
                        && let Ok(n) = rest.parse::<u16>()
                        && (1..=24).contains(&n)
                    {
                        ks.virtual_key = 0x6F + n;
                    }
                }
            }
        }
        ks
    }

    pub fn to_display_string(&self) -> String {
        let mut parts = Vec::new();
        if (self.modifiers & MOUSE_MOD_CTRL) != 0 {
            parts.push("Ctrl".to_string());
        }
        if (self.modifiers & MOUSE_MOD_ALT) != 0 {
            parts.push("Alt".to_string());
        }
        if (self.modifiers & MOUSE_MOD_SHIFT) != 0 {
            parts.push("Shift".to_string());
        }
        if (self.modifiers & MOUSE_MOD_WIN) != 0 {
            parts.push("Win".to_string());
        }
        let key_name = match self.virtual_key {
            0 => String::new(),
            0x1B => "Esc".to_string(),
            0x09 => "Tab".to_string(),
            0x0D => "Enter".to_string(),
            0x20 => "Space".to_string(),
            0x08 => "Backspace".to_string(),
            0x2E => "Delete".to_string(),
            0x25 => "Left".to_string(),
            0x26 => "Up".to_string(),
            0x27 => "Right".to_string(),
            0x28 => "Down".to_string(),
            0x70..=0x87 => format!("F{}", self.virtual_key - 0x6F),
            v if (b'0' as u16..=b'9' as u16).contains(&v)
                || (b'A' as u16..=b'Z' as u16).contains(&v) =>
            {
                ((v as u8) as char).to_string()
            }
            v => format!("VK_{v:02X}"),
        };
        if !key_name.is_empty() {
            parts.push(key_name);
        }
        parts.join("+")
    }

    /// 判断是否为系统级全局快捷键（Win+* / Alt+Tab / Ctrl+Shift+Esc），无需前置激活普通应用窗。
    pub const fn is_global_action(&self) -> bool {
        if (self.modifiers & MOUSE_MOD_WIN) != 0 {
            return true;
        }
        if (self.modifiers & MOUSE_MOD_ALT) != 0 && self.virtual_key == 0x09 {
            return true;
        }
        (self.modifiers & MOUSE_MOD_CTRL) != 0
            && (self.modifiers & MOUSE_MOD_SHIFT) != 0
            && self.virtual_key == 0x1B
    }
}

/// 手势动作完整定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureAction {
    #[serde(default)]
    pub action_type: ActionType,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub key_stroke: KeyStroke,
    #[serde(default)]
    pub lua_script: String,
    #[serde(default)]
    pub requested_permissions: Vec<String>,
    #[serde(default)]
    pub builtin_cmd: BuiltinCommand,
    #[serde(default)]
    pub builtin_param: String,
    #[serde(default)]
    pub program_path: String,
    #[serde(default)]
    pub program_args: String,
    #[serde(default = "default_run_mode")]
    pub run_mode: String,
    #[serde(default = "default_shell_type")]
    pub shell_type: String,
    #[serde(default)]
    pub shell_command: String,
    #[serde(default = "default_shell_dir_mode")]
    pub shell_working_dir_mode: String,
    #[serde(default)]
    pub shell_working_dir: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub send_text_shift_enter: bool,
}

fn default_run_mode() -> String {
    "always_new".to_string()
}
fn default_shell_type() -> String {
    "powershell".to_string()
}
fn default_shell_dir_mode() -> String {
    "context_window".to_string()
}

impl Default for GestureAction {
    fn default() -> Self {
        Self {
            action_type: ActionType::SendKeys,
            name: String::new(),
            description: String::new(),
            key_stroke: KeyStroke::default(),
            lua_script: String::new(),
            requested_permissions: Vec::new(),
            builtin_cmd: BuiltinCommand::CloseWindow,
            builtin_param: String::new(),
            program_path: String::new(),
            program_args: String::new(),
            run_mode: default_run_mode(),
            shell_type: default_shell_type(),
            shell_command: String::new(),
            shell_working_dir_mode: default_shell_dir_mode(),
            shell_working_dir: String::new(),
            text: String::new(),
            send_text_shift_enter: false,
        }
    }
}

impl GestureAction {
    pub fn send_keys(name: impl Into<String>, shortcut: &str) -> Self {
        Self {
            action_type: ActionType::SendKeys,
            name: name.into(),
            key_stroke: KeyStroke::parse_str(shortcut),
            ..Self::default()
        }
    }

    pub fn builtin(name: impl Into<String>, cmd: BuiltinCommand) -> Self {
        Self {
            action_type: ActionType::BuiltinCommand,
            name: name.into(),
            builtin_cmd: cmd,
            ..Self::default()
        }
    }

    pub fn disabled_noop() -> Self {
        Self {
            action_type: ActionType::None,
            name: "禁用此手势".to_string(),
            ..Self::default()
        }
    }

    /// 校验动作配置是否有效（`ActionType::None` 恒有效）。
    pub fn is_valid(&self) -> bool {
        match self.action_type {
            ActionType::SendKeys => self.key_stroke.virtual_key != 0 || self.key_stroke.modifiers != 0,
            ActionType::LuaScript => !self.lua_script.trim().is_empty(),
            ActionType::BuiltinCommand => true,
            ActionType::RunProgram => !self.program_path.trim().is_empty(),
            ActionType::ShellCommand => matches!(
                self.shell_type.as_str(),
                "cmd" | "powershell" | "pwsh"
            ),
            ActionType::None => true,
            ActionType::SendText => !self.text.is_empty(),
        }
    }
}

/// 手势映射条目：`方向/形状编码 -> 动作`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureMapping {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub instant_execute: bool,
    #[serde(default)]
    pub silent_toast: bool,
    pub gesture_code: String,
    pub action: GestureAction,
}

const fn default_true() -> bool {
    true
}

/// 动作执行上下文。
#[derive(Debug, Clone, Copy, Default)]
pub struct ActionExecutionContext {
    pub target_hwnd: usize,
    pub spatial: Option<GestureSpatialContext>,
}

/// 多态动作策略执行器接口（OCP：按 `ActionType` 策略分发，消灭冗长 switch）。
pub trait ActionStrategyHandler: Send + Sync {
    fn execute(&self, action: &GestureAction, ctx: &ActionExecutionContext) -> Result<(), String>;
}

/// 多态动作策略分发表。
#[derive(Default)]
pub struct ActionDispatcher {
    handlers: HashMap<ActionType, Arc<dyn ActionStrategyHandler>>,
}

impl ActionDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_strategy(
        &mut self,
        action_type: ActionType,
        handler: Arc<dyn ActionStrategyHandler>,
    ) {
        self.handlers.insert(action_type, handler);
    }

    pub fn dispatch(
        &self,
        action: &GestureAction,
        ctx: &ActionExecutionContext,
    ) -> Result<(), String> {
        if action.action_type == ActionType::None {
            return Ok(());
        }
        if !action.is_valid() {
            return Err(format!("invalid gesture action for {:?}", action.action_type));
        }
        let Some(handler) = self.handlers.get(&action.action_type) else {
            return Err(format!(
                "no action strategy registered for {:?}",
                action.action_type
            ));
        };
        handler.execute(action, ctx)
    }
}

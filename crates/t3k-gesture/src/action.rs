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

/// 跨模块核心内置命令枚举（覆盖原版 C++ `BuiltinCommandBus.h` 全量命令与编号映射）。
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
    RestoreWindow = 25,
    SwitchDesktop = 26,
    PauseGestures = 27,
    ToggleWindowTransparency = 28,
    WebSearch = 29,
    PasteAsPin = 30,
    MediaNext = 31,
    MediaPrev = 32,
    DeleteKey = 33,
    BackspaceKey = 34,
    BrightnessUp = 35,
    BrightnessDown = 36,
    AppVolumeUp = 37,
    AppVolumeDown = 38,
    AppVolumeMute = 39,
    ShowStartMenu = 40,
    ScrollToTop = 41,
    ScrollToBottom = 42,
    DisableGesturesForCurrentApp = 43,
    TranslateInPlaceReplace = 44,
    OpenSuperPanel = 45,
    CaptureRegionTranslate = 46,
    ExecuteWorkflow = 47,
    OpenTodo = 48,
    ToggleScreenAnnotator = 49,
    ConvertChineseScript = 50,
    CaptureRegionOcrSilentCopy = 51,
    CaptureRegionOcrSilentCopyFromGestureBounds = 52,
    ToggleDesktopIcons = 53,
    WindowKitNextZone = 54,
    WindowKitPrevZone = 55,
    WindowKitRestoreZone = 56,
    WindowKitMoveNextMonitor = 57,
    WindowKitMinimizeToTray = 58,
    WindowKitQuickSwitch = 59,
    WindowKitOpenLayoutEditor = 60,
    WindowKitApplyLayout = 61,
    WindowKitLaunchWorkspace = 62,
    WindowKitStartWorkspaceCapture = 63,
    WindowKitRestoreAllTray = 64,
    WindowKitRescueOffscreen = 65,
    FileLocksmith = 66,
    QuickLook = 67,
}

impl BuiltinCommand {
    pub const MAX_INDEX: i32 = 67;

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
            25 => Some(Self::RestoreWindow),
            26 => Some(Self::SwitchDesktop),
            27 => Some(Self::PauseGestures),
            28 => Some(Self::ToggleWindowTransparency),
            29 => Some(Self::WebSearch),
            30 => Some(Self::PasteAsPin),
            31 => Some(Self::MediaNext),
            32 => Some(Self::MediaPrev),
            33 => Some(Self::DeleteKey),
            34 => Some(Self::BackspaceKey),
            35 => Some(Self::BrightnessUp),
            36 => Some(Self::BrightnessDown),
            37 => Some(Self::AppVolumeUp),
            38 => Some(Self::AppVolumeDown),
            39 => Some(Self::AppVolumeMute),
            40 => Some(Self::ShowStartMenu),
            41 => Some(Self::ScrollToTop),
            42 => Some(Self::ScrollToBottom),
            43 => Some(Self::DisableGesturesForCurrentApp),
            44 => Some(Self::TranslateInPlaceReplace),
            45 => Some(Self::OpenSuperPanel),
            46 => Some(Self::CaptureRegionTranslate),
            47 => Some(Self::ExecuteWorkflow),
            48 => Some(Self::OpenTodo),
            49 => Some(Self::ToggleScreenAnnotator),
            50 => Some(Self::ConvertChineseScript),
            51 => Some(Self::CaptureRegionOcrSilentCopy),
            52 => Some(Self::CaptureRegionOcrSilentCopyFromGestureBounds),
            53 => Some(Self::ToggleDesktopIcons),
            54 => Some(Self::WindowKitNextZone),
            55 => Some(Self::WindowKitPrevZone),
            56 => Some(Self::WindowKitRestoreZone),
            57 => Some(Self::WindowKitMoveNextMonitor),
            58 => Some(Self::WindowKitMinimizeToTray),
            59 => Some(Self::WindowKitQuickSwitch),
            60 => Some(Self::WindowKitOpenLayoutEditor),
            61 => Some(Self::WindowKitApplyLayout),
            62 => Some(Self::WindowKitLaunchWorkspace),
            63 => Some(Self::WindowKitStartWorkspaceCapture),
            64 => Some(Self::WindowKitRestoreAllTray),
            65 => Some(Self::WindowKitRescueOffscreen),
            66 => Some(Self::FileLocksmith),
            67 => Some(Self::QuickLook),
            _ => None,
        }
    }

    /// 精确映射原版 C++ `BuiltinCommandBus.h` 枚举编号 (`0..=64`)，100% 兼容老 `config.json` 与 GPUI 设置页。
    pub const fn from_cpp_index(idx: i32) -> Option<Self> {
        match idx {
            0 => Some(Self::CloseWindow),
            1 => Some(Self::CloseTab),
            2 => Some(Self::MaximizeRestoreWindow),
            3 => Some(Self::MinimizeWindow),
            4 => Some(Self::RestoreWindow),
            5 => Some(Self::ShowDesktop),
            6 => Some(Self::SwitchDesktop),
            7 => Some(Self::TaskView),
            8 => Some(Self::LockScreen),
            9 => Some(Self::PauseGestures),
            10 => Some(Self::TakeScreenshot),
            11 => Some(Self::StartRecording),
            12 => Some(Self::ReopenClosedTab),
            13 => Some(Self::ToggleAlwaysOnTop),
            14 => Some(Self::ToggleWindowTransparency),
            15 => Some(Self::WebSearch),
            16 => Some(Self::ToggleSearch),
            18 => Some(Self::PasteAsPin),
            19 => Some(Self::MediaNext),
            20 => Some(Self::MediaPrev),
            21 => Some(Self::MediaPlayPause),
            22 => Some(Self::VolumeUp),
            23 => Some(Self::VolumeDown),
            24 => Some(Self::VolumeMute),
            25 => Some(Self::PrevVirtualDesktop),
            26 => Some(Self::NextVirtualDesktop),
            27 => Some(Self::DeleteKey),
            28 => Some(Self::BackspaceKey),
            29 => Some(Self::BrightnessUp),
            30 => Some(Self::BrightnessDown),
            31 => Some(Self::QuickTranslate),
            32 => Some(Self::WindowKitNextZone),
            33 => Some(Self::WindowKitPrevZone),
            34 => Some(Self::WindowKitRestoreZone),
            35 => Some(Self::WindowKitMoveNextMonitor),
            36 => Some(Self::WindowKitMinimizeToTray),
            37 => Some(Self::WindowKitQuickSwitch),
            38 => Some(Self::WindowKitOpenLayoutEditor),
            39 => Some(Self::WindowKitApplyLayout),
            40 => Some(Self::WindowKitLaunchWorkspace),
            41 => Some(Self::WindowKitStartWorkspaceCapture),
            42 => Some(Self::WindowKitRestoreAllTray),
            43 => Some(Self::WindowKitRescueOffscreen),
            44 => Some(Self::AppVolumeUp),
            45 => Some(Self::AppVolumeDown),
            46 => Some(Self::AppVolumeMute),
            47 => Some(Self::ShowStartMenu),
            48 => Some(Self::ScrollToTop),
            49 => Some(Self::ScrollToBottom),
            50 => Some(Self::DisableGesturesForCurrentApp),
            51 => Some(Self::TranslateInPlaceReplace),
            52 => Some(Self::OpenSuperPanel),
            53 => Some(Self::OcrCapture),
            54 => Some(Self::CaptureRegionTranslate),
            55 => Some(Self::ExecuteWorkflow),
            56 => Some(Self::OpenTodo),
            57 => Some(Self::ToggleScreenAnnotator),
            58 => Some(Self::ConvertChineseScript),
            59 => Some(Self::CaptureRegionOcrSilentCopy),
            60 => Some(Self::TakeScreenshotFromGestureBounds),
            61 => Some(Self::CaptureRegionOcrSilentCopyFromGestureBounds),
            62 => Some(Self::ToggleDesktopIcons),
            63 => Some(Self::FileLocksmith),
            64 => Some(Self::QuickLook),
            100 => Some(Self::NavigateBack),
            101 => Some(Self::NavigateForward),
            102 => Some(Self::OpenClipboardHistory),
            103 => Some(Self::OpenTaskManager),
            _ => None,
        }
    }

    pub const fn to_cpp_index(self) -> i32 {
        match self {
            Self::CloseWindow => 0,
            Self::CloseTab => 1,
            Self::MaximizeRestoreWindow => 2,
            Self::MinimizeWindow => 3,
            Self::RestoreWindow => 4,
            Self::ShowDesktop => 5,
            Self::SwitchDesktop => 6,
            Self::TaskView => 7,
            Self::LockScreen => 8,
            Self::PauseGestures => 9,
            Self::TakeScreenshot => 10,
            Self::StartRecording => 11,
            Self::ReopenClosedTab => 12,
            Self::ToggleAlwaysOnTop => 13,
            Self::ToggleWindowTransparency => 14,
            Self::WebSearch => 15,
            Self::ToggleSearch => 16,
            Self::PasteAsPin => 18,
            Self::MediaNext => 19,
            Self::MediaPrev => 20,
            Self::MediaPlayPause => 21,
            Self::VolumeUp => 22,
            Self::VolumeDown => 23,
            Self::VolumeMute => 24,
            Self::PrevVirtualDesktop => 25,
            Self::NextVirtualDesktop => 26,
            Self::DeleteKey => 27,
            Self::BackspaceKey => 28,
            Self::BrightnessUp => 29,
            Self::BrightnessDown => 30,
            Self::QuickTranslate => 31,
            Self::WindowKitNextZone => 32,
            Self::WindowKitPrevZone => 33,
            Self::WindowKitRestoreZone => 34,
            Self::WindowKitMoveNextMonitor => 35,
            Self::WindowKitMinimizeToTray => 36,
            Self::WindowKitQuickSwitch => 37,
            Self::WindowKitOpenLayoutEditor => 38,
            Self::WindowKitApplyLayout => 39,
            Self::WindowKitLaunchWorkspace => 40,
            Self::WindowKitStartWorkspaceCapture => 41,
            Self::WindowKitRestoreAllTray => 42,
            Self::WindowKitRescueOffscreen => 43,
            Self::AppVolumeUp => 44,
            Self::AppVolumeDown => 45,
            Self::AppVolumeMute => 46,
            Self::ShowStartMenu => 47,
            Self::ScrollToTop => 48,
            Self::ScrollToBottom => 49,
            Self::DisableGesturesForCurrentApp => 50,
            Self::TranslateInPlaceReplace => 51,
            Self::OpenSuperPanel => 52,
            Self::OcrCapture => 53,
            Self::CaptureRegionTranslate => 54,
            Self::ExecuteWorkflow => 55,
            Self::OpenTodo => 56,
            Self::ToggleScreenAnnotator => 57,
            Self::ConvertChineseScript => 58,
            Self::CaptureRegionOcrSilentCopy => 59,
            Self::TakeScreenshotFromGestureBounds => 60,
            Self::CaptureRegionOcrSilentCopyFromGestureBounds => 61,
            Self::ToggleDesktopIcons => 62,
            Self::FileLocksmith => 63,
            Self::QuickLook => 64,
            Self::NavigateBack => 100,
            Self::NavigateForward => 101,
            Self::OpenClipboardHistory => 102,
            Self::OpenTaskManager => 103,
        }
    }

    /// 精确映射到 `t3k_actions::BUILTIN_COMMAND_CATALOG` 的规范 `builtin.*` 代码（SSOT）。
    ///
    /// 返回 `None` 的仅限 4 项早期兼容扩展枚举（`NavigateBack`/`NavigateForward`/`OpenClipboardHistory`/`OpenTaskManager`），
    /// 由上层执行器走专属快捷键或 RPC 通道执行，杜绝任何「命名失配静默蒸发」。
    pub const fn to_actions_bus_code(self) -> Option<&'static str> {
        match self {
            Self::CloseWindow => Some("builtin.close_window"),
            Self::CloseTab => Some("builtin.close_tab"),
            Self::MaximizeRestoreWindow => Some("builtin.maximize_window"),
            Self::MinimizeWindow => Some("builtin.minimize_window"),
            Self::RestoreWindow => Some("builtin.restore_window"),
            Self::ShowDesktop => Some("builtin.show_desktop"),
            Self::SwitchDesktop => Some("builtin.switch_desktop"),
            Self::TaskView => Some("builtin.task_view"),
            Self::LockScreen => Some("builtin.lock_screen"),
            Self::PauseGestures => Some("builtin.pause_gestures"),
            Self::TakeScreenshot => Some("builtin.screenshot"),
            Self::StartRecording => Some("builtin.start_recording"),
            Self::ReopenClosedTab => Some("builtin.restore_closed_tab"),
            Self::ToggleAlwaysOnTop => Some("builtin.toggle_topmost"),
            Self::ToggleWindowTransparency => Some("builtin.toggle_transparency"),
            Self::WebSearch => Some("builtin.web_search"),
            Self::ToggleSearch => Some("builtin.toggle_search"),
            Self::PasteAsPin => Some("builtin.paste_as_pin"),
            Self::MediaNext => Some("builtin.media_next"),
            Self::MediaPrev => Some("builtin.media_prev"),
            Self::MediaPlayPause => Some("builtin.media_play_pause"),
            Self::VolumeUp => Some("builtin.volume_up"),
            Self::VolumeDown => Some("builtin.volume_down"),
            Self::VolumeMute => Some("builtin.volume_mute"),
            Self::PrevVirtualDesktop => Some("builtin.prev_virtual_desktop"),
            Self::NextVirtualDesktop => Some("builtin.next_virtual_desktop"),
            Self::DeleteKey => Some("builtin.delete_key"),
            Self::BackspaceKey => Some("builtin.backspace_key"),
            Self::BrightnessUp => Some("builtin.brightness_up"),
            Self::BrightnessDown => Some("builtin.brightness_down"),
            Self::QuickTranslate => Some("builtin.quick_translate"),
            Self::WindowKitNextZone => Some("builtin.windowkit_next_zone"),
            Self::WindowKitPrevZone => Some("builtin.windowkit_prev_zone"),
            Self::WindowKitRestoreZone => Some("builtin.windowkit_restore_zone"),
            Self::WindowKitMoveNextMonitor => Some("builtin.windowkit_move_next_monitor"),
            Self::WindowKitMinimizeToTray => Some("builtin.windowkit_minimize_to_tray"),
            Self::WindowKitQuickSwitch => Some("builtin.window_quick_switch"),
            Self::WindowKitOpenLayoutEditor => Some("builtin.windowkit_open_layout_editor"),
            Self::WindowKitApplyLayout => Some("builtin.windowkit_apply_layout"),
            Self::WindowKitLaunchWorkspace => Some("builtin.windowkit_launch_workspace"),
            Self::WindowKitStartWorkspaceCapture => Some("builtin.windowkit_start_workspace_capture"),
            Self::WindowKitRestoreAllTray => Some("builtin.windowkit_restore_all_tray"),
            Self::WindowKitRescueOffscreen => Some("builtin.windowkit_rescue_offscreen"),
            Self::AppVolumeUp => Some("builtin.app_volume_up"),
            Self::AppVolumeDown => Some("builtin.app_volume_down"),
            Self::AppVolumeMute => Some("builtin.app_volume_mute"),
            Self::ShowStartMenu => Some("builtin.show_start_menu"),
            Self::ScrollToTop => Some("builtin.scroll_to_top"),
            Self::ScrollToBottom => Some("builtin.scroll_to_bottom"),
            Self::DisableGesturesForCurrentApp => Some("builtin.disable_gestures_for_current_app"),
            Self::TranslateInPlaceReplace => Some("builtin.translate_in_place_replace"),
            Self::OpenSuperPanel => Some("builtin.open_super_panel"),
            Self::OcrCapture => Some("builtin.capture_region_ocr"),
            Self::CaptureRegionTranslate => Some("builtin.capture_region_translate"),
            Self::ExecuteWorkflow => Some("builtin.execute_workflow"),
            Self::OpenTodo => Some("builtin.open_todo"),
            Self::ToggleScreenAnnotator => Some("builtin.toggle_screen_annotator"),
            Self::ConvertChineseScript => Some("builtin.convert_chinese_script"),
            Self::CaptureRegionOcrSilentCopy => Some("builtin.capture_region_ocr_silent_copy"),
            Self::TakeScreenshotFromGestureBounds => {
                Some("builtin.take_screenshot_from_gesture_bounds")
            }
            Self::CaptureRegionOcrSilentCopyFromGestureBounds => {
                Some("builtin.capture_region_ocr_silent_copy_from_gesture_bounds")
            }
            Self::ToggleDesktopIcons => Some("builtin.toggle_desktop_icons"),
            Self::FileLocksmith => Some("builtin.file_locksmith"),
            Self::QuickLook => Some("builtin.quicklook"),
            Self::NavigateBack
            | Self::NavigateForward
            | Self::OpenClipboardHistory
            | Self::OpenTaskManager => None,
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
            Self::RestoreWindow => "restore_window",
            Self::SwitchDesktop => "switch_desktop",
            Self::PauseGestures => "pause_gestures",
            Self::ToggleWindowTransparency => "toggle_window_transparency",
            Self::WebSearch => "web_search",
            Self::PasteAsPin => "paste_as_pin",
            Self::MediaNext => "media_next",
            Self::MediaPrev => "media_prev",
            Self::DeleteKey => "delete_key",
            Self::BackspaceKey => "backspace_key",
            Self::BrightnessUp => "brightness_up",
            Self::BrightnessDown => "brightness_down",
            Self::AppVolumeUp => "app_volume_up",
            Self::AppVolumeDown => "app_volume_down",
            Self::AppVolumeMute => "app_volume_mute",
            Self::ShowStartMenu => "show_start_menu",
            Self::ScrollToTop => "scroll_to_top",
            Self::ScrollToBottom => "scroll_to_bottom",
            Self::DisableGesturesForCurrentApp => "disable_gestures_for_current_app",
            Self::TranslateInPlaceReplace => "translate_in_place_replace",
            Self::OpenSuperPanel => "open_super_panel",
            Self::CaptureRegionTranslate => "capture_region_translate",
            Self::ExecuteWorkflow => "execute_workflow",
            Self::OpenTodo => "open_todo",
            Self::ToggleScreenAnnotator => "toggle_screen_annotator",
            Self::ConvertChineseScript => "convert_chinese_script",
            Self::CaptureRegionOcrSilentCopy => "capture_region_ocr_silent_copy",
            Self::CaptureRegionOcrSilentCopyFromGestureBounds => {
                "capture_region_ocr_silent_copy_from_gesture_bounds"
            }
            Self::ToggleDesktopIcons => "toggle_desktop_icons",
            Self::WindowKitNextZone => "windowkit_next_zone",
            Self::WindowKitPrevZone => "windowkit_prev_zone",
            Self::WindowKitRestoreZone => "windowkit_restore_zone",
            Self::WindowKitMoveNextMonitor => "windowkit_move_next_monitor",
            Self::WindowKitMinimizeToTray => "windowkit_minimize_to_tray",
            Self::WindowKitQuickSwitch => "window_quick_switch",
            Self::WindowKitOpenLayoutEditor => "windowkit_open_layout_editor",
            Self::WindowKitApplyLayout => "windowkit_apply_layout",
            Self::WindowKitLaunchWorkspace => "windowkit_launch_workspace",
            Self::WindowKitStartWorkspaceCapture => "windowkit_start_workspace_capture",
            Self::WindowKitRestoreAllTray => "windowkit_restore_all_tray",
            Self::WindowKitRescueOffscreen => "windowkit_rescue_offscreen",
            Self::FileLocksmith => "file_locksmith",
            Self::QuickLook => "quicklook",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if let Ok(idx) = trimmed.parse::<i32>() {
            return Self::from_cpp_index(idx).or_else(|| Self::from_index(idx));
        }
        let lower = trimmed.to_ascii_lowercase();
        let stripped = lower.strip_prefix("builtin.").unwrap_or(&lower);
        match stripped {
            "capture" | "screenshot" | "take_screenshot" | "takescreenshot" => {
                Some(Self::TakeScreenshot)
            }
            "search" | "toggle_search" | "togglesearch" => Some(Self::ToggleSearch),
            "translate" | "quick_translate" | "quicktranslate" => Some(Self::QuickTranslate),
            "close_window" | "closewindow" => Some(Self::CloseWindow),
            "minimize_window" | "minimizewindow" => Some(Self::MinimizeWindow),
            "maximize_restore_window"
            | "maximizerestorewindow"
            | "maximize_window"
            | "maximizewindow" => Some(Self::MaximizeRestoreWindow),
            "restore_window" | "restorewindow" => Some(Self::RestoreWindow),
            "toggle_always_on_top"
            | "togglealwaysontop"
            | "toggle_topmost"
            | "toggletopmost" => Some(Self::ToggleAlwaysOnTop),
            "show_desktop" | "showdesktop" => Some(Self::ShowDesktop),
            "task_view" | "taskview" => Some(Self::TaskView),
            "switch_desktop" | "switchdesktop" => Some(Self::SwitchDesktop),
            "next_virtual_desktop" | "nextvirtualdesktop" | "nextdesktop" => {
                Some(Self::NextVirtualDesktop)
            }
            "prev_virtual_desktop" | "prevvirtualdesktop" | "prevdesktop" => {
                Some(Self::PrevVirtualDesktop)
            }
            "navigate_back" | "navigateback" => Some(Self::NavigateBack),
            "navigate_forward" | "navigateforward" => Some(Self::NavigateForward),
            "close_tab" | "closetab" => Some(Self::CloseTab),
            "reopen_closed_tab" | "restoreclosedtab" | "restore_closed_tab" => {
                Some(Self::ReopenClosedTab)
            }
            "volume_up" | "volumeup" => Some(Self::VolumeUp),
            "volume_down" | "volumedown" => Some(Self::VolumeDown),
            "volume_mute" | "volumemute" => Some(Self::VolumeMute),
            "media_play_pause" | "mediaplaypause" => Some(Self::MediaPlayPause),
            "media_next" | "medianext" => Some(Self::MediaNext),
            "media_prev" | "mediaprev" => Some(Self::MediaPrev),
            "take_screenshot_from_gesture_bounds" | "takescreenshotfromgesturebounds" => {
                Some(Self::TakeScreenshotFromGestureBounds)
            }
            "start_recording" | "startrecording" => Some(Self::StartRecording),
            "ocr_capture" | "captureregionocr" | "capture_region_ocr" => Some(Self::OcrCapture),
            "capture_region_ocr_silent_copy" | "captureregionocrsilentcopy" => {
                Some(Self::CaptureRegionOcrSilentCopy)
            }
            "capture_region_ocr_silent_copy_from_gesture_bounds"
            | "captureregionocrsilentcopyfromgesturebounds" => {
                Some(Self::CaptureRegionOcrSilentCopyFromGestureBounds)
            }
            "capture_region_translate" | "captureregiontranslate" => {
                Some(Self::CaptureRegionTranslate)
            }
            "open_clipboard_history" | "openclipboardhistory" => Some(Self::OpenClipboardHistory),
            "lock_screen" | "lockscreen" => Some(Self::LockScreen),
            "open_task_manager" | "opentaskmanager" => Some(Self::OpenTaskManager),
            "pause_gestures" | "pausegestures" => Some(Self::PauseGestures),
            "toggle_window_transparency"
            | "togglewindowtransparency"
            | "toggle_transparency"
            | "toggletransparency" => Some(Self::ToggleWindowTransparency),
            "web_search" | "websearch" => Some(Self::WebSearch),
            "paste_as_pin" | "pasteaspin" => Some(Self::PasteAsPin),
            "delete_key" | "deletekey" => Some(Self::DeleteKey),
            "backspace_key" | "backspacekey" => Some(Self::BackspaceKey),
            "brightness_up" | "brightnessup" => Some(Self::BrightnessUp),
            "brightness_down" | "brightnessdown" => Some(Self::BrightnessDown),
            "app_volume_up" | "appvolumeup" => Some(Self::AppVolumeUp),
            "app_volume_down" | "appvolumedown" => Some(Self::AppVolumeDown),
            "app_volume_mute" | "appvolumemute" => Some(Self::AppVolumeMute),
            "show_start_menu" | "showstartmenu" => Some(Self::ShowStartMenu),
            "scroll_to_top" | "scrolltotop" => Some(Self::ScrollToTop),
            "scroll_to_bottom" | "scrolltobottom" => Some(Self::ScrollToBottom),
            "disable_gestures_for_current_app" | "disablegesturesforcurrentapp" => {
                Some(Self::DisableGesturesForCurrentApp)
            }
            "translate_in_place_replace" | "translateinplacereplace" => {
                Some(Self::TranslateInPlaceReplace)
            }
            "open_super_panel" | "opensuperpanel" => Some(Self::OpenSuperPanel),
            "execute_workflow" | "executeworkflow" => Some(Self::ExecuteWorkflow),
            "open_todo" | "opentodo" => Some(Self::OpenTodo),
            "toggle_screen_annotator" | "togglescreenannotator" => {
                Some(Self::ToggleScreenAnnotator)
            }
            "convert_chinese_script" | "convertchinesescript" => Some(Self::ConvertChineseScript),
            "toggle_desktop_icons" | "toggledesktopicons" => Some(Self::ToggleDesktopIcons),
            "windowkit_next_zone" | "windowkitnextzone" => Some(Self::WindowKitNextZone),
            "windowkit_prev_zone" | "windowkitprevzone" => Some(Self::WindowKitPrevZone),
            "windowkit_restore_zone" | "windowkitrestorezone" => Some(Self::WindowKitRestoreZone),
            "windowkit_move_next_monitor" | "windowkitmovenextmonitor" => {
                Some(Self::WindowKitMoveNextMonitor)
            }
            "windowkit_minimize_to_tray" | "windowkitminimizetotray" => {
                Some(Self::WindowKitMinimizeToTray)
            }
            "window_quick_switch" | "windowkit_quick_switch" | "windowkitquickswitch" => {
                Some(Self::WindowKitQuickSwitch)
            }
            "windowkit_open_layout_editor" | "windowkitopenlayouteditor" => {
                Some(Self::WindowKitOpenLayoutEditor)
            }
            "windowkit_apply_layout" | "windowkitapplylayout" => Some(Self::WindowKitApplyLayout),
            "windowkit_launch_workspace" | "windowkitlaunchworkspace" => {
                Some(Self::WindowKitLaunchWorkspace)
            }
            "windowkit_start_workspace_capture" | "windowkitstartworkspacecapture" => {
                Some(Self::WindowKitStartWorkspaceCapture)
            }
            "windowkit_restore_all_tray" | "windowkitrestorealltray" => {
                Some(Self::WindowKitRestoreAllTray)
            }
            "windowkit_rescue_offscreen" | "windowkitrescueoffscreen" => {
                Some(Self::WindowKitRescueOffscreen)
            }
            "file_locksmith" | "filelocksmith" => Some(Self::FileLocksmith),
            "quicklook" | "quick_look" => Some(Self::QuickLook),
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
                | Self::CaptureRegionOcrSilentCopy
                | Self::CaptureRegionOcrSilentCopyFromGestureBounds
                | Self::CaptureRegionTranslate
        )
    }

    /// 命令是否自带独立原生实时 OSD（命中时直接静默隐藏手势轨迹，避免双重弹窗重叠）。
    pub const fn is_live_osd_command(self) -> bool {
        matches!(
            self,
            Self::BrightnessUp
                | Self::BrightnessDown
                | Self::AppVolumeUp
                | Self::AppVolumeDown
                | Self::AppVolumeMute
                | Self::ToggleAlwaysOnTop
                | Self::PauseGestures
                | Self::DisableGesturesForCurrentApp
        )
    }

    /// 命令是否属于系统全局命令（不依赖聚焦光标下特定应用窗）。
    pub const fn is_global_command(self) -> bool {
        matches!(
            self,
            Self::PrevVirtualDesktop
                | Self::NextVirtualDesktop
                | Self::SwitchDesktop
                | Self::ShowDesktop
                | Self::TaskView
                | Self::LockScreen
                | Self::ShowStartMenu
                | Self::MediaNext
                | Self::MediaPrev
                | Self::MediaPlayPause
                | Self::VolumeUp
                | Self::VolumeDown
                | Self::VolumeMute
                | Self::BrightnessUp
                | Self::BrightnessDown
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
    /// 1:1 复刻 `v1.7.25` `GestureAction.cpp` 全键表解析：
    /// 完整覆盖修饰键、导航键、多媒体/音量/浏览器专键、功能键 F1..F24、小键盘、OEM 标点与十六进制 VK。
    pub fn parse_str(raw: &str) -> Self {
        let mut ks = Self::default();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return ks;
        }
        // 处理以 `+` 作为主键的特殊写法（如 `"+"` 或 `"Ctrl++"`）
        let (body, trailing_plus_key) = if trimmed == "+" {
            ("", true)
        } else if let Some(prefix) = trimmed.strip_suffix("++") {
            (prefix, true)
        } else {
            (trimmed, false)
        };

        for part in body.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            let up = part.to_ascii_uppercase();
            match up.as_str() {
                "CTRL" | "CONTROL" => ks.modifiers |= MOUSE_MOD_CTRL,
                "ALT" | "MENU" => ks.modifiers |= MOUSE_MOD_ALT,
                "SHIFT" => ks.modifiers |= MOUSE_MOD_SHIFT,
                "WIN" | "SUPER" | "META" => ks.modifiers |= MOUSE_MOD_WIN,
                "ESC" | "ESCAPE" => ks.virtual_key = 0x1B,
                "TAB" => ks.virtual_key = 0x09,
                "ENTER" | "RETURN" => ks.virtual_key = 0x0D,
                "SPACE" | "SPACEBAR" => ks.virtual_key = 0x20,
                "BACKSPACE" | "BACK" => ks.virtual_key = 0x08,
                "DELETE" | "DEL" => ks.virtual_key = 0x2E,
                "INSERT" | "INS" => ks.virtual_key = 0x2D,
                "LEFT" | "ARROWLEFT" => ks.virtual_key = 0x25,
                "UP" | "ARROWUP" => ks.virtual_key = 0x26,
                "RIGHT" | "ARROWRIGHT" => ks.virtual_key = 0x27,
                "DOWN" | "ARROWDOWN" => ks.virtual_key = 0x28,
                "HOME" => ks.virtual_key = 0x24,
                "END" => ks.virtual_key = 0x23,
                "PGUP" | "PAGEUP" => ks.virtual_key = 0x21,
                "PGDN" | "PAGEDOWN" => ks.virtual_key = 0x22,
                "PRINTSCREEN" | "PRTSC" | "PRTSCN" | "SNAPSHOT" => ks.virtual_key = 0x2C,
                "SCROLLLOCK" | "SCROLL" => ks.virtual_key = 0x91,
                "PAUSE" | "BREAK" => ks.virtual_key = 0x13,
                "CAPSLOCK" | "CAPS" => ks.virtual_key = 0x14,
                "NUMLOCK" => ks.virtual_key = 0x90,
                "APPS" | "CONTEXTMENU" => ks.virtual_key = 0x5D,
                // 多媒体与音量键
                "VOLUMEMUTE" | "MUTE" => ks.virtual_key = 0xAD,
                "VOLUMEDOWN" | "VOLDOWN" => ks.virtual_key = 0xAE,
                "VOLUMEUP" | "VOLUP" => ks.virtual_key = 0xAF,
                "MEDIANEXT" | "MEDIANEXTTRACK" => ks.virtual_key = 0xB0,
                "MEDIAPREV" | "MEDIAPREVTRACK" | "MEDIAPREVIOUS" => ks.virtual_key = 0xB1,
                "MEDIASTOP" => ks.virtual_key = 0xB2,
                "MEDIAPLAYPAUSE" | "PLAYPAUSE" => ks.virtual_key = 0xB3,
                // 浏览器专用硬件键
                "BROWSERBACK" => ks.virtual_key = 0xA6,
                "BROWSERFORWARD" => ks.virtual_key = 0xA7,
                "BROWSERREFRESH" => ks.virtual_key = 0xA8,
                "BROWSERSTOP" => ks.virtual_key = 0xA9,
                "BROWSERSEARCH" => ks.virtual_key = 0xAA,
                "BROWSERFAVORITES" => ks.virtual_key = 0xAB,
                "BROWSERHOME" => ks.virtual_key = 0xAC,
                // 小键盘
                "NUM0" | "NUMPAD0" => ks.virtual_key = 0x60,
                "NUM1" | "NUMPAD1" => ks.virtual_key = 0x61,
                "NUM2" | "NUMPAD2" => ks.virtual_key = 0x62,
                "NUM3" | "NUMPAD3" => ks.virtual_key = 0x63,
                "NUM4" | "NUMPAD4" => ks.virtual_key = 0x64,
                "NUM5" | "NUMPAD5" => ks.virtual_key = 0x65,
                "NUM6" | "NUMPAD6" => ks.virtual_key = 0x66,
                "NUM7" | "NUMPAD7" => ks.virtual_key = 0x67,
                "NUM8" | "NUMPAD8" => ks.virtual_key = 0x68,
                "NUM9" | "NUMPAD9" => ks.virtual_key = 0x69,
                "NUM*" | "NUMPAD*" | "MULTIPLY" => ks.virtual_key = 0x6A,
                "NUM+" | "NUMPAD+" | "ADD" => ks.virtual_key = 0x6B,
                "NUM-" | "NUMPAD-" | "SUBTRACT" => ks.virtual_key = 0x6D,
                "NUM." | "NUMPAD." | "DECIMAL" => ks.virtual_key = 0x6E,
                "NUM/" | "NUMPAD/" | "DIVIDE" => ks.virtual_key = 0x6F,
                // 常用 OEM 标点键
                "=" | "EQUAL" | "PLUS" | "OEMPLUS" => ks.virtual_key = 0xBB,
                "-" | "MINUS" | "OEMMINUS" => ks.virtual_key = 0xBD,
                "," | "COMMA" | "OEMCOMMA" => ks.virtual_key = 0xBC,
                "." | "PERIOD" | "OEMPERIOD" => ks.virtual_key = 0xBE,
                ";" | "SEMICOLON" | "OEM1" => ks.virtual_key = 0xBA,
                "/" | "SLASH" | "OEM2" => ks.virtual_key = 0xBF,
                "`" | "~" | "BACKQUOTE" | "TILDE" | "OEM3" => ks.virtual_key = 0xC0,
                "[" | "BRACKETLEFT" | "OEM4" => ks.virtual_key = 0xDB,
                "\\" | "BACKSLASH" | "OEM5" => ks.virtual_key = 0xDC,
                "]" | "BRACKETRIGHT" | "OEM6" => ks.virtual_key = 0xDD,
                "'" | "QUOTE" | "OEM7" => ks.virtual_key = 0xDE,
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
                    } else if let Some(hex) = up.strip_prefix("0X").or_else(|| up.strip_prefix("VK_"))
                        && let Ok(v) = u16::from_str_radix(hex, 16)
                        && (1..=0xFE).contains(&v)
                    {
                        ks.virtual_key = v;
                    }
                }
            }
        }
        if trailing_plus_key {
            ks.virtual_key = 0xBB;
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
            0x08 => "Backspace".to_string(),
            0x09 => "Tab".to_string(),
            0x0D => "Enter".to_string(),
            0x13 => "Pause".to_string(),
            0x14 => "CapsLock".to_string(),
            0x1B => "Escape".to_string(),
            0x20 => "Space".to_string(),
            0x21 => "PageUp".to_string(),
            0x22 => "PageDown".to_string(),
            0x23 => "End".to_string(),
            0x24 => "Home".to_string(),
            0x25 => "Left".to_string(),
            0x26 => "Up".to_string(),
            0x27 => "Right".to_string(),
            0x28 => "Down".to_string(),
            0x2C => "PrintScreen".to_string(),
            0x2D => "Insert".to_string(),
            0x2E => "Delete".to_string(),
            0x5D => "Apps".to_string(),
            0x60..=0x69 => format!("Num{}", self.virtual_key - 0x60),
            0x6A => "Num*".to_string(),
            0x6B => "Num+".to_string(),
            0x6D => "Num-".to_string(),
            0x6E => "Num.".to_string(),
            0x6F => "Num/".to_string(),
            0x70..=0x87 => format!("F{}", self.virtual_key - 0x6F),
            0x90 => "NumLock".to_string(),
            0x91 => "ScrollLock".to_string(),
            0xA6 => "BrowserBack".to_string(),
            0xA7 => "BrowserForward".to_string(),
            0xA8 => "BrowserRefresh".to_string(),
            0xA9 => "BrowserStop".to_string(),
            0xAA => "BrowserSearch".to_string(),
            0xAB => "BrowserFavorites".to_string(),
            0xAC => "BrowserHome".to_string(),
            0xAD => "VolumeMute".to_string(),
            0xAE => "VolumeDown".to_string(),
            0xAF => "VolumeUp".to_string(),
            0xB0 => "MediaNext".to_string(),
            0xB1 => "MediaPrev".to_string(),
            0xB2 => "MediaStop".to_string(),
            0xB3 => "MediaPlayPause".to_string(),
            0xBA => ";".to_string(),
            0xBB => "=".to_string(),
            0xBC => ",".to_string(),
            0xBD => "-".to_string(),
            0xBE => ".".to_string(),
            0xBF => "/".to_string(),
            0xC0 => "`".to_string(),
            0xDB => "[".to_string(),
            0xDC => "\\".to_string(),
            0xDD => "]".to_string(),
            0xDE => "'".to_string(),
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

    /// 判断是否为系统级全局快捷键（Win+* / Alt+Tab / Ctrl+Shift+Esc / 多媒体与音量键），无需前置激活普通应用窗。
    pub const fn is_global_action(&self) -> bool {
        if (self.modifiers & MOUSE_MOD_WIN) != 0 {
            return true;
        }
        if (self.modifiers & MOUSE_MOD_ALT) != 0 && self.virtual_key == 0x09 {
            return true;
        }
        if (self.modifiers & MOUSE_MOD_CTRL) != 0
            && (self.modifiers & MOUSE_MOD_SHIFT) != 0
            && self.virtual_key == 0x1B
        {
            return true;
        }
        matches!(self.virtual_key, 0xAD..=0xB3)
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

    /// 兼容原版 C++ `config.json`（`type: 0..6`, `keyStroke: "Ctrl+W"`, `builtinCmd: 0..62`）与 Rust serde 格式。
    pub fn from_json_compat(v: &serde_json::Value) -> Option<Self> {
        let obj = v.as_object()?;
        if let Ok(parsed) = serde_json::from_value::<Self>(v.clone())
            && (obj.contains_key("actionType") || !obj.contains_key("type"))
        {
            return Some(parsed);
        }

        let mut act = Self::default();
        if let Some(t) = obj.get("type").or_else(|| obj.get("actionType")) {
            if let Some(n) = t.as_i64() {
                if let Some(at) = ActionType::from_index(n as i32) {
                    act.action_type = at;
                }
            } else if let Some(s) = t.as_str() {
                act.action_type = match s.trim().to_ascii_lowercase().as_str() {
                    "send_keys" | "sendkeys" | "0" => ActionType::SendKeys,
                    "lua_script" | "luascript" | "1" => ActionType::LuaScript,
                    "builtin_command" | "builtincommand" | "builtin" | "2" => {
                        ActionType::BuiltinCommand
                    }
                    "run_program" | "runprogram" | "3" => ActionType::RunProgram,
                    "shell_command" | "shellcommand" | "4" => ActionType::ShellCommand,
                    "none" | "disabled" | "5" => ActionType::None,
                    "send_text" | "sendtext" | "6" => ActionType::SendText,
                    _ => ActionType::SendKeys,
                };
            }
        }
        if let Some(s) = obj.get("name").and_then(serde_json::Value::as_str) {
            act.name = s.to_string();
        }
        if let Some(s) = obj.get("description").and_then(serde_json::Value::as_str) {
            act.description = s.to_string();
        }
        if let Some(ks) = obj.get("keyStroke") {
            if let Some(s) = ks.as_str() {
                act.key_stroke = KeyStroke::parse_str(s);
            } else if let Ok(k) = serde_json::from_value::<KeyStroke>(ks.clone()) {
                act.key_stroke = k;
            }
        }
        if let Some(s) = obj.get("luaScript").and_then(serde_json::Value::as_str) {
            act.lua_script = s.to_string();
        }
        if let Some(arr) = obj
            .get("permissions")
            .or_else(|| obj.get("requestedPermissions"))
            .and_then(serde_json::Value::as_array)
        {
            act.requested_permissions = arr
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
        }
        if let Some(bc) = obj.get("builtinCmd") {
            if let Some(n) = bc.as_i64() {
                if let Some(cmd) = BuiltinCommand::from_cpp_index(n as i32) {
                    act.builtin_cmd = cmd;
                }
            } else if let Some(s) = bc.as_str()
                && let Some(cmd) = BuiltinCommand::parse_str(s)
            {
                act.builtin_cmd = cmd;
            }
        }
        if let Some(s) = obj.get("builtinParam").and_then(serde_json::Value::as_str) {
            act.builtin_param = s.to_string();
        }
        if let Some(s) = obj.get("programPath").and_then(serde_json::Value::as_str) {
            act.program_path = s.to_string();
        }
        if let Some(s) = obj.get("programArgs").and_then(serde_json::Value::as_str) {
            act.program_args = s.to_string();
        }
        if let Some(s) = obj.get("runMode").and_then(serde_json::Value::as_str) {
            act.run_mode = s.to_string();
        }
        if let Some(s) = obj.get("shellType").and_then(serde_json::Value::as_str) {
            act.shell_type = s.to_string();
        }
        if let Some(s) = obj.get("shellCommand").and_then(serde_json::Value::as_str) {
            act.shell_command = s.to_string();
        }
        if let Some(s) = obj.get("shellWorkingDirMode").and_then(serde_json::Value::as_str) {
            act.shell_working_dir_mode = s.to_string();
        }
        if let Some(s) = obj.get("shellWorkingDir").and_then(serde_json::Value::as_str) {
            act.shell_working_dir = s.to_string();
        }
        if let Some(s) = obj.get("text").and_then(serde_json::Value::as_str) {
            act.text = s.to_string();
        }
        if let Some(b) = obj
            .get("sendTextShiftEnter")
            .or_else(|| obj.get("shiftEnter"))
            .and_then(serde_json::Value::as_bool)
        {
            act.send_text_shift_enter = b;
        }
        Some(act)
    }

    /// 导出与原版 C++ `config.json` 及 GPUI 设置页 100% 兼容的动作 JSON。
    pub fn to_compat_json(&self) -> serde_json::Value {
        serde_json::json!({
            "type": self.action_type as u8,
            "actionType": self.action_type,
            "name": self.name,
            "description": self.description,
            "keyStroke": self.key_stroke.to_display_string(),
            "luaScript": self.lua_script,
            "permissions": self.requested_permissions,
            "builtinCmd": self.builtin_cmd.to_cpp_index(),
            "builtinParam": self.builtin_param,
            "programPath": self.program_path,
            "programArgs": self.program_args,
            "runMode": self.run_mode,
            "shellType": self.shell_type,
            "shellCommand": self.shell_command,
            "shellWorkingDirMode": self.shell_working_dir_mode,
            "shellWorkingDir": self.shell_working_dir,
            "text": self.text,
            "sendTextShiftEnter": self.send_text_shift_enter,
            "shiftEnter": self.send_text_shift_enter,
        })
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

impl GestureMapping {
    pub fn from_json_compat(v: &serde_json::Value) -> Option<Self> {
        let obj = v.as_object()?;
        let code = obj.get("gestureCode")?.as_str()?.trim().to_string();
        if code.is_empty() {
            return None;
        }
        let action = obj
            .get("action")
            .and_then(GestureAction::from_json_compat)
            .unwrap_or_default();
        let id = obj
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| code.clone());
        Some(Self {
            id,
            enabled: obj
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            instant_execute: obj
                .get("instantExecute")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            silent_toast: obj
                .get("silentToast")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            gesture_code: code,
            action,
        })
    }

    pub fn to_compat_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "enabled": self.enabled,
            "instantExecute": self.instant_execute,
            "silentToast": self.silent_toast,
            "gestureCode": self.gesture_code,
            "action": self.action.to_compat_json(),
        })
    }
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

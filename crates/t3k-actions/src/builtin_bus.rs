//! `BuiltinCommandBus` 60+ 项内置命令目录、强类型多态策略分发与 `#435` CloseTab 策略 SSOT。

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_error, t3k_warn};

use crate::constants::{
    MIN_CLAMPED_SPATIAL_CAPTURE_EDGE_PX, VOLUME_FEEDBACK_SOUND_MIN_INTERVAL_MS,
};

/// `#435` 关闭标签页动作 (`Ctrl+W` / `BuiltinCommand::CloseTab`) 策略 SSOT。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum CloseTabFallbackPolicy {
    /// 默认策略 (`#341`)：忠实透传 `Ctrl+W`，仅对 Tools3000 自身无标签窗与极小单窗黑名单升格关窗。
    #[default]
    Passthrough = 0,
    /// 智能关窗：已知现代多标签应用透传 `Ctrl+W`，其余非多标签普通窗口升格直接关窗。
    SmartClose = 1,
}

impl CloseTabFallbackPolicy {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "smart_close" | "smartclose" => Self::SmartClose,
            _ => Self::Passthrough,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passthrough => "passthrough",
            Self::SmartClose => "smart_close",
        }
    }
}

/// Tools3000 自身顶层原生窗口类名统一前缀。
pub fn is_tools3000_ui_class_name(cls: &str) -> bool {
    cls.starts_with("Tools3000_")
}

/// Windows 桌面、任务栏、托盘、系统弹出菜单等壳层窗口类名（所有模式下严禁关窗）。
pub fn is_system_desktop_or_shell_class_name(cls: &str) -> bool {
    matches!(
        cls,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "TrayNotifyWnd"
            | "MSTaskListWClass"
            | "MSTaskSwWClass"
            | "TrayClockWClass"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "TaskListThumbnailWnd"
            | "Progman"
            | "WorkerW"
            | "SHELLDLL_DefView"
            | "SysListView32"
            | "ReBarWindow32"
            | "#32768"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "DV2ControlHost"
    )
}

/// 明确不支持 `Ctrl+W` 关闭标签页的已知无标签单窗宿主专有类名。
pub fn is_non_tabbed_single_window_host_class_name(cls: &str) -> bool {
    matches!(cls, "OrpheusBrowserHost" | "WeChatMainWndForPC")
}

/// 已知现代多标签应用白名单（严禁将通用 `Chrome_WidgetWin_1` 或泛化的 `explorer.exe` 列入白名单）。
pub fn is_known_multi_tab_window(class_name: &str, process_exe: &str) -> bool {
    if matches!(
        class_name,
        "MozillaWindowClass"
            | "CabinetWClass"
            | "Notepad"
            | "PX_WINDOW_CLASS"
            | "SUMATRA_PDF_FRAME"
            | "AcrobatSDIWindow"
            | "Notepad++"
            | "CASCADIA_HOSTING_WINDOW_CLASS"
            | "SunAwtFrame"
            | "classFoxitReader"
            | "classFoxitPhantom"
            | "OpusApp"
            | "XLMAIN"
            | "PPTFrameClass"
            | "TTOTAL_CMD"
            | "dopus.lister"
    ) {
        return true;
    }

    if process_exe.is_empty() {
        return false;
    }
    let leaf = process_exe
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(process_exe)
        .to_ascii_lowercase();

    matches!(
        leaf.as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "opera_gx.exe"
            | "arc.exe"
            | "waterfox.exe"
            | "librewolf.exe"
            | "zen.exe"
            | "360chrome.exe"
            | "360chromex.exe"
            | "360se.exe"
            | "qqbrowser.exe"
            | "sogouexplorer.exe"
            | "centbrowser.exe"
            | "thorium.exe"
            | "floorp.exe"
            | "yandex.exe"
            | "chromium.exe"
            | "maxthon.exe"
            | "dopus.exe"
            | "totalcmd.exe"
            | "totalcmd64.exe"
            | "onecommander.exe"
            | "files.exe"
            | "rustyfiles.exe"
            | "xyplorer.exe"
            | "q-dir.exe"
            | "doublecmd.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "antigravity.exe"
            | "zed.exe"
            | "sublime_text.exe"
            | "notepad++.exe"
            | "windowsterminal.exe"
            | "wezterm-gui.exe"
            | "alacritty.exe"
            | "tabby.exe"
            | "mobaxterm.exe"
            | "xshell.exe"
            | "finalshell.exe"
            | "sumatrapdf.exe"
            | "acrobat.exe"
            | "acrord32.exe"
            | "foxitpdfreader.exe"
            | "foxitpdfeditor.exe"
            | "wps.exe"
            | "et.exe"
            | "wpp.exe"
            | "winword.exe"
            | "excel.exe"
            | "powerpnt.exe"
            | "obsidian.exe"
            | "idea64.exe"
            | "pycharm64.exe"
            | "clion64.exe"
            | "webstorm64.exe"
            | "goland64.exe"
            | "rider64.exe"
            | "datagrip64.exe"
            | "phpstorm64.exe"
            | "studio64.exe"
            | "devenv.exe"
            | "notepad.exe"
            | "typora.exe"
            | "figma.exe"
            | "photoshop.exe"
    )
}

/// `#435` 纯策略裁决：`CloseTab` 动作是否应升格为直接关闭目标窗口。
pub fn should_close_window_for_close_tab_action(
    class_name: &str,
    policy: CloseTabFallbackPolicy,
    process_exe: &str,
) -> bool {
    if is_system_desktop_or_shell_class_name(class_name) {
        return false;
    }
    if is_tools3000_ui_class_name(class_name) {
        return true;
    }
    if is_non_tabbed_single_window_host_class_name(class_name) {
        return true;
    }
    if policy == CloseTabFallbackPolicy::Passthrough {
        return false;
    }
    if class_name.is_empty() && process_exe.is_empty() {
        return false;
    }
    !is_known_multi_tab_window(class_name, process_exe)
}

/// 全局内置命令枚举（数值顺序为全仓持久化 SSOT，只追加不重排，覆盖全部 0..=62 项内置命令）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u16)]
pub enum BuiltinCommand {
    CloseWindow = 0,
    CloseTab = 1,
    MaximizeWindow = 2,
    MinimizeWindow = 3,
    RestoreWindow = 4,
    ShowDesktop = 5,
    SwitchDesktop = 6,
    TaskView = 7,
    LockScreen = 8,
    PauseGestures = 9,
    TakeScreenshot = 10,
    StartRecording = 11,
    RestoreClosedTab = 12,
    ToggleTopmost = 13,
    ToggleWindowTransparency = 14,
    WebSearch = 15,
    ToggleSearch = 16,
    ShowRadialMenuReserved = 17,
    PasteAsPin = 18,
    MediaNext = 19,
    MediaPrev = 20,
    MediaPlayPause = 21,
    VolumeUp = 22,
    VolumeDown = 23,
    VolumeMute = 24,
    PrevVirtualDesktop = 25,
    NextVirtualDesktop = 26,
    DeleteKey = 27,
    BackspaceKey = 28,
    BrightnessUp = 29,
    BrightnessDown = 30,
    QuickTranslate = 31,
    WindowKitNextZone = 32,
    WindowKitPrevZone = 33,
    WindowKitRestoreZone = 34,
    WindowKitMoveNextMonitor = 35,
    WindowKitMinimizeToTray = 36,
    WindowKitQuickSwitch = 37,
    WindowKitOpenLayoutEditor = 38,
    WindowKitApplyLayout = 39,
    WindowKitLaunchWorkspace = 40,
    WindowKitStartWorkspaceCapture = 41,
    WindowKitRestoreAllTray = 42,
    WindowKitRescueOffscreen = 43,
    AppVolumeUp = 44,
    AppVolumeDown = 45,
    AppVolumeMute = 46,
    ShowStartMenu = 47,
    ScrollToTop = 48,
    ScrollToBottom = 49,
    DisableGesturesForCurrentApp = 50,
    TranslateInPlaceReplace = 51,
    OpenSuperPanel = 52,
    CaptureRegionOcr = 53,
    CaptureRegionTranslate = 54,
    ExecuteWorkflow = 55,
    OpenTodo = 56,
    ToggleScreenAnnotator = 57,
    ConvertChineseScript = 58,
    CaptureRegionOcrSilentCopy = 59,
    TakeScreenshotFromGestureBounds = 60,
    CaptureRegionOcrSilentCopyFromGestureBounds = 61,
    ToggleDesktopIcons = 62,
    FileLocksmith = 63,
    QuickLook = 64,
}

/// 单项内置命令的静态元数据描述。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinCommandMeta {
    pub index: u16,
    pub code: &'static str,
    pub category: &'static str,
    pub active: bool,
    pub window_management: bool,
    pub repeatable: bool,
}

/// 全部内置命令元数据单一事实源目录（63 个稳定槽位，62 项活跃 + 1 项已退役占位，满足 >= 60 项内置命令契约）。
pub const BUILTIN_COMMAND_CATALOG: &[BuiltinCommandMeta] = &[
    BuiltinCommandMeta { index: 0, code: "builtin.close_window", category: "window", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 1, code: "builtin.close_tab", category: "window", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 2, code: "builtin.maximize_window", category: "window", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 3, code: "builtin.minimize_window", category: "window", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 4, code: "builtin.restore_window", category: "window", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 5, code: "builtin.show_desktop", category: "system", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 6, code: "builtin.switch_desktop", category: "desktop", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 7, code: "builtin.task_view", category: "desktop", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 8, code: "builtin.lock_screen", category: "system", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 9, code: "builtin.pause_gestures", category: "gesture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 10, code: "builtin.screenshot", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 11, code: "builtin.start_recording", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 12, code: "builtin.restore_closed_tab", category: "window", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 13, code: "builtin.toggle_topmost", category: "window", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 14, code: "builtin.toggle_transparency", category: "window", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 15, code: "builtin.web_search", category: "search", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 16, code: "builtin.toggle_search", category: "search", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 17, code: "builtin.radial_menu_reserved", category: "reserved", active: false, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 18, code: "builtin.paste_as_pin", category: "clipboard", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 19, code: "builtin.media_next", category: "media", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 20, code: "builtin.media_prev", category: "media", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 21, code: "builtin.media_play_pause", category: "media", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 22, code: "builtin.volume_up", category: "audio", active: true, window_management: false, repeatable: true },
    BuiltinCommandMeta { index: 23, code: "builtin.volume_down", category: "audio", active: true, window_management: false, repeatable: true },
    BuiltinCommandMeta { index: 24, code: "builtin.volume_mute", category: "audio", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 25, code: "builtin.prev_virtual_desktop", category: "desktop", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 26, code: "builtin.next_virtual_desktop", category: "desktop", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 27, code: "builtin.delete_key", category: "input", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 28, code: "builtin.backspace_key", category: "input", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 29, code: "builtin.brightness_up", category: "display", active: true, window_management: false, repeatable: true },
    BuiltinCommandMeta { index: 30, code: "builtin.brightness_down", category: "display", active: true, window_management: false, repeatable: true },
    BuiltinCommandMeta { index: 31, code: "builtin.quick_translate", category: "translate", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 32, code: "builtin.windowkit_next_zone", category: "windowkit", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 33, code: "builtin.windowkit_prev_zone", category: "windowkit", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 34, code: "builtin.windowkit_restore_zone", category: "windowkit", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 35, code: "builtin.windowkit_move_next_monitor", category: "windowkit", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 36, code: "builtin.windowkit_minimize_to_tray", category: "windowkit", active: true, window_management: true, repeatable: false },
    BuiltinCommandMeta { index: 37, code: "builtin.window_quick_switch", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 38, code: "builtin.windowkit_open_layout_editor", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 39, code: "builtin.windowkit_apply_layout", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 40, code: "builtin.windowkit_launch_workspace", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 41, code: "builtin.windowkit_start_workspace_capture", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 42, code: "builtin.windowkit_restore_all_tray", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 43, code: "builtin.windowkit_rescue_offscreen", category: "windowkit", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 44, code: "builtin.app_volume_up", category: "audio", active: true, window_management: false, repeatable: true },
    BuiltinCommandMeta { index: 45, code: "builtin.app_volume_down", category: "audio", active: true, window_management: false, repeatable: true },
    BuiltinCommandMeta { index: 46, code: "builtin.app_volume_mute", category: "audio", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 47, code: "builtin.show_start_menu", category: "system", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 48, code: "builtin.scroll_to_top", category: "scroll", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 49, code: "builtin.scroll_to_bottom", category: "scroll", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 50, code: "builtin.disable_gestures_for_current_app", category: "gesture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 51, code: "builtin.translate_in_place_replace", category: "translate", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 52, code: "builtin.open_super_panel", category: "actions", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 53, code: "builtin.capture_region_ocr", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 54, code: "builtin.capture_region_translate", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 55, code: "builtin.execute_workflow", category: "actions", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 56, code: "builtin.open_todo", category: "todo", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 57, code: "builtin.toggle_screen_annotator", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 58, code: "builtin.convert_chinese_script", category: "translate", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 59, code: "builtin.capture_region_ocr_silent_copy", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 60, code: "builtin.take_screenshot_from_gesture_bounds", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 61, code: "builtin.capture_region_ocr_silent_copy_from_gesture_bounds", category: "capture", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 62, code: "builtin.toggle_desktop_icons", category: "system", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 63, code: "builtin.file_locksmith", category: "system", active: true, window_management: false, repeatable: false },
    BuiltinCommandMeta { index: 64, code: "builtin.quicklook", category: "system", active: true, window_management: false, repeatable: false },
];

impl BuiltinCommand {
    pub fn from_index(index: u16) -> Option<Self> {
        match index {
            0 => Some(Self::CloseWindow),
            1 => Some(Self::CloseTab),
            2 => Some(Self::MaximizeWindow),
            3 => Some(Self::MinimizeWindow),
            4 => Some(Self::RestoreWindow),
            5 => Some(Self::ShowDesktop),
            6 => Some(Self::SwitchDesktop),
            7 => Some(Self::TaskView),
            8 => Some(Self::LockScreen),
            9 => Some(Self::PauseGestures),
            10 => Some(Self::TakeScreenshot),
            11 => Some(Self::StartRecording),
            12 => Some(Self::RestoreClosedTab),
            13 => Some(Self::ToggleTopmost),
            14 => Some(Self::ToggleWindowTransparency),
            15 => Some(Self::WebSearch),
            16 => Some(Self::ToggleSearch),
            17 => Some(Self::ShowRadialMenuReserved),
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
            53 => Some(Self::CaptureRegionOcr),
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
            _ => None,
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        let trimmed = code.trim();
        BUILTIN_COMMAND_CATALOG
            .iter()
            .find(|m| m.code == trimmed)
            .and_then(|m| Self::from_index(m.index))
    }

    pub fn meta(self) -> &'static BuiltinCommandMeta {
        &BUILTIN_COMMAND_CATALOG[self as usize]
    }
}

/// 跨显示器空间矩形（兼容负坐标虚拟桌面）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 纯几何策略（SSOT）：校验原始手势轨迹包围盒、按 DPI 安全外扩并钳位至虚拟屏幕边界。
pub fn normalize_spatial_capture_rect(
    raw_bounds: ScreenRectPx,
    virtual_screen_bounds: ScreenRectPx,
    dpi_scale: f64,
    min_edge_dp: i32,
    padding_dp: i32,
) -> Option<ScreenRectPx> {
    if virtual_screen_bounds.right <= virtual_screen_bounds.left
        || virtual_screen_bounds.bottom <= virtual_screen_bounds.top
    {
        return None;
    }
    if raw_bounds.right <= raw_bounds.left || raw_bounds.bottom <= raw_bounds.top {
        return None;
    }
    let safe_scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };

    let raw_w = i64::from(raw_bounds.right) - i64::from(raw_bounds.left);
    let raw_h = i64::from(raw_bounds.bottom) - i64::from(raw_bounds.top);
    if min_edge_dp > 0 {
        let min_edge_px = f64::from(min_edge_dp) * safe_scale;
        if (raw_w as f64) < min_edge_px - 1e-6 || (raw_h as f64) < min_edge_px - 1e-6 {
            return None;
        }
    }

    let pad_px = if padding_dp > 0 {
        (f64::from(padding_dp) * safe_scale).round() as i64
    } else {
        0
    };
    let v_left = i64::from(virtual_screen_bounds.left);
    let v_top = i64::from(virtual_screen_bounds.top);
    let v_right = i64::from(virtual_screen_bounds.right);
    let v_bottom = i64::from(virtual_screen_bounds.bottom);

    let left = (i64::from(raw_bounds.left) - pad_px).clamp(v_left, v_right);
    let top = (i64::from(raw_bounds.top) - pad_px).clamp(v_top, v_bottom);
    let right = (i64::from(raw_bounds.right) + pad_px).clamp(v_left, v_right);
    let bottom = (i64::from(raw_bounds.bottom) + pad_px).clamp(v_top, v_bottom);

    let min_clamped = if min_edge_dp > 0 {
        i64::from(MIN_CLAMPED_SPATIAL_CAPTURE_EDGE_PX)
    } else {
        1
    };
    if (right - left) < min_clamped || (bottom - top) < min_clamped {
        return None;
    }
    Some(ScreenRectPx {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
    })
}

/// 音量调节提示音 150ms 节流纯策略。
pub const fn should_play_volume_feedback_sound(
    enabled: bool,
    muted: bool,
    now_ms: u64,
    last_played_ms: u64,
) -> bool {
    if !enabled || muted {
        return false;
    }
    if last_played_ms == 0 || now_ms < last_played_ms {
        return true;
    }
    now_ms - last_played_ms >= VOLUME_FEEDBACK_SOUND_MIN_INTERVAL_MS
}

/// 根据选中文本与搜索引擎构造安全的网页搜索或直达 URL。
pub fn build_web_search_url(raw_text: &str, engine: &str) -> String {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let has_ws = trimmed.chars().any(char::is_whitespace);
    let low = trimmed.to_ascii_lowercase();
    if !has_ws && (low.starts_with("http://") || low.starts_with("https://")) {
        return trimmed.to_string();
    }
    let prefix = match engine.trim().to_ascii_lowercase().as_str() {
        "google" => "https://www.google.com/search?q=",
        "baidu" => "https://www.baidu.com/s?wd=",
        "duckduckgo" => "https://duckduckgo.com/?q=",
        _ => "https://www.bing.com/search?q=",
    };
    format!("{prefix}{}", crate::text_transforms::url_encode_utf8(trimmed))
}

/// 内置命令执行上下文。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandExecutionContext {
    pub target_window_hwnd: usize,
    pub target_class_name: String,
    pub target_process_exe: String,
    pub param: String,
    pub prefer_foreground_window: bool,
    pub spatial_bounds: Option<ScreenRectPx>,
    pub spatial_dpi_scale: f64,
    #[serde(default)]
    pub cursor_pos: Option<(i32, i32)>,
}

/// 内置命令执行结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandDispatchOutcome {
    pub dispatched: bool,
    pub command_index: u16,
    pub command_code: String,
    pub note: String,
}

/// 强类型多态命令处理器抽象接口（Strategy Pattern）。
pub trait BuiltinCommandHandler: Send + Sync {
    fn execute(&self, ctx: &CommandExecutionContext) -> Result<String, String>;
}

/// 便捷闭包命令处理器适配器。
pub struct FnCommandHandler<F>(pub F);

impl<F> BuiltinCommandHandler for FnCommandHandler<F>
where
    F: Fn(&CommandExecutionContext) -> Result<String, String> + Send + Sync,
{
    fn execute(&self, ctx: &CommandExecutionContext) -> Result<String, String> {
        (self.0)(ctx)
    }
}

/// 全进程统一内置命令总线（O(1) 策略表分发 + 零连坐异常隔离屏障）。
pub struct BuiltinCommandBus {
    handlers: RwLock<HashMap<BuiltinCommand, Arc<dyn BuiltinCommandHandler>>>,
    close_tab_policy: AtomicU8,
    volume_sound_enabled: AtomicBool,
    last_volume_sound_ms: AtomicU64,
}

impl Default for BuiltinCommandBus {
    fn default() -> Self {
        Self::new()
    }
}

impl BuiltinCommandBus {
    pub fn new() -> Self {
        Self {
            handlers: RwLock::new(HashMap::new()),
            close_tab_policy: AtomicU8::new(CloseTabFallbackPolicy::Passthrough as u8),
            volume_sound_enabled: AtomicBool::new(false),
            last_volume_sound_ms: AtomicU64::new(0),
        }
    }

    pub fn register_handler(
        &self,
        cmd: BuiltinCommand,
        handler: Arc<dyn BuiltinCommandHandler>,
    ) {
        let mut g = match self.handlers.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        g.insert(cmd, handler);
    }

    pub fn register_fn<F>(&self, cmd: BuiltinCommand, func: F)
    where
        F: Fn(&CommandExecutionContext) -> Result<String, String> + Send + Sync + 'static,
    {
        self.register_handler(cmd, Arc::new(FnCommandHandler(func)));
    }

    pub fn unregister_handler(&self, cmd: BuiltinCommand) {
        let mut g = match self.handlers.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        g.remove(&cmd);
    }

    pub fn has_handler(&self, cmd: BuiltinCommand) -> bool {
        let g = match self.handlers.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        g.contains_key(&cmd)
    }

    pub fn set_close_tab_fallback_policy(&self, policy: CloseTabFallbackPolicy) {
        self.close_tab_policy.store(policy as u8, Ordering::Release);
    }

    pub fn close_tab_fallback_policy(&self) -> CloseTabFallbackPolicy {
        if self.close_tab_policy.load(Ordering::Acquire) == CloseTabFallbackPolicy::SmartClose as u8
        {
            CloseTabFallbackPolicy::SmartClose
        } else {
            CloseTabFallbackPolicy::Passthrough
        }
    }

    pub fn set_volume_feedback_sound_enabled(&self, enabled: bool) {
        self.volume_sound_enabled.store(enabled, Ordering::Release);
    }

    pub fn is_volume_feedback_sound_enabled(&self) -> bool {
        self.volume_sound_enabled.load(Ordering::Acquire)
    }

    pub fn try_consume_volume_sound_quota(&self, muted: bool, now_ms: u64) -> bool {
        let enabled = self.is_volume_feedback_sound_enabled();
        let prev = self.last_volume_sound_ms.load(Ordering::Acquire);
        if !should_play_volume_feedback_sound(enabled, muted, now_ms, prev) {
            return false;
        }
        self.last_volume_sound_ms
            .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// 零连坐异常隔离分发：受保护系统外壳窗口拦截、`#435` CloseTab 策略决策与 `catch_unwind` 屏障。
    pub fn execute(
        &self,
        cmd: BuiltinCommand,
        ctx: &CommandExecutionContext,
    ) -> CommandDispatchOutcome {
        let meta = cmd.meta();
        if !meta.active {
            return CommandDispatchOutcome {
                dispatched: false,
                command_index: meta.index,
                command_code: meta.code.to_string(),
                note: "retired_command_slot".to_string(),
            };
        }

        if meta.window_management && is_system_desktop_or_shell_class_name(&ctx.target_class_name) {
            return CommandDispatchOutcome {
                dispatched: false,
                command_index: meta.index,
                command_code: meta.code.to_string(),
                note: "blocked_protected_system_shell".to_string(),
            };
        }

        let handler_opt = {
            let g = match self.handlers.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            g.get(&cmd).cloned()
        };

        if let Some(handler) = handler_opt {
            match catch_unwind(AssertUnwindSafe(|| handler.execute(ctx))) {
                Ok(Ok(note)) => {
                    return CommandDispatchOutcome {
                        dispatched: true,
                        command_index: meta.index,
                        command_code: meta.code.to_string(),
                        note,
                    };
                }
                Ok(Err(err)) => {
                    t3k_warn!(
                        "[WARN] BuiltinCommandBus handler error: cmd={} err={}",
                        meta.code,
                        err
                    );
                    return CommandDispatchOutcome {
                        dispatched: false,
                        command_index: meta.index,
                        command_code: meta.code.to_string(),
                        note: err,
                    };
                }
                Err(_) => {
                    t3k_error!(
                        "[ERROR] BuiltinCommandBus caught panic in handler: cmd={}",
                        meta.code
                    );
                    return CommandDispatchOutcome {
                        dispatched: false,
                        command_index: meta.index,
                        command_code: meta.code.to_string(),
                        note: "handler_panicked".to_string(),
                    };
                }
            }
        }

        // 未注册自定义处理器时，对 CloseTab 输出确定性 #435 策略路由计划
        if cmd == BuiltinCommand::CloseTab {
            let escalate = should_close_window_for_close_tab_action(
                &ctx.target_class_name,
                self.close_tab_fallback_policy(),
                &ctx.target_process_exe,
            );
            return CommandDispatchOutcome {
                dispatched: true,
                command_index: meta.index,
                command_code: meta.code.to_string(),
                note: if escalate {
                    "close_tab_escalate_close_window".to_string()
                } else {
                    "close_tab_passthrough_ctrl_w".to_string()
                },
            };
        }

        CommandDispatchOutcome {
            dispatched: false,
            command_index: meta.index,
            command_code: meta.code.to_string(),
            note: "no_handler_registered".to_string(),
        }
    }
}

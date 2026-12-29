//! `t3k-tray` 不可变常量单一事实源 (SSOT)。

/// 模块唯一标识符与配置段根路径。
pub const MODULE_ID: &str = "tray";
pub const CONFIG_SECTION_POINTER: &str = "/tray";

/// Win32 托盘消息与定时器 ID（与原 C++ TrayIcon.h 1:1 对齐）。
pub const WM_USER_BASE: u32 = 0x0400;
pub const WM_TRAYICON: u32 = WM_USER_BASE + 100;
pub const NIN_SELECT: u32 = WM_USER_BASE;
pub const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
pub const WM_MOUSEMOVE_MSG: u32 = 0x0200;
pub const WM_LBUTTONUP_MSG: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK_MSG: u32 = 0x0203;
pub const WM_RBUTTONUP_MSG: u32 = 0x0205;
pub const WM_MBUTTONUP_MSG: u32 = 0x0208;
pub const WM_CONTEXTMENU_MSG: u32 = 0x007B;

pub const TIMER_ID_TRAY_RETRY: usize = 2001;
pub const TRAY_RETRY_INTERVAL_MS: u32 = 2000;
pub const TRAY_ICON_UID: u32 = 1;

/// 嵌入 EXE 的多主题图标资源 ID（1:1 对齐 `main:src/resource.h` 与 `Tools3000.rc`）。
pub const IDI_APP_ICON: u16 = 101;
pub const IDI_TRAY_LIGHT_ICON: u16 = 102;
pub const IDI_TRAY_DARK_ICON: u16 = 103;
pub const IDI_TRAY_COLOR_ICON: u16 = 104;

/// Explorer 崩溃重启广播消息名（用于自动重建系统托盘图标）。
pub const TASKBAR_CREATED_MESSAGE_NAME: &str = "TaskbarCreated";

/// 托盘左键单击触发截图/录屏/OCR 前等待系统 Tooltip 气泡彻底消散的让帧窗口（毫秒）。
/// 防止 Windows 托盘黑色悬浮提示框被直接冻结进桌面截屏底图。
pub const TRAY_TOOLTIP_CLEAR_DELAY_MS: u32 = 35;

/// 托盘孪生消息与点击防抖时间窗口（毫秒）。
pub const RIGHT_CLICK_TWIN_DEDUP_MS: u64 = 350;
pub const LEFT_CLICK_TWIN_DEDUP_MS: u64 = 50;
pub const LEFT_CLICK_OPEN_DEBOUNCE_MS: u64 = 180;
pub const LEFT_CLICK_FEATURE_DEBOUNCE_MS: u64 = 220;
pub const SYNTHETIC_DBLCLICK_MIN_GAP_MS: u64 = 55;
pub const SYNTHETIC_DBLCLICK_MIN_SYS_MS: u32 = 250;
pub const SYNTHETIC_DBLCLICK_MAX_SYS_MS: u32 = 800;
pub const THEME_REFRESH_THROTTLE_MS: u64 = 2000;

/// 多屏锚点决议与边界校正几何阈值（像素）。
pub const DEFAULT_MAX_CURSOR_DEVIATION_PX: i32 = 180;
pub const DEFAULT_ICON_HIT_TOLERANCE_PX: i32 = 64;
pub const MONITOR_SEAM_SNAP_TOLERANCE_PX: i32 = 8;
pub const ICON_RECT_INFLATE_PX: i32 = 12;
pub const DEFAULT_TRAY_MENU_MARGIN_DIP: i32 = 8;

/// 默认通知提示气泡超时（毫秒）与缓冲上限。
pub const DEFAULT_NOTIFICATION_TIMEOUT_MS: u32 = 3000;
pub const NOTIFYICON_TIP_MAX_CHARS: usize = 127;
pub const NOTIFYICON_INFO_MAX_CHARS: usize = 255;
pub const NOTIFYICON_INFO_TITLE_MAX_CHARS: usize = 63;

/// 默认左键单击动作与默认快捷功能。
pub const DEFAULT_LEFT_CLICK_ACTION: &str = "double_click";
pub const DEFAULT_LEFT_CLICK_FEATURE: &str = "screenshot";
pub const DEFAULT_TRAY_ICON_THEME: &str = "system";

/// 任务栏与托盘溢出区窗口类名白名单。
pub const TASKBAR_AND_OVERFLOW_CLASS_NAMES: [&str; 8] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "TrayNotifyWnd",
    "SysPager",
    "ToolbarWindow32",
];

pub const XAML_CONTENT_BRIDGE_CLASS: &str = "Windows.UI.Composition.DesktopWindowContentBridge";

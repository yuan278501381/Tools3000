//! `t3k-keycast` 不可变常量单一事实源 (SSOT)。

/// 模块唯一标识符与配置段根路径。
pub const MODULE_ID: &str = "keycast";
pub const CONFIG_SECTION_POINTER: &str = "/keycast";
pub const TOGGLE_HOTKEY_ACTION_ID: &str = "keycast.toggle";

/// 96 DPI 基准尺寸与安全边距。
pub const BASE_WIDTH_PX: i32 = 800;
pub const BASE_HEIGHT_PX: i32 = 160;
pub const BASE_BOTTOM_MARGIN_PX: i32 = 64;
pub const DEFAULT_FONT_SIZE_PX: i32 = 36;
pub const MIN_FONT_SIZE_PX: i32 = 12;
pub const MAX_FONT_SIZE_PX: i32 = 120;

pub const BASE_MARGIN_X_DIP: f32 = 32.0;
pub const BASE_MARGIN_Y_DIP: f32 = 42.0;
pub const DOCKED_MARGIN_X_DIP: f32 = 8.0;
pub const DOCKED_MARGIN_Y_DIP: f32 = 12.0;
pub const MIN_OFFSET_PX: i32 = -300;
pub const MAX_OFFSET_PX: i32 = 300;

/// 透明度与动效时间窗边界。
pub const DEFAULT_OPACITY_PERCENT: i32 = 80;
pub const MIN_OPACITY_PERCENT: i32 = 20;
pub const MAX_OPACITY_PERCENT: i32 = 100;
pub const DEFAULT_MODIFIER_KEYCAP_OPACITY: i32 = 50;
pub const MIN_MODIFIER_KEYCAP_OPACITY: i32 = 0;
pub const MAX_MODIFIER_KEYCAP_OPACITY: i32 = 100;

pub const DEFAULT_MERGE_TIMEOUT_MS: u64 = 1200;
pub const MIN_MERGE_TIMEOUT_MS: u64 = 100;
pub const MAX_MERGE_TIMEOUT_MS: u64 = 10_000;

pub const DEFAULT_DISPLAY_DURATION_MS: u64 = 2500;
pub const MIN_DISPLAY_DURATION_MS: u64 = 200;
pub const MAX_DISPLAY_DURATION_MS: u64 = 30_000;

pub const DEFAULT_PREVIEW_DURATION_MS: u64 = 1500;
pub const MIN_PREVIEW_DURATION_MS: u64 = 500;
pub const MAX_PREVIEW_DURATION_MS: u64 = 5000;
pub const DEFAULT_PREVIEW_SAMPLE_COMBO: &str = "Ctrl + Shift + K";

/// 活跃行队列容量上限（超过 3 行将首行转入消融退场，超过 4 行立即裁剪防堆积）。
pub const MAX_ACTIVE_ROWS: usize = 3;
pub const HARD_MAX_ROWS: usize = 4;

/// 物理动画帧步长安全范围（秒）与消融归零阈值。
pub const MIN_ANIM_DT_SEC: f32 = 0.001;
pub const MAX_ANIM_DT_SEC: f32 = 0.05;
pub const ROW_VISIBLE_OPACITY_THRESHOLD: f32 = 0.01;

/// 录屏选区停靠最小有效尺寸（像素）。
pub const MIN_DOCK_REGION_WIDTH: i32 = 100;
pub const MIN_DOCK_REGION_HEIGHT: i32 = 80;

/// WCAG 对比度基线阈值。
pub const WCAG_AA_CONTRAST_RATIO: f32 = 4.5;
pub const WCAG_AAA_CONTRAST_RATIO: f32 = 7.0;

/// Win32 密码编辑框样式与查询消息常量。
pub const ES_PASSWORD_STYLE: u32 = 0x0020;
pub const EM_GETPASSWORDCHAR_MSG: u32 = 0x00D2;
pub const PASSWORD_PROBE_TIMEOUT_MS: u32 = 15;

/// 3x3 九宫格规范位置字符串表（与原 C++ KeycastStyle.h 1:1 对齐）。
pub const CANONICAL_POSITIONS: [&str; 9] = [
    "top_left",
    "top_center",
    "top_right",
    "middle_left",
    "center",
    "middle_right",
    "bottom_left",
    "bottom_center",
    "bottom_right",
];

/// 内置隐私静音敏感进程表（密码管理器、远程桌面、系统凭据与 UAC 提权对话）。
pub const DEFAULT_PRIVACY_EXCLUDED_PROCESSES: [&str; 11] = [
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "enpass.exe",
    "lastpass.exe",
    "roboform.exe",
    "dashlane.exe",
    "mstsc.exe",
    "credentialuibroker.exe",
    "consent.exe",
];

/// 允许保持回显的截图/系统辅助浮层窗口类名前缀或完整类名。
pub const ALLOWED_OVERLAY_CLASS_SUBSTRINGS: [&str; 4] = [
    "ScreenClip",
    "Snipping",
    "ScreenSketch",
    "Qt",
];

pub const ALLOWED_OVERLAY_EXACT_CLASSES: [&str; 4] = [
    "Windows.UI.Core.CoreWindow",
    "Snipaste",
    "WeChatMainWndForPC",
    "TXGuiFoundation",
];

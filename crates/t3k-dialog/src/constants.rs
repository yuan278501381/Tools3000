//! `t3k-dialog` 领域不可变常量定义（零魔术字面量，SSOT）。

/// 模块唯一标识符。
pub const DIALOG_MODULE_ID: &str = "dialog";
/// 模块多语言命名空间。
pub const DIALOG_I18N_NAMESPACE: &str = "dialog";
/// 配置根 JSON Pointer。
pub const DIALOG_CONFIG_POINTER: &str = "/dialog";
/// 配置 Schema 版本号。
pub const DIALOG_CONFIG_SCHEMA_VERSION: u32 = 1;

/// 默认快速跳转热键（对话框作用域）。
pub const DEFAULT_QUICK_JUMP_HOTKEY: &str = "Ctrl+G";
/// 默认内嵌搜索热键（对话框作用域）。
pub const DEFAULT_INLINE_SEARCH_HOTKEY: &str = "Ctrl+Shift+G";
/// 默认丝带浮层停靠位置。
pub const DEFAULT_RIBBON_POSITION: &str = "top-right";

/// 全局最近使用路径最大保留条数。
pub const MAX_RECENT_PATHS: usize = 20;
/// 系统最近位置每个数据源默认上限。
pub const MAX_SYSTEM_RECENT_PER_SOURCE: usize = 20;
/// 注册表 MRUListEx 索引解析上限。
pub const MAX_MRU_INDICES: usize = 1024;
/// LastVisitedPidlMRU 可执行文件名字符上限。
pub const MAX_LAST_VISITED_EXE_CHARS: usize = 520;
/// MS-SHLLINK 头部固定字节数 (`0x4C`)。
pub const SHELL_LINK_HEADER_SIZE: usize = 0x4C;
/// MS-SHLLINK `HasLinkTargetIDList` 标志位。
pub const SHELL_LINK_FLAG_HAS_ID_LIST: u32 = 0x0000_0001;
/// MS-SHLLINK LinkCLSID `{00021401-0000-0000-C000-000000000046}`（小端序）。
pub const SHELL_LINK_CLSID_LE: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// DPI 缩放钳制范围。
pub const MIN_DIALOG_DPI_SCALE: f32 = 0.75;
pub const MAX_DIALOG_DPI_SCALE: f32 = 4.0;

/// 顶部停靠丝带预留标题栏左侧图标+标题宽度（逻辑像素）。
pub const RIBBON_TOP_LEFT_RESERVE_DP: f32 = 112.0;
/// 顶部停靠丝带预留右上角三键宽度（逻辑像素）。
pub const RIBBON_TOP_RIGHT_RESERVE_DP: f32 = 145.0;
/// 底部停靠丝带左右视觉边距（逻辑像素）。
pub const RIBBON_BOTTOM_SIDE_MARGIN_DP: f32 = 10.0;
/// 丝带最小可用水平宽度（逻辑像素）。
pub const RIBBON_MIN_AVAILABLE_WIDTH_DP: f32 = 64.0;
/// 顶部丝带距离对话框顶边偏移（逻辑像素）。
pub const RIBBON_TOP_OFFSET_DP: f32 = 3.0;
/// 底部丝带距离对话框底边间隙（逻辑像素）。
pub const RIBBON_BOTTOM_GAP_DP: f32 = 4.0;

/// 非标文件对话框逻辑宽高最小门槛（防小弹窗误挂）。
pub const NON_STANDARD_DIALOG_MIN_LOGICAL_WIDTH_DP: f32 = 460.0;
pub const NON_STANDARD_DIALOG_MIN_LOGICAL_HEIGHT_DP: f32 = 300.0;

/// Listary 风格切窗自动同步（Auto-Switch）时间窗与宿主焦点重定向容差。
pub const AUTO_SWITCH_MAX_WINDOW_MS: u64 = 120_000;
pub const AUTO_SWITCH_OWNER_REDIRECT_GRACE_MS: u64 = 250;

/// WinEvent 常量（对齐 `winuser.h`）。
pub const EVENT_OBJECT_INVOKED: u32 = 0x8013;
pub const CHILDID_SELF: i32 = 0;

/// 安全路径探测默认超时（毫秒）。
pub const DIALOG_SAFE_PROBE_TIMEOUT_MS: u32 = 200;

/// 跨进程对话框消息发送超时（毫秒）。
pub const DIALOG_CROSS_PROCESS_TIMEOUT_MS: u32 = 150;
/// 跨进程控件文本读取超时（毫秒）。
pub const DIALOG_TEXT_READ_TIMEOUT_MS: u32 = 80;
/// 标准对话框导航到位轮询步进（毫秒）。
pub const DIALOG_NAV_VERIFY_STEP_MS: u64 = 20;
/// 非标对话框导航到位轮询步进（毫秒）。
pub const DIALOG_NON_STD_VERIFY_STEP_MS: u64 = 25;

/// 非标对话框有界 UIA BFS 节点硬预算（严禁突破 <= 96 上限）。
pub const NON_STD_UIA_MAX_VISITED_NODES: u32 = 96;
/// 非标对话框有界 UIA 最大遍历深度。
pub const NON_STD_UIA_MAX_WALK_DEPTH: u32 = 6;
/// 非标对话框最多采集的 Edit 候选个数。
pub const NON_STD_UIA_MAX_EDIT_CANDIDATES: usize = 16;

/// Windows Recent 目录枚举与扫描上限。
pub const MAX_RECENT_SHORTCUTS_ENUMERATED: usize = 8192;
pub const RECENT_SHORTCUT_SCAN_FACTOR: usize = 4;
pub const MAX_RECENT_SHORTCUT_BYTES: usize = 1_048_576;
pub const MAX_REGISTRY_VALUE_BYTES: usize = 262_144;
/// Windows 最近位置缓存默认有效期（毫秒）。
pub const SYSTEM_RECENT_CACHE_TTL_MS: u64 = 5_000;

/// `Win32ExplorerTracker` 节流与轮询间隔（毫秒）。
pub const TRACKER_MIN_REFRESH_INTERVAL_MS: u64 = 180;
pub const TRACKER_ACTIVE_POLLING_INTERVAL_MS: u64 = 1_500;

/// XYplorer WM_COPYDATA 远程脚本指令常量。
pub const XYPLORER_COPYDATA_TAG: usize = 4_194_305;
pub const XYPLORER_COPYDATA_TIMEOUT_MS: u32 = 250;
pub const XYPLORER_MAX_REPLY_BYTES: usize = 1_048_576;

/// Arke v1 命名管道与 WM_COPYDATA 常量 (`"ARKE"` 小端序)。
pub const ARKE_COPYDATA_TAG: usize = 0x454B_5241;
pub const ARKE_COPYDATA_TIMEOUT_MS: u32 = 600;
pub const ARKE_MAX_REPLY_BYTES: usize = 4 * 1024 * 1024;

/// Directory Opus `dopusrt.exe /info` 超时（毫秒）。
pub const DOPUS_QUERY_TIMEOUT_MS: u32 = 220;

/// 标准 Win32 文件对话框控件 ID 常量。
pub const CTRL_ID_OK: i32 = 1;
pub const CTRL_ID_CANCEL: i32 = 2;
pub const CTRL_ID_ALT_OK: i32 = 0x0400;
pub const CTRL_ID_LST1: i32 = 1120;
pub const CTRL_ID_FILE_TYPE_COMBO: i32 = 1136;
pub const CTRL_ID_LOOK_IN_COMBO: i32 = 1137;
pub const CTRL_ID_FILE_NAME_COMBO: i32 = 1148;
pub const CTRL_ID_FILE_NAME_EDIT: i32 = 1152;
pub const CTRL_ID_ADDRESS_EDIT: i32 = 41477;
pub const CTRL_ID_APPLY_BUTTON: i32 = 12321;
pub const CTRL_ID_BACK_BUTTON: i32 = 12323;
pub const CTRL_ID_WIZARD_BACK_1002: i32 = 1002;
pub const CTRL_ID_WIZARD_BACK_1028: i32 = 1028;
pub const CTRL_ID_WIZARD_BACK_1044: i32 = 1044;

/// 15 项核心 `dialog.*` RPC 方法名（单一事实源，100% 对齐 `src/dialog/PluginEntry.cpp`）。
pub const RPC_DIALOG_GET_CONFIG: &str = "dialog.getConfig";
pub const RPC_DIALOG_UPDATE_CONFIG: &str = "dialog.updateConfig";
pub const RPC_DIALOG_BROWSE_DIRECTORY: &str = "dialog.browseDirectory";
pub const RPC_DIALOG_GET_FAVORITES: &str = "dialog.getFavorites";
pub const RPC_DIALOG_SET_FAVORITES: &str = "dialog.setFavorites";
pub const RPC_DIALOG_ADD_FAVORITE: &str = "dialog.addFavorite";
pub const RPC_DIALOG_REMOVE_FAVORITE: &str = "dialog.removeFavorite";
pub const RPC_DIALOG_GET_APP_MEMORIES: &str = "dialog.getAppMemories";
pub const RPC_DIALOG_SET_APP_FIXED_WORKSPACE: &str = "dialog.setAppFixedWorkspace";
pub const RPC_DIALOG_REMOVE_APP_MEMORY: &str = "dialog.removeAppMemory";
pub const RPC_DIALOG_CLEAR_APP_MEMORIES: &str = "dialog.clearAppMemories";
pub const RPC_DIALOG_GET_BLACKLIST: &str = "dialog.getBlacklist";
pub const RPC_DIALOG_SET_BLACKLIST: &str = "dialog.setBlacklist";
pub const RPC_DIALOG_INSPECT_WINDOW: &str = "dialog.inspectWindow";
pub const RPC_DIALOG_NAVIGATE_TO_FOLDER: &str = "dialog.navigateToFolder";

/// 全部 15 项核心 RPC 方法清单。
pub const DIALOG_RPC_METHODS: [&str; 15] = [
    RPC_DIALOG_GET_CONFIG,
    RPC_DIALOG_UPDATE_CONFIG,
    RPC_DIALOG_BROWSE_DIRECTORY,
    RPC_DIALOG_GET_FAVORITES,
    RPC_DIALOG_SET_FAVORITES,
    RPC_DIALOG_ADD_FAVORITE,
    RPC_DIALOG_REMOVE_FAVORITE,
    RPC_DIALOG_GET_APP_MEMORIES,
    RPC_DIALOG_SET_APP_FIXED_WORKSPACE,
    RPC_DIALOG_REMOVE_APP_MEMORY,
    RPC_DIALOG_CLEAR_APP_MEMORIES,
    RPC_DIALOG_GET_BLACKLIST,
    RPC_DIALOG_SET_BLACKLIST,
    RPC_DIALOG_INSPECT_WINDOW,
    RPC_DIALOG_NAVIGATE_TO_FOLDER,
];

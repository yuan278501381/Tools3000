//! `t3k-search` 领域不可变常量定义（零魔术字面量，单一事实源）。

/// 模块唯一标识符。
pub const SEARCH_MODULE_ID: &str = "search";
/// 模块多语言命名空间。
pub const SEARCH_I18N_NAMESPACE: &str = "search";
/// 配置根 JSON Pointer。
pub const SEARCH_CONFIG_POINTER: &str = "/search";
/// 配置 Schema 版本号。
pub const SEARCH_CONFIG_SCHEMA_VERSION: u32 = 1;
/// 默认搜索热键。
pub const DEFAULT_SEARCH_HOTKEY: &str = "Alt+Space";

/// 词边界匹配最大词数与最大查询长度（栈上零堆分配定长 DP 上限）。
pub const MAX_BOUNDARY_WORDS: usize = 20;
pub const MAX_BOUNDARY_QUERY_LEN: usize = 48;

/// 置顶搜索与固定启动项数量及字节长度限制。
pub const MAX_PINNED_SEARCHES: usize = 48;
pub const MAX_DEFAULT_PINNED_SEARCH_ID_BYTES: usize = 128;
pub const MAX_PINNED_LAUNCH_ITEMS: usize = 200;
pub const MAX_PINNED_CATEGORIES: usize = 24;
pub const MAX_PINNED_CATEGORY_NAME_BYTES: usize = 48;
pub const MAX_PINNED_KEYWORDS_PER_ITEM: usize = 8;
pub const MAX_PINNED_TITLE_BYTES: usize = 128;
pub const MAX_PINNED_ARGS_BYTES: usize = 512;
pub const MAX_PINNED_KEYWORD_BYTES: usize = 64;

/// 排除规则限制（与 `SearchRequestLimits.h` 对齐）。
pub const MAX_FORMAT_UTF8_BYTES: usize = 32;
pub const MAX_FORMAT_ITEMS: usize = 128;
pub const MAX_EXCLUDE_UTF8_BYTES: usize = 512;
pub const MAX_EXCLUDE_ITEMS: usize = 256;
pub const MAX_EXCLUDED_FILE_PATTERNS: usize = 64;
pub const MAX_EXCLUDED_FILE_PATTERN_BYTES: usize = 128;

/// 书签最大缓存条数。
pub const MAX_BOOKMARK_ENTRIES: usize = 8_000;
/// 自定义快捷方式目录扫描上限。
pub const MAX_CUSTOM_SHORTCUT_DIRS: usize = 32;
pub const MAX_LOCAL_SHORTCUTS: usize = 2_048;

/// 外部文件夹二进制离线缓存 `T3KFIDX1` 协议常量（与 `FolderIndexStore.cpp` 1:1 二进制对齐）。
pub const T3KFIDX_MAGIC_V1: u64 = 0x3158_4449_464B_3354; // "T3KFIDX1" LE
pub const T3KFIDX_VERSION_V1: u32 = 1;
pub const T3KFIDX_HEADER_SIZE: usize = 64;
pub const T3KFIDX_RECORD_SIZE: usize = 48;
pub const T3KFIDX_HEADER_FLAG_NETWORK_DRIVE: u32 = 1 << 0;
pub const T3KFIDX_RECORD_FLAG_DIRECTORY: u16 = 1 << 0;
pub const MAX_FOLDER_SNAPSHOT_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_FOLDER_SNAPSHOT_RECORDS: u64 = 10_000_000;

/// 外部文件夹管道分块推送双硬上限（严守 <= 384 KiB 与 <= 2500 条/块，远低于 1 MiB 管道单帧限制）。
pub const MAX_FOLDER_CHUNK_PAYLOAD_BYTES: usize = 384 * 1024;
pub const MAX_FOLDER_RECORDS_PER_CHUNK: usize = 2_500;
pub const DEFAULT_FOLDER_RESCAN_MINUTES: u32 = 360;

/// 安全路径探测超时（毫秒）。
pub const SEARCH_SAFE_PROBE_TIMEOUT_MS: u32 = 200;

/// 快捷启动页默认 3 大区块顺序。
pub const DEFAULT_HOME_SECTION_ORDER: [&str; 3] = ["pinnedItems", "pinnedSearches", "history"];

/// 默认 7 类结果来源优先级顺序。
pub const DEFAULT_RESULT_TYPE_ORDER: [&str; 7] = [
    "app", "command", "shortcut", "folder", "file", "bookmark", "web",
];

/// Win32 瞬态管道忙错与权限错误常量。
pub const WIN32_ERROR_ACCESS_DENIED: u32 = 5;
pub const WIN32_ERROR_SEM_TIMEOUT: u32 = 121;
pub const WIN32_ERROR_PIPE_BUSY: u32 = 231;

/// 核心 `search.*` RPC 方法名。
pub const RPC_SEARCH_QUERY: &str = "search.query";
pub const RPC_SEARCH_OPEN_VIEWPORT: &str = "search.openViewport";
pub const RPC_SEARCH_FETCH_VIEWPORT_PAGE: &str = "search.fetchViewportPage";
pub const RPC_SEARCH_CLOSE_VIEWPORT: &str = "search.closeViewport";
pub const RPC_SEARCH_QUERY_LOCAL_INSTANT: &str = "search.queryLocalInstant";
pub const RPC_SEARCH_GET_SERVICE_STATUS: &str = "search.getServiceStatus";
pub const RPC_SEARCH_GET_SETTINGS: &str = "search.getSettings";
pub const RPC_SEARCH_UPDATE_SETTINGS: &str = "search.updateSettings";
pub const RPC_SEARCH_SAVE_SETTINGS: &str = "search.saveSettings";
pub const RPC_SEARCH_RECORD_RUN: &str = "search.recordRun";
pub const RPC_SEARCH_RECORD_SEARCH: &str = "search.recordSearch";
pub const RPC_SEARCH_GET_SEARCH_HISTORY: &str = "search.getSearchHistory";
pub const RPC_SEARCH_REMOVE_SEARCH_HISTORY: &str = "search.removeSearchHistory";
pub const RPC_SEARCH_CLEAR_SEARCH_HISTORY: &str = "search.clearSearchHistory";
pub const RPC_SEARCH_GET_INDEXED_FOLDERS_STATUS: &str = "search.getIndexedFoldersStatus";
pub const RPC_SEARCH_SYNC_INDEXED_FOLDER: &str = "search.syncIndexedFolder";
pub const RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES: &str = "search.setIndexExcludeDrives";
pub const RPC_SEARCH_WINDOW_SHOWN: &str = "search.windowShown";
pub const RPC_SEARCH_WINDOW_HIDDEN: &str = "search.windowHidden";
pub const RPC_SEARCH_CANCEL: &str = "search.cancel";

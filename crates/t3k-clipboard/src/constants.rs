//! `t3k-clipboard` 不可变常量单一事实源 (SSOT)。

/// 模块唯一标识符与配置段根路径。
pub const MODULE_ID: &str = "clipboard";
pub const CONFIG_SECTION_POINTER: &str = "/clipboard";

/// 剪贴板容量、保留期与回收站边界常量（`maxItems = 0` / `maxDays = 0` / `maxImageStorageMb = 0` 均表示无限制）。
pub const MIN_CLIPBOARD_MAX_ITEMS: u32 = 20;
pub const MAX_CLIPBOARD_MAX_ITEMS: u32 = 1_000_000;
pub const DEFAULT_CLIPBOARD_MAX_ITEMS: u32 = 5000;
pub const DEFAULT_CLIPBOARD_MAX_DAYS: u32 = 30;
pub const DEFAULT_TRASH_RETENTION_DAYS: u32 = 7;
pub const MAX_TRASH_RETENTION_DAYS: u32 = 30;
pub const DEFAULT_TRASH_MAX_ITEMS: usize = 100;
pub const DEFAULT_MAX_IMAGE_MB: u32 = 16;
pub const DEFAULT_MAX_IMAGE_STORAGE_MB: u32 = 1024;
pub const MAX_IMAGE_STORAGE_MB: u32 = 51_200;
pub const MAX_RICH_TEXT_BYTES: usize = 512 * 1024;

/// 规范化剪贴板最大保留条数：`0` 保留为无限制，非零值钳制至 `20..=1_000_000`。
#[inline]
pub const fn normalize_clipboard_max_items(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else if raw < MIN_CLIPBOARD_MAX_ITEMS {
        MIN_CLIPBOARD_MAX_ITEMS
    } else if raw > MAX_CLIPBOARD_MAX_ITEMS {
        MAX_CLIPBOARD_MAX_ITEMS
    } else {
        raw
    }
}

/// 剪贴板去抖与云盘安全探测超时（毫秒）。
pub const CLIPBOARD_DEBOUNCE_MS: u64 = 85;
pub const SAFE_PATH_PROBE_TIMEOUT_MS: u32 = 150;
pub const DEFAULT_CLIPBOARD_RETRY_DELAY_MS: u64 = 5;

/// 粘贴队列上限、单行预览字节数与连复制快速合批窗口。
pub const MAX_PASTE_QUEUE_ITEMS: usize = 200;
pub const MAX_PASTE_QUEUE_PREVIEW_BYTES: usize = 96;
pub const RAPID_RECORD_MERGE_WINDOW_MS: u64 = 650;
pub const DEFAULT_PASTE_QUEUE_TAB_DELAY_MS: u32 = 65;
pub const MIN_PASTE_QUEUE_TAB_DELAY_MS: u32 = 15;
pub const MAX_PASTE_QUEUE_TAB_DELAY_MS: u32 = 2000;

/// 内部合成键盘防自环标签。
pub const TAG_INTERNAL_KB: usize = 0x5433_4B42; // "T3KB"
pub const TAG_PASTE_QUEUE: usize = 0x5433_5051; // "T3PQ"

/// 默认排除采集的敏感进程列表。
pub const DEFAULT_EXCLUDED_APPS_CSV: &str =
    "KeePass.exe,KeePassXC.exe,1Password.exe,Bitwarden.exe,Enpass.exe,LastPass.exe,RoboForm.exe";

/// 剪贴板列表密度白名单分类。
pub const DENSITY_CATEGORIES: [&str; 6] = ["all", "pinned", "text", "image", "files", "color"];

/// 标准 Win32 剪贴板格式 ID（跨平台离线策略复用）。
pub const CF_TEXT_ID: u32 = 1;
pub const CF_DIB_ID: u32 = 8;
pub const CF_UNICODETEXT_ID: u32 = 13;
pub const CF_HDROP_ID: u32 = 15;
pub const CF_DIBV5_ID: u32 = 17;

//! `t3k-text-expander` 不可变常量单一事实源 (SSOT)。

/// 模块唯一标识符与配置段根路径。
pub const MODULE_ID: &str = "text_expander";
pub const I18N_NAMESPACE: &str = "textExpander";
pub const CONFIG_SECTION_POINTER: &str = "/textExpander";

/// 注入防递归签名 ("T3KT")。
pub const INJECTED_EXTRA_INFO_TAG: usize = 0x5433_4B54;

/// 滑动输入缓冲与正则模板安全上限。
pub const MAX_BUFFER_LEN: usize = 64;
pub const MAX_REGEX_PATTERN_LEN: usize = 128;
pub const DEFAULT_MAX_CLIPBOARD_CHARS: usize = 4096;
pub const FAST_DIRECT_UNICODE_MAX_CHARS: usize = 48;
pub const TYPING_IDLE_RESET_MS: u64 = 5000;
pub const MAX_MACRO_TOKEN_LEN: usize = 64;

/// 外部脚本执行超时边界（毫秒）。
pub const EXTERNAL_SCRIPT_MIN_TIMEOUT_MS: u32 = 500;
pub const EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS: u32 = 3000;
pub const EXTERNAL_SCRIPT_MAX_TIMEOUT_MS: u32 = 10_000;

/// 退格落地自适应延时参数（毫秒）。
pub const POST_BACKSPACE_BASE_DELAY_MS: u32 = 24;
pub const POST_BACKSPACE_PER_CHAR_DELAY_MS: u32 = 4;
pub const POST_BACKSPACE_MAX_DELAY_MS: u32 = 72;
pub const PASTE_KEY_STAGE_DELAY_MS: u32 = 6;

/// `#522` 非阻塞异步 `WM_RENDERFORMAT` 剪贴板握手与还原守护窗口参数（毫秒）：
/// - `450ms` 下限：无论是否提前收到回执，发完粘贴后至少守护 450ms，防第三方监控预读导致抢跑还原；
/// - `+220ms` 消费宽限：收到目标应用 `WM_RENDERFORMAT` 消费回执后额外留足 220ms 供富文本/Electron 落盘；
/// - `1200ms` 兜底：若极慢目标未触发回执，最长守护 1200ms 后兜底还原，绝不永久占用剪贴板。
pub const MIN_RESTORE_FLOOR_AFTER_PASTE_MS: u64 = 450;
pub const POST_CONSUME_GRACE_MS: u64 = 220;
pub const UNCONSUMED_FALLBACK_RESTORE_MS: u64 = 1200;
pub const CURSOR_LEFT_MAX_WAIT_FOR_CONSUME_MS: u32 = 180;
pub const CURSOR_LEFT_POST_CONSUME_SETTLE_MS: u32 = 24;

/// 单格式与整快照剪贴板体积上限。
pub const MAX_SINGLE_CLIPBOARD_BLOB_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TOTAL_CLIPBOARD_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;

/// Windows 官方剪贴板隐私排除格式与本模块 Nonce 指纹格式名。
pub const FMT_EXCLUDE_MONITOR: &str = "ExcludeClipboardContentFromMonitorProcessing";
pub const FMT_CAN_INCLUDE_HISTORY: &str = "CanIncludeInClipboardHistory";
pub const FMT_VIEWER_IGNORE: &str = "Clipboard Viewer Ignore";
pub const FMT_TEXT_EXPANDER_NONCE: &str = "Tools3000_TextExpander_Nonce";

/// 内置 11 个敏感进程排除名单（密码管理器、远程桌面、系统凭据与 UAC 提权对话）。
/// 拥有模块级最高一票否决权：即便单条规则将某敏感进程写入 `AppScopeMode::Whitelist`，也严禁触发。
pub const DEFAULT_SENSITIVE_PROCESSES: [&str; 11] = [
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

/// Win32 标准剪贴板格式 ID 常量（用于跨平台离线测试）。
pub const CF_TEXT_ID: u32 = 1;
pub const CF_BITMAP_ID: u32 = 2;
pub const CF_METAFILEPICT_ID: u32 = 3;
pub const CF_OEMTEXT_ID: u32 = 7;
pub const CF_DIB_ID: u32 = 8;
pub const CF_PALETTE_ID: u32 = 9;
pub const CF_UNICODETEXT_ID: u32 = 13;
pub const CF_ENHMETAFILE_ID: u32 = 14;
pub const CF_HDROP_ID: u32 = 15;
pub const CF_LOCALE_ID: u32 = 16;
pub const CF_DIBV5_ID: u32 = 17;
pub const CF_OWNERDISPLAY_ID: u32 = 0x0080;
pub const CF_DSPTEXT_ID: u32 = 0x0081;
pub const CF_DSPENHMETAFILE_ID: u32 = 0x008E;
pub const CF_PRIVATEFIRST_ID: u32 = 0x0200;
pub const CF_PRIVATELAST_ID: u32 = 0x02FF;
pub const CF_GDIOBJFIRST_ID: u32 = 0x0300;
pub const CF_GDIOBJLAST_ID: u32 = 0x03FF;

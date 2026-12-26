//! `t3k-backup` 不可变业务常量单一事实源（SSOT）。

/// 模块注册表唯一标识。
pub const BACKUP_MODULE_ID: &str = "backup";

/// 当前软件包版本号。
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `.t3kpack` v2 契约版本常量。
pub const BACKUP_SCHEMA_VERSION: i32 = 2;
pub const BACKUP_MIN_READER_VERSION: i32 = 2;
pub const CONFIG_SCHEMA_VERSION: i32 = 1;
pub const LEGACY_BACKUP_SCHEMA_VERSION: i32 = 1;

pub const BACKUP_FORMAT_V2: &str = "tools3000-backup-pack";
pub const BACKUP_FORMAT_V1: &str = "tools3000-config-backup";
pub const BACKUP_ENVELOPE_FORMAT: &str = "tools3000-backup-envelope";
pub const LEGACY_CONFIG_JSON_FORMAT: &str = "legacy-config-json";

pub const BACKUP_FILE_PREFIX: &str = "tools3000-backup-";
pub const BACKUP_FILE_EXTENSION: &str = ".t3kpack";
pub const ENCRYPTED_BACKUP_FILE_EXTENSION: &str = ".enc.t3kpack";
pub const LEGACY_BACKUP_FILE_EXTENSION: &str = ".t3kbak";
pub const LEGACY_ENCRYPTED_BACKUP_FILE_EXTENSION: &str = ".enc.t3kbak";

pub const PRE_RESTORE_FILE_PREFIX: &str = "config.pre-restore-";
pub const DPAPI_PREFIX: &str = "dpapi:v1:";
pub const APP_SECRET_DPAPI_PREFIX: &str = "dpapi:";

pub const DEFAULT_KEEP_COUNT: i32 = 10;
pub const MIN_KEEP_COUNT: i32 = 1;
pub const MAX_KEEP_COUNT: i32 = 100;

pub const PBKDF2_ITERATIONS: u32 = 100_000;
pub const MIN_PBKDF2_ITERATIONS: u32 = 10_000;
pub const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;

pub const HTTP_CONNECT_TIMEOUT_MS: u32 = 10_000;
pub const HTTP_REQUEST_TIMEOUT_MS: u32 = 20_000;

/// 64 MiB 明文载荷安全上限。
pub const MAX_BACKUP_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;
/// 96 MiB 传输/落盘安全上限。
pub const MAX_BACKUP_WIRE_BYTES: usize = 96 * 1024 * 1024;

pub const MIN_CLIPBOARD_MAX_IMAGE_KB: i32 = 64;
pub const MAX_CLIPBOARD_MAX_IMAGE_KB: i32 = 16_384;
pub const DEFAULT_CLIPBOARD_MAX_IMAGE_KB: i32 = 2_048;
pub const MIN_CLIPBOARD_MAX_TOTAL_IMAGE_MB: i32 = 1;
pub const MAX_CLIPBOARD_MAX_TOTAL_IMAGE_MB: i32 = 48;
pub const DEFAULT_CLIPBOARD_MAX_TOTAL_IMAGE_MB: i32 = 16;
pub const MIN_CLIPBOARD_MAX_ITEMS: i32 = 10;
pub const MAX_CLIPBOARD_MAX_ITEMS: i32 = 5_000;
pub const DEFAULT_CLIPBOARD_MAX_ITEMS: i32 = 500;

/// 受管大模型 API 密钥字段列表（导出时一律清除本机密文，仅端到端加密且勾选时提取）。
pub const MANAGED_API_SECRET_FIELDS: &[(&str, &str, &str)] = &[
    ("translate", "openaiApiKey", "translate.openaiApiKey"),
    ("translate", "deeplApiKey", "translate.deeplApiKey"),
    ("translate", "claudeApiKeyEnc", "translate.claudeApiKey"),
    ("ocr", "customVlmApiKeyEnc", "ocr.customVlmApiKey"),
];

/// 历史明文遗留密钥字段（导出时强制剥离）。
pub const LEGACY_PLAIN_SECRET_FIELDS: &[(&str, &str, &str)] = &[
    ("translate", "claudeApiKey", "translate.claudeApiKey"),
    ("ocr", "customVlmApiKey", "ocr.customVlmApiKey"),
];

/// 本机专属绝对路径字段（跨机还原时按策略保留目标机本地路径）。
pub const MACHINE_LOCAL_PATH_FIELDS: &[(&str, &str)] = &[
    ("capture", "savePath"),
    ("capture", "saveDirectory"),
    ("capture", "defaultSavePath"),
    ("capture", "recordingSavePath"),
    ("capture", "recordingOutputDir"),
    ("capture", "screenshotSavePath"),
    ("general", "customDataDir"),
    ("general", "fileManagerCustomPath"),
    ("search", "customIndexPath"),
];

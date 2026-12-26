//! `t3k-diagnostics` 不可变业务常量单一事实源（SSOT）。

pub const DIAGNOSTICS_MODULE_ID: &str = "diagnostics";
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const DEFAULT_FEEDBACK_RELAY_ENDPOINT: &str = "https://api.tools3000.org/v1/feedback";
pub const DEFAULT_FEEDBACK_STATUS_ENDPOINT: &str = "https://api.tools3000.org/v1/feedback/status";
pub const GITHUB_ISSUES_NEW_URL: &str = "https://github.com/yuan278501381/Tools3000/issues/new";
pub const GITHUB_REPO_OWNER: &str = "yuan278501381";
pub const GITHUB_REPO_NAME: &str = "Tools3000";
pub const TRUSTED_GITHUB_ISSUE_PREFIX: &str =
    "https://github.com/yuan278501381/tools3000/issues/";

pub const DEFAULT_LOG_LINES: usize = 1_000;
pub const MAX_SCREENSHOT_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_SCREENSHOT_ATTACHMENTS: usize = 5;
pub const MAX_CLIP_ATTACHMENTS: usize = 1;
pub const MAX_MEDIA_ATTACHMENTS: usize = MAX_SCREENSHOT_ATTACHMENTS + MAX_CLIP_ATTACHMENTS;
pub const MAX_TOTAL_MEDIA_BYTES: usize = 8 * 1024 * 1024;

pub const DEFAULT_POW_LEADING_ZERO_HEX: u32 = 4;
pub const MIN_POW_LEADING_ZERO_HEX: u32 = 1;
pub const MAX_POW_LEADING_ZERO_HEX: u32 = 6;
pub const MAX_POW_ITERATIONS: u64 = 5_000_000;

pub const MAX_STORED_HISTORY_ITEMS: usize = 30;
pub const MAX_GATEWAY_BATCH_IDS: usize = 20;
pub const MAX_ISSUE_NUMBER: i32 = 9_999_999;
pub const REFRESH_COOLDOWN_SECS: i64 = 300;
pub const FORCED_REFRESH_MAX_GATEWAY_AGE_SECS: i64 = 15;

pub const ZIP_LOCAL_FILE_HEADER_SIG: u32 = 0x0403_4b50;
pub const ZIP_CENTRAL_DIR_HEADER_SIG: u32 = 0x0201_4b50;
pub const ZIP_EOCD_SIG: u32 = 0x0605_4b50;
pub const ZIP_FLAG_UTF8: u16 = 0x0800;
pub const ZIP_METHOD_STORE: u16 = 0;
pub const ZIP_METHOD_DEFLATE: u16 = 8;

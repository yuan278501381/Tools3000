//! `t3k-update` 不可变业务常量与配置键单一事实源（SSOT）。

/// 模块注册表唯一标识。
pub const UPDATE_MODULE_ID: &str = "update";

/// 当前软件包语义版本号（与工作区单一事实源对齐）。
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Ed25519 清单签名方案标识。
pub const ED25519_SIGNATURE_SCHEME: &str = "tools3000-ed25519-v1";

/// 官方发布 Ed25519 公钥条目。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialReleaseEd25519Key {
    pub key_id: &'static str,
    /// 64 位小写十六进制（32 字节原始 Ed25519 公钥）。
    pub public_key_hex: &'static str,
}

/// 官方发布 Ed25519 公钥轮换表（私钥仅托管于 GitHub Actions Secrets）。
pub const OFFICIAL_RELEASE_ED25519_KEYS: &[OfficialReleaseEd25519Key] = &[
    OfficialReleaseEd25519Key {
        key_id: "t3k-rel-2026",
        public_key_hex: "eb815815929a5adef6619b402dd4713d25c0e3481afd61f3bd42c417bf4cd3a2",
    },
];

/// Ed25519 群阶 L（小端序），用于 RFC 8032 §5.1.7 严格 `0 <= S < L` 防延展性校验。
pub const ED25519_GROUP_ORDER_L_LE: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58,
    0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

/// 边缘更新缓存网关公共源站。
pub const GATEWAY_ORIGIN: &str = "https://api.tools3000.org";

/// 官方镜像源站公共前缀。
pub const MIRROR_PUBLIC_ORIGIN: &str = "https://dl.tools3000.org";

/// GitHub 官方仓库 Release 网页前缀。
pub const GITHUB_RELEASES_HTML_PREFIX: &str =
    "https://github.com/yuan278501381/tools3000/releases";

/// GitHub 官方仓库主页。
pub const STAR_PROMPT_GITHUB_REPO_URL: &str = "https://github.com/yuan278501381/Tools3000";

/// 紧急熔断 (`halted`) 快速探活超时窗口（5 秒）。
pub const HALT_CIRCUIT_BREAKER_TIMEOUT_MS: u32 = 5_000;

/// 自动更新成功冷却间隔（4 小时）。
pub const AUTOMATIC_SUCCESS_INTERVAL_SECS: i64 = 4 * 3_600;

/// 自动更新失败短重试间隔（30 分钟）。
pub const AUTOMATIC_FAILURE_RETRY_SECS: i64 = 30 * 60;

/// 最大自动下载重试次数。
pub const MAX_AUTO_DOWNLOAD_RETRIES: u32 = 4;

/// 更新资产最大安全体积（512 MiB）。
pub const MAX_UPDATE_ASSET_BYTES: u64 = 512 * 1024 * 1024;

/// 网关 JSON 最大安全字节数（2 MiB）。
pub const MAX_GATEWAY_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// Star 轻引导门槛：最少装机天数。
pub const STAR_PROMPT_MIN_INSTALLED_DAYS: i32 = 14;

/// Star 轻引导门槛：最少活跃日数。
pub const STAR_PROMPT_MIN_ACTIVE_DAYS: i32 = 5;

/// Star 轻引导门槛：最少核心效率操作次数。
pub const STAR_PROMPT_MIN_CORE_ACTIONS: u64 = 30;

/// Star 轻引导负面情绪避让期（7 天）。
pub const STAR_PROMPT_NEGATIVE_COOLDOWN_SECS: i64 = 7 * 24 * 3_600;

/// Star 轻引导「稍后再说」冷却期（30 天）。
pub const STAR_PROMPT_SNOOZE_COOLDOWN_SECS: i64 = 30 * 24 * 3_600;

/// Star 轻引导全生命周期最多展示次数。
pub const STAR_PROMPT_MAX_SHOWS: i32 = 2;

/// 稳态模块统计门槛（72 小时）。
pub const STEADY_STATE_MIN_AGE_SECS: i64 = 72 * 3_600;

/// 槽 3 (`/v1/mod`) 内置模块目录修订号。
pub const BUILTIN_MODULE_CATALOG_REV: u32 = 6;

/// 2020-01-01T00:00:00Z，用于过滤畸形/归零文件系统时间戳。
pub const MIN_PLAUSIBLE_FIRST_SEEN_UNIX: i64 = 1_577_836_800;

/// 槽 1 / 槽 2 / 槽 3 配置键单一事实源。
pub const CFG_CHECK_UPDATES: &str = "/general/checkUpdates";
pub const CFG_ANONYMOUS_UPDATE_PING: &str = "/general/anonymousUpdatePing";
pub const CFG_RECEIVE_BETA_UPDATES: &str = "/general/receiveBetaUpdates";
pub const CFG_FIRST_SEEN_UNIX: &str = "/app/firstSeenUnix";
pub const CFG_LAST_SEEN_VERSION: &str = "/app/lastSeenVersion";
pub const CFG_SHOW_CHANGELOG_ON_UPDATE: &str = "/general/showChangelogOnUpdate";
pub const CFG_DISMISSED_VERSION: &str = "/update/dismissedVersion";
pub const CFG_ROLLOUT_SEED: &str = "/update/rolloutSeed";
pub const CFG_LAST_PING_DAY: &str = "/update/lastPingDay";
pub const CFG_LAST_PING_DAY_VERSION: &str = "/update/lastPingDayVersion";
pub const CFG_LAST_PING_WEEK: &str = "/update/lastPingWeek";
pub const CFG_LAST_PING_MONTH: &str = "/update/lastPingMonth";
pub const CFG_LAST_ENV_PING_MONTH: &str = "/update/lastEnvPingMonth";
pub const CFG_LAST_MOD_PING_MONTH: &str = "/update/lastModPingMonth";
pub const CFG_LAST_MOD_PING_CATALOG_REV: &str = "/update/lastModPingCatalogRev";
pub const CFG_LAST_UPDATE_ERROR_UNIX: &str = "/update/lastErrorUnix";
pub const CFG_LAST_BUG_FEEDBACK_UNIX: &str = "/feedback/lastBugSubmitUnix";

/// StarPrompt 配置键单一事实源。
pub const CFG_STAR_PROMPT_STATE: &str = "/engagement/starPromptState";
pub const CFG_STAR_PROMPT_SNOOZE_COUNT: &str = "/engagement/starPromptSnoozeCount";
pub const CFG_STAR_PROMPT_LAST_SNOOZED_UNIX: &str = "/engagement/starPromptLastSnoozedUnix";
pub const CFG_STAR_PROMPT_ACTIVE_DAYS: &str = "/engagement/activeDays";
pub const CFG_STAR_PROMPT_CORE_ACTIONS: &str = "/engagement/coreActionCount";

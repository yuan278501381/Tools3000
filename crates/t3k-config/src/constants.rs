//! `t3k-config` 不可变业务与持久化规则常量（全大写蛇形命名，零魔术字面量）。

/// 默认配置文件名。
pub const DEFAULT_CONFIG_FILENAME: &str = "config.json";

/// 热备快照文件名后缀。
pub const CONFIG_BACKUP_SUFFIX: &str = ".bak";

/// 损坏配置隔离备份前缀。
pub const CONFIG_CORRUPT_PREFIX: &str = ".corrupt.";

/// 配置导入/导出最大允许文件字节数（4 MiB）。
pub const MAX_TRANSFER_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

/// SSD 固态盘脏合并异步刷盘防抖窗口（200 毫秒）。
pub const SSD_DIRTY_DEBOUNCE_MS: u64 = 200;

/// HDD 机械盘脏合并异步刷盘防抖窗口（800 毫秒）。
pub const HDD_DIRTY_DEBOUNCE_MS: u64 = 800;

/// 搜索服务内部鉴权令牌 JSON Pointer（永久保留不变量，禁止被 merge_patch 或 reset 清除）。
pub const PIPE_TOKEN_POINTER: &str = "/search/pipeToken";

/// 通配全量刷新通知键。
pub const WILDCARD_NOTIFICATION_KEY: &str = "*";

/// 上下文微引导配置根前缀。
pub const MICRO_GUIDE_ROOT_PREFIX: &str = "/onboarding/microGuides";

/// 上下文微引导默认自动毕业使用次数阈值（`useCount >= 3`）。
pub const MICRO_GUIDE_DEFAULT_GRADUATE_USE_COUNT: u32 = 3;

/// 微引导提示 ID 最大允许长度。
pub const MICRO_GUIDE_MAX_TIP_ID_LEN: usize = 64;

/// 微引导使用计数饱和上限。
pub const MICRO_GUIDE_MAX_USE_COUNT: u32 = 1_000_000;

/// R3.1 独立功能开关与老配置继承指针。
pub const LEGACY_CAPTURE_PLUGIN_ENABLED_POINTER: &str = "/plugins/capture/enabled";
pub const FEATURE_SCREENSHOT_ENABLED_POINTER: &str = "/features/screenshot/enabled";
pub const FEATURE_RECORDING_ENABLED_POINTER: &str = "/features/recording/enabled";
pub const FEATURE_PIN_ENABLED_POINTER: &str = "/features/pin/enabled";
pub const OCR_ENABLED_POINTER: &str = "/ocr/enabled";

/// R3.4 企业级断网模式与剪贴板 DLP / TTL 策略指针。
pub const NETWORK_AIRGAP_MODE_POINTER: &str = "/network/airgapMode";
pub const CLIPBOARD_DLP_DISABLE_PERSISTENCE_POINTER: &str = "/clipboard/dlp/disablePersistence";
pub const CLIPBOARD_DLP_TTL_SECONDS_POINTER: &str = "/clipboard/dlp/ttlSeconds";
pub const CLIPBOARD_DLP_DISABLE_REMOTE_SYNC_POINTER: &str = "/clipboard/dlp/disableRemoteSync";

/// R3.4 策略锁定标准化错误码。
pub const ERR_POLICY_LOCKED: &str = "E_POLICY_LOCKED";

/// L2 回滚快照文件前缀与最大保留份数。
pub const ROLLBACK_FILENAME_PREFIX: &str = "config.rollback.";
pub const ROLLBACK_FILENAME_SUFFIX: &str = ".json";
pub const MAX_ROLLBACK_SNAPSHOTS: usize = 10;

/// DPAPI 密文信封前缀与默认域熵标签。
pub const DPAPI_ENVELOPE_PREFIX: &str = "dpapi:v1:";
pub const DPAPI_CONFIG_ENTROPY: &[u8] = b"Tools3000-Config-DPAPI-v1";

/// 通用诊断日志配置指针与默认值单一事实源（收敛自 `t3k-logging`）。
pub const GENERAL_LOG_LEVEL_POINTER: &str = "/general/logLevel";
pub const GENERAL_LOG_RETENTION_DAYS_POINTER: &str = "/general/logRetentionDays";
pub const DEFAULT_LOG_LEVEL: t3k_logging::LogLevel = t3k_logging::DEFAULT_LOG_LEVEL;
pub const DEFAULT_LOG_LEVEL_STR: &str = t3k_logging::DEFAULT_LOG_LEVEL_STR;
pub const DEFAULT_LOG_RETENTION_DAYS: u32 = t3k_logging::constants::DEFAULT_RETENTION_DAYS;

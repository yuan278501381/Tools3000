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

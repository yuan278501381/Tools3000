//! `t3k-system` 不可变系统工程常量（全大写蛇形命名，零魔术字面量）。

/// 原子写单次分块上限（16 MiB）。
pub const ATOMIC_WRITE_MAX_CHUNK_BYTES: usize = 16 * 1024 * 1024;

/// 原子替换遇外部短暂共享占用时的退避重试阶梯（毫秒）。
pub const ATOMIC_RENAME_RETRY_BACKOFF_MS: [u64; 3] = [10, 20, 35];

/// Windows 10/11 云按需占位文件属性掩码单一事实源（OneDrive / iCloud / SharePoint）。
/// - `0x0000_1000`: `FILE_ATTRIBUTE_OFFLINE`
/// - `0x0004_0000`: `FILE_ATTRIBUTE_RECALL_ON_OPEN`
/// - `0x0040_0000`: `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`
pub const CLOUD_PLACEHOLDER_ATTR_MASK: u32 = 0x0000_1000 | 0x0004_0000 | 0x0040_0000;

/// 已知驱动器类型缓存 TTL（15 秒）。
pub const DRIVE_TYPE_CACHE_TTL_MS: u64 = 15_000;

/// 未知/离线驱动器类型短缓存 TTL（2 秒）。
pub const UNKNOWN_DRIVE_TYPE_CACHE_TTL_MS: u64 = 2_000;

/// UAC 映射网络盘注册表回退查询缓存 TTL（30 秒）。
pub const MAPPED_DRIVE_REG_CACHE_TTL_MS: u64 = 30_000;

/// 网络路径安全探测默认超时（300 毫秒）。
pub const DEFAULT_NETWORK_PROBE_TIMEOUT_MS: u32 = 300;

/// 网络路径熔断器默认冷却时长（30 秒）。
pub const DEFAULT_CIRCUIT_COOLDOWN_MS: u64 = 30_000;

/// 网络路径熔断器最大追踪分桶上限（LRU 淘汰）。
pub const MAX_CIRCUIT_TRACKED_SCOPES: usize = 256;

/// 有界并发在途异步网络探测上限（防离线共享拖垮线程池）。
pub const MAX_IN_FLIGHT_ASYNC_PROBES: usize = 8;

/// 混沌慢路径仿真环境变量名。
pub const ENV_SIMULATE_SLOW_PATH: &str = "TOOLS3000_SIMULATE_SLOW_PATH";

/// 历史兼容数据根目录环境变量名（与 `t3k-isolation::constants::ENV_DATA_DIR` 并列最高优先级）。
pub const ENV_DATA_ROOT: &str = "TOOLS3000_DATA_ROOT";

/// 标准安装版自定义数据目录注册表子键与值名。
pub const DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY: &str = r"Software\Tools3000";
pub const CUSTOM_DATA_DIR_REG_VALUE_NAME: &str = "DataDir";

/// Windows 11 首个正式版内核 Build 号（21H2）。
pub const WIN11_FIRST_BUILD: u32 = 22_000;

/// Windows 11 22H2+ 官方 `DWMWA_SYSTEMBACKDROP_TYPE` 最低 Build 号。
pub const WIN11_BACKDROP_FIRST_BUILD: u32 = 22_621;

/// 混沌仿真 `TOOLS3000_SIMULATE_WIN10=1` 使用的 Windows 10 22H2 基准 Build 号。
pub const WIN10_SIMULATED_BUILD: u32 = 19_045;

/// Windows 辅助功能 `TextScaleFactor` 合法区间。
pub const MIN_TEXT_SCALE_FACTOR: f32 = 1.0;
pub const MAX_TEXT_SCALE_FACTOR: f32 = 2.25;
pub const DEFAULT_TEXT_SCALE_FACTOR: f32 = 1.0;
pub const TEXT_SCALE_COMPARE_EPSILON: f32 = 1e-4;

/// 5 路运行期能力混沌仿真环境变量 + 脏区红框调试开关。
pub const ENV_SIMULATE_WARP: &str = "TOOLS3000_SIMULATE_WARP";
pub const ENV_SIMULATE_WIN10: &str = "TOOLS3000_SIMULATE_WIN10";
pub const ENV_SIMULATE_HIGH_CONTRAST: &str = "TOOLS3000_SIMULATE_HIGH_CONTRAST";
pub const ENV_SIMULATE_REDUCED_MOTION: &str = "TOOLS3000_SIMULATE_REDUCED_MOTION";
pub const ENV_SIMULATE_TEXT_SCALE: &str = "TOOLS3000_SIMULATE_TEXT_SCALE";
pub const ENV_DEBUG_DIRTY_RECTS: &str = "TOOLS3000_DEBUG_DIRTY_RECTS";

/// Windows 主题个性化与辅助功能注册表路径。
pub const REG_PERSONALIZE_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
pub const REG_ACCESSIBILITY_SUBKEY: &str = r"Software\Microsoft\Accessibility";
pub const REG_ENABLE_TRANSPARENCY_VALUE: &str = "EnableTransparency";
pub const REG_TEXT_SCALE_FACTOR_VALUE: &str = "TextScaleFactor";
pub const REG_SYSTEM_USES_LIGHT_THEME_VALUE: &str = "SystemUsesLightTheme";
pub const REG_APPS_USE_LIGHT_THEME_VALUE: &str = "AppsUseLightTheme";
pub const REG_COLOR_PREVALENCE_VALUE: &str = "ColorPrevalence";

/// 自动深浅色调度器防连坐 Dry-Run 环境变量与调度参数。
pub const ENV_AUTO_THEME_DRY_RUN: &str = "TOOLS3000_AUTO_THEME_DRY_RUN";
pub const AUTO_THEME_HEARTBEAT_INTERVAL_MS: u64 = 60_000;
pub const AUTO_THEME_MIN_SUN_OFFSET_MIN: i32 = -60;
pub const AUTO_THEME_MAX_SUN_OFFSET_MIN: i32 = 60;
pub const AUTO_THEME_DEFAULT_LIGHT_MINUTE: i32 = 7 * 60;
pub const AUTO_THEME_DEFAULT_DARK_MINUTE: i32 = 19 * 60;

/// 低级钩子无锁键鼠统计槽容量与 64-bit 位图常量。
pub const TRACKED_KEY_SLOT_COUNT: usize = 512;
pub const KEY_REPEAT_FILTER_WORD_COUNT: usize = 8;
pub const MAX_FAST_TRACKED_FEATURES: usize = 64;
pub const MAX_RETAINED_FEATURE_USAGE_MONTHS: usize = 24;

/// 进程关机优先级与极速关机快车道常量。
pub const HOST_SHUTDOWN_LEVEL: u32 = 0x280;
pub const CHILD_UI_SHUTDOWN_LEVEL: u32 = 0x300;
pub const DEFAULT_SHUTDOWN_WATCHDOG_MS: u32 = 1_500;
pub const FAST_SHUTDOWN_TARGET_BUDGET_MS: u64 = 300;

/// EventBus 退订排空默认超时（毫秒）。
pub const EVENT_BUS_RETIRE_WAIT_TIMEOUT_MS: u64 = 2_000;

/// 企业级 GPO/MDM 策略注册表子键 (`HKLM` / `HKCU`)。
pub const GPO_POLICY_REG_SUBKEY: &str = r"SOFTWARE\Policies\Tools3000";

/// 企业 JSONL 审计日志默认目录与文件名。
pub const AUDIT_DIR_NAME: &str = "audit";
pub const AUDIT_LOG_FILENAME: &str = "audit.jsonl";
/// 单个审计日志文件轮转上限（10 MiB）。
pub const AUDIT_DEFAULT_MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// 审计日志历史归档最大保留份数。
pub const AUDIT_DEFAULT_MAX_BACKUPS: usize = 5;

/// 自启动计划任务默认目录名与安全策略常量 (SSOT)。
pub const AUTOSTART_TASK_FOLDER_NAME: &str = "Tools3000";
pub const AUTOSTART_TEST_MODE_ENV: &str = "TOOLS3000_TEST_MODE";
/// 开机自启注册表 Run 路径与值名（普通权限通道，Windows 任务管理器「启动应用」原生可见）。
pub const AUTOSTART_HKCU_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const AUTOSTART_HKCU_RUN_VALUE_NAME: &str = "Tools3000";
/// Windows 10/11 任务管理器「启动应用」启用/禁用状态键路径。
pub const AUTOSTART_STARTUP_APPROVED_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// 开机自启专属命令行标识（用于主宿主识别登录自启并执行两段式错峰调度）。
pub const AUTOSTART_CLI_FLAG: &str = "--autostart";
/// Task Scheduler 登录触发延迟（ISO-8601）：3 秒轻核入托盘，避开 Explorer 初始化峰值。
pub const AUTOSTART_LOGON_DELAY_ISO8601: &str = "PT3S";
pub const AUTOSTART_LOGON_DELAY_SECONDS: u32 = 3;
/// 任务计划自定义 SDDL（已评审产品决策：允许当前交互用户非提权读取/管理自身任务）。
pub const AUTOSTART_TASK_SDDL_EVERYONE_FA: &str = "D:(A;;FA;;;WD)";

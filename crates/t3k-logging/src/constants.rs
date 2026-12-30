//! 日志基础设施不可变规则常量（全大写蛇形命名，零魔术字面量，零业务依赖）。

pub use crate::level::{DEFAULT_LOG_LEVEL, DEFAULT_LOG_LEVEL_STR};

/// 可选进程启动日志级别环境变量名（显式设置时优先于默认 `DEFAULT_LOG_LEVEL`）。
pub const ENV_LOG_LEVEL: &str = "TOOLS3000_LOG_LEVEL";

/// 默认活动日志文件主干名称（对应活动文件 `tools3000.log`）。
pub const DEFAULT_LOG_FILE_STEM: &str = "tools3000";

/// 单文件体积滚动触发上限（10 MiB）。
pub const DEFAULT_MAX_FILE_SIZE_BYTES: u64 = 10 * 1024 * 1024;

/// 历史归档默认保留天数（7 天；0 表示永久保留）。
pub const DEFAULT_RETENTION_DAYS: u32 = 7;

/// 日志目录历史归档与活动日志总容量上限（50 MiB）。
pub const DEFAULT_MAX_TOTAL_SIZE_BYTES: u64 = 50 * 1024 * 1024;

/// 空闲自动释放物理文件句柄超时（10 秒，进入 0 句柄防锁死态；0 表示禁用自动释放）。
pub const DEFAULT_IDLE_HANDLE_TIMEOUT_MS: u64 = 10_000;

/// 异步日志有界队列容量（防止极端日志风暴导致内存无限膨胀）。
pub const DEFAULT_ASYNC_QUEUE_CAPACITY: usize = 8_192;

/// 后台周期刷盘时间间隔（3 秒）。
pub const PERIODIC_FLUSH_INTERVAL_MS: u64 = 3_000;

/// 后台 gzip 流式压缩读写块大小（64 KiB）。
pub const GZIP_STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// 后台 gzip 默认压缩等级（平衡压缩率与 CPU 占用）。
pub const DEFAULT_GZIP_COMPRESSION_LEVEL: u32 = 6;

/// 午夜轮转等待最小保底间隔（毫秒）。
pub const MIN_MIDNIGHT_WAIT_MS: u64 = 1_000;

/// 午夜轮转跨日宽限偏移（毫秒）。
pub const MIDNIGHT_GRACE_OFFSET_MS: u64 = 250;

/// 日志文件归档扩展名常量。
pub const LOG_EXTENSION: &str = ".log";
pub const GZIP_LOG_EXTENSION: &str = ".log.gz";
pub const GZIP_TEMP_SUFFIX: &str = ".gz.tmp";

/// TraceId 固定文本长度：`YYYYMMDD-HHmmss-XXXX`（8 + 1 + 6 + 1 + 4 = 20）。
pub const TRACE_ID_FIXED_LEN: usize = 20;

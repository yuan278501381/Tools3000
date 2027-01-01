//! `t3k-logging` — Tools3000 零业务依赖核心日志基础设施。
//!
//! 分层红线：本 crate 处于 DAG 最底层，严禁依赖 `t3k-i18n`、`t3k-config` 或任何业务模块。

pub mod constants;
pub mod i18n_catalog;
pub mod level;
pub mod rotating_sink;
pub mod trace_id;

use std::sync::{Arc, RwLock};

pub use constants::ENV_LOG_LEVEL;
pub use i18n_catalog::{
    BILINGUAL_LOG_CATALOG, LogLanguage, contains_native_emoji, count_format_placeholders,
    current_log_language, lookup_localized_template, resolve_template, set_log_language,
    set_log_language_from_tag,
};
pub use level::{DEFAULT_LOG_LEVEL, DEFAULT_LOG_LEVEL_STR, LogLevel};
pub use rotating_sink::{AsyncLogger, RotatingFileSink, RotatingSinkConfig};
pub use trace_id::{LocalTimestamp, TraceContext, TraceId, TraceScope};

static GLOBAL_LOGGER: RwLock<Option<Arc<AsyncLogger>>> = RwLock::new(None);

/// 初始化全局异步日志器（可幂等重初始化，自动优雅刷盘关闭旧实例）。
pub fn init_global_logger(config: RotatingSinkConfig) -> Arc<AsyncLogger> {
    let logger = Arc::new(AsyncLogger::new(config));
    let old = {
        let mut slot = match GLOBAL_LOGGER.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        slot.replace(Arc::clone(&logger))
    };
    if let Some(prev) = old {
        prev.shutdown_flush();
    }
    logger
}

/// 获取当前全局异步日志器强引用快照（无锁竞争，杜绝与 shutdown 并发 UAF）。
pub fn global_logger() -> Option<Arc<AsyncLogger>> {
    let slot = match GLOBAL_LOGGER.read() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    slot.clone()
}

/// 查询当前全局日志器最小输出等级（尚未初始化时返回全仓默认 `DEFAULT_LOG_LEVEL`）。
pub fn global_log_level() -> LogLevel {
    let slot = match GLOBAL_LOGGER.read() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    slot.as_ref().map_or(DEFAULT_LOG_LEVEL, |l| l.level())
}

/// 动态更新全局异步日志器最小输出等级（供启动配置水合与设置页热切使用）。
pub fn set_global_log_level(level: LogLevel) {
    let slot = match GLOBAL_LOGGER.read() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if let Some(logger) = slot.as_ref() {
        logger.set_level(level);
    }
}

/// 快速检查某等级日志在当前全局日志器下是否会被输出（避免未初始化或被过滤时提前 `format!` 分配）。
#[inline]
pub fn is_global_level_enabled(level: LogLevel) -> bool {
    let slot = match GLOBAL_LOGGER.read() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    slot.as_ref().is_some_and(|logger| level >= logger.level())
}

/// 写入一条日志到全局日志器（自动附带当前线程 `TraceId`）。
pub fn log_message(level: LogLevel, message: &str) {
    if let Some(logger) = global_logger() {
        let trace = TraceId::current();
        logger.log(level, &trace, message);
    }
}

/// 同步刷盘全局日志器（供 OS 关机快车道使用）。
pub fn flush_global_logger() {
    if let Some(logger) = global_logger() {
        logger.flush();
    }
}

/// 优雅关闭并刷盘全局日志器。
pub fn shutdown_global_logger() {
    let old = {
        let mut slot = match GLOBAL_LOGGER.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        slot.take()
    };
    if let Some(logger) = old {
        logger.shutdown_flush();
    }
}

#[macro_export]
macro_rules! t3k_log {
    ($level:expr, $($arg:tt)+) => {{
        let __t3k_lvl = $level;
        if $crate::is_global_level_enabled(__t3k_lvl) {
            let __t3k_msg = ::std::format!($($arg)+);
            $crate::log_message(__t3k_lvl, &__t3k_msg);
        }
    }};
}

#[macro_export]
macro_rules! t3k_trace {
    ($($arg:tt)+) => { $crate::t3k_log!($crate::LogLevel::Trace, $($arg)+) };
}

#[macro_export]
macro_rules! t3k_debug {
    ($($arg:tt)+) => { $crate::t3k_log!($crate::LogLevel::Debug, $($arg)+) };
}

#[macro_export]
macro_rules! t3k_info {
    ($($arg:tt)+) => { $crate::t3k_log!($crate::LogLevel::Info, $($arg)+) };
}

#[macro_export]
macro_rules! t3k_warn {
    ($($arg:tt)+) => { $crate::t3k_log!($crate::LogLevel::Warn, $($arg)+) };
}

#[macro_export]
macro_rules! t3k_error {
    ($($arg:tt)+) => { $crate::t3k_log!($crate::LogLevel::Error, $($arg)+) };
}

#[macro_export]
macro_rules! t3k_critical {
    ($($arg:tt)+) => { $crate::t3k_log!($crate::LogLevel::Critical, $($arg)+) };
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    #[test]
    fn global_logger_defaults_to_trace_and_supports_live_level_switching() {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "t3k_global_logger_default_trace_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");

        shutdown_global_logger();
        assert_eq!(global_log_level(), DEFAULT_LOG_LEVEL);
        assert!(!is_global_level_enabled(LogLevel::Trace));

        let mut cfg = RotatingSinkConfig::new(&dir);
        cfg.enable_compression = false;
        cfg.idle_handle_timeout_ms = 0;
        assert_eq!(cfg.min_level, DEFAULT_LOG_LEVEL);

        let logger = init_global_logger(cfg);
        let active_path = logger.sink().active_log_path().to_path_buf();
        assert_eq!(global_log_level(), LogLevel::Trace);
        assert!(is_global_level_enabled(LogLevel::Trace));

        t3k_trace!("global trace marker initial");
        set_global_log_level(LogLevel::Warn);
        assert_eq!(global_log_level(), LogLevel::Warn);
        assert!(!is_global_level_enabled(LogLevel::Info));
        assert!(is_global_level_enabled(LogLevel::Warn));

        t3k_trace!("global trace suppressed after warn");
        t3k_info!("global info suppressed after warn");
        t3k_warn!("global warn emitted after switch");

        shutdown_global_logger();

        let content = fs::read_to_string(&active_path).expect("read active log");
        assert!(content.contains("[TRACE]"));
        assert!(content.contains("global trace marker initial"));
        assert!(!content.contains("global trace suppressed after warn"));
        assert!(!content.contains("global info suppressed after warn"));
        assert!(content.contains("[WARN]"));
        assert!(content.contains("global warn emitted after switch"));

        let _ = fs::remove_dir_all(&dir);
    }
}

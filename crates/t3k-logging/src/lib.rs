//! `t3k-logging` — Tools3000 零业务依赖核心日志基础设施。
//!
//! 分层红线：本 crate 处于 DAG 最底层，严禁依赖 `t3k-i18n`、`t3k-config` 或任何业务模块。

pub mod constants;
pub mod i18n_catalog;
pub mod level;
pub mod rotating_sink;
pub mod trace_id;

use std::sync::{Arc, RwLock};

pub use i18n_catalog::{
    BILINGUAL_LOG_CATALOG, LogLanguage, contains_native_emoji, count_format_placeholders,
    current_log_language, lookup_localized_template, resolve_template, set_log_language,
    set_log_language_from_tag,
};
pub use level::LogLevel;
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
        let msg = ::std::format!($($arg)+);
        $crate::log_message($level, &msg);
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

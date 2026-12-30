//! 6 级日志等级与纯 ASCII 级别标签定义（严格 0 Emoji）。

use std::fmt;

use crate::constants::ENV_LOG_LEVEL;

/// 全仓日志初始化默认等级单一事实源（SSOT）：默认 `Trace`。
pub const DEFAULT_LOG_LEVEL: LogLevel = LogLevel::Trace;

/// 全仓日志初始化默认等级规范小写文本单一事实源（SSOT）：默认 `"trace"`。
pub const DEFAULT_LOG_LEVEL_STR: &str = DEFAULT_LOG_LEVEL.as_str();

/// 6 级专业日志等级（按严重度严格递增，可直接比较过滤）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum LogLevel {
    Trace = 0,
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
    Critical = 5,
}

impl Default for LogLevel {
    #[inline]
    fn default() -> Self {
        DEFAULT_LOG_LEVEL
    }
}

impl LogLevel {
    /// 全部 6 个日志等级按严重度升序枚举。
    pub const ALL: [LogLevel; 6] = [
        LogLevel::Trace,
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warn,
        LogLevel::Error,
        LogLevel::Critical,
    ];

    /// 返回标准纯 ASCII 方括号标签（0 Emoji）。
    #[inline]
    pub const fn as_ascii_tag(self) -> &'static str {
        match self {
            LogLevel::Trace => "[TRACE]",
            LogLevel::Debug => "[DEBUG]",
            LogLevel::Info => "[INFO]",
            LogLevel::Warn => "[WARN]",
            LogLevel::Error => "[ERROR]",
            LogLevel::Critical => "[CRITICAL]",
        }
    }

    /// 返回小写规范名称（用于配置序列化与诊断输出）。
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
            LogLevel::Critical => "critical",
        }
    }

    /// 判断该等级是否属于高优先级紧急落盘级别（WARN 及以上须触发硬件 `FlushFileBuffers`）。
    #[inline]
    pub const fn requires_urgent_flush(self) -> bool {
        (self as u8) >= (LogLevel::Warn as u8)
    }

    /// 从整数安全还原日志等级（越界默认返回 `DEFAULT_LOG_LEVEL`）。
    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            0 => LogLevel::Trace,
            1 => LogLevel::Debug,
            2 => LogLevel::Info,
            3 => LogLevel::Warn,
            4 => LogLevel::Error,
            5 => LogLevel::Critical,
            _ => DEFAULT_LOG_LEVEL,
        }
    }

    /// 大小写不敏感解析日志等级文本（兼容 `warning` 与 `fatal` 别名）。
    pub fn parse_level(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "trace" => Some(LogLevel::Trace),
            "debug" => Some(LogLevel::Debug),
            "info" => Some(LogLevel::Info),
            "warn" | "warning" => Some(LogLevel::Warn),
            "error" | "err" => Some(LogLevel::Error),
            "critical" | "crit" | "fatal" => Some(LogLevel::Critical),
            _ => None,
        }
    }

    /// 大小写不敏感解析日志等级文本；为空或无法识别时回退全仓默认 `DEFAULT_LOG_LEVEL` (`Trace`)。
    pub fn parse_level_or_default(raw: &str) -> Self {
        Self::parse_level(raw).unwrap_or(DEFAULT_LOG_LEVEL)
    }

    /// 从环境变量 `TOOLS3000_LOG_LEVEL` 解析初始日志等级；未配置或非法时回退 `DEFAULT_LOG_LEVEL` (`Trace`)。
    pub fn from_env_or_default() -> Self {
        Self::from_env_override().unwrap_or(DEFAULT_LOG_LEVEL)
    }

    /// 读取环境变量 `TOOLS3000_LOG_LEVEL` 的合法日志等级覆盖值（未设置或非法返回 `None`）。
    pub fn from_env_override() -> Option<Self> {
        std::env::var(ENV_LOG_LEVEL)
            .ok()
            .and_then(|raw| Self::parse_level(&raw))
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_ascii_tag())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_ordering_and_ascii_tags_are_strict() {
        assert!(LogLevel::Trace < LogLevel::Debug);
        assert!(LogLevel::Debug < LogLevel::Info);
        assert!(LogLevel::Info < LogLevel::Warn);
        assert!(LogLevel::Warn < LogLevel::Error);
        assert!(LogLevel::Error < LogLevel::Critical);

        for lvl in LogLevel::ALL {
            let tag = lvl.as_ascii_tag();
            assert!(tag.is_ascii(), "level tag must be pure ASCII: {tag}");
            assert!(tag.starts_with('[') && tag.ends_with(']'));
            assert_eq!(LogLevel::from_u8(lvl as u8), lvl);
            assert_eq!(LogLevel::parse_level(lvl.as_str()), Some(lvl));
        }

        assert!(!LogLevel::Trace.requires_urgent_flush());
        assert!(!LogLevel::Info.requires_urgent_flush());
        assert!(LogLevel::Warn.requires_urgent_flush());
        assert!(LogLevel::Critical.requires_urgent_flush());
        assert_eq!(LogLevel::parse_level("TRACE"), Some(LogLevel::Trace));
        assert_eq!(LogLevel::parse_level(" trace "), Some(LogLevel::Trace));
        assert_eq!(LogLevel::parse_level("WARNING"), Some(LogLevel::Warn));
        assert_eq!(LogLevel::parse_level("fatal"), Some(LogLevel::Critical));
        assert_eq!(LogLevel::parse_level("unknown"), None);
    }

    #[test]
    fn default_log_level_ssot_is_trace() {
        assert_eq!(DEFAULT_LOG_LEVEL, LogLevel::Trace);
        assert_eq!(DEFAULT_LOG_LEVEL_STR, "trace");
        assert_eq!(LogLevel::default(), LogLevel::Trace);
        assert_eq!(LogLevel::from_u8(255), LogLevel::Trace);
        assert_eq!(LogLevel::parse_level_or_default(""), LogLevel::Trace);
        assert_eq!(LogLevel::parse_level_or_default("unknown"), LogLevel::Trace);
        assert_eq!(LogLevel::parse_level_or_default("DEBUG"), LogLevel::Debug);
        assert_eq!(LogLevel::parse_level_or_default("info"), LogLevel::Info);
    }
}

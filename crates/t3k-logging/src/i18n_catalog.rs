//! 极简无锁双语日志模板映射中枢（零 `t3k-i18n` / `t3k-config` 反向依赖）。
//!
//! 仅维护 `Zh` / `En` 原子枚举切换与静态双语查表，通过单测永久守护占位符 `{}` 1:1 严格对齐与 0 Emoji 红线。

use std::sync::atomic::{AtomicU8, Ordering};

/// 日志输出语言（0 锁原子切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum LogLanguage {
    Zh = 0,
    En = 1,
}

impl LogLanguage {
    /// 根据语言标签归一化（中文系 `zh*` 归入 `Zh`，其余全部归入 `En`）。
    pub fn from_tag(tag: &str) -> Self {
        let lower = tag.trim().to_ascii_lowercase();
        if lower == "zh" || lower.starts_with("zh-") || lower.starts_with("zh_") {
            Self::Zh
        } else {
            Self::En
        }
    }

    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            0 => Self::Zh,
            _ => Self::En,
        }
    }
}

static ACTIVE_LOG_LANGUAGE: AtomicU8 = AtomicU8::new(LogLanguage::Zh as u8);

/// 原子切换当前全局日志语言（零锁，亚纳秒级）。
#[inline]
pub fn set_log_language(lang: LogLanguage) {
    ACTIVE_LOG_LANGUAGE.store(lang as u8, Ordering::Relaxed);
}

/// 根据 BCP-47 标签原子切换当前全局日志语言。
#[inline]
pub fn set_log_language_from_tag(tag: &str) {
    set_log_language(LogLanguage::from_tag(tag));
}

/// 无锁原子读取当前全局日志语言。
#[inline]
pub fn current_log_language() -> LogLanguage {
    LogLanguage::from_u8(ACTIVE_LOG_LANGUAGE.load(Ordering::Relaxed))
}

/// 静态双语核心日志模板表（`zh_template`, `en_template`）。
///
/// 全部条目必须严格满足：
/// 1. `zh_template` 与 `en_template` 占位符 `{}` 数量 1:1 完全对齐；
/// 2. 0 原生 Unicode Emoji；
/// 3. 键唯一无重复。
pub const BILINGUAL_LOG_CATALOG: &[(&str, &str)] = &[
    (
        "日志系统初始化完成, 日志目录={}",
        "Logging system initialized, log_dir={}",
    ),
    ("日志系统正在关闭...", "Logging system shutting down..."),
    ("日志级别已切换为: {}", "Log level switched to: {}"),
    (
        "日志保留天数已切换为: {} 天",
        "Log retention days switched to: {} days",
    ),
    (
        "检测到系统进入休眠或睡眠 (0x{:X})，主动挂起渲染并释放物理内存",
        "Detected system entering sleep or hibernate (0x{:X}), suspending rendering and trimming working set",
    ),
    (
        "检测到系统从休眠或睡眠中唤醒 (0x{:X})，防御性重置输入拦截状态",
        "Detected system resuming from sleep or hibernate (0x{:X}), defensively resetting input interception state",
    ),
    (
        "EventBus: 取消订阅超时，可能存在未完成的在途调用, id={}",
        "EventBus: Retire subscription timeout, pending calls remaining, id={}",
    ),
    ("EventBus: 清除所有订阅", "EventBus: Cleared all subscriptions"),
    (
        "配置管理器初始化, 配置文件路径={}",
        "ConfigManager initialized, config_path={}",
    ),
    (
        "配置文件加载成功, 键数量={}",
        "Config file loaded successfully, key_count={}",
    ),
    (
        "配置文件解析失败: {}, 首次启动使用默认配置",
        "Config file parse failed: {}, using default config on initial startup",
    ),
    (
        "损坏配置已保留到: {}",
        "Corrupted config preserved at: {}",
    ),
    (
        "配置原子硬件刷盘失败: {}",
        "Atomic hardware flush of config failed: {}",
    ),
    ("配置已重置", "Configuration reset"),
    (
        "自动深浅色调度器启动校准: mode={}, scope={}",
        "AutoThemeScheduler startup calibration: mode={}, scope={}",
    ),
    (
        "检测到系统休眠唤醒，立即校准自动深浅色主题状态",
        "System power resume detected; calibrating auto light/dark theme immediately",
    ),
    (
        "全屏独占或录屏进行中，延后自动深浅色切换（退出后下一次心跳自动补切）",
        "Fullscreen exclusive app or screen recording active; deferring auto theme switch",
    ),
    (
        "自动深浅色切换已更新 Tools3000 主题: theme={}",
        "AutoThemeScheduler updated Tools3000 theme: theme={}",
    ),
    (
        "自动深浅色切换因尚未获得系统注册表修改授权，已跳过写入: scope={}",
        "AutoThemeScheduler skipped registry write because systemRegistryConfirmed is false: scope={}",
    ),
    (
        "自动深浅色切换已应用 Windows 主题: dark={}, scope={}",
        "AutoThemeScheduler applied Windows theme: dark={}, scope={}",
    ),
    (
        "自动深浅色已恢复开启前的 Windows 主题: systemLight={}, appsLight={}, colorPrevalence={}",
        "AutoThemeScheduler restored pre-enable Windows theme: systemLight={}, appsLight={}, colorPrevalence={}",
    ),
    (
        "进程关机协调器进入极速关机快车道, flags=0x{:X}",
        "ProcessShutdownCoordinator entered fast-shutdown lane, flags=0x{:X}",
    ),
    (
        "用户取消系统关机，协调器恢复运行态",
        "User cancelled OS shutdown; coordinator restored to Running state",
    ),
    (
        "网络路径熔断器进入断开冷却态: scope={}, cooldownMs={}",
        "NetworkPathCircuitBreaker entered Open cooldown: scope={}, cooldownMs={}",
    ),
    (
        "拒绝不安全的配置导出路径: {}",
        "Rejected unsafe config export path: {}",
    ),
    (
        "拒绝不安全的配置导入路径: {}",
        "Rejected unsafe config import path: {}",
    ),
];

/// 按当前指定语言解析日志模板（零堆分配，静态切片直返；未命中时透传原文）。
pub fn resolve_template(raw_zh: &'static str, lang: LogLanguage) -> &'static str {
    if lang == LogLanguage::Zh {
        return raw_zh;
    }
    for &(zh, en) in BILINGUAL_LOG_CATALOG {
        if zh == raw_zh {
            return en;
        }
    }
    raw_zh
}

/// 动态查找任意字符串对应的本地化模板（未命中时回退 `raw_zh`）。
pub fn lookup_localized_template(raw_zh: &str, lang: LogLanguage) -> &str {
    if lang == LogLanguage::Zh {
        return raw_zh;
    }
    for &(zh, en) in BILINGUAL_LOG_CATALOG {
        if zh == raw_zh {
            return en;
        }
    }
    raw_zh
}

/// 统计模板中有效格式化占位符 `{}` / `{:...}` 数量（自动忽略转义 `{{` 与 `}}`）。
pub fn count_format_placeholders(template: &str) -> Result<usize, &'static str> {
    let bytes = template.as_bytes();
    let mut idx = 0;
    let mut count = 0;
    while idx < bytes.len() {
        match bytes[idx] {
            b'{' => {
                if idx + 1 < bytes.len() && bytes[idx + 1] == b'{' {
                    idx += 2;
                    continue;
                }
                let mut close = idx + 1;
                while close < bytes.len() && bytes[close] != b'}' {
                    if bytes[close] == b'{' {
                        return Err("nested '{' inside placeholder");
                    }
                    close += 1;
                }
                if close >= bytes.len() {
                    return Err("unclosed '{' placeholder");
                }
                count += 1;
                idx = close + 1;
            }
            b'}' => {
                if idx + 1 < bytes.len() && bytes[idx + 1] == b'}' {
                    idx += 2;
                    continue;
                }
                return Err("unmatched '}' brace");
            }
            _ => idx += 1,
        }
    }
    Ok(count)
}

/// 判定文本是否包含原生 Unicode Emoji（用于静态门禁与语言包零 Emoji 红线校验）。
pub fn contains_native_emoji(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        (0x1F300..=0x1FAFF).contains(&cp)
            || (0x1F1E6..=0x1F1FF).contains(&cp)
            || (0x2600..=0x27BF).contains(&cp)
            || (0x1F000..=0x1F02F).contains(&cp)
            || cp == 0xFE0F
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn catalog_placeholders_align_one_to_one_and_contain_zero_emoji() {
        let mut seen_keys = HashSet::new();
        for &(zh, en) in BILINGUAL_LOG_CATALOG {
            assert!(!zh.is_empty(), "empty zh template");
            assert!(!en.is_empty(), "empty en template");
            assert!(
                seen_keys.insert(zh),
                "duplicate zh catalog template: {zh}"
            );
            assert!(
                !contains_native_emoji(zh) && !contains_native_emoji(en),
                "native Unicode emoji forbidden in log catalog: {zh} | {en}"
            );

            let zh_count = count_format_placeholders(zh)
                .unwrap_or_else(|e| panic!("invalid zh placeholder in `{zh}`: {e}"));
            let en_count = count_format_placeholders(en)
                .unwrap_or_else(|e| panic!("invalid en placeholder in `{en}`: {e}"));
            assert_eq!(
                zh_count, en_count,
                "placeholder count mismatch between zh (`{zh}`) and en (`{en}`)"
            );
        }
    }

    #[test]
    fn lock_free_language_switching_and_lookup_work() {
        let saved = current_log_language();
        set_log_language_from_tag("en-US");
        assert_eq!(current_log_language(), LogLanguage::En);
        let tpl = resolve_template("日志级别已切换为: {}", current_log_language());
        assert_eq!(tpl, "Log level switched to: {}");

        set_log_language_from_tag("zh-CN");
        assert_eq!(current_log_language(), LogLanguage::Zh);
        let tpl_zh = resolve_template("日志级别已切换为: {}", current_log_language());
        assert_eq!(tpl_zh, "日志级别已切换为: {}");

        // 未命中模板安全透传原文
        assert_eq!(
            lookup_localized_template("未注册自定义模板 {}", LogLanguage::En),
            "未注册自定义模板 {}"
        );
        set_log_language(saved);
    }

    #[test]
    fn placeholder_counter_handles_escaped_braces_and_errors() {
        assert_eq!(count_format_placeholders("plain text"), Ok(0));
        assert_eq!(count_format_placeholders("a={}, b=0x{:X}"), Ok(2));
        assert_eq!(count_format_placeholders("json={{k: {}}}"), Ok(1));
        assert!(count_format_placeholders("bad {unclosed").is_err());
        assert!(count_format_placeholders("bad } unmatched").is_err());
    }
}

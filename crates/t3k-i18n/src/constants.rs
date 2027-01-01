//! `t3k-i18n` 不可变国际化与自定义语言包规则常量（全大写蛇形命名，零魔术字面量）。

/// 官方内置支持语种总数（与 `i18n/languages.manifest.json` 严格对齐）。
pub const SUPPORTED_LANGUAGE_COUNT: usize = 16;

/// 全局兜底规范语言标签。
pub const DEFAULT_FALLBACK_LOCALE: &str = "en-US";

/// 自定义语言包 (`.t3klang.json`) 最大允许字节数（10 MiB）。
pub const MAX_CUSTOM_LANGUAGE_PACK_BYTES: usize = 10 * 1024 * 1024;

/// 自定义语言包 Schema 版本号。
pub const CUSTOM_LANGUAGE_PACK_SCHEMA_VERSION: i64 = 1;

/// 自定义语言包文件扩展名后缀。
pub const CUSTOM_PACK_FILE_SUFFIX: &str = ".t3klang.json";

/// 自定义语言包设置前缀（`custom:<id>`）。
pub const CUSTOM_LANGUAGE_SETTING_PREFIX: &str = "custom:";

/// 自定义语言包安全 ID 长度范围。
pub const CUSTOM_PACK_ID_MIN_LEN: usize = 2;
pub const CUSTOM_PACK_ID_MAX_LEN: usize = 32;

/// 自定义语言包 `ui` 嵌套对象最大递归深度上限。
pub const MAX_UI_NESTING_DEPTH: usize = 16;

/// 原生词典复合键分隔符（`zh||en`）。
pub const NATIVE_COMPOSITE_KEY_SEP: &str = "||";

/// 96 DPI 经典低分屏判定上限（等效缩放 `<= 1.05` 时优先微软原生 TrueType Hinting 中文字体）。
pub const LOW_DPI_HINTED_FONT_MAX_SCALE: f32 = 1.05;

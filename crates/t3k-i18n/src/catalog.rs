//! 16 官方语种单语种按需加载词典、`en-US` 兜底、RTL 判断与无 panic 位置占位符格式化。
//!
//! 分层红线：本模块绝不反向依赖 `t3k-config`；活动语言设置由上层显式传入。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::{
    LOW_DPI_HINTED_FONT_MAX_SCALE, NATIVE_COMPOSITE_KEY_SEP, SUPPORTED_LANGUAGE_COUNT,
};
use crate::custom_pack::{
    CustomLanguagePackMeta, extract_custom_pack_id, is_untranslated_identity_native_overlay_entry,
    load_custom_pack_meta_from_file, load_custom_pack_native_entries_from_file,
    resolve_custom_pack_file_path_in_dir,
};

/// 16 个官方内置语种枚举（与 `i18n/languages.manifest.json` 1:1 严格对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum UiLanguage {
    ZhCN = 0,
    ZhTW = 1,
    EnUS = 2,
    JaJP = 3,
    KoKR = 4,
    RuRU = 5,
    PtBR = 6,
    EsES = 7,
    DeDE = 8,
    FrFR = 9,
    PlPL = 10,
    TrTR = 11,
    ViVN = 12,
    ItIT = 13,
    IdID = 14,
    ArSA = 15,
}

impl UiLanguage {
    /// 全部 16 个官方语种有序切片。
    pub const ALL: [UiLanguage; SUPPORTED_LANGUAGE_COUNT] = [
        UiLanguage::ZhCN,
        UiLanguage::ZhTW,
        UiLanguage::EnUS,
        UiLanguage::JaJP,
        UiLanguage::KoKR,
        UiLanguage::RuRU,
        UiLanguage::PtBR,
        UiLanguage::EsES,
        UiLanguage::DeDE,
        UiLanguage::FrFR,
        UiLanguage::PlPL,
        UiLanguage::TrTR,
        UiLanguage::ViVN,
        UiLanguage::ItIT,
        UiLanguage::IdID,
        UiLanguage::ArSA,
    ];

    /// 返回规范 BCP-47 标签（与 `i18n/languages.manifest.json` `code` 字段严格一致）。
    pub const fn canonical_tag(self) -> &'static str {
        match self {
            Self::ZhCN => "zh-CN",
            Self::ZhTW => "zh-TW",
            Self::EnUS => "en-US",
            Self::JaJP => "ja-JP",
            Self::KoKR => "ko-KR",
            Self::RuRU => "ru-RU",
            Self::PtBR => "pt-BR",
            Self::EsES => "es-ES",
            Self::DeDE => "de-DE",
            Self::FrFR => "fr-FR",
            Self::PlPL => "pl-PL",
            Self::TrTR => "tr-TR",
            Self::ViVN => "vi-VN",
            Self::ItIT => "it-IT",
            Self::IdID => "id-ID",
            Self::ArSA => "ar-SA",
        }
    }

    /// 返回 UI 词典包短代码（与 `i18n/languages.manifest.json` `bundle` 字段及 `i18n/locales/*.json` 一致）。
    pub const fn bundle_code(self) -> &'static str {
        match self {
            Self::ZhCN => "zh",
            Self::ZhTW => "zh-TW",
            Self::EnUS => "en",
            Self::JaJP => "ja",
            Self::KoKR => "ko",
            Self::RuRU => "ru",
            Self::PtBR => "pt-BR",
            Self::EsES => "es",
            Self::DeDE => "de",
            Self::FrFR => "fr",
            Self::PlPL => "pl",
            Self::TrTR => "tr",
            Self::ViVN => "vi",
            Self::ItIT => "it",
            Self::IdID => "id",
            Self::ArSA => "ar",
        }
    }

    /// 返回标准英文显示名。
    pub const fn english_name(self) -> &'static str {
        match self {
            Self::ZhCN => "Chinese (Simplified)",
            Self::ZhTW => "Chinese (Traditional)",
            Self::EnUS => "English",
            Self::JaJP => "Japanese",
            Self::KoKR => "Korean",
            Self::RuRU => "Russian",
            Self::PtBR => "Portuguese (Brazil)",
            Self::EsES => "Spanish",
            Self::DeDE => "German",
            Self::FrFR => "French",
            Self::PlPL => "Polish",
            Self::TrTR => "Turkish",
            Self::ViVN => "Vietnamese",
            Self::ItIT => "Italian",
            Self::IdID => "Indonesian",
            Self::ArSA => "Arabic",
        }
    }

    /// 返回母语显示名。
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::ZhCN => "简体中文",
            Self::ZhTW => "繁體中文",
            Self::EnUS => "English",
            Self::JaJP => "日本語",
            Self::KoKR => "한국어",
            Self::RuRU => "Русский",
            Self::PtBR => "Português (Brasil)",
            Self::EsES => "Español",
            Self::DeDE => "Deutsch",
            Self::FrFR => "Français",
            Self::PlPL => "Polski",
            Self::TrTR => "Türkçe",
            Self::ViVN => "Tiếng Việt",
            Self::ItIT => "Italiano",
            Self::IdID => "Bahasa Indonesia",
            Self::ArSA => "العربية",
        }
    }

    /// 判断官方语种是否为从右到左 (RTL) 书写方向（当前仅 `ar-SA` 为 RTL）。
    #[inline]
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::ArSA)
    }

    /// 判断语种是否为中文（简体或繁体）。
    #[inline]
    pub const fn is_chinese(self) -> bool {
        matches!(self, Self::ZhCN | Self::ZhTW)
    }

    /// 是否禁止非汉字语境出现 CJK 汉字字符（对齐 `languages.manifest.json` `forbidHanScript`）。
    #[inline]
    pub const fn forbid_han_script(self) -> bool {
        !matches!(self, Self::ZhCN | Self::ZhTW | Self::JaJP)
    }

    /// 返回该语种是否为内联原值语种（`zh-CN` / `en-US` 零磁盘词典加载）。
    #[inline]
    pub const fn uses_inline_source_literals(self) -> bool {
        matches!(self, Self::ZhCN | Self::EnUS)
    }

    /// 将 Windows `LANGID`（`winnt.h` PRIMARYLANGID + SUBLANGID）精准映射为 16 官方语种（未知语言安全回退 `EnUS`）。
    pub const fn from_windows_langid(lang_id: u16) -> Self {
        let primary = lang_id & 0x03FF;
        let sub = (lang_id >> 10) & 0x003F;
        match primary {
            0x01 => Self::ArSA, // LANG_ARABIC
            0x04 => match sub {
                // 繁体中文：台湾 (0x01) / 香港 (0x03) / 澳门 (0x05)
                0x01 | 0x03 | 0x05 => Self::ZhTW,
                _ => Self::ZhCN,
            },
            0x07 => Self::DeDE, // LANG_GERMAN
            0x09 => Self::EnUS, // LANG_ENGLISH
            0x0A => Self::EsES, // LANG_SPANISH
            0x0C => Self::FrFR, // LANG_FRENCH
            0x10 => Self::ItIT, // LANG_ITALIAN
            0x11 => Self::JaJP, // LANG_JAPANESE
            0x12 => Self::KoKR, // LANG_KOREAN
            0x15 => Self::PlPL, // LANG_POLISH
            0x16 => Self::PtBR, // LANG_PORTUGUESE
            0x19 => Self::RuRU, // LANG_RUSSIAN
            0x1F => Self::TrTR, // LANG_TURKISH
            0x21 => Self::IdID, // LANG_INDONESIAN
            0x2A => Self::ViVN, // LANG_VIETNAMESE
            _ => Self::EnUS,
        }
    }

    /// 通过 Win32 `GetUserDefaultUILanguage()` 探测当前操作系统界面语言。
    #[inline]
    pub fn detect_system() -> Self {
        detect_system_ui_language()
    }

    /// 返回匹配当前语种书写系统的首选原生 Windows UI 字体族（与 `languages.manifest.json` `cjkFontFallback` 一致）。
    pub const fn preferred_ui_font_family(self) -> &'static str {
        match self {
            Self::ZhCN => "Microsoft YaHei UI",
            Self::ZhTW => "Microsoft JhengHei UI",
            Self::JaJP => "Yu Gothic UI",
            Self::KoKR => "Malgun Gothic",
            Self::EnUS
            | Self::RuRU
            | Self::PtBR
            | Self::EsES
            | Self::DeDE
            | Self::FrFR
            | Self::PlPL
            | Self::TrTR
            | Self::ViVN
            | Self::ItIT
            | Self::IdID
            | Self::ArSA => "Segoe UI",
        }
    }

    /// 按语种与是否偏好 Hinting 字体（96 DPI 低分屏）返回最匹配清晰度的 Windows 字族候选序列。
    pub const fn preferred_font_stack(self, prefer_hinted_cjk: bool) -> &'static [&'static str] {
        if prefer_hinted_cjk {
            match self {
                Self::ZhCN => &[
                    "Microsoft YaHei UI",
                    "Segoe UI Variable Text",
                    "Segoe UI",
                    "Noto Sans SC",
                    "Source Han Sans SC",
                    "HarmonyOS Sans SC",
                ],
                Self::ZhTW => &[
                    "Microsoft JhengHei UI",
                    "Microsoft YaHei UI",
                    "Segoe UI",
                    "Noto Sans TC",
                    "Noto Sans SC",
                ],
                _ => self.preferred_font_stack(false),
            }
        } else {
            match self {
                Self::ZhCN => &[
                    "Noto Sans SC",
                    "Source Han Sans SC",
                    "HarmonyOS Sans SC",
                    "Microsoft YaHei UI",
                    "Segoe UI Variable Text",
                    "Segoe UI",
                ],
                Self::ZhTW => &[
                    "Noto Sans TC",
                    "Noto Sans SC",
                    "Microsoft JhengHei UI",
                    "Source Han Sans SC",
                    "Microsoft YaHei UI",
                    "Segoe UI",
                ],
                Self::JaJP => &[
                    "Yu Gothic UI",
                    "Meiryo UI",
                    "Noto Sans JP",
                    "Noto Sans SC",
                    "Segoe UI Variable Text",
                    "Segoe UI",
                ],
                Self::KoKR => &[
                    "Malgun Gothic",
                    "Noto Sans KR",
                    "Noto Sans SC",
                    "Segoe UI Variable Text",
                    "Segoe UI",
                ],
                Self::ArSA => &[
                    "Segoe UI",
                    "Tahoma",
                    "Segoe UI Variable Text",
                    "Arial",
                ],
                Self::EnUS
                | Self::RuRU
                | Self::PtBR
                | Self::EsES
                | Self::DeDE
                | Self::FrFR
                | Self::PlPL
                | Self::TrTR
                | Self::ViVN
                | Self::ItIT
                | Self::IdID => &[
                    "Segoe UI Variable Text",
                    "Segoe UI",
                    "Noto Sans SC",
                    "Microsoft YaHei UI",
                ],
            }
        }
    }

    /// 阿语/越南语等含上下附加音标的文字适当放宽行高系数，防止连写/音标截顶或重叠。
    #[inline]
    pub const fn line_height_multiplier(self) -> f32 {
        match self {
            Self::ArSA => 1.15,
            Self::ViVN => 1.06,
            _ => 1.0,
        }
    }
}

/// 探测宿主当前 OS 默认界面语言（零 `windows` crate 依赖，仅在 Windows 下按需链接 `kernel32`）。
pub fn detect_system_ui_language() -> UiLanguage {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        UiLanguage::from_windows_langid(lang_id)
    }
    #[cfg(not(windows))]
    {
        UiLanguage::EnUS
    }
}

pub(crate) fn normalize_tag_ascii(tag: &str) -> String {
    tag.trim()
        .chars()
        .map(|c| {
            if c == '_' {
                '-'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

/// 判断配置值是否表示「跟随系统语言」（`""` / `"auto"` / `"system"` / `"default"`）。
pub fn is_follow_system_setting(raw: &str) -> bool {
    let lower = normalize_tag_ascii(raw);
    lower.is_empty() || lower == "auto" || lower == "system" || lower == "default"
}

/// 精确匹配 16 个官方语种标签及官方别名（未知标签返回 `None`，不自动回退 `EnUS`）。
pub fn try_parse_official_language_tag(tag: &str) -> Option<UiLanguage> {
    match normalize_tag_ascii(tag).as_str() {
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "zh-hans-cn" | "zh-hans-sg" | "chs" => {
            Some(UiLanguage::ZhCN)
        }
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" | "zh-hant-hk" | "zh-hant-mo"
        | "cht" => Some(UiLanguage::ZhTW),
        "en" | "en-us" | "en-gb" => Some(UiLanguage::EnUS),
        "ja" | "ja-jp" => Some(UiLanguage::JaJP),
        "ko" | "ko-kr" => Some(UiLanguage::KoKR),
        "ru" | "ru-ru" => Some(UiLanguage::RuRU),
        "pt" | "pt-br" | "pt-pt" => Some(UiLanguage::PtBR),
        "es" | "es-es" | "es-419" | "es-mx" => Some(UiLanguage::EsES),
        "de" | "de-de" | "de-at" | "de-ch" => Some(UiLanguage::DeDE),
        "fr" | "fr-fr" | "fr-ca" | "fr-be" | "fr-ch" => Some(UiLanguage::FrFR),
        "pl" | "pl-pl" => Some(UiLanguage::PlPL),
        "tr" | "tr-tr" => Some(UiLanguage::TrTR),
        "vi" | "vi-vn" => Some(UiLanguage::ViVN),
        "it" | "it-it" | "it-ch" => Some(UiLanguage::ItIT),
        "id" | "id-id" | "in" | "in-id" => Some(UiLanguage::IdID),
        "ar" | "ar-sa" | "ar-eg" | "ar-ae" => Some(UiLanguage::ArSA),
        _ => None,
    }
}

/// 将任意 BCP-47 语言标签或简写归一化为 16 官方语种（未知语种统一安全兜底 `EnUS`）。
pub fn parse_language_tag(tag: &str) -> UiLanguage {
    let lower = normalize_tag_ascii(tag);
    let primary = lower.split('-').next().unwrap_or("");
    match primary {
        "zh" => {
            if lower.contains("tw")
                || lower.contains("hk")
                || lower.contains("mo")
                || lower.contains("hant")
            {
                UiLanguage::ZhTW
            } else {
                UiLanguage::ZhCN
            }
        }
        "tw" | "cht" => UiLanguage::ZhTW,
        "chs" => UiLanguage::ZhCN,
        "ja" | "jp" => UiLanguage::JaJP,
        "ko" | "kr" => UiLanguage::KoKR,
        "ru" => UiLanguage::RuRU,
        "pt" => UiLanguage::PtBR,
        "es" => UiLanguage::EsES,
        "de" => UiLanguage::DeDE,
        "fr" => UiLanguage::FrFR,
        "pl" => UiLanguage::PlPL,
        "tr" => UiLanguage::TrTR,
        "vi" => UiLanguage::ViVN,
        "it" => UiLanguage::ItIT,
        "id" | "in" => UiLanguage::IdID,
        "ar" => UiLanguage::ArSA,
        _ => UiLanguage::EnUS,
    }
}

/// 解析用户配置语言设置（支持 `"auto"`/`"system"`/`"default"`/`""` 自动跟随系统语言，否则按 16 语种解析）。
pub fn resolve_ui_language(raw: &str) -> UiLanguage {
    if is_follow_system_setting(raw) {
        detect_system_ui_language()
    } else {
        parse_language_tag(raw)
    }
}

/// 按主请求覆盖标签与备选配置标签解析最终生效语种。
pub fn resolve_ui_language_with_fallback(primary_tag: &str, config_tag: &str) -> UiLanguage {
    let primary = primary_tag.trim();
    if !primary.is_empty() {
        resolve_ui_language(primary)
    } else {
        resolve_ui_language(config_tag)
    }
}

/// 将配置语言标签归一化为 16 语种规范 BCP-47 标签（`"zh-CN"`, `"en-US"`, ...）。
#[inline]
pub fn normalize_canonical_language_tag(raw: &str) -> &'static str {
    resolve_ui_language(raw).canonical_tag()
}

/// 将配置语言标签归一化为 16 语种短代码（`"zh"`, `"zh-TW"`, `"en"`, ...）。
#[inline]
pub fn normalize_bundle_code(raw: &str) -> &'static str {
    resolve_ui_language(raw).bundle_code()
}

/// 判断任意语言标签字符串是否为 RTL 书写方向（涵盖 `ar` / `ar-*` / `he` / `fa`）。
#[inline]
pub fn is_rtl_language_tag(raw: &str) -> bool {
    let lower = normalize_tag_ascii(raw);
    let primary = lower.split('-').next().unwrap_or("");
    matches!(primary, "ar" | "he" | "iw" | "fa")
}

/// 判断在给定屏幕 DPI 缩放与用户 UI 缩放下是否应优先使用 TrueType Hinting 中文字体（`<= 1.05`）。
#[inline]
pub fn should_prefer_hinted_cjk_font(dpi_scale: f32, user_ui_scale: f32) -> bool {
    let eff = dpi_scale * user_ui_scale;
    eff.is_finite() && eff > 0.0 && eff <= LOW_DPI_HINTED_FONT_MAX_SCALE
}

fn is_valid_native_locales_dir(dir: &Path) -> bool {
    dir.is_dir() && dir.join("zh-CN.json").is_file()
}

/// 4 级原生词典目录探测：
/// 1) `exe_dir/resources/locales/native`
/// 2) `exe_dir/../resources/locales/native`
/// 3) `app_data_dir/resources/locales/native`
/// 4) 开发态 workspace 祖先目录（依次遍历 `exe_dir`、`extra_search_seeds` 各自的祖先）`resources/locales/native`
pub fn resolve_native_locales_dir(
    exe_dir: Option<&Path>,
    app_data_dir: &Path,
    extra_search_seeds: &[&Path],
) -> Option<PathBuf> {
    if let Some(ed) = exe_dir {
        let p1 = ed.join("resources").join("locales").join("native");
        if is_valid_native_locales_dir(&p1) {
            return Some(p1);
        }
        if let Some(parent) = ed.parent() {
            let p2 = parent.join("resources").join("locales").join("native");
            if is_valid_native_locales_dir(&p2) {
                return Some(p2);
            }
        }
    }

    let p3 = app_data_dir.join("resources").join("locales").join("native");
    if is_valid_native_locales_dir(&p3) {
        return Some(p3);
    }

    for seed in exe_dir.into_iter().chain(extra_search_seeds.iter().copied()) {
        for ancestor in seed.ancestors() {
            let candidate = ancestor.join("resources").join("locales").join("native");
            if is_valid_native_locales_dir(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

/// 将任意原始系统区域标签归一化为零隐私 26 桶白名单 OS 主语言粗桶。
pub fn normalize_os_primary_lang_bucket(raw_locale_tag: &str) -> &'static str {
    let lower = normalize_tag_ascii(raw_locale_tag);
    if lower.is_empty() {
        return "other";
    }
    let primary = lower.split('-').next().unwrap_or("");
    match primary {
        "zh" => {
            if lower.contains("tw")
                || lower.contains("hk")
                || lower.contains("mo")
                || lower.contains("hant")
            {
                "zh-tw"
            } else {
                "zh"
            }
        }
        "id" | "in" => "id",
        "he" | "iw" => "he",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        "ru" => "ru",
        "pt" => "pt",
        "es" => "es",
        "de" => "de",
        "fr" => "fr",
        "pl" => "pl",
        "tr" => "tr",
        "vi" => "vi",
        "it" => "it",
        "ar" => "ar",
        "uk" => "uk",
        "nl" => "nl",
        "cs" => "cs",
        "th" => "th",
        "hi" => "hi",
        "sv" => "sv",
        "hu" => "hu",
        "fa" => "fa",
        _ => "other",
    }
}

/// 位置占位符 `{0}`, `{1}`, ... 无 panic 单遍扫描格式化函数。
///
/// 工程保证：
/// - 永不 panic（越界索引、未闭合 `{`、非法数字均原样安全保留）；
/// - 支持日/韩/俄/阿拉伯语任意语序重排及重复引用同一参数；
/// - 单遍线性扫描：参数文本中即使包含 `{1}` 也绝不会被二次展开。
pub fn format_positional(template: &str, args: &[&str]) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1
                && j < bytes.len()
                && bytes[j] == b'}'
                && let Ok(idx) = template[i + 1..j].parse::<usize>()
                && let Some(&replacement) = args.get(idx)
            {
                out.push_str(replacement);
                i = j + 1;
                continue;
            }
        }
        let ch = template[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// 内存单语种原生词典快照。
#[derive(Debug, Default)]
struct NativeCatalog {
    entries: HashMap<String, String>,
}

impl NativeCatalog {
    fn lookup(&self, zh: &str, en: &str) -> Option<&str> {
        if !zh.is_empty() {
            let composite = format!("{zh}{NATIVE_COMPOSITE_KEY_SEP}{en}");
            if let Some(val) = self.entries.get(&composite) {
                return Some(val.as_str());
            }
        }
        self.entries.get(en).map(String::as_str)
    }

    fn lookup_overlay_safe(&self, target_lang: UiLanguage, zh: &str, en: &str) -> Option<&str> {
        if !zh.is_empty() {
            let composite = format!("{zh}{NATIVE_COMPOSITE_KEY_SEP}{en}");
            if let Some(val) = self.entries.get(&composite) {
                if !is_untranslated_identity_native_overlay_entry(
                    target_lang,
                    &composite,
                    val,
                    zh,
                    en,
                ) {
                    return Some(val.as_str());
                }
                return None;
            }
        }
        if let Some(val) = self.entries.get(en)
            && !is_untranslated_identity_native_overlay_entry(target_lang, en, val, zh, en)
        {
            return Some(val.as_str());
        }
        None
    }
}

struct ActiveCatalogSlot {
    language: UiLanguage,
    catalog: Arc<NativeCatalog>,
}

struct ActiveCustomOverlay {
    meta: CustomLanguagePackMeta,
    pack_path: PathBuf,
    loaded: bool,
    catalog: Option<Arc<NativeCatalog>>,
}

struct ManagerState {
    configured_setting: String,
    system_language: UiLanguage,
    effective_language: UiLanguage,
    effective_rtl: bool,
    catalog_dir: Option<PathBuf>,
    custom_pack_dir: Option<PathBuf>,
    /// 严格单活跃语种按需加载槽位：切换语种时立即驱逐旧语种，绝不驻留多份词典。
    active_official: Option<ActiveCatalogSlot>,
    active_custom: Option<ActiveCustomOverlay>,
}

/// 线程安全 16 语种单语种按需加载国际化引擎（零 `t3k-config` 反向依赖）。
pub struct I18nCatalogManager {
    state: RwLock<ManagerState>,
}

impl I18nCatalogManager {
    /// 构造词典管理器（显式注入官方原生词典目录、自定义语言包目录及宿主系统语言）。
    pub fn new(
        catalog_dir: Option<PathBuf>,
        custom_pack_dir: Option<PathBuf>,
        system_language: UiLanguage,
    ) -> Self {
        let mgr = Self {
            state: RwLock::new(ManagerState {
                configured_setting: "auto".to_string(),
                system_language,
                effective_language: system_language,
                effective_rtl: system_language.is_rtl(),
                catalog_dir,
                custom_pack_dir,
                active_official: None,
                active_custom: None,
            }),
        };
        mgr.set_language("auto");
        mgr
    }

    /// 切换活跃语言设置（支持 `"auto"`, 16 官方标签及 `"custom:<id>"`）。
    /// 切换时立即驱逐旧语种大词典与旧自定义覆盖层，新语种在首次 `tr()` 查询时按需单语种懒加载。
    pub fn set_language(&self, raw_setting: &str) {
        let mut st = match self.state.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        st.configured_setting = raw_setting.trim().to_string();
        st.active_custom = None;

        if let Some(ext_id) = extract_custom_pack_id(raw_setting) {
            let mut eff_lang = UiLanguage::EnUS;
            let mut eff_rtl = false;
            if let Some(ref custom_dir) = st.custom_pack_dir
                && let Some(pack_path) = resolve_custom_pack_file_path_in_dir(custom_dir, &ext_id)
                && let Some((meta, _, _)) = load_custom_pack_meta_from_file(&pack_path)
            {
                eff_lang = parse_language_tag(&meta.base_locale);
                eff_rtl = meta.dir == "rtl";
                st.active_custom = Some(ActiveCustomOverlay {
                    meta,
                    pack_path,
                    loaded: false,
                    catalog: None,
                });
            }
            st.effective_language = eff_lang;
            st.effective_rtl = eff_rtl;
        } else {
            let eff_lang = if is_follow_system_setting(raw_setting) {
                st.system_language
            } else {
                parse_language_tag(raw_setting)
            };
            let mut eff_rtl = eff_lang.is_rtl();
            if let Some(ref custom_dir) = st.custom_pack_dir
                && let Some(pack_path) =
                    resolve_custom_pack_file_path_in_dir(custom_dir, eff_lang.canonical_tag())
                && let Some((meta, _, _)) = load_custom_pack_meta_from_file(&pack_path)
            {
                eff_rtl = meta.dir == "rtl";
                st.active_custom = Some(ActiveCustomOverlay {
                    meta,
                    pack_path,
                    loaded: false,
                    catalog: None,
                });
            }
            st.effective_language = eff_lang;
            st.effective_rtl = eff_rtl;
        }

        // 若新语种与已加载槽位不一致（或为内联语种 zh-CN/en-US），立即释放旧词典内存
        let keep = st
            .active_official
            .as_ref()
            .is_some_and(|slot| {
                slot.language == st.effective_language && !slot.language.uses_inline_source_literals()
            });
        if !keep {
            st.active_official = None;
        }
    }

    /// 返回用户配置的目标语言原始设置值（如 `"auto"` / `"zh-CN"` / `"custom:my_pack"`）。
    pub fn configured_language(&self) -> String {
        match self.state.read() {
            Ok(g) => g.configured_setting.clone(),
            Err(p) => p.into_inner().configured_setting.clone(),
        }
    }

    /// 立即从磁盘重载当前配置语种及自定义语言包覆盖层（驱逐内存旧缓存）。
    pub fn reload(&self) {
        let cur = self.configured_language();
        self.set_language(&cur);
    }

    /// 若当前激活的是 `"custom:<id>"` 且对应包已被删除或损坏，安全回退到 `fallback_lang` 并返回 `true`。
    pub fn fallback_if_active_pack_missing(&self, fallback_lang: &str) -> bool {
        let should_fallback = {
            let guard = match self.state.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            extract_custom_pack_id(&guard.configured_setting).is_some()
                && guard.active_custom.is_none()
        };
        if should_fallback {
            self.set_language(fallback_lang);
            true
        } else {
            false
        }
    }

    /// 返回当前生效的官方基础语种。
    pub fn effective_language(&self) -> UiLanguage {
        match self.state.read() {
            Ok(g) => g.effective_language,
            Err(p) => p.into_inner().effective_language,
        }
    }

    /// 返回当前生效界面是否为 RTL 书写方向（遵循活跃自定义包 `meta.dir`，否则遵循官方语种 `ar-SA`）。
    pub fn is_rtl(&self) -> bool {
        match self.state.read() {
            Ok(g) => g.effective_rtl,
            Err(p) => p.into_inner().effective_rtl,
        }
    }

    /// 返回当前活跃自定义语言包元数据快照（无活跃自定义包时返回 `None`）。
    pub fn active_custom_pack_meta(&self) -> Option<CustomLanguagePackMeta> {
        let guard = match self.state.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.active_custom.as_ref().map(|c| c.meta.clone())
    }

    /// 诊断查询：当前内存中实际加载的官方语种槽位（用于断言单语种按需懒加载）。
    pub fn loaded_official_language(&self) -> Option<UiLanguage> {
        let guard = match self.state.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.active_official.as_ref().map(|s| s.language)
    }

    /// 翻译原生 UI 文案：
    /// 1. 优先命中活跃自定义语言包覆盖层（自动拦截未翻译英文原键毒化条目）；
    /// 2. `zh-CN` 直返 `zh`、`en-US` 直返 `en`（零磁盘 I/O）；
    /// 3. 其余 14 语种按需单语种懒加载 `<tag>.json` 查表；
    /// 4. 词典缺失或词条未命中时统一安全兜底 `en` (`en-US`)。
    pub fn tr(&self, zh: &str, en: &str) -> String {
        let (eff_lang, overlay_cat) = self.ensure_custom_overlay_loaded();
        if let Some(overlay) = overlay_cat
            && let Some(hit) = overlay.lookup_overlay_safe(eff_lang, zh, en)
        {
            return hit.to_string();
        }

        if eff_lang == UiLanguage::ZhCN {
            return zh.to_string();
        }
        if eff_lang == UiLanguage::EnUS {
            return en.to_string();
        }

        if let Some(cat) = self.ensure_official_catalog_loaded(eff_lang)
            && let Some(hit) = cat.lookup(zh, en)
        {
            return hit.to_string();
        }

        // 最终全局兜底 en-US
        en.to_string()
    }

    /// 翻译并执行无 panic 位置占位符 `{0}`, `{1}` 格式化。
    pub fn tr_fmt(&self, zh_fmt: &str, en_fmt: &str, args: &[&str]) -> String {
        let translated = self.tr(zh_fmt, en_fmt);
        format_positional(&translated, args)
    }

    fn ensure_custom_overlay_loaded(&self) -> (UiLanguage, Option<Arc<NativeCatalog>>) {
        let maybe_path = {
            let guard = match self.state.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            match &guard.active_custom {
                None => return (guard.effective_language, None),
                Some(c) if c.loaded => return (guard.effective_language, c.catalog.clone()),
                Some(c) => (guard.effective_language, c.pack_path.clone()),
            }
        };

        let entries = load_custom_pack_native_entries_from_file(&maybe_path.1);
        let catalog = (!entries.is_empty()).then(|| Arc::new(NativeCatalog { entries }));

        let mut guard = match self.state.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(ref mut c) = guard.active_custom
            && c.pack_path == maybe_path.1
        {
            c.loaded = true;
            c.catalog = catalog.clone();
        }
        (guard.effective_language, catalog)
    }

    fn ensure_official_catalog_loaded(&self, lang: UiLanguage) -> Option<Arc<NativeCatalog>> {
        if lang.uses_inline_source_literals() {
            return None;
        }
        let catalog_dir = {
            let guard = match self.state.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(ref slot) = guard.active_official
                && slot.language == lang
            {
                return Some(Arc::clone(&slot.catalog));
            }
            guard.catalog_dir.clone()
        };

        let loaded = Arc::new(load_official_catalog_from_disk(lang, catalog_dir.as_deref()));

        let mut guard = match self.state.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        // 严格单语种驻留：直接替换槽位，旧语种词典引用计数归零释放
        guard.active_official = Some(ActiveCatalogSlot {
            language: lang,
            catalog: Arc::clone(&loaded),
        });
        Some(loaded)
    }
}

fn load_official_catalog_from_disk(lang: UiLanguage, catalog_dir: Option<&Path>) -> NativeCatalog {
    let Some(dir) = catalog_dir else {
        return NativeCatalog::default();
    };
    let path = dir.join(format!("{}.json", lang.canonical_tag()));
    let Ok(raw) = fs::read_to_string(&path) else {
        return NativeCatalog::default();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) else {
        return NativeCatalog::default();
    };
    let mut entries = HashMap::with_capacity(map.len());
    for (k, v) in map {
        if let Value::String(s) = v
            && !k.is_empty()
            && !s.is_empty()
        {
            entries.insert(k, s);
        }
    }
    NativeCatalog { entries }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("t3k_i18n_cat_{tag}_{}_{}", std::process::id(), id));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sixteen_official_languages_rtl_and_en_us_fallback() {
        assert_eq!(UiLanguage::ALL.len(), 16);
        for lang in UiLanguage::ALL {
            let tag = lang.canonical_tag();
            assert_eq!(try_parse_official_language_tag(tag), Some(lang));
            assert_eq!(parse_language_tag(tag), lang);
            assert_eq!(lang.is_rtl(), lang == UiLanguage::ArSA);
        }
        assert_eq!(try_parse_official_language_tag("uk-UA"), None);
        assert_eq!(parse_language_tag("uk-UA"), UiLanguage::EnUS);
        assert_eq!(normalize_os_primary_lang_bucket("zh-HK"), "zh-tw");
        assert_eq!(normalize_os_primary_lang_bucket("uk-UA"), "uk");
        assert_eq!(normalize_os_primary_lang_bucket("xx-ZZ"), "other");
    }

    #[test]
    fn positional_formatter_reorders_and_never_panics_or_double_expands() {
        // 日语/韩语语序重排
        assert_eq!(
            format_positional("{1}件中{0}件完了 ({0})", &["3", "10"]),
            "10件中3件完了 (3)"
        );
        // 越界与非法占位符原样保留绝不 panic
        assert_eq!(
            format_positional("val={0}, oob={5}, bad={abc}, unclosed={0", &["OK"]),
            "val=OK, oob={5}, bad={abc}, unclosed={0"
        );
        // 防二次展开注入：参数 0 内包含 "{1}" 不得被参数 1 再次替换
        assert_eq!(
            format_positional("{0} -> {1}", &["literal {1}", "SECOND"]),
            "literal {1} -> SECOND"
        );
    }

    #[test]
    fn single_language_lazy_load_evicts_previous_and_falls_back_to_en_us() {
        let dir = unique_dir("lazy");
        fs::write(
            dir.join("ja-JP.json"),
            r#"{"保存||Save":"保存する","导出 {0} 个项目||Export {0} items":"{0} 件をエクスポート"}"#,
        )
        .unwrap();
        fs::write(
            dir.join("ar-SA.json"),
            r#"{"Save":"حفظ"}"#,
        )
        .unwrap();

        let mgr = I18nCatalogManager::new(Some(dir.clone()), None, UiLanguage::ZhCN);
        assert_eq!(mgr.loaded_official_language(), None);
        assert_eq!(mgr.tr("保存", "Save"), "保存");
        assert_eq!(mgr.loaded_official_language(), None);

        // 切至 ja-JP：未查询前尚未读盘；查询后仅加载 ja-JP
        mgr.set_language("ja-JP");
        assert_eq!(mgr.loaded_official_language(), None);
        assert_eq!(mgr.tr("保存", "Save"), "保存する");
        assert_eq!(mgr.loaded_official_language(), Some(UiLanguage::JaJP));
        assert_eq!(
            mgr.tr_fmt("导出 {0} 个项目", "Export {0} items", &["5"]),
            "5 件をエクスポート"
        );
        // 缺失键安全兜底 en-US
        assert_eq!(mgr.tr("未知词条", "Missing Entry"), "Missing Entry");

        // 切至 ar-SA：立即驱逐 ja-JP，RTL 变为 true
        mgr.set_language("ar-SA");
        assert!(mgr.is_rtl());
        assert_eq!(mgr.loaded_official_language(), None);
        assert_eq!(mgr.tr("保存", "Save"), "حفظ");
        assert_eq!(mgr.loaded_official_language(), Some(UiLanguage::ArSA));

        // 切回 en-US：驱逐 ar-SA，零词典常驻
        mgr.set_language("en-US");
        assert!(!mgr.is_rtl());
        assert_eq!(mgr.loaded_official_language(), None);
        assert_eq!(mgr.tr("保存", "Save"), "Save");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn maps_windows_langid_accurately_for_all_16_languages() {
        assert_eq!(UiLanguage::from_windows_langid(0x0401), UiLanguage::ArSA);
        assert_eq!(UiLanguage::from_windows_langid(0x0C01), UiLanguage::ArSA);
        assert_eq!(UiLanguage::from_windows_langid(0x0804), UiLanguage::ZhCN);
        assert_eq!(UiLanguage::from_windows_langid(0x1004), UiLanguage::ZhCN);
        assert_eq!(UiLanguage::from_windows_langid(0x0404), UiLanguage::ZhTW);
        assert_eq!(UiLanguage::from_windows_langid(0x0C04), UiLanguage::ZhTW);
        assert_eq!(UiLanguage::from_windows_langid(0x1404), UiLanguage::ZhTW);
        assert_eq!(UiLanguage::from_windows_langid(0x0407), UiLanguage::DeDE);
        assert_eq!(UiLanguage::from_windows_langid(0x0C07), UiLanguage::DeDE);
        assert_eq!(UiLanguage::from_windows_langid(0x0409), UiLanguage::EnUS);
        assert_eq!(UiLanguage::from_windows_langid(0x0809), UiLanguage::EnUS);
        assert_eq!(UiLanguage::from_windows_langid(0x0C0A), UiLanguage::EsES);
        assert_eq!(UiLanguage::from_windows_langid(0x080A), UiLanguage::EsES);
        assert_eq!(UiLanguage::from_windows_langid(0x040C), UiLanguage::FrFR);
        assert_eq!(UiLanguage::from_windows_langid(0x0C0C), UiLanguage::FrFR);
        assert_eq!(UiLanguage::from_windows_langid(0x0410), UiLanguage::ItIT);
        assert_eq!(UiLanguage::from_windows_langid(0x0411), UiLanguage::JaJP);
        assert_eq!(UiLanguage::from_windows_langid(0x0412), UiLanguage::KoKR);
        assert_eq!(UiLanguage::from_windows_langid(0x0415), UiLanguage::PlPL);
        assert_eq!(UiLanguage::from_windows_langid(0x0416), UiLanguage::PtBR);
        assert_eq!(UiLanguage::from_windows_langid(0x0816), UiLanguage::PtBR);
        assert_eq!(UiLanguage::from_windows_langid(0x0419), UiLanguage::RuRU);
        assert_eq!(UiLanguage::from_windows_langid(0x041F), UiLanguage::TrTR);
        assert_eq!(UiLanguage::from_windows_langid(0x0421), UiLanguage::IdID);
        assert_eq!(UiLanguage::from_windows_langid(0x042A), UiLanguage::ViVN);
        // 未知 LANGID（如瑞典语 0x041D）安全兜底 EnUS
        assert_eq!(UiLanguage::from_windows_langid(0x041D), UiLanguage::EnUS);
    }

    #[test]
    fn rtl_bundle_codes_and_font_stacks_match_all_16_languages() {
        use std::collections::HashSet;

        let mut canonical_seen = HashSet::new();
        let mut bundle_seen = HashSet::new();
        for lang in UiLanguage::ALL {
            assert!(canonical_seen.insert(lang.canonical_tag()));
            assert!(bundle_seen.insert(lang.bundle_code()));
            assert_eq!(parse_language_tag(lang.bundle_code()), lang);
            assert_eq!(normalize_canonical_language_tag(lang.bundle_code()), lang.canonical_tag());
            assert_eq!(normalize_bundle_code(lang.canonical_tag()), lang.bundle_code());
            assert_eq!(lang.is_rtl(), lang == UiLanguage::ArSA);
            assert_eq!(is_rtl_language_tag(lang.canonical_tag()), lang == UiLanguage::ArSA);
            assert_eq!(is_rtl_language_tag(lang.bundle_code()), lang == UiLanguage::ArSA);
            assert_eq!(
                lang.forbid_han_script(),
                !matches!(lang, UiLanguage::ZhCN | UiLanguage::ZhTW | UiLanguage::JaJP)
            );

            let expected_family = match lang {
                UiLanguage::ZhCN => "Microsoft YaHei UI",
                UiLanguage::ZhTW => "Microsoft JhengHei UI",
                UiLanguage::JaJP => "Yu Gothic UI",
                UiLanguage::KoKR => "Malgun Gothic",
                _ => "Segoe UI",
            };
            assert_eq!(lang.preferred_ui_font_family(), expected_family);
        }
        assert_eq!(canonical_seen.len(), 16);
        assert_eq!(bundle_seen.len(), 16);

        // RTL 语种与行高系数
        assert!(is_rtl_language_tag("ar-EG"));
        assert!(is_rtl_language_tag("he-IL"));
        assert!(is_rtl_language_tag("fa-IR"));
        assert!(!is_rtl_language_tag("en-US"));
        assert!((UiLanguage::ArSA.line_height_multiplier() - 1.15).abs() < f32::EPSILON);
        assert!((UiLanguage::ViVN.line_height_multiplier() - 1.06).abs() < f32::EPSILON);
        assert!((UiLanguage::EnUS.line_height_multiplier() - 1.0).abs() < f32::EPSILON);

        // 96 DPI 清晰度字体栈分支
        assert!(should_prefer_hinted_cjk_font(1.0, 1.0));
        assert!(!should_prefer_hinted_cjk_font(1.25, 1.0));
        assert_eq!(UiLanguage::ZhCN.preferred_font_stack(true)[0], "Microsoft YaHei UI");
        assert_eq!(UiLanguage::ZhCN.preferred_font_stack(false)[0], "Noto Sans SC");
        assert_eq!(UiLanguage::ZhTW.preferred_font_stack(true)[0], "Microsoft JhengHei UI");
        assert_eq!(UiLanguage::ZhTW.preferred_font_stack(false)[0], "Noto Sans TC");
        assert_eq!(UiLanguage::JaJP.preferred_font_stack(false)[0], "Yu Gothic UI");
        assert_eq!(UiLanguage::KoKR.preferred_font_stack(false)[0], "Malgun Gothic");
        assert_eq!(UiLanguage::ArSA.preferred_font_stack(false)[0], "Segoe UI");
        assert_eq!(UiLanguage::EnUS.preferred_font_stack(false)[0], "Segoe UI Variable Text");
    }

    #[test]
    fn detect_system_and_tag_aliases_are_consistent() {
        let detected = detect_system_ui_language();
        assert!(UiLanguage::ALL.contains(&detected));
        assert_eq!(UiLanguage::detect_system(), detected);
        assert_eq!(resolve_ui_language("auto"), detected);
        assert_eq!(resolve_ui_language("system"), detected);
        assert_eq!(resolve_ui_language(""), detected);
        assert_eq!(resolve_ui_language_with_fallback("", "ja-JP"), UiLanguage::JaJP);
        assert_eq!(resolve_ui_language_with_fallback("ko", "ja-JP"), UiLanguage::KoKR);
        assert_eq!(parse_language_tag("jp"), UiLanguage::JaJP);
        assert_eq!(parse_language_tag("kr"), UiLanguage::KoKR);
        assert_eq!(parse_language_tag("zh_HK"), UiLanguage::ZhTW);
        assert_eq!(parse_language_tag("chs"), UiLanguage::ZhCN);
        assert_eq!(parse_language_tag("cht"), UiLanguage::ZhTW);
    }

    #[test]
    fn resolves_four_tier_native_locales_dir_priority() {
        let root = unique_dir("dirs");
        let exe_dir = root.join("bin");
        let app_data = root.join("appdata");
        let ws_root = root.join("ws");

        let d_ws = ws_root.join("resources").join("locales").join("native");
        let d_app = app_data.join("resources").join("locales").join("native");
        let d_parent = root.join("resources").join("locales").join("native");
        let d_exe = exe_dir.join("resources").join("locales").join("native");

        for d in [&d_ws, &d_app, &d_parent, &d_exe] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join("zh-CN.json"), r#"{"Save":"保存"}"#).unwrap();
        }

        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, &[&ws_root]),
            Some(d_exe.clone())
        );
        let _ = fs::remove_dir_all(&d_exe);
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, &[&ws_root]),
            Some(d_parent.clone())
        );
        let _ = fs::remove_dir_all(&d_parent);
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, &[&ws_root]),
            Some(d_app.clone())
        );
        let _ = fs::remove_dir_all(&d_app);
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, &[&ws_root]),
            Some(d_ws)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_refreshes_active_custom_pack_and_fallback_recovers_missing_pack() {
        let root = unique_dir("reload_fallback");
        let custom_dir = root.join("locales");
        fs::create_dir_all(&custom_dir).unwrap();
        let pack_path = custom_dir.join("pirate.t3klang.json");
        let v1 = serde_json::json!({
            "schemaVersion": 1,
            "meta": {
                "id": "pirate",
                "name": "Pirate",
                "nativeName": "Pirate",
                "baseLocale": "en-US",
                "dir": "ltr"
            },
            "ui": { "app": { "title": "Tools3000" } },
            "native": { "Save": "Stow v1" }
        });
        fs::write(&pack_path, serde_json::to_string(&v1).unwrap()).unwrap();

        let mgr = I18nCatalogManager::new(None, Some(custom_dir.clone()), UiLanguage::EnUS);
        mgr.set_language("custom:pirate");
        assert_eq!(mgr.tr("保存", "Save"), "Stow v1");

        let v2 = serde_json::json!({
            "schemaVersion": 1,
            "meta": {
                "id": "pirate",
                "name": "Pirate",
                "nativeName": "Pirate",
                "baseLocale": "en-US",
                "dir": "ltr"
            },
            "ui": { "app": { "title": "Tools3000" } },
            "native": { "Save": "Stow v2" }
        });
        fs::write(&pack_path, serde_json::to_string(&v2).unwrap()).unwrap();
        mgr.reload();
        assert_eq!(mgr.tr("保存", "Save"), "Stow v2");

        fs::remove_file(&pack_path).unwrap();
        mgr.reload();
        assert!(mgr.fallback_if_active_pack_missing("zh-CN"));
        assert_eq!(mgr.configured_language(), "zh-CN");
        assert_eq!(mgr.effective_language(), UiLanguage::ZhCN);
        assert_eq!(mgr.tr("保存", "Save"), "保存");

        let _ = fs::remove_dir_all(&root);
    }
}

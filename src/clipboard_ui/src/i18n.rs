// ─────────────────────────────────────────────────────────────────────────────
// i18n.rs — 16 语种单一事实源（编译期从 ui/src/i18n/locales/*.json 生成）
//           + 自定义语言包 (.t3klang.json) 运行期热覆盖 + RTL 与字族解析
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipboardLanguage {
    ZhCN,
    ZhTW,
    EnUS,
    JaJP,
    KoKR,
    RuRU,
    PtBR,
    EsES,
    DeDE,
    FrFR,
    PlPL,
    TrTR,
    ViVN,
    ItIT,
    IdID,
    ArSA,
}

include!(concat!(env!("OUT_DIR"), "/generated_i18n.rs"));

impl ClipboardLanguage {
    pub const ALL: [ClipboardLanguage; 16] = [
        Self::ZhCN,
        Self::ZhTW,
        Self::EnUS,
        Self::JaJP,
        Self::KoKR,
        Self::RuRU,
        Self::PtBR,
        Self::EsES,
        Self::DeDE,
        Self::FrFR,
        Self::PlPL,
        Self::TrTR,
        Self::ViVN,
        Self::ItIT,
        Self::IdID,
        Self::ArSA,
    ];

    pub fn from_tag(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
        match norm.as_str() {
            "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" | "zh-hant-hk"
            | "zh-hant-mo" | "tw" | "cht" => Self::ZhTW,
            "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "zh-hans-cn" | "zh-hans-sg" | "chs" => {
                Self::ZhCN
            }
            "en" | "en-us" | "en-gb" => Self::EnUS,
            "ja" | "ja-jp" | "jp" => Self::JaJP,
            "ko" | "ko-kr" | "kr" => Self::KoKR,
            "ru" | "ru-ru" => Self::RuRU,
            "pt" | "pt-br" | "pt-pt" => Self::PtBR,
            "es" | "es-es" | "es-419" | "es-mx" => Self::EsES,
            "de" | "de-de" | "de-at" | "de-ch" => Self::DeDE,
            "fr" | "fr-fr" | "fr-ca" | "fr-ch" => Self::FrFR,
            "pl" | "pl-pl" => Self::PlPL,
            "tr" | "tr-tr" => Self::TrTR,
            "vi" | "vi-vn" => Self::ViVN,
            "it" | "it-it" => Self::ItIT,
            "id" | "id-id" | "in" | "in-id" => Self::IdID,
            "ar" | "ar-sa" | "ar-eg" | "ar-ae" => Self::ArSA,
            _ => {
                if norm.starts_with("zh-hant")
                    || norm.starts_with("zh-tw")
                    || norm.starts_with("zh-hk")
                    || norm.starts_with("zh-mo")
                {
                    Self::ZhTW
                } else if norm.starts_with("zh-") {
                    Self::ZhCN
                } else if norm.starts_with("ja-") {
                    Self::JaJP
                } else if norm.starts_with("ko-") {
                    Self::KoKR
                } else if norm.starts_with("ru-") {
                    Self::RuRU
                } else if norm.starts_with("pt-") {
                    Self::PtBR
                } else if norm.starts_with("es-") {
                    Self::EsES
                } else if norm.starts_with("de-") {
                    Self::DeDE
                } else if norm.starts_with("fr-") {
                    Self::FrFR
                } else if norm.starts_with("pl-") {
                    Self::PlPL
                } else if norm.starts_with("tr-") {
                    Self::TrTR
                } else if norm.starts_with("vi-") {
                    Self::ViVN
                } else if norm.starts_with("it-") {
                    Self::ItIT
                } else if norm.starts_with("id-") {
                    Self::IdID
                } else if norm.starts_with("ar-") {
                    Self::ArSA
                } else {
                    Self::EnUS
                }
            }
        }
    }

    pub fn is_rtl(self) -> bool {
        matches!(self, Self::ArSA)
    }

    /// 严格对齐 ui/src/index.css 16 语种字体栈：
    /// - 简体中文优先使用已注册的思源黑体 500（Option 2B），回退 Microsoft YaHei UI；
    /// - 其余 15 语种走各自 Windows 原生最正宗字族，由 parley + fontique 自动跨语种回退。
    pub fn primary_font_family<'a>(self, noto_sc_family: Option<&'a str>) -> &'a str {
        match self {
            Self::ZhCN => noto_sc_family.unwrap_or("Microsoft YaHei UI"),
            Self::ZhTW => "Microsoft JhengHei UI",
            Self::JaJP => "Yu Gothic UI",
            Self::KoKR => "Malgun Gothic",
            Self::ArSA => "Segoe UI",
            _ => "Segoe UI",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocaleBundle {
    pub lang: ClipboardLanguage,
    pub is_rtl: bool,
    pub overrides: HashMap<String, String>,
}

impl Default for LocaleBundle {
    fn default() -> Self {
        Self {
            lang: ClipboardLanguage::EnUS,
            is_rtl: false,
            overrides: HashMap::new(),
        }
    }
}

impl LocaleBundle {
    pub fn new(tag: &str, rtl_override: Option<bool>, overrides: HashMap<String, String>) -> Self {
        let lang = ClipboardLanguage::from_tag(tag);
        let is_rtl = rtl_override.unwrap_or_else(|| lang.is_rtl());
        Self {
            lang,
            is_rtl,
            overrides,
        }
    }

    pub fn tr(&self, key: &str) -> String {
        if let Some(custom) = self.overrides.get(key) {
            if !custom.is_empty() {
                return custom.clone();
            }
        }
        let val = lookup_builtin(self.lang, key);
        if !val.is_empty() {
            return val.to_string();
        }
        lookup_builtin(ClipboardLanguage::EnUS, key).to_string()
    }

    pub fn tr_fmt(&self, key: &str, pairs: &[(&str, &str)]) -> String {
        let mut s = self.tr(key);
        for &(name, value) in pairs {
            let token = format!("{{{{{}}}}}", name);
            s = s.replace(&token, value);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_emoji(s: &str) -> bool {
        s.chars().any(|c| {
            let cp = c as u32;
            (0x1F300..=0x1FAFF).contains(&cp) || (0x2600..=0x27BF).contains(&cp)
        })
    }

    #[test]
    fn all_16_languages_have_100_percent_non_empty_zero_emoji_keys() {
        assert!(ALL_CLIPBOARD_KEYS.len() >= 120, "expected >= 120 clipboard i18n keys");
        for &lang in &ClipboardLanguage::ALL {
            for &key in ALL_CLIPBOARD_KEYS {
                let val = lookup_builtin(lang, key);
                assert!(!val.is_empty(), "empty translation for {:?}.{}", lang, key);
                assert!(!contains_emoji(val), "emoji detected in {:?}.{}: {}", lang, key, val);
            }
        }
    }

    #[test]
    fn custom_override_and_placeholder_formatting_work() {
        let mut overrides = HashMap::new();
        overrides.insert("popupTitle".to_string(), "Custom Clip".to_string());
        let bundle = LocaleBundle::new("ar-SA", None, overrides);
        assert!(bundle.is_rtl);
        assert_eq!(bundle.tr("popupTitle"), "Custom Clip");
        assert!(!bundle.tr("filterAll").is_empty());

        let en = LocaleBundle::new("en-US", None, HashMap::new());
        assert_eq!(en.tr_fmt("totalCountBadge", &[("count", "500")]), "500 items");
        assert_eq!(en.tr_fmt("actionPinImageWithShortcut", &[("shortcut", "F3")]), "Pin (F3)");
    }
}

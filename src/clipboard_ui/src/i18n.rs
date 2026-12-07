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

#[cfg(test)]
const EXTRA_CLIPBOARD_KEYS: &[&str] = &[
    "clearHistoryBtn",
    "confirmClearHistoryBtn",
    "historyClearedToast",
    "copiedToast",
];

fn lookup_extra_builtin(lang: ClipboardLanguage, key: &str) -> &'static str {
    match lang {
        ClipboardLanguage::ZhCN => match key {
            "clearHistoryBtn" => "清空历史（保留置顶）",
            "confirmClearHistoryBtn" => "确认清空",
            "historyClearedToast" => "已清空非置顶历史",
            "copiedToast" => "已复制到剪贴板",
            _ => "",
        },
        ClipboardLanguage::ZhTW => match key {
            "clearHistoryBtn" => "清空歷史（保留釘選）",
            "confirmClearHistoryBtn" => "確認清空",
            "historyClearedToast" => "已清空未釘選歷史",
            "copiedToast" => "已複製到剪貼簿",
            _ => "",
        },
        ClipboardLanguage::EnUS => match key {
            "clearHistoryBtn" => "Clear history (keep pinned)",
            "confirmClearHistoryBtn" => "Confirm Clear",
            "historyClearedToast" => "Cleared unpinned history",
            "copiedToast" => "Copied to clipboard",
            _ => "",
        },
        ClipboardLanguage::JaJP => match key {
            "clearHistoryBtn" => "履歴をクリア（ピン留めを保持）",
            "confirmClearHistoryBtn" => "クリア確認",
            "historyClearedToast" => "ピン留め以外の履歴をクリアしました",
            "copiedToast" => "クリップボードにコピーしました",
            _ => "",
        },
        ClipboardLanguage::KoKR => match key {
            "clearHistoryBtn" => "기록 지우기 (고정 항목 유지)",
            "confirmClearHistoryBtn" => "지우기 확인",
            "historyClearedToast" => "고정되지 않은 기록을 지웠습니다",
            "copiedToast" => "클립보드에 복사되었습니다",
            _ => "",
        },
        ClipboardLanguage::RuRU => match key {
            "clearHistoryBtn" => "Очистить историю (сохранить закреплённые)",
            "confirmClearHistoryBtn" => "Подтвердить",
            "historyClearedToast" => "Незакреплённая история очищена",
            "copiedToast" => "Скопировано в буфер обмена",
            _ => "",
        },
        ClipboardLanguage::PtBR => match key {
            "clearHistoryBtn" => "Limpar histórico (manter fixados)",
            "confirmClearHistoryBtn" => "Confirmar",
            "historyClearedToast" => "Histórico não fixado limpo",
            "copiedToast" => "Copiado para a área de transferência",
            _ => "",
        },
        ClipboardLanguage::EsES => match key {
            "clearHistoryBtn" => "Limpiar historial (mantener fijados)",
            "confirmClearHistoryBtn" => "Confirmar",
            "historyClearedToast" => "Historial no fijado limpiado",
            "copiedToast" => "Copiado al portapapeles",
            _ => "",
        },
        ClipboardLanguage::DeDE => match key {
            "clearHistoryBtn" => "Verlauf leeren (Angeheftete behalten)",
            "confirmClearHistoryBtn" => "Bestätigen",
            "historyClearedToast" => "Nicht angehefteter Verlauf geleert",
            "copiedToast" => "In die Zwischenablage kopiert",
            _ => "",
        },
        ClipboardLanguage::FrFR => match key {
            "clearHistoryBtn" => "Effacer l'historique (garder les épinglés)",
            "confirmClearHistoryBtn" => "Confirmer",
            "historyClearedToast" => "Historique non épinglé effacé",
            "copiedToast" => "Copié dans le presse-papiers",
            _ => "",
        },
        ClipboardLanguage::PlPL => match key {
            "clearHistoryBtn" => "Wyczyść historię (zachowaj przypięte)",
            "confirmClearHistoryBtn" => "Potwierdź",
            "historyClearedToast" => "Wyczyszczono nieprzypiętą historię",
            "copiedToast" => "Skopiowano do schowka",
            _ => "",
        },
        ClipboardLanguage::TrTR => match key {
            "clearHistoryBtn" => "Geçmişi temizle (sabitlenenleri koru)",
            "confirmClearHistoryBtn" => "Onayla",
            "historyClearedToast" => "Sabitlenmeyen geçmiş temizlendi",
            "copiedToast" => "Panoya kopyalandı",
            _ => "",
        },
        ClipboardLanguage::ViVN => match key {
            "clearHistoryBtn" => "Xóa lịch sử (giữ mục đã ghim)",
            "confirmClearHistoryBtn" => "Xác nhận xóa",
            "historyClearedToast" => "Đã xóa lịch sử chưa ghim",
            "copiedToast" => "Đã sao chép vào bảng tạm",
            _ => "",
        },
        ClipboardLanguage::ItIT => match key {
            "clearHistoryBtn" => "Cancella cronologia (mantieni fissati)",
            "confirmClearHistoryBtn" => "Conferma",
            "historyClearedToast" => "Cronologia non fissata cancellata",
            "copiedToast" => "Copiato negli appunti",
            _ => "",
        },
        ClipboardLanguage::IdID => match key {
            "clearHistoryBtn" => "Hapus riwayat (pertahankan yang disematkan)",
            "confirmClearHistoryBtn" => "Konfirmasi",
            "historyClearedToast" => "Riwayat tidak disematkan dihapus",
            "copiedToast" => "Disalin ke papan klip",
            _ => "",
        },
        ClipboardLanguage::ArSA => match key {
            "clearHistoryBtn" => "مسح السجل (الاحتفاظ بالمثبتة)",
            "confirmClearHistoryBtn" => "تأكيد المسح",
            "historyClearedToast" => "تم مسح السجل غير المثبت",
            "copiedToast" => "تم النسخ إلى الحافظة",
            _ => "",
        },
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
        let extra = lookup_extra_builtin(self.lang, key);
        if !extra.is_empty() {
            return extra.to_string();
        }
        let en = lookup_builtin(ClipboardLanguage::EnUS, key);
        if !en.is_empty() {
            return en.to_string();
        }
        lookup_extra_builtin(ClipboardLanguage::EnUS, key).to_string()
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
            for &key in EXTRA_CLIPBOARD_KEYS {
                let val = lookup_extra_builtin(lang, key);
                assert!(!val.is_empty(), "empty extra translation for {:?}.{}", lang, key);
                assert!(!contains_emoji(val), "emoji detected in extra {:?}.{}: {}", lang, key, val);
                if lang != ClipboardLanguage::EnUS {
                    let en_val = lookup_extra_builtin(ClipboardLanguage::EnUS, key);
                    assert_ne!(val, en_val, "untranslated extra key {:?}.{}", lang, key);
                }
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

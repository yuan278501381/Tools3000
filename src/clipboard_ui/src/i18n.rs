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
    "clearHistoryShort",
    "confirmClearHistoryBtn",
    "historyClearedToast",
    "copiedToast",
    "densityComfortable",
    "densityStandard",
    "densityCompact",
    "tooltipListDensity",
    "actionEditNote",
    "addNoteHint",
    "notePlaceholder",
    "noteSavedToast",
];

fn lookup_extra_builtin(lang: ClipboardLanguage, key: &str) -> &'static str {
    match lang {
        ClipboardLanguage::ZhCN => match key {
            "clearHistoryBtn" => "清空历史（保留置顶）",
            "clearHistoryShort" => "清空",
            "confirmClearHistoryBtn" => "确认清空",
            "historyClearedToast" => "已清空非置顶历史",
            "copiedToast" => "已复制到剪贴板",
            "densityComfortable" => "舒适卡片",
            "densityStandard" => "标准双行",
            "densityCompact" => "紧凑单行",
            "tooltipListDensity" => "切换列表密度",
            "actionEditNote" => "编辑备注 (F2)",
            "addNoteHint" => "添加备注 (F2)...",
            "notePlaceholder" => "输入自定义备注，留空清除（另存图片优先使用此名）",
            "noteSavedToast" => "备注已更新",
            _ => "",
        },
        ClipboardLanguage::ZhTW => match key {
            "clearHistoryBtn" => "清空歷史（保留釘選）",
            "clearHistoryShort" => "清空",
            "confirmClearHistoryBtn" => "確認清空",
            "historyClearedToast" => "已清空未釘選歷史",
            "copiedToast" => "已複製到剪貼簿",
            "densityComfortable" => "舒適卡片",
            "densityStandard" => "標準雙行",
            "densityCompact" => "緊湊單行",
            "tooltipListDensity" => "切換清單密度",
            "actionEditNote" => "編輯備註 (F2)",
            "addNoteHint" => "新增備註 (F2)...",
            "notePlaceholder" => "輸入自訂備註，留空清除（另存圖片優先使用此名稱）",
            "noteSavedToast" => "備註已更新",
            _ => "",
        },
        ClipboardLanguage::EnUS => match key {
            "clearHistoryBtn" => "Clear history (keep pinned)",
            "clearHistoryShort" => "Clear",
            "confirmClearHistoryBtn" => "Confirm Clear",
            "historyClearedToast" => "Cleared unpinned history",
            "copiedToast" => "Copied to clipboard",
            "densityComfortable" => "Comfortable",
            "densityStandard" => "Standard",
            "densityCompact" => "Compact",
            "tooltipListDensity" => "Switch list density",
            "actionEditNote" => "Edit Note (F2)",
            "addNoteHint" => "Add note (F2)...",
            "notePlaceholder" => "Enter custom note, leave empty to clear",
            "noteSavedToast" => "Note updated",
            _ => "",
        },
        ClipboardLanguage::JaJP => match key {
            "clearHistoryBtn" => "履歴をクリア（ピン留めを保持）",
            "clearHistoryShort" => "クリア",
            "confirmClearHistoryBtn" => "クリア確認",
            "historyClearedToast" => "ピン留め以外の履歴をクリアしました",
            "copiedToast" => "クリップボードにコピーしました",
            "densityComfortable" => "ゆったり",
            "densityStandard" => "標準",
            "densityCompact" => "コンパクト",
            "tooltipListDensity" => "リスト密度を切り替え",
            "actionEditNote" => "メモを編集 (F2)",
            "addNoteHint" => "メモを追加 (F2)...",
            "notePlaceholder" => "カスタムメモを入力（空欄でクリア）",
            "noteSavedToast" => "メモを更新しました",
            _ => "",
        },
        ClipboardLanguage::KoKR => match key {
            "clearHistoryBtn" => "기록 지우기 (고정 항목 유지)",
            "clearHistoryShort" => "비우기",
            "confirmClearHistoryBtn" => "지우기 확인",
            "historyClearedToast" => "고정되지 않은 기록을 지웠습니다",
            "copiedToast" => "클립보드에 복사되었습니다",
            "densityComfortable" => "여유롭게",
            "densityStandard" => "표준",
            "densityCompact" => "간략히",
            "tooltipListDensity" => "목록 밀도 전환",
            "actionEditNote" => "메모 편집 (F2)",
            "addNoteHint" => "메모 추가 (F2)...",
            "notePlaceholder" => "사용자 지정 메모 입력 (비워 두면 삭제)",
            "noteSavedToast" => "메모가 업데이트되었습니다",
            _ => "",
        },
        ClipboardLanguage::RuRU => match key {
            "clearHistoryBtn" => "Очистить историю (сохранить закреплённые)",
            "clearHistoryShort" => "Очистить",
            "confirmClearHistoryBtn" => "Подтвердить",
            "historyClearedToast" => "Незакреплённая история очищена",
            "copiedToast" => "Скопировано в буфер обмена",
            "densityComfortable" => "Просторный",
            "densityStandard" => "Стандартный",
            "densityCompact" => "Компактный",
            "tooltipListDensity" => "Переключить плотность списка",
            "actionEditNote" => "Изменить заметку (F2)",
            "addNoteHint" => "Добавить заметку (F2)...",
            "notePlaceholder" => "Введите заметку или оставьте пустым для очистки",
            "noteSavedToast" => "Заметка обновлена",
            _ => "",
        },
        ClipboardLanguage::PtBR => match key {
            "clearHistoryBtn" => "Limpar histórico (manter fixados)",
            "clearHistoryShort" => "Limpar",
            "confirmClearHistoryBtn" => "Confirmar",
            "historyClearedToast" => "Histórico não fixado limpo",
            "copiedToast" => "Copiado para a área de transferência",
            "densityComfortable" => "Confortável",
            "densityStandard" => "Padrão",
            "densityCompact" => "Compacto",
            "tooltipListDensity" => "Alternar densidade da lista",
            "actionEditNote" => "Editar nota (F2)",
            "addNoteHint" => "Adicionar nota (F2)...",
            "notePlaceholder" => "Digite uma nota personalizada ou deixe vazio para limpar",
            "noteSavedToast" => "Nota atualizada",
            _ => "",
        },
        ClipboardLanguage::EsES => match key {
            "clearHistoryBtn" => "Limpiar historial (mantener fijados)",
            "clearHistoryShort" => "Limpiar",
            "confirmClearHistoryBtn" => "Confirmar",
            "historyClearedToast" => "Historial no fijado limpiado",
            "copiedToast" => "Copiado al portapapeles",
            "densityComfortable" => "Cómoda",
            "densityStandard" => "Estándar",
            "densityCompact" => "Compacta",
            "tooltipListDensity" => "Cambiar densidad de la lista",
            "actionEditNote" => "Editar nota (F2)",
            "addNoteHint" => "Añadir nota (F2)...",
            "notePlaceholder" => "Escribe una nota o déjalo vacío para borrar",
            "noteSavedToast" => "Nota actualizada",
            _ => "",
        },
        ClipboardLanguage::DeDE => match key {
            "clearHistoryBtn" => "Verlauf leeren (Angeheftete behalten)",
            "clearHistoryShort" => "Leeren",
            "confirmClearHistoryBtn" => "Bestätigen",
            "historyClearedToast" => "Nicht angehefteter Verlauf geleert",
            "copiedToast" => "In die Zwischenablage kopiert",
            "densityComfortable" => "Komfortabel",
            "densityStandard" => "Standardansicht",
            "densityCompact" => "Kompakt",
            "tooltipListDensity" => "Listendichte wechseln",
            "actionEditNote" => "Notiz bearbeiten (F2)",
            "addNoteHint" => "Notiz hinzufügen (F2)...",
            "notePlaceholder" => "Eigene Notiz eingeben, leer lassen zum Löschen",
            "noteSavedToast" => "Notiz aktualisiert",
            _ => "",
        },
        ClipboardLanguage::FrFR => match key {
            "clearHistoryBtn" => "Effacer l'historique (garder les épinglés)",
            "clearHistoryShort" => "Effacer",
            "confirmClearHistoryBtn" => "Confirmer",
            "historyClearedToast" => "Historique non épinglé effacé",
            "copiedToast" => "Copié dans le presse-papiers",
            "densityComfortable" => "Confortable",
            "densityStandard" => "Vue standard",
            "densityCompact" => "Vue compacte",
            "tooltipListDensity" => "Changer la densité de la liste",
            "actionEditNote" => "Modifier la note (F2)",
            "addNoteHint" => "Ajouter une note (F2)...",
            "notePlaceholder" => "Saisissez une note, laissez vide pour effacer",
            "noteSavedToast" => "Note mise à jour",
            _ => "",
        },
        ClipboardLanguage::PlPL => match key {
            "clearHistoryBtn" => "Wyczyść historię (zachowaj przypięte)",
            "clearHistoryShort" => "Wyczyść",
            "confirmClearHistoryBtn" => "Potwierdź",
            "historyClearedToast" => "Wyczyszczono nieprzypiętą historię",
            "copiedToast" => "Skopiowano do schowka",
            "densityComfortable" => "Komfortowy",
            "densityStandard" => "Standardowy",
            "densityCompact" => "Kompaktowy",
            "tooltipListDensity" => "Przełącz gęstość listy",
            "actionEditNote" => "Edytuj notatkę (F2)",
            "addNoteHint" => "Dodaj notatkę (F2)...",
            "notePlaceholder" => "Wpisz własną notatkę, pozostaw puste aby wyczyścić",
            "noteSavedToast" => "Notatka zaktualizowana",
            _ => "",
        },
        ClipboardLanguage::TrTR => match key {
            "clearHistoryBtn" => "Geçmişi temizle (sabitlenenleri koru)",
            "clearHistoryShort" => "Temizle",
            "confirmClearHistoryBtn" => "Onayla",
            "historyClearedToast" => "Sabitlenmeyen geçmiş temizlendi",
            "copiedToast" => "Panoya kopyalandı",
            "densityComfortable" => "Rahat",
            "densityStandard" => "Standart",
            "densityCompact" => "Sıkı",
            "tooltipListDensity" => "Liste yoğunluğunu değiştir",
            "actionEditNote" => "Notu düzenle (F2)",
            "addNoteHint" => "Not ekle (F2)...",
            "notePlaceholder" => "Özel not girin, temizlemek için boş bırakın",
            "noteSavedToast" => "Not güncellendi",
            _ => "",
        },
        ClipboardLanguage::ViVN => match key {
            "clearHistoryBtn" => "Xóa lịch sử (giữ mục đã ghim)",
            "clearHistoryShort" => "Xóa",
            "confirmClearHistoryBtn" => "Xác nhận xóa",
            "historyClearedToast" => "Đã xóa lịch sử chưa ghim",
            "copiedToast" => "Đã sao chép vào bảng tạm",
            "densityComfortable" => "Thoải mái",
            "densityStandard" => "Tiêu chuẩn",
            "densityCompact" => "Gọn nhẹ",
            "tooltipListDensity" => "Chuyển mật độ danh sách",
            "actionEditNote" => "Sửa ghi chú (F2)",
            "addNoteHint" => "Thêm ghi chú (F2)...",
            "notePlaceholder" => "Nhập ghi chú tùy chỉnh, để trống để xóa",
            "noteSavedToast" => "Đã cập nhật ghi chú",
            _ => "",
        },
        ClipboardLanguage::ItIT => match key {
            "clearHistoryBtn" => "Cancella cronologia (mantieni fissati)",
            "clearHistoryShort" => "Pulisci",
            "confirmClearHistoryBtn" => "Conferma",
            "historyClearedToast" => "Cronologia non fissata cancellata",
            "copiedToast" => "Copiato negli appunti",
            "densityComfortable" => "Comoda",
            "densityStandard" => "Predefinita",
            "densityCompact" => "Compatta",
            "tooltipListDensity" => "Cambia densità elenco",
            "actionEditNote" => "Modifica nota (F2)",
            "addNoteHint" => "Aggiungi nota (F2)...",
            "notePlaceholder" => "Inserisci una nota, lascia vuoto per cancellare",
            "noteSavedToast" => "Nota aggiornata",
            _ => "",
        },
        ClipboardLanguage::IdID => match key {
            "clearHistoryBtn" => "Hapus riwayat (pertahankan yang disematkan)",
            "clearHistoryShort" => "Hapus",
            "confirmClearHistoryBtn" => "Konfirmasi",
            "historyClearedToast" => "Riwayat tidak disematkan dihapus",
            "copiedToast" => "Disalin ke papan klip",
            "densityComfortable" => "Nyaman",
            "densityStandard" => "Standar",
            "densityCompact" => "Ringkas",
            "tooltipListDensity" => "Ubah kepadatan daftar",
            "actionEditNote" => "Edit catatan (F2)",
            "addNoteHint" => "Tambah catatan (F2)...",
            "notePlaceholder" => "Masukkan catatan khusus, kosongkan untuk menghapus",
            "noteSavedToast" => "Catatan diperbarui",
            _ => "",
        },
        ClipboardLanguage::ArSA => match key {
            "clearHistoryBtn" => "مسح السجل (الاحتفاظ بالمثبتة)",
            "clearHistoryShort" => "مسح",
            "confirmClearHistoryBtn" => "تأكيد المسح",
            "historyClearedToast" => "تم مسح السجل غير المثبت",
            "copiedToast" => "تم النسخ إلى الحافظة",
            "densityComfortable" => "مريح",
            "densityStandard" => "قياسي",
            "densityCompact" => "مضغوط",
            "tooltipListDensity" => "تبديل كثافة القائمة",
            "actionEditNote" => "تعديل الملاحظة (F2)",
            "addNoteHint" => "إضافة ملاحظة (F2)...",
            "notePlaceholder" => "أدخل ملاحظة مخصصة أو اتركه فارغاً للمسح",
            "noteSavedToast" => "تم تحديث الملاحظة",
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

// ─────────────────────────────────────────────────────────────────────────────
// core/i18n.rs — Tools3000 WindowKit 16-Language Compile-Time Embedded SSOT
//
// 100% aligned with `i18n/languages.manifest.json` and `i18n/glossary.json`:
//   - Zero external JSON / I/O overhead at runtime (all 16 locales compiled in)
//   - Win32 `GetUserDefaultUILanguage()` detection covering all 16 PRIMARYLANGIDs
//     and Traditional Chinese SUBLANG_CHINESE_* variants
//   - Fallback is ALWAYS `EnUS` (never `ZhCN`) for unknown locales or non-Chinese tags
//   - RTL support (`ArSA`) and script-appropriate Windows system font family selection
//   - Zero Unicode Emoji anywhere; glossary brand tokens kept verbatim
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::ZoneLayout;
use windows::Win32::Globalization::GetUserDefaultUILanguage;

/// Canonical 16 languages supported across Tools3000 (exact order of `languages.manifest.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowKitLanguage {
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

impl WindowKitLanguage {
    /// Complete ordered list of all 16 supported languages.
    #[allow(dead_code)]
    pub const ALL: [WindowKitLanguage; 16] = [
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

    /// Resolve a user/config language tag (`"auto"`, `"system"`, `""`, or BCP-47/alias).
    /// Unknown explicit tags ALWAYS fall back to `EnUS`, never `ZhCN`.
    pub fn from_tag(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("auto")
            || trimmed.eq_ignore_ascii_case("system")
            || trimmed.eq_ignore_ascii_case("default")
        {
            return Self::detect_system();
        }
        Self::from_explicit_tag(trimmed)
    }

    /// Resolve with a primary request override tag and a secondary config tag.
    pub fn resolve_with_fallback(primary_tag: &str, config_tag: &str) -> Self {
        let primary = primary_tag.trim();
        if !primary.is_empty() {
            Self::from_tag(primary)
        } else {
            Self::from_tag(config_tag)
        }
    }

    /// Pure BCP-47 / alias parser (does not call Win32; unknown tags always return `EnUS`).
    pub fn from_explicit_tag(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
        if norm.is_empty() {
            return Self::EnUS;
        }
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
                } else if norm.starts_with("en-") {
                    Self::EnUS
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
                } else if norm.starts_with("id-") || norm.starts_with("in-") {
                    Self::IdID
                } else if norm.starts_with("ar-") {
                    Self::ArSA
                } else {
                    Self::EnUS
                }
            }
        }
    }

    /// Detect the active Windows user UI language via `GetUserDefaultUILanguage()`.
    pub fn detect_system() -> Self {
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        Self::from_windows_langid(lang_id)
    }

    /// Pure Win32 `LANGID` mapper covering all 16 `PRIMARYLANGID`s + Chinese `SUBLANG_CHINESE_*`.
    pub const fn from_windows_langid(lang_id: u16) -> Self {
        let primary = lang_id & 0x03FF;
        let sub = (lang_id >> 10) & 0x003F;
        match primary {
            // LANG_CHINESE (0x04): 0x01=TW, 0x03=HK, 0x05=MO -> ZhTW; 0x02=CN, 0x04=SG -> ZhCN
            0x04 => match sub {
                0x01 | 0x03 | 0x05 => Self::ZhTW,
                _ => Self::ZhCN,
            },
            0x09 => Self::EnUS, // LANG_ENGLISH
            0x11 => Self::JaJP, // LANG_JAPANESE
            0x12 => Self::KoKR, // LANG_KOREAN
            0x19 => Self::RuRU, // LANG_RUSSIAN
            0x16 => Self::PtBR, // LANG_PORTUGUESE
            0x0A => Self::EsES, // LANG_SPANISH
            0x07 => Self::DeDE, // LANG_GERMAN
            0x0C => Self::FrFR, // LANG_FRENCH
            0x15 => Self::PlPL, // LANG_POLISH
            0x1F => Self::TrTR, // LANG_TURKISH
            0x2A => Self::ViVN, // LANG_VIETNAMESE
            0x10 => Self::ItIT, // LANG_ITALIAN
            0x21 => Self::IdID, // LANG_INDONESIAN
            0x01 => Self::ArSA, // LANG_ARABIC
            _ => Self::EnUS,
        }
    }

    /// Alias of [`Self::from_windows_langid`] for readability.
    #[allow(dead_code)]
    pub const fn from_win32_lang_id(lang_id: u16) -> Self {
        Self::from_windows_langid(lang_id)
    }

    /// Canonical BCP-47 language tag (matches `code` in `languages.manifest.json`).
    pub const fn tag(self) -> &'static str {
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

    /// DirectWrite locale string for script-accurate glyph selection and shaping.
    pub const fn dwrite_locale(self) -> &'static str {
        self.tag()
    }

    /// Whether the language uses Right-to-Left layout and reading direction.
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::ArSA)
    }

    /// Matches `forbidHanScript` in `languages.manifest.json` (true for all 13 non-ZH/JA locales).
    #[allow(dead_code)]
    pub const fn forbid_han_script(self) -> bool {
        !matches!(self, Self::ZhCN | Self::ZhTW | Self::JaJP)
    }

    /// Preferred Windows system UI font family for this language's script.
    pub const fn preferred_font_family(self) -> &'static str {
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

    /// Look up any static UI string by key.
    pub const fn text(self, key: UiKey) -> &'static str {
        use UiKey::*;
        match key {
            // ── QuickSwitch ─────────────────────────────────────────────────
            QsSearchPlaceholder => match self {
                Self::ZhCN => "搜索 / 拼音 · 空格/回车切换 · 1-9 直达",
                Self::ZhTW => "搜尋 / 拼音 · 空白/Enter 切換 · 1-9 直達",
                Self::EnUS => "Search windows · Space/Enter switch · 1-9 jump",
                Self::JaJP => "ウィンドウを検索 · Space/Enter 切替 · 1-9 移動",
                Self::KoKR => "창 검색 · Space/Enter 전환 · 1-9 바로 이동",
                Self::RuRU => "Поиск окон · Space/Enter перекл. · 1-9 переход",
                Self::PtBR => "Buscar janelas · Space/Enter alternar · 1-9 ir",
                Self::EsES => "Buscar ventanas · Space/Enter cambiar · 1-9 ir",
                Self::DeDE => "Fenster suchen · Space/Enter wechseln · 1-9",
                Self::FrFR => "Rechercher · Espace/Entrée basculer · 1-9",
                Self::PlPL => "Szukaj okien · Spacja/Enter przełącz · 1-9",
                Self::TrTR => "Pencere ara · Space/Enter geçiş · 1-9 git",
                Self::ViVN => "Tìm cửa sổ · Space/Enter chuyển · 1-9 nhảy",
                Self::ItIT => "Cerca finestre · Spazio/Invio cambia · 1-9",
                Self::IdID => "Cari jendela · Spasi/Enter alih · 1-9 lompat",
                Self::ArSA => "ابحث في النوافذ · Space/Enter للتبديل · 1-9",
            },
            QsEmptyLabel => match self {
                Self::ZhCN => "没有匹配的窗口",
                Self::ZhTW => "沒有符合的視窗",
                Self::EnUS => "No matching windows",
                Self::JaJP => "一致するウィンドウがありません",
                Self::KoKR => "일치하는 창이 없습니다",
                Self::RuRU => "Нет подходящих окон",
                Self::PtBR => "Nenhuma janela encontrada",
                Self::EsES => "No hay ventanas coincidentes",
                Self::DeDE => "Keine passenden Fenster",
                Self::FrFR => "Aucune fenêtre correspondante",
                Self::PlPL => "Brak pasujących okien",
                Self::TrTR => "Eşleşen pencere yok",
                Self::ViVN => "Không có cửa sổ phù hợp",
                Self::ItIT => "Nessuna finestra corrispondente",
                Self::IdID => "Tidak ada jendela yang cocok",
                Self::ArSA => "لا توجد نوافذ مطابقة",
            },
            QsPreviewUnavailableHint => match self {
                Self::ZhCN => "窗口已最小化或收纳至托盘，按 Space / Enter 或双击立即恢复",
                Self::ZhTW => "視窗已最小化或收至系統匣，按 Space / Enter 或連按兩下立即還原",
                Self::EnUS => "Window is minimized or in tray. Press Space / Enter or double-click to restore.",
                Self::JaJP => "ウィンドウは最小化またはトレイ格納中です。Space / Enter またはダブルクリックで復元します。",
                Self::KoKR => "창이 최소화되었거나 트레이에 있습니다. Space / Enter 또는 더블클릭으로 복원하세요.",
                Self::RuRU => "Окно свёрнуто или в трее. Нажмите Space / Enter или дважды щёлкните для восстановления.",
                Self::PtBR => "Janela minimizada ou na bandeja. Pressione Space / Enter ou clique duas vezes para restaurar.",
                Self::EsES => "Ventana minimizada o en la bandeja. Pulsa Space / Enter o haz doble clic para restaurar.",
                Self::DeDE => "Fenster ist minimiert oder im Infobereich. Mit Space / Enter oder Doppelklick wiederherstellen.",
                Self::FrFR => "Fenêtre réduite ou dans la zone de notification. Appuyez sur Espace / Entrée ou double-cliquez.",
                Self::PlPL => "Okno jest zminimalizowane lub w zasobniku. Naciśnij Space / Enter lub kliknij dwukrotnie.",
                Self::TrTR => "Pencere simge durumunda veya tepside. Geri yüklemek için Space / Enter veya çift tıklayın.",
                Self::ViVN => "Cửa sổ đang thu nhỏ hoặc ở khay hệ thống. Nhấn Space / Enter hoặc nhấp đúp để khôi phục.",
                Self::ItIT => "Finestra ridotta a icona o nella barra. Premi Space / Enter o fai doppio clic per ripristinare.",
                Self::IdID => "Jendela diminimalkan atau di baki sistem. Tekan Space / Enter atau klik ganda untuk memulihkan.",
                Self::ArSA => "النافذة مصغّرة أو في درج النظام. اضغط Space / Enter أو انقر مرتين للاستعادة.",
            },
            QsBadgeTray => match self {
                Self::ZhCN => "托盘",
                Self::ZhTW => "系統匣",
                Self::EnUS => "TRAY",
                Self::JaJP => "トレイ",
                Self::KoKR => "트레이",
                Self::RuRU => "ТРЕЙ",
                Self::PtBR => "BANDEJA",
                Self::EsES => "BANDEJA",
                Self::DeDE => "TRAY",
                Self::FrFR => "NOTIF",
                Self::PlPL => "TRAY",
                Self::TrTR => "TEPSİ",
                Self::ViVN => "KHAY",
                Self::ItIT => "BARRA",
                Self::IdID => "BAKI",
                Self::ArSA => "الدرج",
            },
            QsBadgePin => match self {
                Self::ZhCN => "置顶",
                Self::ZhTW => "釘選",
                Self::EnUS => "PIN",
                Self::JaJP => "固定",
                Self::KoKR => "고정",
                Self::RuRU => "ПОВЕРХ",
                Self::PtBR => "FIXO",
                Self::EsES => "FIJO",
                Self::DeDE => "FIX",
                Self::FrFR => "FIXÉ",
                Self::PlPL => "PIN",
                Self::TrTR => "SABİT",
                Self::ViVN => "GHIM",
                Self::ItIT => "FISSO",
                Self::IdID => "SEMAT",
                Self::ArSA => "مثبّت",
            },
            QsBadgeMin => match self {
                Self::ZhCN => "最小化",
                Self::ZhTW => "最小化",
                Self::EnUS => "MIN",
                Self::JaJP => "最小化",
                Self::KoKR => "최소화",
                Self::RuRU => "СВЁРН.",
                Self::PtBR => "MIN",
                Self::EsES => "MIN",
                Self::DeDE => "MIN",
                Self::FrFR => "RÉD.",
                Self::PlPL => "MIN",
                Self::TrTR => "KÜÇ.",
                Self::ViVN => "THU",
                Self::ItIT => "MIN",
                Self::IdID => "MIN",
                Self::ArSA => "مصغّر",
            },

            // ── SnapZones LayoutHub ─────────────────────────────────────────
            HubTitle => match self {
                Self::ZhCN => "SnapZones 布局编辑器",
                Self::ZhTW => "SnapZones 版面編輯器",
                Self::EnUS => "SnapZones Layout Editor",
                Self::JaJP => "SnapZones レイアウトエディター",
                Self::KoKR => "SnapZones 레이아웃 편집기",
                Self::RuRU => "Редактор макетов SnapZones",
                Self::PtBR => "Editor de layouts SnapZones",
                Self::EsES => "Editor de diseños SnapZones",
                Self::DeDE => "SnapZones-Layout-Editor",
                Self::FrFR => "Éditeur de dispositions SnapZones",
                Self::PlPL => "Edytor układów SnapZones",
                Self::TrTR => "SnapZones Düzen Düzenleyici",
                Self::ViVN => "Trình chỉnh sửa bố cục SnapZones",
                Self::ItIT => "Editor layout SnapZones",
                Self::IdID => "Editor Tata Letak SnapZones",
                Self::ArSA => "محرر تخطيطات SnapZones",
            },
            HubTemplates => match self {
                Self::ZhCN => "模板",
                Self::ZhTW => "範本",
                Self::EnUS => "Templates",
                Self::JaJP => "テンプレート",
                Self::KoKR => "템플릿",
                Self::RuRU => "Шаблоны",
                Self::PtBR => "Modelos",
                Self::EsES => "Plantillas",
                Self::DeDE => "Vorlagen",
                Self::FrFR => "Modèles",
                Self::PlPL => "Szablony",
                Self::TrTR => "Şablonlar",
                Self::ViVN => "Mẫu có sẵn",
                Self::ItIT => "Modelli",
                Self::IdID => "Templat",
                Self::ArSA => "القوالب",
            },
            HubCustom => match self {
                Self::ZhCN => "自定义",
                Self::ZhTW => "自訂",
                Self::EnUS => "Custom",
                Self::JaJP => "カスタム",
                Self::KoKR => "사용자 지정",
                Self::RuRU => "Пользовательские",
                Self::PtBR => "Personalizados",
                Self::EsES => "Personalizados",
                Self::DeDE => "Benutzerdefiniert",
                Self::FrFR => "Personnalisés",
                Self::PlPL => "Własne",
                Self::TrTR => "Özel",
                Self::ViVN => "Tùy chỉnh",
                Self::ItIT => "Personalizzati",
                Self::IdID => "Kustom",
                Self::ArSA => "مخصص",
            },
            HubNewLayout => match self {
                Self::ZhCN => "新建布局",
                Self::ZhTW => "新增版面",
                Self::EnUS => "Create new",
                Self::JaJP => "新規作成",
                Self::KoKR => "새로 만들기",
                Self::RuRU => "Создать макет",
                Self::PtBR => "Criar novo",
                Self::EsES => "Crear nuevo",
                Self::DeDE => "Neu erstellen",
                Self::FrFR => "Créer",
                Self::PlPL => "Utwórz nowy",
                Self::TrTR => "Yeni oluştur",
                Self::ViVN => "Tạo mới",
                Self::ItIT => "Crea nuovo",
                Self::IdID => "Buat baru",
                Self::ArSA => "إنشاء جديد",
            },
            HubSave => match self {
                Self::ZhCN => "保存",
                Self::ZhTW => "儲存",
                Self::EnUS => "Save",
                Self::JaJP => "保存",
                Self::KoKR => "저장",
                Self::RuRU => "Сохранить",
                Self::PtBR => "Salvar",
                Self::EsES => "Guardar",
                Self::DeDE => "Speichern",
                Self::FrFR => "Enregistrer",
                Self::PlPL => "Zapisz",
                Self::TrTR => "Kaydet",
                Self::ViVN => "Lưu",
                Self::ItIT => "Salva",
                Self::IdID => "Simpan",
                Self::ArSA => "حفظ",
            },
            HubCancel => match self {
                Self::ZhCN => "取消",
                Self::ZhTW => "取消",
                Self::EnUS => "Cancel",
                Self::JaJP => "キャンセル",
                Self::KoKR => "취소",
                Self::RuRU => "Отмена",
                Self::PtBR => "Cancelar",
                Self::EsES => "Cancelar",
                Self::DeDE => "Abbrechen",
                Self::FrFR => "Annuler",
                Self::PlPL => "Anuluj",
                Self::TrTR => "İptal",
                Self::ViVN => "Hủy",
                Self::ItIT => "Annulla",
                Self::IdID => "Batal",
                Self::ArSA => "إلغاء",
            },
            HubCreate => match self {
                Self::ZhCN => "创建",
                Self::ZhTW => "建立",
                Self::EnUS => "Create",
                Self::JaJP => "作成",
                Self::KoKR => "만들기",
                Self::RuRU => "Создать",
                Self::PtBR => "Criar",
                Self::EsES => "Crear",
                Self::DeDE => "Erstellen",
                Self::FrFR => "Créer",
                Self::PlPL => "Utwórz",
                Self::TrTR => "Oluştur",
                Self::ViVN => "Tạo",
                Self::ItIT => "Crea",
                Self::IdID => "Buat",
                Self::ArSA => "إنشاء",
            },
            HubEdit => match self {
                Self::ZhCN => "编辑",
                Self::ZhTW => "編輯",
                Self::EnUS => "Edit",
                Self::JaJP => "編集",
                Self::KoKR => "편집",
                Self::RuRU => "Изменить",
                Self::PtBR => "Editar",
                Self::EsES => "Editar",
                Self::DeDE => "Bearbeiten",
                Self::FrFR => "Modifier",
                Self::PlPL => "Edytuj",
                Self::TrTR => "Düzenle",
                Self::ViVN => "Chỉnh sửa",
                Self::ItIT => "Modifica",
                Self::IdID => "Edit",
                Self::ArSA => "تعديل",
            },
            HubEditZones => match self {
                Self::ZhCN => "编辑区域",
                Self::ZhTW => "編輯區域",
                Self::EnUS => "Edit zones",
                Self::JaJP => "ゾーンを編集",
                Self::KoKR => "영역 편집",
                Self::RuRU => "Изменить зоны",
                Self::PtBR => "Editar zonas",
                Self::EsES => "Editar zonas",
                Self::DeDE => "Bereiche bearbeiten",
                Self::FrFR => "Modifier les zones",
                Self::PlPL => "Edytuj strefy",
                Self::TrTR => "Bölgeleri düzenle",
                Self::ViVN => "Sửa vùng",
                Self::ItIT => "Modifica zone",
                Self::IdID => "Edit zona",
                Self::ArSA => "تعديل المناطق",
            },
            HubDuplicate => match self {
                Self::ZhCN => "复制",
                Self::ZhTW => "複製",
                Self::EnUS => "Duplicate",
                Self::JaJP => "複製",
                Self::KoKR => "복제",
                Self::RuRU => "Дублировать",
                Self::PtBR => "Duplicar",
                Self::EsES => "Duplicar",
                Self::DeDE => "Duplizieren",
                Self::FrFR => "Dupliquer",
                Self::PlPL => "Duplikuj",
                Self::TrTR => "Çoğalt",
                Self::ViVN => "Nhân bản",
                Self::ItIT => "Duplica",
                Self::IdID => "Duplikat",
                Self::ArSA => "تكرار",
            },
            HubDelete => match self {
                Self::ZhCN => "删除",
                Self::ZhTW => "刪除",
                Self::EnUS => "Delete",
                Self::JaJP => "削除",
                Self::KoKR => "삭제",
                Self::RuRU => "Удалить",
                Self::PtBR => "Excluir",
                Self::EsES => "Eliminar",
                Self::DeDE => "Löschen",
                Self::FrFR => "Supprimer",
                Self::PlPL => "Usuń",
                Self::TrTR => "Sil",
                Self::ViVN => "Xóa",
                Self::ItIT => "Elimina",
                Self::IdID => "Hapus",
                Self::ArSA => "حذف",
            },
            HubZoneCount => match self {
                Self::ZhCN => "区域数",
                Self::ZhTW => "區域數",
                Self::EnUS => "Number of zones",
                Self::JaJP => "ゾーン数",
                Self::KoKR => "영역 수",
                Self::RuRU => "Количество зон",
                Self::PtBR => "Número de zonas",
                Self::EsES => "Número de zonas",
                Self::DeDE => "Anzahl der Bereiche",
                Self::FrFR => "Nombre de zones",
                Self::PlPL => "Liczba stref",
                Self::TrTR => "Bölge sayısı",
                Self::ViVN => "Số lượng vùng",
                Self::ItIT => "Numero di zone",
                Self::IdID => "Jumlah zona",
                Self::ArSA => "عدد المناطق",
            },
            HubZoneCountUnit => match self {
                Self::ZhCN => "区域",
                Self::ZhTW => "區域",
                Self::EnUS => "zones",
                Self::JaJP => "ゾーン",
                Self::KoKR => "영역",
                Self::RuRU => "зон",
                Self::PtBR => "zonas",
                Self::EsES => "zonas",
                Self::DeDE => "Ber.",
                Self::FrFR => "zones",
                Self::PlPL => "stref",
                Self::TrTR => "bölge",
                Self::ViVN => "vùng",
                Self::ItIT => "zone",
                Self::IdID => "zona",
                Self::ArSA => "مناطق",
            },
            HubSpacing => match self {
                Self::ZhCN => "区域周围的空间",
                Self::ZhTW => "區域周圍的間距",
                Self::EnUS => "Space around zones",
                Self::JaJP => "ゾーン間の間隔",
                Self::KoKR => "영역 주변 간격",
                Self::RuRU => "Отступ вокруг зон",
                Self::PtBR => "Espaço entre zonas",
                Self::EsES => "Espacio entre zonas",
                Self::DeDE => "Abstand um Bereiche",
                Self::FrFR => "Espace autour des zones",
                Self::PlPL => "Odstęp wokół stref",
                Self::TrTR => "Bölgeler arası boşluk",
                Self::ViVN => "Khoảng cách quanh vùng",
                Self::ItIT => "Spazio attorno alle zone",
                Self::IdID => "Jarak antar zona",
                Self::ArSA => "المسافة حول المناطق",
            },
            HubPixels => match self {
                Self::ZhCN => "像素",
                Self::ZhTW => "像素",
                Self::EnUS => "px",
                Self::JaJP => "px",
                Self::KoKR => "px",
                Self::RuRU => "пикс",
                Self::PtBR => "px",
                Self::EsES => "px",
                Self::DeDE => "px",
                Self::FrFR => "px",
                Self::PlPL => "px",
                Self::TrTR => "px",
                Self::ViVN => "px",
                Self::ItIT => "px",
                Self::IdID => "px",
                Self::ArSA => "بكسل",
            },
            HubHighlightDist => match self {
                Self::ZhCN => "突出显示距离",
                Self::ZhTW => "醒目顯示距離",
                Self::EnUS => "Distance to highlight adjacent zones",
                Self::JaJP => "隣接ゾーンのハイライト距離",
                Self::KoKR => "인접 영역 강조 거리",
                Self::RuRU => "Дистанция подсветки смежных зон",
                Self::PtBR => "Distância para destacar zonas adjacentes",
                Self::EsES => "Distancia para resaltar zonas adyacentes",
                Self::DeDE => "Abstand zum Hervorheben benachbarter Bereiche",
                Self::FrFR => "Distance de surbrillance des zones voisines",
                Self::PlPL => "Odległość podświetlania sąsiednich stref",
                Self::TrTR => "Komşu bölgeleri vurgulama mesafesi",
                Self::ViVN => "Khoảng cách làm nổi vùng liền kề",
                Self::ItIT => "Distanza di evidenziazione zone adiacenti",
                Self::IdID => "Jarak sorotan zona berdekatan",
                Self::ArSA => "مسافة تمييز المناطق المجاورة",
            },
            HubDefaultHoriz => match self {
                Self::ZhCN => "水平监视器方向的默认布局",
                Self::ZhTW => "橫向顯示器的預設版面",
                Self::EnUS => "Default layout for horizontal monitors",
                Self::JaJP => "横向きモニターの既定レイアウト",
                Self::KoKR => "가로 모니터 기본 레이아웃",
                Self::RuRU => "Макет по умолчанию для горизонтальных экранов",
                Self::PtBR => "Layout padrão para monitores horizontais",
                Self::EsES => "Diseño predeterminado para monitores horizontales",
                Self::DeDE => "Standardlayout für horizontale Monitore",
                Self::FrFR => "Disposition par défaut (écrans horizontaux)",
                Self::PlPL => "Domyślny układ dla monitorów poziomych",
                Self::TrTR => "Yatay monitörler için varsayılan düzen",
                Self::ViVN => "Bố cục mặc định cho màn hình ngang",
                Self::ItIT => "Layout predefinito per monitor orizzontali",
                Self::IdID => "Tata letak default untuk monitor horizontal",
                Self::ArSA => "التخطيط الافتراضي للشاشات الأفقية",
            },
            HubDefaultVert => match self {
                Self::ZhCN => "垂直监视器方向的默认布局",
                Self::ZhTW => "直向顯示器的預設版面",
                Self::EnUS => "Default layout for vertical monitors",
                Self::JaJP => "縦向きモニターの既定レイアウト",
                Self::KoKR => "세로 모니터 기본 레이아웃",
                Self::RuRU => "Макет по умолчанию для вертикальных экранов",
                Self::PtBR => "Layout padrão para monitores verticais",
                Self::EsES => "Diseño predeterminado para monitores verticales",
                Self::DeDE => "Standardlayout für vertikale Monitore",
                Self::FrFR => "Disposition par défaut (écrans verticaux)",
                Self::PlPL => "Domyślny układ dla monitorów pionowych",
                Self::TrTR => "Dikey monitörler için varsayılan düzen",
                Self::ViVN => "Bố cục mặc định cho màn hình dọc",
                Self::ItIT => "Layout predefinito per monitor verticali",
                Self::IdID => "Tata letak default untuk monitor vertikal",
                Self::ArSA => "التخطيط الافتراضي للشاشات العمودية",
            },
            HubLayoutName => match self {
                Self::ZhCN => "名称",
                Self::ZhTW => "名稱",
                Self::EnUS => "Name",
                Self::JaJP => "名前",
                Self::KoKR => "이름",
                Self::RuRU => "Название",
                Self::PtBR => "Nome",
                Self::EsES => "Nombre",
                Self::DeDE => "Name",
                Self::FrFR => "Nom",
                Self::PlPL => "Nazwa",
                Self::TrTR => "Ad",
                Self::ViVN => "Tên",
                Self::ItIT => "Nome",
                Self::IdID => "Nama",
                Self::ArSA => "الاسم",
            },
            HubLayoutHotkey => match self {
                Self::ZhCN => "布局快捷键",
                Self::ZhTW => "版面快速鍵",
                Self::EnUS => "Shortcut key",
                Self::JaJP => "ショートカットキー",
                Self::KoKR => "단축키",
                Self::RuRU => "Горячая клавиша",
                Self::PtBR => "Tecla de atalho",
                Self::EsES => "Tecla de atajo",
                Self::DeDE => "Tastenkürzel",
                Self::FrFR => "Raccourci",
                Self::PlPL => "Skrót klawiszowy",
                Self::TrTR => "Kısayol tuşu",
                Self::ViVN => "Phím tắt bố cục",
                Self::ItIT => "Scorciatoia",
                Self::IdID => "Tombol pintasan",
                Self::ArSA => "مفتاح الاختصار",
            },
            HubHotkeyNone => match self {
                Self::ZhCN => "无",
                Self::ZhTW => "無",
                Self::EnUS => "None",
                Self::JaJP => "なし",
                Self::KoKR => "없음",
                Self::RuRU => "Нет",
                Self::PtBR => "Nenhum",
                Self::EsES => "Ninguno",
                Self::DeDE => "Keine",
                Self::FrFR => "Aucun",
                Self::PlPL => "Brak",
                Self::TrTR => "Yok",
                Self::ViVN => "Không",
                Self::ItIT => "Nessuno",
                Self::IdID => "Tidak ada",
                Self::ArSA => "بلا",
            },
            HubGridLabel => match self {
                Self::ZhCN => "网格 (Grid)",
                Self::ZhTW => "格線 (Grid)",
                Self::EnUS => "Grid",
                Self::JaJP => "グリッド",
                Self::KoKR => "그리드",
                Self::RuRU => "Сетка",
                Self::PtBR => "Grade",
                Self::EsES => "Cuadrícula",
                Self::DeDE => "Raster",
                Self::FrFR => "Grille",
                Self::PlPL => "Siatka",
                Self::TrTR => "Izgara",
                Self::ViVN => "Lưới",
                Self::ItIT => "Griglia",
                Self::IdID => "Kisi",
                Self::ArSA => "شبكة",
            },
            HubGridDesc => match self {
                Self::ZhCN => "通过分割线和合并单元格精准切分",
                Self::ZhTW => "透過分割線與合併儲存格精準切分",
                Self::EnUS => "Split and merge zones cleanly on a grid",
                Self::JaJP => "分割線とセル結合で正確に区画分け",
                Self::KoKR => "분할선과 셀 병합으로 깔끔하게 영역 구성",
                Self::RuRU => "Точное разделение и объединение ячеек сетки",
                Self::PtBR => "Divida e mescle zonas com precisão na grade",
                Self::EsES => "Divide y combina zonas con precisión en cuadrícula",
                Self::DeDE => "Bereiche sauber im Raster teilen und verbinden",
                Self::FrFR => "Divisez et fusionnez les zones sur une grille",
                Self::PlPL => "Dziel i łącz strefy precyzyjnie na siatce",
                Self::TrTR => "Bölgeleri ızgara üzerinde bölün ve birleştirin",
                Self::ViVN => "Chia và gộp vùng chính xác trên hệ lưới",
                Self::ItIT => "Dividi e unisci zone con precisione su griglia",
                Self::IdID => "Bagi dan gabungkan zona secara rapi pada kisi",
                Self::ArSA => "قسّم المناطق وادمجها بدقة على شبكة",
            },
            HubCanvasLabel => match self {
                Self::ZhCN => "画布 (Canvas)",
                Self::ZhTW => "畫布 (Canvas)",
                Self::EnUS => "Canvas",
                Self::JaJP => "キャンバス",
                Self::KoKR => "캔버스",
                Self::RuRU => "Холст",
                Self::PtBR => "Tela livre",
                Self::EsES => "Lienzo",
                Self::DeDE => "Freiform",
                Self::FrFR => "Canevas",
                Self::PlPL => "Płótno",
                Self::TrTR => "Tuval",
                Self::ViVN => "Khung tự do",
                Self::ItIT => "Tela libera",
                Self::IdID => "Kanvas",
                Self::ArSA => "لوحة حرة",
            },
            HubCanvasDesc => match self {
                Self::ZhCN => "自由拖放和重叠任意尺寸分区",
                Self::ZhTW => "自由拖放並重疊任意尺寸的分區",
                Self::EnUS => "Freeform resizable and overlapping zones",
                Self::JaJP => "自由なサイズ調整と重ね合わせが可能",
                Self::KoKR => "크기 조절과 겹치기가 자유로운 영역",
                Self::RuRU => "Свободное размещение и перекрытие зон",
                Self::PtBR => "Zonas livres redimensionáveis e sobrepostas",
                Self::EsES => "Zonas libres redimensionables y superpuestas",
                Self::DeDE => "Frei skalierbare und überlappende Bereiche",
                Self::FrFR => "Zones libres redimensionnables et superposables",
                Self::PlPL => "Dowolnie skalowane i nakładające się strefy",
                Self::TrTR => "Serbest boyutlandırılabilir ve örtüşen bölgeler",
                Self::ViVN => "Kéo thả tự do và chồng lớp vùng tùy kích thước",
                Self::ItIT => "Zone libere ridimensionabili e sovrapponibili",
                Self::IdID => "Zona bebas yang dapat diubah ukuran dan ditumpuk",
                Self::ArSA => "مناطق حرة قابلة لتغيير الحجم والتداخل",
            },
            HubNoCustom => match self {
                Self::ZhCN => "暂无自定义布局，点击右下角“新建布局”或复制模板开始创建",
                Self::ZhTW => "尚無自訂版面，點擊右下角「新增版面」或複製範本開始建立",
                Self::EnUS => "No custom layouts yet. Click Create new or duplicate a template.",
                Self::JaJP => "カスタムレイアウトはまだありません。「新規作成」またはテンプレート複製から始められます。",
                Self::KoKR => "사용자 지정 레이아웃이 없습니다. 새로 만들기 또는 템플릿 복제로 시작하세요.",
                Self::RuRU => "Пока нет пользовательских макетов. Нажмите «Создать макет» или дублируйте шаблон.",
                Self::PtBR => "Nenhum layout personalizado ainda. Clique em Criar novo ou duplique um modelo.",
                Self::EsES => "Aún no hay diseños personalizados. Haz clic en Crear nuevo o duplica una plantilla.",
                Self::DeDE => "Noch keine eigenen Layouts. Auf „Neu erstellen“ klicken oder eine Vorlage duplizieren.",
                Self::FrFR => "Aucune disposition personnalisée. Cliquez sur Créer ou dupliquez un modèle.",
                Self::PlPL => "Brak własnych układów. Kliknij Utwórz nowy lub duplikuj szablon.",
                Self::TrTR => "Henüz özel düzen yok. Yeni oluştur'a tıklayın veya bir şablonu çoğaltın.",
                Self::ViVN => "Chưa có bố cục tùy chỉnh. Nhấn Tạo mới hoặc nhân bản một mẫu để bắt đầu.",
                Self::ItIT => "Nessun layout personalizzato. Fai clic su Crea nuovo o duplica un modello.",
                Self::IdID => "Belum ada tata letak kustom. Klik Buat baru atau duplikat templat.",
                Self::ArSA => "لا توجد تخطيطات مخصصة بعد. انقر على إنشاء جديد أو كرّر قالباً.",
            },
            HubCreateModalTitle => match self {
                Self::ZhCN => "新建布局",
                Self::ZhTW => "新增版面",
                Self::EnUS => "Create new layout",
                Self::JaJP => "新しいレイアウトを作成",
                Self::KoKR => "새 레이아웃 만들기",
                Self::RuRU => "Создать новый макет",
                Self::PtBR => "Criar novo layout",
                Self::EsES => "Crear nuevo diseño",
                Self::DeDE => "Neues Layout erstellen",
                Self::FrFR => "Créer une disposition",
                Self::PlPL => "Utwórz nowy układ",
                Self::TrTR => "Yeni düzen oluştur",
                Self::ViVN => "Tạo bố cục mới",
                Self::ItIT => "Crea nuovo layout",
                Self::IdID => "Buat tata letak baru",
                Self::ArSA => "إنشاء تخطيط جديد",
            },
            HubCustomLayoutPrefix => match self {
                Self::ZhCN => "自定义布局 ",
                Self::ZhTW => "自訂版面 ",
                Self::EnUS => "Custom Layout ",
                Self::JaJP => "カスタムレイアウト ",
                Self::KoKR => "사용자 지정 레이아웃 ",
                Self::RuRU => "Мой макет ",
                Self::PtBR => "Layout personalizado ",
                Self::EsES => "Diseño personalizado ",
                Self::DeDE => "Eigenes Layout ",
                Self::FrFR => "Disposition personnalisée ",
                Self::PlPL => "Własny układ ",
                Self::TrTR => "Özel Düzen ",
                Self::ViVN => "Bố cục tùy chỉnh ",
                Self::ItIT => "Layout personalizzato ",
                Self::IdID => "Tata letak kustom ",
                Self::ArSA => "تخطيط مخصص ",
            },
            HubCopySuffix => match self {
                Self::ZhCN => " (副本)",
                Self::ZhTW => " (複本)",
                Self::EnUS => " (Copy)",
                Self::JaJP => " (コピー)",
                Self::KoKR => " (복사본)",
                Self::RuRU => " (Копия)",
                Self::PtBR => " (Cópia)",
                Self::EsES => " (Copia)",
                Self::DeDE => " (Kopie)",
                Self::FrFR => " (Copie)",
                Self::PlPL => " (Kopia)",
                Self::TrTR => " (Kopya)",
                Self::ViVN => " (Bản sao)",
                Self::ItIT => " (Copia)",
                Self::IdID => " (Salinan)",
                Self::ArSA => " (نسخة)",
            },

            // ── Built-in SnapZones Templates ────────────────────────────────
            TplNone => match self {
                Self::ZhCN => "无布局",
                Self::ZhTW => "無版面",
                Self::EnUS => "No layout",
                Self::JaJP => "レイアウトなし",
                Self::KoKR => "레이아웃 없음",
                Self::RuRU => "Без макета",
                Self::PtBR => "Sem layout",
                Self::EsES => "Sin diseño",
                Self::DeDE => "Kein Layout",
                Self::FrFR => "Aucune disposition",
                Self::PlPL => "Brak układu",
                Self::TrTR => "Düzen yok",
                Self::ViVN => "Không bố cục",
                Self::ItIT => "Nessun layout",
                Self::IdID => "Tanpa tata letak",
                Self::ArSA => "بلا تخطيط",
            },
            TplFocus => match self {
                Self::ZhCN => "焦点",
                Self::ZhTW => "焦點",
                Self::EnUS => "Focus",
                Self::JaJP => "フォーカス",
                Self::KoKR => "포커스",
                Self::RuRU => "Фокус",
                Self::PtBR => "Foco",
                Self::EsES => "Enfoque",
                Self::DeDE => "Fokus",
                Self::FrFR => "Focus",
                Self::PlPL => "Skupienie",
                Self::TrTR => "Odak",
                Self::ViVN => "Tập trung",
                Self::ItIT => "Focus",
                Self::IdID => "Fokus",
                Self::ArSA => "التركيز",
            },
            TplColumns => match self {
                Self::ZhCN => "列",
                Self::ZhTW => "欄",
                Self::EnUS => "Columns",
                Self::JaJP => "列",
                Self::KoKR => "열",
                Self::RuRU => "Столбцы",
                Self::PtBR => "Colunas",
                Self::EsES => "Columnas",
                Self::DeDE => "Spalten",
                Self::FrFR => "Colonnes",
                Self::PlPL => "Kolumny",
                Self::TrTR => "Sütunlar",
                Self::ViVN => "Cột",
                Self::ItIT => "Colonne",
                Self::IdID => "Kolom",
                Self::ArSA => "أعمدة",
            },
            TplRows => match self {
                Self::ZhCN => "行",
                Self::ZhTW => "列",
                Self::EnUS => "Rows",
                Self::JaJP => "行",
                Self::KoKR => "행",
                Self::RuRU => "Строки",
                Self::PtBR => "Linhas",
                Self::EsES => "Filas",
                Self::DeDE => "Zeilen",
                Self::FrFR => "Lignes",
                Self::PlPL => "Wiersze",
                Self::TrTR => "Satırlar",
                Self::ViVN => "Hàng",
                Self::ItIT => "Righe",
                Self::IdID => "Baris",
                Self::ArSA => "صفوف",
            },
            TplGrid => match self {
                Self::ZhCN => "网格",
                Self::ZhTW => "格線",
                Self::EnUS => "Grid",
                Self::JaJP => "グリッド",
                Self::KoKR => "그리드",
                Self::RuRU => "Сетка",
                Self::PtBR => "Grade",
                Self::EsES => "Cuadrícula",
                Self::DeDE => "Raster",
                Self::FrFR => "Grille",
                Self::PlPL => "Siatka",
                Self::TrTR => "Izgara",
                Self::ViVN => "Lưới",
                Self::ItIT => "Griglia",
                Self::IdID => "Kisi",
                Self::ArSA => "شبكة",
            },
            TplPriorityGrid => match self {
                Self::ZhCN => "优先级网格",
                Self::ZhTW => "優先格線",
                Self::EnUS => "Priority Grid",
                Self::JaJP => "優先グリッド",
                Self::KoKR => "우선순위 그리드",
                Self::RuRU => "Приоритетная сетка",
                Self::PtBR => "Grade prioritária",
                Self::EsES => "Cuadrícula prioritaria",
                Self::DeDE => "Prioritätsraster",
                Self::FrFR => "Grille prioritaire",
                Self::PlPL => "Siatka priorytetowa",
                Self::TrTR => "Öncelikli Izgara",
                Self::ViVN => "Lưới ưu tiên",
                Self::ItIT => "Griglia prioritaria",
                Self::IdID => "Kisi Prioritas",
                Self::ArSA => "شبكة الأولوية",
            },

            // ── Fullscreen LayoutEditor ─────────────────────────────────────
            EdDesktopWindow => match self {
                Self::ZhCN => "桌面窗口",
                Self::ZhTW => "桌面視窗",
                Self::EnUS => "Window",
                Self::JaJP => "ウィンドウ",
                Self::KoKR => "창",
                Self::RuRU => "Окно",
                Self::PtBR => "Janela",
                Self::EsES => "Ventana",
                Self::DeDE => "Fenster",
                Self::FrFR => "Fenêtre",
                Self::PlPL => "Okno",
                Self::TrTR => "Pencere",
                Self::ViVN => "Cửa sổ",
                Self::ItIT => "Finestra",
                Self::IdID => "Jendela",
                Self::ArSA => "نافذة",
            },
            EdCustomLayoutDefault => match self {
                Self::ZhCN => "自定义布局",
                Self::ZhTW => "自訂版面",
                Self::EnUS => "Custom Layout",
                Self::JaJP => "カスタムレイアウト",
                Self::KoKR => "사용자 지정 레이아웃",
                Self::RuRU => "Пользовательский макет",
                Self::PtBR => "Layout personalizado",
                Self::EsES => "Diseño personalizado",
                Self::DeDE => "Eigenes Layout",
                Self::FrFR => "Disposition personnalisée",
                Self::PlPL => "Własny układ",
                Self::TrTR => "Özel Düzen",
                Self::ViVN => "Bố cục tùy chỉnh",
                Self::ItIT => "Layout personalizzato",
                Self::IdID => "Tata letak kustom",
                Self::ArSA => "تخطيط مخصص",
            },
            EdCustomSuffix => match self {
                Self::ZhCN => "自定义",
                Self::ZhTW => "自訂",
                Self::EnUS => "Custom",
                Self::JaJP => "カスタム",
                Self::KoKR => "사용자 지정",
                Self::RuRU => "Польз.",
                Self::PtBR => "Personalizado",
                Self::EsES => "Personalizado",
                Self::DeDE => "Eigene",
                Self::FrFR => "Perso",
                Self::PlPL => "Własny",
                Self::TrTR => "Özel",
                Self::ViVN => "Tùy chỉnh",
                Self::ItIT => "Pers.",
                Self::IdID => "Kustom",
                Self::ArSA => "مخصص",
            },
            EdBtnGrid => match self {
                Self::ZhCN => "网格",
                Self::ZhTW => "格線",
                Self::EnUS => "Grid",
                Self::JaJP => "グリッド",
                Self::KoKR => "그리드",
                Self::RuRU => "Сетка",
                Self::PtBR => "Grade",
                Self::EsES => "Cuadrícula",
                Self::DeDE => "Raster",
                Self::FrFR => "Grille",
                Self::PlPL => "Siatka",
                Self::TrTR => "Izgara",
                Self::ViVN => "Lưới",
                Self::ItIT => "Griglia",
                Self::IdID => "Kisi",
                Self::ArSA => "شبكة",
            },
            EdBtnCanvas => match self {
                Self::ZhCN => "自由画布",
                Self::ZhTW => "自由畫布",
                Self::EnUS => "Canvas",
                Self::JaJP => "キャンバス",
                Self::KoKR => "캔버스",
                Self::RuRU => "Холст",
                Self::PtBR => "Tela livre",
                Self::EsES => "Lienzo",
                Self::DeDE => "Freiform",
                Self::FrFR => "Canevas",
                Self::PlPL => "Płótno",
                Self::TrTR => "Tuval",
                Self::ViVN => "Tự do",
                Self::ItIT => "Tela",
                Self::IdID => "Kanvas",
                Self::ArSA => "لوحة حرة",
            },
            EdBtnPreset => match self {
                Self::ZhCN => "换模板",
                Self::ZhTW => "切換範本",
                Self::EnUS => "Preset",
                Self::JaJP => "プリセット",
                Self::KoKR => "프리셋",
                Self::RuRU => "Шаблон",
                Self::PtBR => "Modelo",
                Self::EsES => "Plantilla",
                Self::DeDE => "Vorlage",
                Self::FrFR => "Modèle",
                Self::PlPL => "Szablon",
                Self::TrTR => "Şablon",
                Self::ViVN => "Mẫu",
                Self::ItIT => "Modello",
                Self::IdID => "Prasetel",
                Self::ArSA => "قالب",
            },
            EdBtnAddZone => match self {
                Self::ZhCN => "+ 区域",
                Self::ZhTW => "+ 區域",
                Self::EnUS => "+ Zone",
                Self::JaJP => "+ ゾーン",
                Self::KoKR => "+ 영역",
                Self::RuRU => "+ Зона",
                Self::PtBR => "+ Zona",
                Self::EsES => "+ Zona",
                Self::DeDE => "+ Bereich",
                Self::FrFR => "+ Zone",
                Self::PlPL => "+ Strefa",
                Self::TrTR => "+ Bölge",
                Self::ViVN => "+ Vùng",
                Self::ItIT => "+ Zona",
                Self::IdID => "+ Zona",
                Self::ArSA => "+ منطقة",
            },
            EdBtnCaptureWins => match self {
                Self::ZhCN => "捕获窗口 (C)",
                Self::ZhTW => "擷取視窗 (C)",
                Self::EnUS => "Capture Wins (C)",
                Self::JaJP => "ウィンドウ取得 (C)",
                Self::KoKR => "창 캡처 (C)",
                Self::RuRU => "Захват окон (C)",
                Self::PtBR => "Capturar janelas (C)",
                Self::EsES => "Capturar ventanas (C)",
                Self::DeDE => "Fenster erfassen (C)",
                Self::FrFR => "Capturer fenêtres (C)",
                Self::PlPL => "Przechwyć okna (C)",
                Self::TrTR => "Pencereleri yakala (C)",
                Self::ViVN => "Bắt cửa sổ (C)",
                Self::ItIT => "Cattura finestre (C)",
                Self::IdID => "Tangkap jendela (C)",
                Self::ArSA => "التقاط النوافذ (C)",
            },
            EdBtnSave => match self {
                Self::ZhCN => "保存生效",
                Self::ZhTW => "儲存並套用",
                Self::EnUS => "Save",
                Self::JaJP => "保存",
                Self::KoKR => "저장",
                Self::RuRU => "Сохранить",
                Self::PtBR => "Salvar",
                Self::EsES => "Guardar",
                Self::DeDE => "Speichern",
                Self::FrFR => "Enregistrer",
                Self::PlPL => "Zapisz",
                Self::TrTR => "Kaydet",
                Self::ViVN => "Lưu",
                Self::ItIT => "Salva",
                Self::IdID => "Simpan",
                Self::ArSA => "حفظ",
            },
            EdToastMaxGrid => match self {
                Self::ZhCN => "已达最大网格细分上限 (8x8)",
                Self::ZhTW => "已達最大格線細分上限 (8x8)",
                Self::EnUS => "Maximum grid subdivision reached (8x8)",
                Self::JaJP => "グリッドの最大分割数 (8x8) に達しました",
                Self::KoKR => "최대 그리드 분할 한도(8x8)에 도달했습니다",
                Self::RuRU => "Достигнут предел деления сетки (8x8)",
                Self::PtBR => "Limite máximo de subdivisão da grade atingido (8x8)",
                Self::EsES => "Se alcanzó el límite máximo de cuadrícula (8x8)",
                Self::DeDE => "Maximale Rasterunterteilung erreicht (8x8)",
                Self::FrFR => "Subdivision maximale de la grille atteinte (8x8)",
                Self::PlPL => "Osiągnięto maksymalny podział siatki (8x8)",
                Self::TrTR => "Maksimum ızgara bölünmesine ulaşıldı (8x8)",
                Self::ViVN => "Đã đạt giới hạn chia lưới tối đa (8x8)",
                Self::ItIT => "Suddivisione massima della griglia raggiunta (8x8)",
                Self::IdID => "Batas pembagian kisi maksimum tercapai (8x8)",
                Self::ArSA => "تم بلوغ الحد الأقصى لتقسيم الشبكة (8x8)",
            },
            EdToastCanvasMode => match self {
                Self::ZhCN => "已切换至自由画布模式 · 拖拽边缘可自动磁吸底层真实窗口",
                Self::ZhTW => "已切換至自由畫布模式 · 拖曳邊緣可自動吸附底層實際視窗",
                Self::EnUS => "Canvas mode active · Drag edges to snap to real windows",
                Self::JaJP => "キャンバスモード · 端をドラッグして実ウィンドウに吸着できます",
                Self::KoKR => "캔버스 모드 활성 · 가장자리를 끌어 실제 창에 스냅하세요",
                Self::RuRU => "Режим холста · Перетаскивайте края для привязки к окнам",
                Self::PtBR => "Modo tela livre · Arraste as bordas para alinhar às janelas",
                Self::EsES => "Modo lienzo · Arrastra los bordes para ajustar a ventanas",
                Self::DeDE => "Freiformmodus · Ränder ziehen zum Einrasten an Fenstern",
                Self::FrFR => "Mode canevas · Glissez les bords pour aimanter aux fenêtres",
                Self::PlPL => "Tryb płótna · Przeciągnij krawędzie, aby przyciągać do okien",
                Self::TrTR => "Tuval modu etkin · Pencerelere yaslamak için kenarları sürükleyin",
                Self::ViVN => "Chế độ khung tự do · Kéo cạnh để hít vào cửa sổ thật",
                Self::ItIT => "Modalità tela · Trascina i bordi per agganciare alle finestre",
                Self::IdID => "Mode kanvas aktif · Seret tepi untuk menempel ke jendela",
                Self::ArSA => "وضع اللوحة الحرة نشط · اسحب الحواف للالتصاق بالنوافذ",
            },
            EdPreset2Col => match self {
                Self::ZhCN => "左右双栏 (50/50)",
                Self::ZhTW => "左右雙欄 (50/50)",
                Self::EnUS => "2 Columns (50/50)",
                Self::JaJP => "2 列 (50/50)",
                Self::KoKR => "2열 (50/50)",
                Self::RuRU => "2 столбца (50/50)",
                Self::PtBR => "2 Colunas (50/50)",
                Self::EsES => "2 Columnas (50/50)",
                Self::DeDE => "2 Spalten (50/50)",
                Self::FrFR => "2 colonnes (50/50)",
                Self::PlPL => "2 kolumny (50/50)",
                Self::TrTR => "2 Sütun (50/50)",
                Self::ViVN => "2 cột (50/50)",
                Self::ItIT => "2 colonne (50/50)",
                Self::IdID => "2 Kolom (50/50)",
                Self::ArSA => "عمودان (50/50)",
            },
            EdPresetPriority => match self {
                Self::ZhCN => "居中聚焦 (25/50/25)",
                Self::ZhTW => "置中聚焦 (25/50/25)",
                Self::EnUS => "Priority (25/50/25)",
                Self::JaJP => "中央優先 (25/50/25)",
                Self::KoKR => "중앙 우선 (25/50/25)",
                Self::RuRU => "Приоритет (25/50/25)",
                Self::PtBR => "Prioritária (25/50/25)",
                Self::EsES => "Prioritaria (25/50/25)",
                Self::DeDE => "Priorität (25/50/25)",
                Self::FrFR => "Prioritaire (25/50/25)",
                Self::PlPL => "Priorytet (25/50/25)",
                Self::TrTR => "Öncelikli (25/50/25)",
                Self::ViVN => "Ưu tiên giữa (25/50/25)",
                Self::ItIT => "Prioritaria (25/50/25)",
                Self::IdID => "Prioritas (25/50/25)",
                Self::ArSA => "أولوية (25/50/25)",
            },
            EdPreset2x2 => match self {
                Self::ZhCN => "2x2 四宫格",
                Self::ZhTW => "2x2 四宮格",
                Self::EnUS => "2x2 Grid",
                Self::JaJP => "2x2 グリッド",
                Self::KoKR => "2x2 그리드",
                Self::RuRU => "Сетка 2x2",
                Self::PtBR => "Grade 2x2",
                Self::EsES => "Cuadrícula 2x2",
                Self::DeDE => "2x2-Raster",
                Self::FrFR => "Grille 2x2",
                Self::PlPL => "Siatka 2x2",
                Self::TrTR => "2x2 Izgara",
                Self::ViVN => "Lưới 2x2",
                Self::ItIT => "Griglia 2x2",
                Self::IdID => "Kisi 2x2",
                Self::ArSA => "شبكة 2x2",
            },
            EdPresetMainStack => match self {
                Self::ZhCN => "左侧主屏 + 右侧堆叠",
                Self::ZhTW => "左側主區 + 右側堆疊",
                Self::EnUS => "Main + Stack",
                Self::JaJP => "メイン + スタック",
                Self::KoKR => "메인 + 스택",
                Self::RuRU => "Основная + стек",
                Self::PtBR => "Principal + Pilha",
                Self::EsES => "Principal + Pila",
                Self::DeDE => "Hauptbereich + Stapel",
                Self::FrFR => "Principal + Pile",
                Self::PlPL => "Główna + Stos",
                Self::TrTR => "Ana + Yığın",
                Self::ViVN => "Chính + Xếp chồng",
                Self::ItIT => "Principale + Pila",
                Self::IdID => "Utama + Tumpukan",
                Self::ArSA => "رئيسي + مكدس",
            },
            EdToastNoWindows => match self {
                Self::ZhCN => "当前屏幕未检测到可捕获的可见普通窗口",
                Self::ZhTW => "目前螢幕未偵測到可擷取的可見一般視窗",
                Self::EnUS => "No visible regular windows found on this display",
                Self::JaJP => "このディスプレイに取得可能な通常ウィンドウがありません",
                Self::KoKR => "이 디스플레이에서 캡처할 수 있는 일반 창이 없습니다",
                Self::RuRU => "На этом экране не найдено видимых обычных окон",
                Self::PtBR => "Nenhuma janela visível encontrada neste monitor",
                Self::EsES => "No se encontraron ventanas visibles en esta pantalla",
                Self::DeDE => "Keine sichtbaren regulären Fenster auf diesem Monitor",
                Self::FrFR => "Aucune fenêtre visible détectée sur cet écran",
                Self::PlPL => "Nie znaleziono widocznych okien na tym monitorze",
                Self::TrTR => "Bu ekranda yakalanabilir görünür pencere bulunamadı",
                Self::ViVN => "Không tìm thấy cửa sổ thường đang hiển thị trên màn hình này",
                Self::ItIT => "Nessuna finestra visibile trovata su questo schermo",
                Self::IdID => "Tidak ada jendela biasa yang terlihat di layar ini",
                Self::ArSA => "لم يتم العثور على نوافذ مرئية على هذه الشاشة",
            },
            EdToastMinOneZone => match self {
                Self::ZhCN => "至少需保留 1 个分屏区域",
                Self::ZhTW => "至少需保留 1 個分割區域",
                Self::EnUS => "At least 1 zone is required",
                Self::JaJP => "最低 1 つのゾーンが必要です",
                Self::KoKR => "최소 1개의 영역이 필요합니다",
                Self::RuRU => "Требуется хотя бы 1 зона",
                Self::PtBR => "É necessária pelo menos 1 zona",
                Self::EsES => "Se requiere al menos 1 zona",
                Self::DeDE => "Mindestens 1 Bereich erforderlich",
                Self::FrFR => "Au moins 1 zone est requise",
                Self::PlPL => "Wymagana jest co najmniej 1 strefa",
                Self::TrTR => "En az 1 bölge gereklidir",
                Self::ViVN => "Cần giữ lại ít nhất 1 vùng",
                Self::ItIT => "È richiesta almeno 1 zona",
                Self::IdID => "Minimal harus ada 1 zona",
                Self::ArSA => "يجب الاحتفاظ بمنطقة واحدة على الأقل",
            },
            EdToastUndid => match self {
                Self::ZhCN => "已撤销上一步操作",
                Self::ZhTW => "已復原上一步操作",
                Self::EnUS => "Undid last change",
                Self::JaJP => "直前の操作を元に戻しました",
                Self::KoKR => "마지막 변경 사항을 실행 취소했습니다",
                Self::RuRU => "Последнее действие отменено",
                Self::PtBR => "Última alteração desfeita",
                Self::EsES => "Último cambio deshecho",
                Self::DeDE => "Letzte Änderung rückgängig gemacht",
                Self::FrFR => "Dernière modification annulée",
                Self::PlPL => "Cofnięto ostatnią zmianę",
                Self::TrTR => "Son değişiklik geri alındı",
                Self::ViVN => "Đã hoàn tác thao tác trước",
                Self::ItIT => "Ultima modifica annullata",
                Self::IdID => "Perubahan terakhir dibatalkan",
                Self::ArSA => "تم التراجع عن آخر تعديل",
            },
            EdMarqueeDrag => match self {
                Self::ZhCN => "拖框跨越相邻区域以合并",
                Self::ZhTW => "框選跨越相鄰區域以合併",
                Self::EnUS => "Drag across zones to merge",
                Self::JaJP => "複数ゾーンをドラッグ選択して結合",
                Self::KoKR => "영역을 드래그해 병합",
                Self::RuRU => "Выделите зоны для объединения",
                Self::PtBR => "Arraste entre zonas para mesclar",
                Self::EsES => "Arrastra sobre zonas para combinar",
                Self::DeDE => "Über Bereiche ziehen zum Verbinden",
                Self::FrFR => "Glissez sur les zones pour fusionner",
                Self::PlPL => "Zaznacz strefy, aby połączyć",
                Self::TrTR => "Birleştirmek için bölgeleri sürükleyin",
                Self::ViVN => "Kéo khung qua các vùng để gộp",
                Self::ItIT => "Trascina sulle zone per unire",
                Self::IdID => "Seret melintasi zona untuk menggabung",
                Self::ArSA => "اسحب عبر المناطق للدمج",
            },
            EdHintGrid => match self {
                Self::ZhCN => "单击切分 (按住 Shift 横切)  |  拖分割线自动磁吸真实窗口  |  拖框跨区合并  |  C 捕获当前窗口  |  Del 删除  |  Ctrl+S 保存  |  Esc 取消",
                Self::ZhTW => "單擊切分 (按住 Shift 橫切)  |  拖曳分割線自動吸附實際視窗  |  框選跨區合併  |  C 擷取視窗  |  Del 刪除  |  Ctrl+S 儲存  |  Esc 取消",
                Self::EnUS => "Click to split (Shift=Horizontal)  |  Drag dividers (snaps to real windows)  |  Marquee to merge  |  C Capture  |  Del Delete  |  Ctrl+S Save  |  Esc Cancel",
                Self::JaJP => "クリックで分割 (Shift=横)  |  境界ドラッグでウィンドウ吸着  |  範囲選択で結合  |  C ウィンドウ取得  |  Del 削除  |  Ctrl+S 保存  |  Esc キャンセル",
                Self::KoKR => "클릭 분할 (Shift=가로)  |  구분선 드래그로 창 스냅  |  드래그 병합  |  C 창 캡처  |  Del 삭제  |  Ctrl+S 저장  |  Esc 취소",
                Self::RuRU => "Клик: разделить (Shift=гориз.)  |  Границы привязываются к окнам  |  Рамка: объединить  |  C Захват  |  Del Удалить  |  Ctrl+S Сохранить  |  Esc Отмена",
                Self::PtBR => "Clique: dividir (Shift=horiz.)  |  Arraste divisórias (alinha a janelas)  |  Arraste para mesclar  |  C Capturar  |  Del Excluir  |  Ctrl+S Salvar  |  Esc Cancelar",
                Self::EsES => "Clic: dividir (Shift=horiz.)  |  Arrastra divisores (ajusta a ventanas)  |  Selección: combinar  |  C Capturar  |  Del Eliminar  |  Ctrl+S Guardar  |  Esc Cancelar",
                Self::DeDE => "Klick: teilen (Shift=horiz.)  |  Trennlinien rasten an Fenstern ein  |  Auswahl: verbinden  |  C Erfassen  |  Entf Löschen  |  Ctrl+S Speichern  |  Esc Abbrechen",
                Self::FrFR => "Clic: diviser (Shift=horiz.)  |  Séparateurs aimantés aux fenêtres  |  Cadre: fusionner  |  C Capturer  |  Suppr Supprimer  |  Ctrl+S Enregistrer  |  Esc Annuler",
                Self::PlPL => "Klik: podziel (Shift=poziomo)  |  Linie przyciągają do okien  |  Zaznacz: połącz  |  C Przechwyć  |  Del Usuń  |  Ctrl+S Zapisz  |  Esc Anuluj",
                Self::TrTR => "Tıkla: böl (Shift=yatay)  |  Ayırıcılar pencerelere yaslanır  |  Sürükle: birleştir  |  C Yakala  |  Del Sil  |  Ctrl+S Kaydet  |  Esc İptal",
                Self::ViVN => "Nhấp: chia (Shift=ngang)  |  Kéo vạch hít cửa sổ  |  Kéo khung: gộp  |  C Bắt cửa sổ  |  Del Xóa  |  Ctrl+S Lưu  |  Esc Hủy",
                Self::ItIT => "Clic: dividi (Shift=orizz.)  |  Divisori agganciati alle finestre  |  Riquadro: unisci  |  C Cattura  |  Canc Elimina  |  Ctrl+S Salva  |  Esc Annulla",
                Self::IdID => "Klik: bagi (Shift=horiz.)  |  Garis menempel ke jendela  |  Seret kotak: gabung  |  C Tangkap  |  Del Hapus  |  Ctrl+S Simpan  |  Esc Batal",
                Self::ArSA => "انقر للتقسيم (Shift أفقي)  |  اسحب الفواصل للالتصاق بالنوافذ  |  حدد للدمج  |  C التقاط  |  Del حذف  |  Ctrl+S حفظ  |  Esc إلغاء",
            },
            EdHintCanvas => match self {
                Self::ZhCN => "拖动移动 / 8向边角缩放 (自动磁吸底层真实窗口 · Alt自由微调)  |  双击空白新增  |  C 捕获当前窗口  |  Ctrl+D 复制  |  Del 删除  |  Ctrl+S 保存  |  Esc 取消",
                Self::ZhTW => "拖曳移動 / 8向邊角縮放 (自動吸附實際視窗 · Alt 自由微調)  |  雙擊空白新增  |  C 擷取視窗  |  Ctrl+D 複製  |  Del 刪除  |  Ctrl+S 儲存  |  Esc 取消",
                Self::EnUS => "Drag to move / 8-way resize (snaps to real windows · Hold Alt to disable snap)  |  Dbl-Click add  |  C Capture  |  Ctrl+D Duplicate  |  Del Delete  |  Ctrl+S Save  |  Esc Cancel",
                Self::JaJP => "ドラッグ移動 / 8方向リサイズ (実ウィンドウ吸着 · Alt で解除)  |  ダブルクリック追加  |  C 取得  |  Ctrl+D 複製  |  Del 削除  |  Ctrl+S 保存  |  Esc キャンセル",
                Self::KoKR => "드래그 이동 / 8방향 크기 조절 (창 스냅 · Alt 해제)  |  더블클릭 추가  |  C 캡처  |  Ctrl+D 복제  |  Del 삭제  |  Ctrl+S 저장  |  Esc 취소",
                Self::RuRU => "Перетаскивание / 8 сторон (привязка к окнам · Alt откл.)  |  2× клик: добавить  |  C Захват  |  Ctrl+D Дублировать  |  Del Удалить  |  Ctrl+S Сохранить  |  Esc Отмена",
                Self::PtBR => "Arraste mover / 8 lados (alinha a janelas · Alt desativa)  |  2× clique: adicionar  |  C Capturar  |  Ctrl+D Duplicar  |  Del Excluir  |  Ctrl+S Salvar  |  Esc Cancelar",
                Self::EsES => "Arrastra mover / 8 lados (ajusta a ventanas · Alt desactiva)  |  Doble clic: añadir  |  C Capturar  |  Ctrl+D Duplicar  |  Del Eliminar  |  Ctrl+S Guardar  |  Esc Cancelar",
                Self::DeDE => "Ziehen / 8-Wege-Größe (rastet an Fenstern ein · Alt aus)  |  Doppelklick: neu  |  C Erfassen  |  Ctrl+D Duplizieren  |  Entf Löschen  |  Ctrl+S Speichern  |  Esc Abbrechen",
                Self::FrFR => "Déplacer / 8 directions (aimantation · Alt désactive)  |  Double-clic: ajouter  |  C Capturer  |  Ctrl+D Dupliquer  |  Suppr Supprimer  |  Ctrl+S Enregistrer  |  Esc Annuler",
                Self::PlPL => "Przeciągnij / 8 kierunków (przyciąganie · Alt wyłącza)  |  2× klik: dodaj  |  C Przechwyć  |  Ctrl+D Duplikuj  |  Del Usuń  |  Ctrl+S Zapisz  |  Esc Anuluj",
                Self::TrTR => "Taşı / 8 yönlü boyutlandır (yaslama · Alt kapatır)  |  Çift tık: ekle  |  C Yakala  |  Ctrl+D Çoğalt  |  Del Sil  |  Ctrl+S Kaydet  |  Esc İptal",
                Self::ViVN => "Kéo di chuyển / 8 hướng (hít cửa sổ · giữ Alt tắt hít)  |  Nhấp đúp: thêm  |  C Bắt  |  Ctrl+D Nhân bản  |  Del Xóa  |  Ctrl+S Lưu  |  Esc Hủy",
                Self::ItIT => "Trascina / 8 direzioni (aggancio finestre · Alt disattiva)  |  Doppio clic: aggiungi  |  C Cattura  |  Ctrl+D Duplica  |  Canc Elimina  |  Ctrl+S Salva  |  Esc Annulla",
                Self::IdID => "Seret / ubah 8 arah (tempel jendela · Alt nonaktif)  |  Klik ganda: tambah  |  C Tangkap  |  Ctrl+D Duplikat  |  Del Hapus  |  Ctrl+S Simpan  |  Esc Batal",
                Self::ArSA => "اسحب للنقل أو التحجيم من 8 اتجاهات (Alt يوقف الالتصاق)  |  نقر مزدوج: إضافة  |  C التقاط  |  Ctrl+D تكرار  |  Del حذف  |  Ctrl+S حفظ  |  Esc إلغاء",
            },

            // ── Workspace Capture Card ──────────────────────────────────────
            CapTitle => match self {
                Self::ZhCN => "快速创建工作区",
                Self::ZhTW => "快速建立工作區",
                Self::EnUS => "Create Workspace",
                Self::JaJP => "ワークスペースを作成",
                Self::KoKR => "작업 공간 만들기",
                Self::RuRU => "Создать рабочее пространство",
                Self::PtBR => "Criar espaço de trabalho",
                Self::EsES => "Crear espacio de trabajo",
                Self::DeDE => "Arbeitsbereich erstellen",
                Self::FrFR => "Créer un espace de travail",
                Self::PlPL => "Utwórz obszar roboczy",
                Self::TrTR => "Çalışma Alanı Oluştur",
                Self::ViVN => "Tạo không gian làm việc",
                Self::ItIT => "Crea area di lavoro",
                Self::IdID => "Buat Ruang Kerja",
                Self::ArSA => "إنشاء مساحة عمل",
            },
            CapBtnCapture => match self {
                Self::ZhCN => "捕获",
                Self::ZhTW => "擷取",
                Self::EnUS => "Capture",
                Self::JaJP => "キャプチャ",
                Self::KoKR => "캡처",
                Self::RuRU => "Захватить",
                Self::PtBR => "Capturar",
                Self::EsES => "Capturar",
                Self::DeDE => "Erfassen",
                Self::FrFR => "Capturer",
                Self::PlPL => "Przechwyć",
                Self::TrTR => "Yakala",
                Self::ViVN => "Chụp ngay",
                Self::ItIT => "Cattura",
                Self::IdID => "Tangkap",
                Self::ArSA => "التقاط",
            },

            // ── Workspace Hub (glossary.json aligned) ───────────────────────
            WsHubTitle => match self {
                Self::ZhCN => "工作区快照",
                Self::ZhTW => "工作區快照",
                Self::EnUS => "Workspaces",
                Self::JaJP => "ワークスペース",
                Self::KoKR => "작업 공간",
                Self::RuRU => "Рабочие пространства",
                Self::PtBR => "Espaços de trabalho",
                Self::EsES => "Espacios de trabajo",
                Self::DeDE => "Arbeitsbereiche",
                Self::FrFR => "Espaces de travail",
                Self::PlPL => "Obszary robocze",
                Self::TrTR => "Çalışma Alanları",
                Self::ViVN => "Không gian làm việc",
                Self::ItIT => "Aree di lavoro",
                Self::IdID => "Ruang Kerja",
                Self::ArSA => "مساحات العمل",
            },
            WsHubPinnedBadge => match self {
                Self::ZhCN => "已置顶",
                Self::ZhTW => "已釘選",
                Self::EnUS => "Pinned",
                Self::JaJP => "ピン留め中",
                Self::KoKR => "고정됨",
                Self::RuRU => "Закреплено",
                Self::PtBR => "Fixado",
                Self::EsES => "Fijado",
                Self::DeDE => "Angeheftet",
                Self::FrFR => "Épinglé",
                Self::PlPL => "Przypięte",
                Self::TrTR => "Sabitlendi",
                Self::ViVN => "Đã ghim",
                Self::ItIT => "Fissato",
                Self::IdID => "Disematkan",
                Self::ArSA => "مثبّت",
            },
            WsHubSearchPlaceholder => match self {
                Self::ZhCN => "搜索工作区、文件夹、项目或路径（支持拼音首字母）...",
                Self::ZhTW => "搜尋工作區、資料夾、專案或路徑（支援拼音首字母）...",
                Self::EnUS => "Search workspaces, folders, projects or paths...",
                Self::JaJP => "ワークスペース、フォルダー、プロジェクト、パスを検索...",
                Self::KoKR => "작업 공간, 폴더, 프로젝트 또는 경로 검색...",
                Self::RuRU => "Поиск пространств, папок, проектов и путей...",
                Self::PtBR => "Buscar espaços, pastas, projetos ou caminhos...",
                Self::EsES => "Buscar espacios, carpetas, proyectos o rutas...",
                Self::DeDE => "Arbeitsbereiche, Ordner, Projekte oder Pfade suchen...",
                Self::FrFR => "Rechercher espaces, dossiers, projets ou chemins...",
                Self::PlPL => "Szukaj obszarów, folderów, projektów lub ścieżek...",
                Self::TrTR => "Çalışma alanı, klasör, proje veya yol ara...",
                Self::ViVN => "Tìm không gian làm việc, thư mục, dự án hoặc đường dẫn...",
                Self::ItIT => "Cerca aree di lavoro, cartelle, progetti o percorsi...",
                Self::IdID => "Cari ruang kerja, folder, proyek, atau jalur...",
                Self::ArSA => "ابحث في مساحات العمل أو المجلدات أو المشاريع أو المسارات...",
            },
            WsHubLaunchAll => match self {
                Self::ZhCN => "启动整个工作区",
                Self::ZhTW => "啟動整個工作區",
                Self::EnUS => "Launch Workspace",
                Self::JaJP => "ワークスペースを起動",
                Self::KoKR => "작업 공간 실행",
                Self::RuRU => "Запустить всё",
                Self::PtBR => "Iniciar espaço",
                Self::EsES => "Iniciar espacio",
                Self::DeDE => "Bereich starten",
                Self::FrFR => "Lancer l'espace",
                Self::PlPL => "Uruchom obszar",
                Self::TrTR => "Alanı Başlat",
                Self::ViVN => "Mở cả không gian",
                Self::ItIT => "Avvia area",
                Self::IdID => "Buka Ruang Kerja",
                Self::ArSA => "تشغيل مساحة العمل",
            },
            WsHubCapture => match self {
                Self::ZhCN => "捕获桌面",
                Self::ZhTW => "擷取桌面",
                Self::EnUS => "Capture",
                Self::JaJP => "キャプチャ",
                Self::KoKR => "캡처",
                Self::RuRU => "Захват",
                Self::PtBR => "Capturar",
                Self::EsES => "Capturar",
                Self::DeDE => "Erfassen",
                Self::FrFR => "Capturer",
                Self::PlPL => "Przechwyć",
                Self::TrTR => "Yakala",
                Self::ViVN => "Chụp",
                Self::ItIT => "Cattura",
                Self::IdID => "Tangkap",
                Self::ArSA => "التقاط",
            },
            WsHubManage => match self {
                Self::ZhCN => "管理工作区",
                Self::ZhTW => "管理工作區",
                Self::EnUS => "Manage",
                Self::JaJP => "管理",
                Self::KoKR => "관리",
                Self::RuRU => "Управление",
                Self::PtBR => "Gerenciar",
                Self::EsES => "Gestionar",
                Self::DeDE => "Verwalten",
                Self::FrFR => "Gérer",
                Self::PlPL => "Zarządzaj",
                Self::TrTR => "Yönet",
                Self::ViVN => "Quản lý",
                Self::ItIT => "Gestisci",
                Self::IdID => "Kelola",
                Self::ArSA => "إدارة",
            },
            WsHubOpenItem => match self {
                Self::ZhCN => "打开",
                Self::ZhTW => "開啟",
                Self::EnUS => "Open",
                Self::JaJP => "開く",
                Self::KoKR => "열기",
                Self::RuRU => "Открыть",
                Self::PtBR => "Abrir",
                Self::EsES => "Abrir",
                Self::DeDE => "Öffnen",
                Self::FrFR => "Ouvrir",
                Self::PlPL => "Otwórz",
                Self::TrTR => "Aç",
                Self::ViVN => "Mở",
                Self::ItIT => "Apri",
                Self::IdID => "Buka",
                Self::ArSA => "فتح",
            },
            WsHubJumpItem => match self {
                Self::ZhCN => "跳转",
                Self::ZhTW => "跳轉",
                Self::EnUS => "Jump",
                Self::JaJP => "移動",
                Self::KoKR => "이동",
                Self::RuRU => "Перейти",
                Self::PtBR => "Ir para",
                Self::EsES => "Ir",
                Self::DeDE => "Wechseln",
                Self::FrFR => "Aller",
                Self::PlPL => "Przejdź",
                Self::TrTR => "Git",
                Self::ViVN => "Chuyển đến",
                Self::ItIT => "Vai",
                Self::IdID => "Lompat",
                Self::ArSA => "انتقال",
            },
            WsHubTerminalTip => match self {
                Self::ZhCN => "终端",
                Self::ZhTW => "終端機",
                Self::EnUS => "Terminal",
                Self::JaJP => "ターミナル",
                Self::KoKR => "터미널",
                Self::RuRU => "Терминал",
                Self::PtBR => "Terminal",
                Self::EsES => "Terminal",
                Self::DeDE => "Terminal",
                Self::FrFR => "Terminal",
                Self::PlPL => "Terminal",
                Self::TrTR => "Terminal",
                Self::ViVN => "Terminal",
                Self::ItIT => "Terminale",
                Self::IdID => "Terminal",
                Self::ArSA => "الطرفية",
            },
            WsHubCopyTip => match self {
                Self::ZhCN => "复制",
                Self::ZhTW => "複製",
                Self::EnUS => "Copy",
                Self::JaJP => "コピー",
                Self::KoKR => "복사",
                Self::RuRU => "Копировать",
                Self::PtBR => "Copiar",
                Self::EsES => "Copiar",
                Self::DeDE => "Kopieren",
                Self::FrFR => "Copier",
                Self::PlPL => "Kopiuj",
                Self::TrTR => "Kopyala",
                Self::ViVN => "Sao chép",
                Self::ItIT => "Copia",
                Self::IdID => "Salin",
                Self::ArSA => "نسخ",
            },
            WsHubEmptyTitle => match self {
                Self::ZhCN => "尚未创建任何工作区",
                Self::ZhTW => "尚未建立任何工作區",
                Self::EnUS => "No Workspaces Saved Yet",
                Self::JaJP => "保存されたワークスペースはありません",
                Self::KoKR => "저장된 작업 공간이 없습니다",
                Self::RuRU => "Рабочие пространства ещё не созданы",
                Self::PtBR => "Nenhum espaço de trabalho salvo",
                Self::EsES => "Aún no hay espacios de trabajo",
                Self::DeDE => "Noch keine Arbeitsbereiche gespeichert",
                Self::FrFR => "Aucun espace de travail enregistré",
                Self::PlPL => "Brak zapisanych obszarów roboczych",
                Self::TrTR => "Henüz kayıtlı çalışma alanı yok",
                Self::ViVN => "Chưa có không gian làm việc nào",
                Self::ItIT => "Nessuna area di lavoro salvata",
                Self::IdID => "Belum ada ruang kerja tersimpan",
                Self::ArSA => "لا توجد مساحات عمل محفوظة بعد",
            },
            WsHubEmptyDesc => match self {
                Self::ZhCN => "可一键捕获当前桌面窗口（自动识别文件夹与 VS Code 项目），或在管理页手动添加文件夹与应用",
                Self::ZhTW => "可一鍵擷取目前桌面視窗（自動辨識資料夾與 VS Code 專案），或在管理頁手動新增資料夾與應用程式",
                Self::EnUS => "Capture your current desktop windows (with folder paths & VS Code projects) or add folders and apps manually.",
                Self::JaJP => "現在のデスクトップウィンドウ（フォルダーや VS Code プロジェクト）をワンクリックで取得、または手動追加できます。",
                Self::KoKR => "현재 데스크톱 창(폴더 경로 및 VS Code 프로젝트)을 캡처하거나 관리 페이지에서 수동으로 추가하세요.",
                Self::RuRU => "Захватите текущие окна рабочего стола (папки и проекты VS Code) или добавьте их вручную в управлении.",
                Self::PtBR => "Capture as janelas atuais (com pastas e projetos do VS Code) ou adicione pastas e apps manualmente.",
                Self::EsES => "Captura las ventanas actuales (con carpetas y proyectos de VS Code) o añade carpetas y aplicaciones manualmente.",
                Self::DeDE => "Erfassen Sie aktuelle Fenster (inkl. Ordner und VS Code-Projekte) oder fügen Sie Einträge manuell hinzu.",
                Self::FrFR => "Capturez vos fenêtres actuelles (dossiers et projets VS Code) ou ajoutez des dossiers et applications manuellement.",
                Self::PlPL => "Przechwyć bieżące okna pulpitu (foldery i projekty VS Code) lub dodaj foldery i aplikacje ręcznie.",
                Self::TrTR => "Mevcut masaüstü pencerelerini (klasörler ve VS Code projeleri) yakalayın veya manuel olarak ekleyin.",
                Self::ViVN => "Chụp nhanh các cửa sổ đang mở (tự nhận diện thư mục và dự án VS Code) hoặc thêm thủ công trong trang quản lý.",
                Self::ItIT => "Cattura le finestre correnti (con cartelle e progetti VS Code) o aggiungi manualmente cartelle e app.",
                Self::IdID => "Tangkap jendela desktop saat ini (termasuk folder & proyek VS Code) atau tambahkan secara manual.",
                Self::ArSA => "التقط نوافذ سطح المكتب الحالية (بما فيها المجلدات ومشاريع VS Code) أو أضفها يدوياً.",
            },
            WsHubNoMatch => match self {
                Self::ZhCN => "没有匹配的工作区条目",
                Self::ZhTW => "沒有符合的工作區項目",
                Self::EnUS => "No matching workspace items",
                Self::JaJP => "一致するワークスペース項目がありません",
                Self::KoKR => "일치하는 작업 공간 항목이 없습니다",
                Self::RuRU => "Нет подходящих элементов",
                Self::PtBR => "Nenhum item correspondente",
                Self::EsES => "No hay elementos coincidentes",
                Self::DeDE => "Keine passenden Einträge gefunden",
                Self::FrFR => "Aucun élément correspondant",
                Self::PlPL => "Brak pasujących elementów",
                Self::TrTR => "Eşleşen çalışma alanı öğesi yok",
                Self::ViVN => "Không có mục nào khớp",
                Self::ItIT => "Nessun elemento corrispondente",
                Self::IdID => "Tidak ada item ruang kerja yang cocok",
                Self::ArSA => "لا توجد عناصر مطابقة",
            },
            WsHubFooterHint => match self {
                Self::ZhCN => "点击/Enter 连续打开  ·  Alt+Enter 启动工作区  ·  Ctrl+Enter 终端  ·  Ctrl+P 置顶  ·  Esc 关闭",
                Self::ZhTW => "點擊/Enter 連續開啟  ·  Alt+Enter 啟動工作區  ·  Ctrl+Enter 終端機  ·  Ctrl+P 釘選  ·  Esc 關閉",
                Self::EnUS => "Click/Enter Keep-Open Launch  ·  Alt+Enter Launch All  ·  Ctrl+Enter Terminal  ·  Ctrl+P Pin  ·  Esc Close",
                Self::JaJP => "クリック/Enter 開く  ·  Alt+Enter 一括起動  ·  Ctrl+Enter ターミナル  ·  Ctrl+P 固定  ·  Esc 閉じる",
                Self::KoKR => "클릭/Enter 열기  ·  Alt+Enter 전체 실행  ·  Ctrl+Enter 터미널  ·  Ctrl+P 고정  ·  Esc 닫기",
                Self::RuRU => "Клик/Enter Открыть  ·  Alt+Enter Запустить всё  ·  Ctrl+Enter Терминал  ·  Ctrl+P Закрепить  ·  Esc Закрыть",
                Self::PtBR => "Clique/Enter Abrir  ·  Alt+Enter Iniciar tudo  ·  Ctrl+Enter Terminal  ·  Ctrl+P Fixar  ·  Esc Fechar",
                Self::EsES => "Clic/Enter Abrir  ·  Alt+Enter Iniciar todo  ·  Ctrl+Enter Terminal  ·  Ctrl+P Fijar  ·  Esc Cerrar",
                Self::DeDE => "Klick/Enter Öffnen  ·  Alt+Enter Alle starten  ·  Ctrl+Enter Terminal  ·  Ctrl+P Anheften  ·  Esc Schließen",
                Self::FrFR => "Clic/Entrée Ouvrir  ·  Alt+Entrée Tout lancer  ·  Ctrl+Entrée Terminal  ·  Ctrl+P Épingler  ·  Esc Fermer",
                Self::PlPL => "Klik/Enter Otwórz  ·  Alt+Enter Uruchom wszystko  ·  Ctrl+Enter Terminal  ·  Ctrl+P Przypnij  ·  Esc Zamknij",
                Self::TrTR => "Tıkla/Enter Aç  ·  Alt+Enter Tümünü Başlat  ·  Ctrl+Enter Terminal  ·  Ctrl+P Sabitle  ·  Esc Kapat",
                Self::ViVN => "Nhấp/Enter Mở  ·  Alt+Enter Mở tất cả  ·  Ctrl+Enter Terminal  ·  Ctrl+P Ghim  ·  Esc Đóng",
                Self::ItIT => "Clic/Invio Apri  ·  Alt+Invio Avvia tutto  ·  Ctrl+Invio Terminale  ·  Ctrl+P Fissa  ·  Esc Chiudi",
                Self::IdID => "Klik/Enter Buka  ·  Alt+Enter Buka Semua  ·  Ctrl+Enter Terminal  ·  Ctrl+P Semat  ·  Esc Tutup",
                Self::ArSA => "نقر/Enter فتح  ·  Alt+Enter تشغيل الكل  ·  Ctrl+Enter الطرفية  ·  Ctrl+P تثبيت  ·  Esc إغلاق",
            },
            WsHubTabAll => match self {
                Self::ZhCN => "全部",
                Self::ZhTW => "全部",
                Self::EnUS => "All",
                Self::JaJP => "すべて",
                Self::KoKR => "전체",
                Self::RuRU => "Все",
                Self::PtBR => "Todos",
                Self::EsES => "Todo",
                Self::DeDE => "Alle",
                Self::FrFR => "Tout",
                Self::PlPL => "Wszystkie",
                Self::TrTR => "Tümü",
                Self::ViVN => "Tất cả",
                Self::ItIT => "Tutti",
                Self::IdID => "Semua",
                Self::ArSA => "الكل",
            },
            WsHubKindFolder => match self {
                Self::ZhCN => "文件夹",
                Self::ZhTW => "資料夾",
                Self::EnUS => "Folder",
                Self::JaJP => "フォルダー",
                Self::KoKR => "폴더",
                Self::RuRU => "Папка",
                Self::PtBR => "Pasta",
                Self::EsES => "Carpeta",
                Self::DeDE => "Ordner",
                Self::FrFR => "Dossier",
                Self::PlPL => "Folder",
                Self::TrTR => "Klasör",
                Self::ViVN => "Thư mục",
                Self::ItIT => "Cartella",
                Self::IdID => "Folder",
                Self::ArSA => "مجلد",
            },
            WsHubKindProject => match self {
                Self::ZhCN => "项目",
                Self::ZhTW => "專案",
                Self::EnUS => "Project",
                Self::JaJP => "プロジェクト",
                Self::KoKR => "프로젝트",
                Self::RuRU => "Проект",
                Self::PtBR => "Projeto",
                Self::EsES => "Proyecto",
                Self::DeDE => "Projekt",
                Self::FrFR => "Projet",
                Self::PlPL => "Projekt",
                Self::TrTR => "Proje",
                Self::ViVN => "Dự án",
                Self::ItIT => "Progetto",
                Self::IdID => "Proyek",
                Self::ArSA => "مشروع",
            },
            WsHubToastPinned => match self {
                Self::ZhCN => "已置顶 · 失焦不关闭",
                Self::ZhTW => "已釘選 · 失焦不關閉",
                Self::EnUS => "Pinned · Stays open on blur",
                Self::JaJP => "ピン留め中 · フォーカスを外しても維持",
                Self::KoKR => "고정됨 · 포커스가 벗어나도 유지",
                Self::RuRU => "Закреплено · Не закрывается при потере фокуса",
                Self::PtBR => "Fixado · Permanece aberto ao desfocar",
                Self::EsES => "Fijado · Permanece abierto al perder el foco",
                Self::DeDE => "Angeheftet · Bleibt bei Fokusverlust offen",
                Self::FrFR => "Épinglé · Reste ouvert hors focus",
                Self::PlPL => "Przypięte · Pozostaje otwarte po utracie fokusu",
                Self::TrTR => "Sabitlendi · Odak kaybında açık kalır",
                Self::ViVN => "Đã ghim · Không tự đóng khi mất tiêu điểm",
                Self::ItIT => "Fissato · Resta aperto senza focus",
                Self::IdID => "Disematkan · Tetap terbuka saat tidak fokus",
                Self::ArSA => "مثبّت · يبقى مفتوحاً عند فقدان التركيز",
            },
            WsHubToastUnpinned => match self {
                Self::ZhCN => "已取消置顶",
                Self::ZhTW => "已取消釘選",
                Self::EnUS => "Unpinned",
                Self::JaJP => "ピン留めを解除しました",
                Self::KoKR => "고정 해제됨",
                Self::RuRU => "Откреплено",
                Self::PtBR => "Desafixado",
                Self::EsES => "Desfijado",
                Self::DeDE => "Gelöst",
                Self::FrFR => "Détaché",
                Self::PlPL => "Odpięto",
                Self::TrTR => "Sabitleme kaldırıldı",
                Self::ViVN => "Đã bỏ ghim",
                Self::ItIT => "Sbloccato",
                Self::IdID => "Semat dilepas",
                Self::ArSA => "تم إلغاء التثبيت",
            },
            WsHubToastLaunching => match self {
                Self::ZhCN => "正在启动整个工作区...",
                Self::ZhTW => "正在啟動整個工作區...",
                Self::EnUS => "Launching workspace...",
                Self::JaJP => "ワークスペースを起動中...",
                Self::KoKR => "작업 공간 실행 중...",
                Self::RuRU => "Запуск рабочего пространства...",
                Self::PtBR => "Iniciando espaço de trabalho...",
                Self::EsES => "Iniciando espacio de trabajo...",
                Self::DeDE => "Arbeitsbereich wird gestartet...",
                Self::FrFR => "Lancement de l'espace de travail...",
                Self::PlPL => "Uruchamianie obszaru roboczego...",
                Self::TrTR => "Çalışma alanı başlatılıyor...",
                Self::ViVN => "Đang khởi chạy không gian làm việc...",
                Self::ItIT => "Avvio dell'area di lavoro...",
                Self::IdID => "Membuka ruang kerja...",
                Self::ArSA => "جاري تشغيل مساحة العمل...",
            },
            WsHubCurrentApp => match self {
                Self::ZhCN => "当前应用",
                Self::ZhTW => "目前應用程式",
                Self::EnUS => "Current App",
                Self::JaJP => "現在のアプリ",
                Self::KoKR => "현재 앱",
                Self::RuRU => "Текущее приложение",
                Self::PtBR => "App atual",
                Self::EsES => "Aplicación actual",
                Self::DeDE => "Aktuelle App",
                Self::FrFR => "Application active",
                Self::PlPL => "Bieżąca aplikacja",
                Self::TrTR => "Geçerli Uygulama",
                Self::ViVN => "Ứng dụng hiện tại",
                Self::ItIT => "App corrente",
                Self::IdID => "Aplikasi saat ini",
                Self::ArSA => "التطبيق الحالي",
            },
        }
    }

    // ── Formatted / Interpolated Helpers ────────────────────────────────────

    /// Localized display name for a SnapZones layout (translates built-in templates, keeps custom names).
    pub fn layout_display_name(self, lay: &ZoneLayout) -> String {
        if !lay.built_in {
            return lay.name.clone();
        }
        match lay.id.as_str() {
            "template_none" => self.text(UiKey::TplNone).to_string(),
            "template_focus" => self.text(UiKey::TplFocus).to_string(),
            "template_columns" => self.text(UiKey::TplColumns).to_string(),
            "template_rows" => self.text(UiKey::TplRows).to_string(),
            "template_grid" => self.text(UiKey::TplGrid).to_string(),
            "template_priority_grid" => self.text(UiKey::TplPriorityGrid).to_string(),
            _ => lay.name.clone(),
        }
    }

    /// SnapZones overlay banner text showing layout name + zone count.
    pub fn snap_zones_banner(self, layout_name: &str, count: usize) -> String {
        match self {
            Self::ZhCN => format!("{layout_name}  ·  {count} 个区域"),
            Self::ZhTW => format!("{layout_name}  ·  {count} 個區域"),
            Self::EnUS => format!("{layout_name}  ·  {count} Zones"),
            Self::JaJP => format!("{layout_name}  ·  {count} ゾーン"),
            Self::KoKR => format!("{layout_name}  ·  {count}개 영역"),
            Self::RuRU => format!("{layout_name}  ·  {count} зон"),
            Self::PtBR => format!("{layout_name}  ·  {count} zonas"),
            Self::EsES => format!("{layout_name}  ·  {count} zonas"),
            Self::DeDE => format!("{layout_name}  ·  {count} Bereiche"),
            Self::FrFR => format!("{layout_name}  ·  {count} zones"),
            Self::PlPL => format!("{layout_name}  ·  {count} stref"),
            Self::TrTR => format!("{layout_name}  ·  {count} bölge"),
            Self::ViVN => format!("{layout_name}  ·  {count} vùng"),
            Self::ItIT => format!("{layout_name}  ·  {count} zone"),
            Self::IdID => format!("{layout_name}  ·  {count} zona"),
            Self::ArSA => format!("{layout_name}  ·  {count} مناطق"),
        }
    }

    /// Virtual desktop fallback pill label (`Desktop 1`, `桌面 1`, etc.).
    pub fn desktop_n(self, index_1_based: usize) -> String {
        match self {
            Self::ZhCN => format!("桌面 {index_1_based}"),
            Self::ZhTW => format!("桌面 {index_1_based}"),
            Self::EnUS => format!("Desktop {index_1_based}"),
            Self::JaJP => format!("デスクトップ {index_1_based}"),
            Self::KoKR => format!("데스크톱 {index_1_based}"),
            Self::RuRU => format!("Рабочий стол {index_1_based}"),
            Self::PtBR => format!("Área {index_1_based}"),
            Self::EsES => format!("Escritorio {index_1_based}"),
            Self::DeDE => format!("Desktop {index_1_based}"),
            Self::FrFR => format!("Bureau {index_1_based}"),
            Self::PlPL => format!("Pulpit {index_1_based}"),
            Self::TrTR => format!("Masaüstü {index_1_based}"),
            Self::ViVN => format!("Màn hình {index_1_based}"),
            Self::ItIT => format!("Desktop {index_1_based}"),
            Self::IdID => format!("Desktop {index_1_based}"),
            Self::ArSA => format!("سطح المكتب {index_1_based}"),
        }
    }

    /// Modal title when editing a named template or custom layout.
    pub fn edit_named_title(self, name: &str) -> String {
        match self {
            Self::ZhCN => format!("编辑“{name}”"),
            Self::ZhTW => format!("編輯「{name}」"),
            Self::EnUS => format!("Edit \"{name}\""),
            Self::JaJP => format!("「{name}」を編集"),
            Self::KoKR => format!("\"{name}\" 편집"),
            Self::RuRU => format!("Изменить «{name}»"),
            Self::PtBR => format!("Editar \"{name}\""),
            Self::EsES => format!("Editar \"{name}\""),
            Self::DeDE => format!("„{name}“ bearbeiten"),
            Self::FrFR => format!("Modifier « {name} »"),
            Self::PlPL => format!("Edytuj „{name}”"),
            Self::TrTR => format!("\"{name}\" düzenle"),
            Self::ViVN => format!("Chỉnh sửa \"{name}\""),
            Self::ItIT => format!("Modifica \"{name}\""),
            Self::IdID => format!("Edit \"{name}\""),
            Self::ArSA => format!("تعديل \"{name}\""),
        }
    }

    /// Snap target label for another zone (`Zone 1`, `区 1`, etc.).
    pub fn ed_zone_n(self, index_1_based: usize) -> String {
        match self {
            Self::ZhCN => format!("区 {index_1_based}"),
            Self::ZhTW => format!("區 {index_1_based}"),
            Self::EnUS => format!("Zone {index_1_based}"),
            Self::JaJP => format!("ゾーン {index_1_based}"),
            Self::KoKR => format!("영역 {index_1_based}"),
            Self::RuRU => format!("Зона {index_1_based}"),
            Self::PtBR => format!("Zona {index_1_based}"),
            Self::EsES => format!("Zona {index_1_based}"),
            Self::DeDE => format!("Bereich {index_1_based}"),
            Self::FrFR => format!("Zone {index_1_based}"),
            Self::PlPL => format!("Strefa {index_1_based}"),
            Self::TrTR => format!("Bölge {index_1_based}"),
            Self::ViVN => format!("Vùng {index_1_based}"),
            Self::ItIT => format!("Zona {index_1_based}"),
            Self::IdID => format!("Zona {index_1_based}"),
            Self::ArSA => format!("منطقة {index_1_based}"),
        }
    }

    /// Dock Undo button label with stack depth (`Undo (3)`).
    pub fn ed_btn_undo(self, count: usize) -> String {
        match self {
            Self::ZhCN => format!("撤销 ({count})"),
            Self::ZhTW => format!("復原 ({count})"),
            Self::EnUS => format!("Undo ({count})"),
            Self::JaJP => format!("元に戻す ({count})"),
            Self::KoKR => format!("실행 취소 ({count})"),
            Self::RuRU => format!("Отменить ({count})"),
            Self::PtBR => format!("Desfazer ({count})"),
            Self::EsES => format!("Deshacer ({count})"),
            Self::DeDE => format!("Rückgängig ({count})"),
            Self::FrFR => format!("Annuler ({count})"),
            Self::PlPL => format!("Cofnij ({count})"),
            Self::TrTR => format!("Geri Al ({count})"),
            Self::ViVN => format!("Hoàn tác ({count})"),
            Self::ItIT => format!("Annulla ({count})"),
            Self::IdID => format!("Urungkan ({count})"),
            Self::ArSA => format!("تراجع ({count})"),
        }
    }

    /// Toast after merging grid zones.
    pub fn ed_toast_merged(self, count: usize) -> String {
        match self {
            Self::ZhCN => format!("已合并 {count} 个相邻区域"),
            Self::ZhTW => format!("已合併 {count} 個相鄰區域"),
            Self::EnUS => format!("Merged {count} zones"),
            Self::JaJP => format!("{count} 個のゾーンを結合しました"),
            Self::KoKR => format!("{count}개 영역을 병합했습니다"),
            Self::RuRU => format!("Объединено зон: {count}"),
            Self::PtBR => format!("{count} zonas mescladas"),
            Self::EsES => format!("Se combinaron {count} zonas"),
            Self::DeDE => format!("{count} Bereiche verbunden"),
            Self::FrFR => format!("{count} zones fusionnées"),
            Self::PlPL => format!("Połączono stref: {count}"),
            Self::TrTR => format!("{count} bölge birleştirildi"),
            Self::ViVN => format!("Đã gộp {count} vùng liền kề"),
            Self::ItIT => format!("{count} zone unite"),
            Self::IdID => format!("{count} zona digabungkan"),
            Self::ArSA => format!("تم دمج {count} مناطق"),
        }
    }

    /// Toast after applying a grid preset in LayoutEditor.
    pub fn ed_toast_applied_preset(self, preset_name: &str) -> String {
        match self {
            Self::ZhCN => format!("已应用模板: {preset_name}"),
            Self::ZhTW => format!("已套用範本: {preset_name}"),
            Self::EnUS => format!("Applied preset: {preset_name}"),
            Self::JaJP => format!("プリセットを適用: {preset_name}"),
            Self::KoKR => format!("프리셋 적용됨: {preset_name}"),
            Self::RuRU => format!("Применён шаблон: {preset_name}"),
            Self::PtBR => format!("Modelo aplicado: {preset_name}"),
            Self::EsES => format!("Plantilla aplicada: {preset_name}"),
            Self::DeDE => format!("Vorlage angewendet: {preset_name}"),
            Self::FrFR => format!("Modèle appliqué : {preset_name}"),
            Self::PlPL => format!("Zastosowano szablon: {preset_name}"),
            Self::TrTR => format!("Şablon uygulandı: {preset_name}"),
            Self::ViVN => format!("Đã áp dụng mẫu: {preset_name}"),
            Self::ItIT => format!("Modello applicato: {preset_name}"),
            Self::IdID => format!("Prasetel diterapkan: {preset_name}"),
            Self::ArSA => format!("تم تطبيق القالب: {preset_name}"),
        }
    }

    /// Toast after capturing real desktop windows into Canvas zones.
    pub fn ed_toast_captured(self, count: usize) -> String {
        match self {
            Self::ZhCN => format!("已从 {count} 个桌面真实窗口一键生成布局 · Ctrl+Z 可撤销"),
            Self::ZhTW => format!("已從 {count} 個桌面實際視窗一鍵產生版面 · Ctrl+Z 可復原"),
            Self::EnUS => format!("Captured {count} real desktop window(s) into zones · Ctrl+Z to undo"),
            Self::JaJP => format!("{count} 個のウィンドウからゾーンを作成しました · Ctrl+Z で元に戻す"),
            Self::KoKR => format!("실제 창 {count}개를 영역으로 캡처했습니다 · Ctrl+Z 실행 취소"),
            Self::RuRU => format!("Захвачено окон: {count} · Ctrl+Z для отмены"),
            Self::PtBR => format!("{count} janela(s) capturada(s) em zonas · Ctrl+Z para desfazer"),
            Self::EsES => format!("Se capturaron {count} ventana(s) en zonas · Ctrl+Z para deshacer"),
            Self::DeDE => format!("{count} Fenster als Bereiche erfasst · Ctrl+Z zum Rückgängigmachen"),
            Self::FrFR => format!("{count} fenêtre(s) capturée(s) en zones · Ctrl+Z pour annuler"),
            Self::PlPL => format!("Przechwycono okna ({count}) jako strefy · Ctrl+Z cofnij"),
            Self::TrTR => format!("{count} pencere bölge olarak yakalandı · Geri almak için Ctrl+Z"),
            Self::ViVN => format!("Đã tạo bố cục từ {count} cửa sổ thật · Ctrl+Z để hoàn tác"),
            Self::ItIT => format!("Catturate {count} finestre in zone · Ctrl+Z per annullare"),
            Self::IdID => format!("{count} jendela ditangkap menjadi zona · Ctrl+Z untuk membatalkan"),
            Self::ArSA => format!("تم التقاط {count} نافذة إلى مناطق · Ctrl+Z للتراجع"),
        }
    }

    /// Marquee pill text when >= 2 zones are hit.
    pub fn ed_marquee_release(self, count: usize) -> String {
        match self {
            Self::ZhCN => format!("松开合并 {count} 个区域"),
            Self::ZhTW => format!("放開以合併 {count} 個區域"),
            Self::EnUS => format!("Release to merge {count} zones"),
            Self::JaJP => format!("離して {count} 個のゾーンを結合"),
            Self::KoKR => format!("놓아서 {count}개 영역 병합"),
            Self::RuRU => format!("Отпустите, чтобы объединить {count} зон"),
            Self::PtBR => format!("Solte para mesclar {count} zonas"),
            Self::EsES => format!("Suelta para combinar {count} zonas"),
            Self::DeDE => format!("Loslassen zum Verbinden ({count})"),
            Self::FrFR => format!("Relâchez pour fusionner {count} zones"),
            Self::PlPL => format!("Puść, aby połączyć ({count})"),
            Self::TrTR => format!("{count} bölgeyi birleştirmek için bırakın"),
            Self::ViVN => format!("Thả ra để gộp {count} vùng"),
            Self::ItIT => format!("Rilascia per unire {count} zone"),
            Self::IdID => format!("Lepaskan untuk menggabung {count} zona"),
            Self::ArSA => format!("أفلت لدمج {count} مناطق"),
        }
    }

    /// Snap guide badge (`Snap: Code.exe`).
    pub fn ed_snap_tag(self, label: &str) -> String {
        match self {
            Self::ZhCN => format!("磁吸: {label}"),
            Self::ZhTW => format!("吸附: {label}"),
            Self::EnUS => format!("Snap: {label}"),
            Self::JaJP => format!("吸着: {label}"),
            Self::KoKR => format!("스냅: {label}"),
            Self::RuRU => format!("Привязка: {label}"),
            Self::PtBR => format!("Alinhar: {label}"),
            Self::EsES => format!("Ajuste: {label}"),
            Self::DeDE => format!("Einrasten: {label}"),
            Self::FrFR => format!("Aimant : {label}"),
            Self::PlPL => format!("Przyciąg.: {label}"),
            Self::TrTR => format!("Yasla: {label}"),
            Self::ViVN => format!("Hít: {label}"),
            Self::ItIT => format!("Aggancia: {label}"),
            Self::IdID => format!("Tempel: {label}"),
            Self::ArSA => format!("التصاق: {label}"),
        }
    }

    /// Workspace Capture card hint with detected window count.
    pub fn cap_hint(self, count: usize) -> String {
        match self {
            Self::ZhCN => format!("排列好窗口布局，完成后单击“捕获”（当前检测到 {count} 个窗口）。"),
            Self::ZhTW => format!("排列好視窗配置，完成後按一下「擷取」（目前偵測到 {count} 個視窗）。"),
            Self::EnUS => format!("Arrange your windows, then click Capture ({count} windows detected)."),
            Self::JaJP => format!("ウィンドウを配置し、「キャプチャ」をクリックしてください（{count} 個のウィンドウを検出）。"),
            Self::KoKR => format!("창을 배치한 뒤 캡처를 클릭하세요({count}개 창 감지됨)."),
            Self::RuRU => format!("Расположите окна и нажмите «Захватить» (обнаружено окон: {count})."),
            Self::PtBR => format!("Organize as janelas e clique em Capturar ({count} janelas detectadas)."),
            Self::EsES => format!("Organiza tus ventanas y haz clic en Capturar ({count} ventanas detectadas)."),
            Self::DeDE => format!("Fenster anordnen und auf „Erfassen“ klicken ({count} Fenster erkannt)."),
            Self::FrFR => format!("Disposez vos fenêtres puis cliquez sur Capturer ({count} fenêtres détectées)."),
            Self::PlPL => format!("Ułóż okna, a następnie kliknij Przechwyć (wykryto okien: {count})."),
            Self::TrTR => format!("Pencerelerinizi düzenleyin ve Yakala'ya tıklayın ({count} pencere algılandı)."),
            Self::ViVN => format!("Sắp xếp cửa sổ xong rồi nhấn Chụp ngay (phát hiện {count} cửa sổ)."),
            Self::ItIT => format!("Disponi le finestre e fai clic su Cattura ({count} finestre rilevate)."),
            Self::IdID => format!("Atur jendela Anda, lalu klik Tangkap ({count} jendela terdeteksi)."),
            Self::ArSA => format!("رتّب نوافذك ثم انقر على التقاط (تم اكتشاف {count} نوافذ)."),
        }
    }

    /// Workspace launch progress status when offline monitors were collapsed onto live displays.
    pub fn ws_progress_collapsed(self, placed: usize, total: usize, collapsed_screens: usize) -> String {
        match self {
            Self::ZhCN => format!("{placed}/{total} · 折叠 {collapsed_screens} 屏"),
            Self::ZhTW => format!("{placed}/{total} · 折疊 {collapsed_screens} 螢幕"),
            Self::EnUS => format!("{placed}/{total} · {collapsed_screens} screen(s) folded"),
            Self::JaJP => format!("{placed}/{total} · {collapsed_screens} 画面を統合"),
            Self::KoKR => format!("{placed}/{total} · 화면 {collapsed_screens}개 통합"),
            Self::RuRU => format!("{placed}/{total} · сжато экранов: {collapsed_screens}"),
            Self::PtBR => format!("{placed}/{total} · {collapsed_screens} tela(s) reagrupada(s)"),
            Self::EsES => format!("{placed}/{total} · {collapsed_screens} pantalla(s) agrupada(s)"),
            Self::DeDE => format!("{placed}/{total} · {collapsed_screens} Monitor(e) angepasst"),
            Self::FrFR => format!("{placed}/{total} · {collapsed_screens} écran(s) regroupé(s)"),
            Self::PlPL => format!("{placed}/{total} · złożono ekranów: {collapsed_screens}"),
            Self::TrTR => format!("{placed}/{total} · {collapsed_screens} ekran birleştirildi"),
            Self::ViVN => format!("{placed}/{total} · gộp {collapsed_screens} màn hình"),
            Self::ItIT => format!("{placed}/{total} · {collapsed_screens} schermi adattati"),
            Self::IdID => format!("{placed}/{total} · {collapsed_screens} layar digabung"),
            Self::ArSA => format!("{placed}/{total} · دمج {collapsed_screens} شاشات"),
        }
    }

    /// Workspace launch progress status once finished.
    pub fn ws_progress_ready(self, placed: usize, total: usize) -> String {
        match self {
            Self::ZhCN => format!("已就绪 {placed}/{total}"),
            Self::ZhTW => format!("已就緒 {placed}/{total}"),
            Self::EnUS => format!("Ready {placed}/{total}"),
            Self::JaJP => format!("準備完了 {placed}/{total}"),
            Self::KoKR => format!("준비됨 {placed}/{total}"),
            Self::RuRU => format!("Готово {placed}/{total}"),
            Self::PtBR => format!("Pronto {placed}/{total}"),
            Self::EsES => format!("Listo {placed}/{total}"),
            Self::DeDE => format!("Bereit {placed}/{total}"),
            Self::FrFR => format!("Prêt {placed}/{total}"),
            Self::PlPL => format!("Gotowe {placed}/{total}"),
            Self::TrTR => format!("Hazır {placed}/{total}"),
            Self::ViVN => format!("Sẵn sàng {placed}/{total}"),
            Self::ItIT => format!("Pronto {placed}/{total}"),
            Self::IdID => format!("Siap {placed}/{total}"),
            Self::ArSA => format!("جاهز {placed}/{total}"),
        }
    }

    /// WorkspaceHub toast after copying path.
    pub fn wshub_toast_copied(self, title: &str) -> String {
        match self {
            Self::ZhCN => format!("已复制路径: {title}"),
            Self::ZhTW => format!("已複製路徑: {title}"),
            Self::EnUS => format!("Copied path: {title}"),
            Self::JaJP => format!("パスをコピーしました: {title}"),
            Self::KoKR => format!("경로 복사됨: {title}"),
            Self::RuRU => format!("Путь скопирован: {title}"),
            Self::PtBR => format!("Caminho copiado: {title}"),
            Self::EsES => format!("Ruta copiada: {title}"),
            Self::DeDE => format!("Pfad kopiert: {title}"),
            Self::FrFR => format!("Chemin copié : {title}"),
            Self::PlPL => format!("Skopiowano ścieżkę: {title}"),
            Self::TrTR => format!("Yol kopyalandı: {title}"),
            Self::ViVN => format!("Đã sao chép đường dẫn: {title}"),
            Self::ItIT => format!("Percorso copiato: {title}"),
            Self::IdID => format!("Jalur disalin: {title}"),
            Self::ArSA => format!("تم نسخ المسار: {title}"),
        }
    }

    /// WorkspaceHub toast after opening terminal in entry directory.
    pub fn wshub_toast_terminal(self, title: &str) -> String {
        match self {
            Self::ZhCN => format!("已在终端打开: {title}"),
            Self::ZhTW => format!("已在終端機開啟: {title}"),
            Self::EnUS => format!("Opened terminal: {title}"),
            Self::JaJP => format!("ターミナルで開きました: {title}"),
            Self::KoKR => format!("터미널 열림: {title}"),
            Self::RuRU => format!("Открыт терминал: {title}"),
            Self::PtBR => format!("Terminal aberto: {title}"),
            Self::EsES => format!("Terminal abierto: {title}"),
            Self::DeDE => format!("Terminal geöffnet: {title}"),
            Self::FrFR => format!("Terminal ouvert : {title}"),
            Self::PlPL => format!("Otwarto terminal: {title}"),
            Self::TrTR => format!("Terminal açıldı: {title}"),
            Self::ViVN => format!("Đã mở terminal: {title}"),
            Self::ItIT => format!("Terminale aperto: {title}"),
            Self::IdID => format!("Terminal dibuka: {title}"),
            Self::ArSA => format!("تم فتح الطرفية: {title}"),
        }
    }

    /// WorkspaceHub toast after launching a single item.
    pub fn wshub_toast_launched(self, title: &str) -> String {
        match self {
            Self::ZhCN => format!("已启动: {title}"),
            Self::ZhTW => format!("已啟動: {title}"),
            Self::EnUS => format!("Launched: {title}"),
            Self::JaJP => format!("起動しました: {title}"),
            Self::KoKR => format!("실행됨: {title}"),
            Self::RuRU => format!("Запущено: {title}"),
            Self::PtBR => format!("Iniciado: {title}"),
            Self::EsES => format!("Iniciado: {title}"),
            Self::DeDE => format!("Gestartet: {title}"),
            Self::FrFR => format!("Lancé : {title}"),
            Self::PlPL => format!("Uruchomiono: {title}"),
            Self::TrTR => format!("Başlatıldı: {title}"),
            Self::ViVN => format!("Đã khởi chạy: {title}"),
            Self::ItIT => format!("Avviato: {title}"),
            Self::IdID => format!("Dibuka: {title}"),
            Self::ArSA => format!("تم التشغيل: {title}"),
        }
    }

    /// WorkspaceHub file dialog jump banner.
    pub fn wshub_dialog_banner(self, proc_disp: &str) -> String {
        match self {
            Self::ZhCN => format!("跳转当前文件对话框 ({proc_disp}) · 点选任意文件夹或项目目录即可原地切换"),
            Self::ZhTW => format!("跳轉目前檔案對話方塊 ({proc_disp}) · 點選任意資料夾或專案目錄即可原地切換"),
            Self::EnUS => format!("Jump Active File Dialog ({proc_disp}) · Select any folder or project directory"),
            Self::JaJP => format!("ファイルダイアログを移動 ({proc_disp}) · フォルダーまたはプロジェクトを選択"),
            Self::KoKR => format!("파일 대화 상자 이동 ({proc_disp}) · 폴더나 프로젝트 디렉터리를 선택하세요"),
            Self::RuRU => format!("Переход в диалоге файла ({proc_disp}) · Выберите папку или каталог проекта"),
            Self::PtBR => format!("Ir no diálogo de arquivo ({proc_disp}) · Selecione uma pasta ou projeto"),
            Self::EsES => format!("Saltar en diálogo de archivo ({proc_disp}) · Selecciona una carpeta o proyecto"),
            Self::DeDE => format!("Dateidialog wechseln ({proc_disp}) · Ordner oder Projektverzeichnis auswählen"),
            Self::FrFR => format!("Boîte de dialogue active ({proc_disp}) · Choisissez un dossier ou projet"),
            Self::PlPL => format!("Przejdź w oknie pliku ({proc_disp}) · Wybierz folder lub katalog projektu"),
            Self::TrTR => format!("Dosya iletişim kutusuna git ({proc_disp}) · Bir klasör veya proje seçin"),
            Self::ViVN => format!("Chuyển hộp thoại tệp ({proc_disp}) · Chọn thư mục hoặc dự án bất kỳ"),
            Self::ItIT => format!("Vai nella finestra file ({proc_disp}) · Seleziona una cartella o progetto"),
            Self::IdID => format!("Lompat dialog berkas ({proc_disp}) · Pilih folder atau direktori proyek"),
            Self::ArSA => format!("الانتقال في مربع حوار الملفات ({proc_disp}) · اختر مجلداً أو مشروعاً"),
        }
    }

    /// Multi-monitor tray icon context menu item: restore single window.
    pub fn tray_restore_one(self, title: &str) -> String {
        match self {
            Self::ZhCN => format!("恢复: {title}"),
            Self::ZhTW => format!("還原: {title}"),
            Self::EnUS => format!("Restore: {title}"),
            Self::JaJP => format!("復元: {title}"),
            Self::KoKR => format!("복원: {title}"),
            Self::RuRU => format!("Восстановить: {title}"),
            Self::PtBR => format!("Restaurar: {title}"),
            Self::EsES => format!("Restaurar: {title}"),
            Self::DeDE => format!("Wiederherstellen: {title}"),
            Self::FrFR => format!("Restaurer : {title}"),
            Self::PlPL => format!("Przywróć: {title}"),
            Self::TrTR => format!("Geri yükle: {title}"),
            Self::ViVN => format!("Khôi phục: {title}"),
            Self::ItIT => format!("Ripristina: {title}"),
            Self::IdID => format!("Pulihkan: {title}"),
            Self::ArSA => format!("استعادة: {title}"),
        }
    }

    /// Multi-monitor tray icon context menu item: restore all tray-minimized windows.
    pub fn tray_restore_all(self, total: usize) -> String {
        match self {
            Self::ZhCN => format!("恢复全部 ({total})"),
            Self::ZhTW => format!("全部還原 ({total})"),
            Self::EnUS => format!("Restore All ({total})"),
            Self::JaJP => format!("すべて復元 ({total})"),
            Self::KoKR => format!("모두 복원 ({total})"),
            Self::RuRU => format!("Восстановить все ({total})"),
            Self::PtBR => format!("Restaurar tudo ({total})"),
            Self::EsES => format!("Restaurar todo ({total})"),
            Self::DeDE => format!("Alle wiederherstellen ({total})"),
            Self::FrFR => format!("Tout restaurer ({total})"),
            Self::PlPL => format!("Przywróć wszystkie ({total})"),
            Self::TrTR => format!("Tümünü geri yükle ({total})"),
            Self::ViVN => format!("Khôi phục tất cả ({total})"),
            Self::ItIT => format!("Ripristina tutto ({total})"),
            Self::IdID => format!("Pulihkan semua ({total})"),
            Self::ArSA => format!("استعادة الكل ({total})"),
        }
    }

    /// Fallback tooltip when a tray-minimized window has an empty title.
    pub fn tray_fallback_tip(self, proc_name: &str) -> String {
        match self {
            Self::ZhCN => format!("Tools3000 托盘 - {proc_name}"),
            Self::ZhTW => format!("Tools3000 系統匣 - {proc_name}"),
            Self::EnUS => format!("Tools3000 Tray - {proc_name}"),
            Self::JaJP => format!("Tools3000 トレイ - {proc_name}"),
            Self::KoKR => format!("Tools3000 트레이 - {proc_name}"),
            Self::RuRU => format!("Tools3000 Трей - {proc_name}"),
            Self::PtBR => format!("Tools3000 Bandeja - {proc_name}"),
            Self::EsES => format!("Tools3000 Bandeja - {proc_name}"),
            Self::DeDE => format!("Tools3000 Infobereich - {proc_name}"),
            Self::FrFR => format!("Tools3000 Barre - {proc_name}"),
            Self::PlPL => format!("Tools3000 Zasobnik - {proc_name}"),
            Self::TrTR => format!("Tools3000 Tepsi - {proc_name}"),
            Self::ViVN => format!("Tools3000 Khay - {proc_name}"),
            Self::ItIT => format!("Tools3000 Barra - {proc_name}"),
            Self::IdID => format!("Tools3000 Baki - {proc_name}"),
            Self::ArSA => format!("Tools3000 الدرج - {proc_name}"),
        }
    }
}

/// Complete enumeration of static user-facing UI keys in WindowKit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiKey {
    QsSearchPlaceholder,
    QsEmptyLabel,
    QsPreviewUnavailableHint,
    QsBadgeTray,
    QsBadgePin,
    QsBadgeMin,

    HubTitle,
    HubTemplates,
    HubCustom,
    HubNewLayout,
    HubSave,
    HubCancel,
    HubCreate,
    HubEdit,
    HubEditZones,
    HubDuplicate,
    HubDelete,
    HubZoneCount,
    HubZoneCountUnit,
    HubSpacing,
    HubPixels,
    HubHighlightDist,
    HubDefaultHoriz,
    HubDefaultVert,
    HubLayoutName,
    HubLayoutHotkey,
    HubHotkeyNone,
    HubGridLabel,
    HubGridDesc,
    HubCanvasLabel,
    HubCanvasDesc,
    HubNoCustom,
    HubCreateModalTitle,
    HubCustomLayoutPrefix,
    HubCopySuffix,

    TplNone,
    TplFocus,
    TplColumns,
    TplRows,
    TplGrid,
    TplPriorityGrid,

    EdDesktopWindow,
    EdCustomLayoutDefault,
    EdCustomSuffix,
    EdBtnGrid,
    EdBtnCanvas,
    EdBtnPreset,
    EdBtnAddZone,
    EdBtnCaptureWins,
    EdBtnSave,
    EdToastMaxGrid,
    EdToastCanvasMode,
    EdPreset2Col,
    EdPresetPriority,
    EdPreset2x2,
    EdPresetMainStack,
    EdToastNoWindows,
    EdToastMinOneZone,
    EdToastUndid,
    EdMarqueeDrag,
    EdHintGrid,
    EdHintCanvas,

    CapTitle,
    CapBtnCapture,

    WsHubTitle,
    WsHubPinnedBadge,
    WsHubSearchPlaceholder,
    WsHubLaunchAll,
    WsHubCapture,
    WsHubManage,
    WsHubOpenItem,
    WsHubJumpItem,
    WsHubTerminalTip,
    WsHubCopyTip,
    WsHubEmptyTitle,
    WsHubEmptyDesc,
    WsHubNoMatch,
    WsHubFooterHint,
    WsHubTabAll,
    WsHubKindFolder,
    WsHubKindProject,
    WsHubToastPinned,
    WsHubToastUnpinned,
    WsHubToastLaunching,
    WsHubCurrentApp,
}

impl UiKey {
    #[cfg(test)]
    pub const ALL: &'static [UiKey] = &[
        Self::QsSearchPlaceholder,
        Self::QsEmptyLabel,
        Self::QsPreviewUnavailableHint,
        Self::QsBadgeTray,
        Self::QsBadgePin,
        Self::QsBadgeMin,
        Self::HubTitle,
        Self::HubTemplates,
        Self::HubCustom,
        Self::HubNewLayout,
        Self::HubSave,
        Self::HubCancel,
        Self::HubCreate,
        Self::HubEdit,
        Self::HubEditZones,
        Self::HubDuplicate,
        Self::HubDelete,
        Self::HubZoneCount,
        Self::HubZoneCountUnit,
        Self::HubSpacing,
        Self::HubPixels,
        Self::HubHighlightDist,
        Self::HubDefaultHoriz,
        Self::HubDefaultVert,
        Self::HubLayoutName,
        Self::HubLayoutHotkey,
        Self::HubHotkeyNone,
        Self::HubGridLabel,
        Self::HubGridDesc,
        Self::HubCanvasLabel,
        Self::HubCanvasDesc,
        Self::HubNoCustom,
        Self::HubCreateModalTitle,
        Self::HubCustomLayoutPrefix,
        Self::HubCopySuffix,
        Self::TplNone,
        Self::TplFocus,
        Self::TplColumns,
        Self::TplRows,
        Self::TplGrid,
        Self::TplPriorityGrid,
        Self::EdDesktopWindow,
        Self::EdCustomLayoutDefault,
        Self::EdCustomSuffix,
        Self::EdBtnGrid,
        Self::EdBtnCanvas,
        Self::EdBtnPreset,
        Self::EdBtnAddZone,
        Self::EdBtnCaptureWins,
        Self::EdBtnSave,
        Self::EdToastMaxGrid,
        Self::EdToastCanvasMode,
        Self::EdPreset2Col,
        Self::EdPresetPriority,
        Self::EdPreset2x2,
        Self::EdPresetMainStack,
        Self::EdToastNoWindows,
        Self::EdToastMinOneZone,
        Self::EdToastUndid,
        Self::EdMarqueeDrag,
        Self::EdHintGrid,
        Self::EdHintCanvas,
        Self::CapTitle,
        Self::CapBtnCapture,
        Self::WsHubTitle,
        Self::WsHubPinnedBadge,
        Self::WsHubSearchPlaceholder,
        Self::WsHubLaunchAll,
        Self::WsHubCapture,
        Self::WsHubManage,
        Self::WsHubOpenItem,
        Self::WsHubJumpItem,
        Self::WsHubTerminalTip,
        Self::WsHubCopyTip,
        Self::WsHubEmptyTitle,
        Self::WsHubEmptyDesc,
        Self::WsHubNoMatch,
        Self::WsHubFooterHint,
        Self::WsHubTabAll,
        Self::WsHubKindFolder,
        Self::WsHubKindProject,
        Self::WsHubToastPinned,
        Self::WsHubToastUnpinned,
        Self::WsHubToastLaunching,
        Self::WsHubCurrentApp,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_han_script(s: &str) -> bool {
        s.chars().any(|c| {
            matches!(
                c as u32,
                0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2A6DF
            )
        })
    }

    fn contains_unicode_emoji(s: &str) -> bool {
        s.chars().any(|c| {
            let u = c as u32;
            matches!(
                u,
                0x1F000..=0x1FAFF
                    | 0x231A..=0x231B
                    | 0x23E9..=0x23FA
                    | 0x2600..=0x26FF
                    | 0x2700..=0x27BF
                    | 0x2B50
                    | 0x2B55
                    | 0xFE0F
                    | 0x200D
            )
        })
    }

    #[test]
    fn parses_all_16_bcp47_tags_aliases_and_auto_fallback() {
        let cases = [
            ("zh-CN", WindowKitLanguage::ZhCN),
            ("zh", WindowKitLanguage::ZhCN),
            ("zh_Hans", WindowKitLanguage::ZhCN),
            ("zh-Hans-CN", WindowKitLanguage::ZhCN),
            ("zh-SG", WindowKitLanguage::ZhCN),
            ("chs", WindowKitLanguage::ZhCN),
            ("zh-TW", WindowKitLanguage::ZhTW),
            ("zh-HK", WindowKitLanguage::ZhTW),
            ("zh-MO", WindowKitLanguage::ZhTW),
            ("zh_Hant_TW", WindowKitLanguage::ZhTW),
            ("zh-Hant-HK", WindowKitLanguage::ZhTW),
            ("cht", WindowKitLanguage::ZhTW),
            ("en-US", WindowKitLanguage::EnUS),
            ("en", WindowKitLanguage::EnUS),
            ("en-GB", WindowKitLanguage::EnUS),
            ("en-AU", WindowKitLanguage::EnUS),
            ("ja-JP", WindowKitLanguage::JaJP),
            ("ja", WindowKitLanguage::JaJP),
            ("ko-KR", WindowKitLanguage::KoKR),
            ("ko", WindowKitLanguage::KoKR),
            ("ru-RU", WindowKitLanguage::RuRU),
            ("ru", WindowKitLanguage::RuRU),
            ("pt-BR", WindowKitLanguage::PtBR),
            ("pt-PT", WindowKitLanguage::PtBR),
            ("pt", WindowKitLanguage::PtBR),
            ("es-ES", WindowKitLanguage::EsES),
            ("es-419", WindowKitLanguage::EsES),
            ("es-MX", WindowKitLanguage::EsES),
            ("de-DE", WindowKitLanguage::DeDE),
            ("de-AT", WindowKitLanguage::DeDE),
            ("de-CH", WindowKitLanguage::DeDE),
            ("fr-FR", WindowKitLanguage::FrFR),
            ("fr-CA", WindowKitLanguage::FrFR),
            ("fr-CH", WindowKitLanguage::FrFR),
            ("pl-PL", WindowKitLanguage::PlPL),
            ("pl", WindowKitLanguage::PlPL),
            ("tr-TR", WindowKitLanguage::TrTR),
            ("tr", WindowKitLanguage::TrTR),
            ("vi-VN", WindowKitLanguage::ViVN),
            ("vi", WindowKitLanguage::ViVN),
            ("it-IT", WindowKitLanguage::ItIT),
            ("it-CH", WindowKitLanguage::ItIT),
            ("id-ID", WindowKitLanguage::IdID),
            ("in-ID", WindowKitLanguage::IdID),
            ("in", WindowKitLanguage::IdID),
            ("ar-SA", WindowKitLanguage::ArSA),
            ("ar-EG", WindowKitLanguage::ArSA),
            ("ar-AE", WindowKitLanguage::ArSA),
        ];
        for (raw, expected) in cases {
            assert_eq!(
                WindowKitLanguage::from_tag(raw),
                expected,
                "failed parsing tag '{raw}'"
            );
            assert_eq!(
                WindowKitLanguage::from_explicit_tag(raw),
                expected,
                "failed explicit parsing tag '{raw}'"
            );
        }

        // Round-trip canonical tags
        for lang in WindowKitLanguage::ALL {
            assert_eq!(WindowKitLanguage::from_tag(lang.tag()), lang);
        }

        // auto / system / empty delegate to detect_system()
        let sys = WindowKitLanguage::detect_system();
        assert_eq!(WindowKitLanguage::from_tag("auto"), sys);
        assert_eq!(WindowKitLanguage::from_tag("SYSTEM"), sys);
        assert_eq!(WindowKitLanguage::from_tag("   "), sys);

        // resolve_with_fallback honors primary override, falls back to config when empty, never defaults to ZhCN
        assert_eq!(
            WindowKitLanguage::resolve_with_fallback("de-DE", "zh-CN"),
            WindowKitLanguage::DeDE
        );
        assert_eq!(
            WindowKitLanguage::resolve_with_fallback("", "ru-RU"),
            WindowKitLanguage::RuRU
        );
        assert_eq!(
            WindowKitLanguage::resolve_with_fallback("xx-ZZ", "zh-CN"),
            WindowKitLanguage::EnUS
        );
    }

    #[test]
    fn non_english_and_unknown_tags_never_resolve_to_chinese() {
        let non_zh = [
            "ru-RU", "ja-JP", "ko-KR", "pt-BR", "es-ES", "de-DE", "fr-FR", "pl-PL", "tr-TR",
            "vi-VN", "it-IT", "id-ID", "ar-SA", "xx-YY", "nl-NL", "uk-UA", "sv-SE", "cs-CZ",
        ];
        for raw in non_zh {
            let resolved = WindowKitLanguage::from_tag(raw);
            assert_ne!(
                resolved,
                WindowKitLanguage::ZhCN,
                "P0 regression: '{raw}' must NEVER resolve to ZhCN"
            );
            assert_ne!(
                resolved,
                WindowKitLanguage::ZhTW,
                "P0 regression: '{raw}' must NEVER resolve to ZhTW"
            );
        }
        assert_eq!(WindowKitLanguage::from_tag("xx-YY"), WindowKitLanguage::EnUS);
        assert_eq!(WindowKitLanguage::from_tag("nl-NL"), WindowKitLanguage::EnUS);
    }

    #[test]
    fn maps_all_16_win32_lang_ids_and_rtl_and_fonts_accurately() {
        let langid_cases: &[(u16, WindowKitLanguage)] = &[
            (0x0804, WindowKitLanguage::ZhCN), // zh-CN
            (0x1004, WindowKitLanguage::ZhCN), // zh-SG
            (0x0404, WindowKitLanguage::ZhTW), // zh-TW
            (0x0C04, WindowKitLanguage::ZhTW), // zh-HK
            (0x1404, WindowKitLanguage::ZhTW), // zh-MO
            (0x0409, WindowKitLanguage::EnUS), // en-US
            (0x0809, WindowKitLanguage::EnUS), // en-GB
            (0x0411, WindowKitLanguage::JaJP), // ja-JP
            (0x0412, WindowKitLanguage::KoKR), // ko-KR
            (0x0419, WindowKitLanguage::RuRU), // ru-RU
            (0x0416, WindowKitLanguage::PtBR), // pt-BR
            (0x0C0A, WindowKitLanguage::EsES), // es-ES
            (0x0407, WindowKitLanguage::DeDE), // de-DE
            (0x040C, WindowKitLanguage::FrFR), // fr-FR
            (0x0415, WindowKitLanguage::PlPL), // pl-PL
            (0x041F, WindowKitLanguage::TrTR), // tr-TR
            (0x042A, WindowKitLanguage::ViVN), // vi-VN
            (0x0410, WindowKitLanguage::ItIT), // it-IT
            (0x0421, WindowKitLanguage::IdID), // id-ID
            (0x0401, WindowKitLanguage::ArSA), // ar-SA
            (0x0413, WindowKitLanguage::EnUS), // nl-NL -> EnUS fallback
            (0x0422, WindowKitLanguage::EnUS), // uk-UA -> EnUS fallback
        ];
        for &(id, expected) in langid_cases {
            assert_eq!(
                WindowKitLanguage::from_windows_langid(id),
                expected,
                "LANGID 0x{id:04X} mapped unexpectedly"
            );
            assert_eq!(
                WindowKitLanguage::from_win32_lang_id(id),
                expected,
                "from_win32_lang_id alias mismatch for 0x{id:04X}"
            );
        }

        // Verify exact count of forbid_han_script locales == 13 (all except ZhCN, ZhTW, JaJP)
        let non_han_count = WindowKitLanguage::ALL
            .iter()
            .filter(|l| l.forbid_han_script())
            .count();
        assert_eq!(non_han_count, 13);

        // Only ArSA is RTL
        for lang in WindowKitLanguage::ALL {
            assert_eq!(lang.is_rtl(), lang == WindowKitLanguage::ArSA);
        }

        // Font family matrix matches languages.manifest.json
        assert_eq!(WindowKitLanguage::ZhCN.preferred_font_family(), "Microsoft YaHei UI");
        assert_eq!(WindowKitLanguage::ZhTW.preferred_font_family(), "Microsoft JhengHei UI");
        assert_eq!(WindowKitLanguage::JaJP.preferred_font_family(), "Yu Gothic UI");
        assert_eq!(WindowKitLanguage::KoKR.preferred_font_family(), "Malgun Gothic");
        for lang in [
            WindowKitLanguage::EnUS,
            WindowKitLanguage::RuRU,
            WindowKitLanguage::PtBR,
            WindowKitLanguage::EsES,
            WindowKitLanguage::DeDE,
            WindowKitLanguage::FrFR,
            WindowKitLanguage::PlPL,
            WindowKitLanguage::TrTR,
            WindowKitLanguage::ViVN,
            WindowKitLanguage::ItIT,
            WindowKitLanguage::IdID,
            WindowKitLanguage::ArSA,
        ] {
            assert_eq!(lang.preferred_font_family(), "Segoe UI");
        }
    }

    #[test]
    fn all_16_languages_have_complete_non_empty_zero_emoji_and_script_pure_translations() {
        for lang in WindowKitLanguage::ALL {
            for &key in UiKey::ALL {
                let val = lang.text(key);
                assert!(
                    !val.trim().is_empty(),
                    "empty translation for {:?}::{:?}",
                    lang,
                    key
                );
                assert!(
                    !contains_unicode_emoji(val),
                    "Unicode emoji forbidden in {:?}::{:?}: '{}'",
                    lang,
                    key,
                    val
                );
                if lang.forbid_han_script() {
                    assert!(
                        !contains_han_script(val),
                        "Han script forbidden in {:?}::{:?}: '{}'",
                        lang,
                        key,
                        val
                    );
                }
            }

            // Also verify every formatted message helper across all 16 languages
            let formatted_samples = [
                lang.snap_zones_banner("Demo", 3),
                lang.desktop_n(2),
                lang.edit_named_title("Demo"),
                lang.ed_zone_n(1),
                lang.ed_btn_undo(4),
                lang.ed_toast_merged(3),
                lang.ed_toast_applied_preset("Demo"),
                lang.ed_toast_captured(2),
                lang.ed_marquee_release(2),
                lang.ed_snap_tag("Code.exe"),
                lang.cap_hint(5),
                lang.ws_progress_collapsed(2, 4, 1),
                lang.ws_progress_ready(4, 4),
                lang.wshub_toast_copied("Demo"),
                lang.wshub_toast_terminal("Demo"),
                lang.wshub_toast_launched("Demo"),
                lang.wshub_dialog_banner("Notepad"),
                lang.tray_restore_one("Notepad"),
                lang.tray_restore_all(3),
                lang.tray_fallback_tip("notepad.exe"),
            ];
            for (idx, sample) in formatted_samples.iter().enumerate() {
                assert!(
                    !sample.trim().is_empty(),
                    "empty formatted sample #{idx} for {:?}",
                    lang
                );
                assert!(
                    !contains_unicode_emoji(sample),
                    "Unicode emoji forbidden in formatted sample #{idx} for {:?}: '{}'",
                    lang,
                    sample
                );
                if lang.forbid_han_script() {
                    assert!(
                        !contains_han_script(sample),
                        "Han script forbidden in formatted sample #{idx} for {:?}: '{}'",
                        lang,
                        sample
                    );
                }
            }

            // Verify brand tokens SnapZones and Tools3000 are preserved verbatim across all 16 languages
            assert!(
                lang.text(UiKey::HubTitle).contains("SnapZones"),
                "HubTitle for {:?} must keep brand token 'SnapZones'",
                lang
            );
            assert!(
                lang.tray_fallback_tip("app.exe").contains("Tools3000"),
                "tray_fallback_tip for {:?} must keep brand token 'Tools3000'",
                lang
            );
        }

        // Verify glossary.json canonical Workspaces translations across all 16 languages
        let expected_workspaces = [
            (WindowKitLanguage::ZhCN, "工作区快照"),
            (WindowKitLanguage::ZhTW, "工作區快照"),
            (WindowKitLanguage::EnUS, "Workspaces"),
            (WindowKitLanguage::JaJP, "ワークスペース"),
            (WindowKitLanguage::KoKR, "작업 공간"),
            (WindowKitLanguage::RuRU, "Рабочие пространства"),
            (WindowKitLanguage::PtBR, "Espaços de trabalho"),
            (WindowKitLanguage::EsES, "Espacios de trabajo"),
            (WindowKitLanguage::DeDE, "Arbeitsbereiche"),
            (WindowKitLanguage::FrFR, "Espaces de travail"),
            (WindowKitLanguage::PlPL, "Obszary robocze"),
            (WindowKitLanguage::TrTR, "Çalışma Alanları"),
            (WindowKitLanguage::ViVN, "Không gian làm việc"),
            (WindowKitLanguage::ItIT, "Aree di lavoro"),
            (WindowKitLanguage::IdID, "Ruang Kerja"),
            (WindowKitLanguage::ArSA, "مساحات العمل"),
        ];
        for (lang, expected) in expected_workspaces {
            assert_eq!(lang.text(UiKey::WsHubTitle), expected);
        }

        // Verify non-English languages are genuinely localized (not stuck on English/Chinese)
        assert_ne!(
            WindowKitLanguage::RuRU.text(UiKey::HubSave),
            WindowKitLanguage::EnUS.text(UiKey::HubSave)
        );
        assert_ne!(
            WindowKitLanguage::DeDE.text(UiKey::HubCancel),
            WindowKitLanguage::EnUS.text(UiKey::HubCancel)
        );
        assert_ne!(
            WindowKitLanguage::ArSA.text(UiKey::WsHubTitle),
            WindowKitLanguage::EnUS.text(UiKey::WsHubTitle)
        );
        assert_ne!(
            WindowKitLanguage::ZhTW.text(UiKey::HubSave),
            WindowKitLanguage::ZhCN.text(UiKey::HubSave)
        );
    }
}

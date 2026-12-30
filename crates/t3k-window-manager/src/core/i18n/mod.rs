mod text_table;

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
#[cfg(feature = "windows-pal")]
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
    #[cfg(test)]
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
        #[cfg(feature = "windows-pal")]
        {
            let lang_id = unsafe { GetUserDefaultUILanguage() };
            Self::from_windows_langid(lang_id)
        }
        #[cfg(not(feature = "windows-pal"))]
        {
            Self::EnUS
        }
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
    #[cfg(test)]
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
    #[cfg(test)]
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
mod tests;

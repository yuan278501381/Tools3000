// ─────────────────────────────────────────────────────────────────────────────
// tools3000_design_tokens — 跨 UI 引擎单一事实源设计令牌 (SSOT)
//
// 零引擎依赖：Slint / GPUI / 原生 Win32-Direct2D 统一读取同一套色板、强调色、
// 字体字重底线 (>=12px / >=500)、16 语种归一化与系统减弱动效策略。
// ─────────────────────────────────────────────────────────────────────────────

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SystemParametersInfoW, SM_REMOTESESSION, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// 引擎无关的 8-bit RGBA 色彩原语
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a: 255,
        }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub const fn to_u32_rgb(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub const fn to_u32_rgba(self) -> u32 {
        ((self.r as u32) << 24)
            | ((self.g as u32) << 16)
            | ((self.b as u32) << 8)
            | (self.a as u32)
    }

    /// 供 Win32 COLORREF (0x00BBGGRR) 直接使用
    pub const fn to_win32_bgr(self) -> u32 {
        ((self.b as u32) << 16) | ((self.g as u32) << 8) | (self.r as u32)
    }

    pub fn to_f32_rgba(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }
}

/// 排版红线常量（与全局工程规范 100% 对齐）
pub mod typography {
    pub const MIN_FONT_SIZE_PX: f32 = 12.0;
    pub const BODY_FONT_SIZE_PX: f32 = 13.5;
    pub const TITLE_FONT_SIZE_PX: f32 = 18.0;
    pub const PAGE_HEADER_FONT_SIZE_PX: f32 = 22.0;

    /// 字重底线严格 >= 500，杜绝 ClearType 次像素发虚
    pub const MIN_FONT_WEIGHT: u16 = 500;
    pub const BODY_FONT_WEIGHT: u16 = 500;
    pub const HEADING_FONT_WEIGHT: u16 = 600;
    pub const BOLD_FONT_WEIGHT: u16 = 700;

    pub const PRIMARY_SANS_FAMILY: &str = "Noto Sans SC";
    pub const FALLBACK_SANS_FAMILIES: &[&str] = &[
        "Source Han Sans SC",
        "Segoe UI Variable Text",
        "Microsoft YaHei UI",
        "Segoe UI",
    ];
    pub const PRIMARY_MONO_FAMILY: &str = "Cascadia Code";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccentPalette {
    pub id: &'static str,
    pub primary: Rgba8,
    pub hover: Rgba8,
    pub soft_bg: Rgba8,
    pub soft_border: Rgba8,
    pub on_primary: Rgba8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub dark: bool,
    pub window_bg: Rgba8,
    pub sidebar_bg: Rgba8,
    pub surface_bg: Rgba8,
    pub surface_elevated: Rgba8,
    pub surface_hover: Rgba8,
    pub input_bg: Rgba8,
    pub border_subtle: Rgba8,
    pub border_strong: Rgba8,
    pub text_primary: Rgba8,
    pub text_secondary: Rgba8,
    pub text_muted: Rgba8,
    pub danger: Rgba8,
    pub success: Rgba8,
    pub warning: Rgba8,
    pub accent: AccentPalette,
}

pub const ACCENT_PRESET_IDS: &[&str] = &["blue", "cyan", "violet", "emerald", "amber", "rose"];

/// 解析 6 档全局主题强调色（深海蓝 / 冰川青 / 极光紫 / 翡翠绿 / 琥珀橙 / 绯红玫）
pub fn resolve_accent_palette(accent_id: &str, dark: bool) -> AccentPalette {
    let (id, r, g, b, hr, hg, hb) = match accent_id.trim().to_ascii_lowercase().as_str() {
        "cyan" => ("cyan", 0x06, 0xB6, 0xD4, 0x08, 0x91, 0xB2),
        "amber" => ("amber", 0xF5, 0x9E, 0x0B, 0xD9, 0x77, 0x06),
        "mint" | "emerald" | "green" => ("emerald", 0x10, 0xB9, 0x81, 0x05, 0x96, 0x69),
        "coral" | "rose" | "red" => ("rose", 0xF4, 0x3F, 0x5E, 0xE1, 0x1D, 0x48),
        "violet" | "purple" => ("violet", 0x8B, 0x5C, 0xF6, 0x7C, 0x3A, 0xED),
        _ => ("blue", 0x25, 0x63, 0xEB, 0x1D, 0x4E, 0xD8),
    };
    let lum = 0.2126 * (r as f32 / 255.0)
        + 0.7152 * (g as f32 / 255.0)
        + 0.0722 * (b as f32 / 255.0);
    let on_primary = if lum > 0.68 {
        Rgba8::rgb(15, 23, 42)
    } else {
        Rgba8::rgb(255, 255, 255)
    };
    AccentPalette {
        id,
        primary: Rgba8::rgb(r, g, b),
        hover: Rgba8::rgb(hr, hg, hb),
        soft_bg: Rgba8::rgba(r, g, b, if dark { 42 } else { 24 }),
        soft_border: Rgba8::rgba(r, g, b, if dark { 112 } else { 86 }),
        on_primary,
    }
}

/// 解析 Obsidian Atelier (深色) / Studio Alabaster (浅色) 高定语义主题令牌
pub fn resolve_theme_palette(dark: bool, accent_id: &str) -> ThemePalette {
    let accent = resolve_accent_palette(accent_id, dark);
    if dark {
        ThemePalette {
            dark: true,
            window_bg: Rgba8::from_hex(0x0D1017),
            sidebar_bg: Rgba8::from_hex(0x111520),
            surface_bg: Rgba8::from_hex(0x161B26),
            surface_elevated: Rgba8::from_hex(0x1C2230),
            surface_hover: Rgba8::from_hex(0x22293A),
            input_bg: Rgba8::from_hex(0x0F131C),
            border_subtle: Rgba8::from_hex(0x252C3B),
            border_strong: Rgba8::from_hex(0x343E52),
            text_primary: Rgba8::from_hex(0xF1F5F9),
            text_secondary: Rgba8::from_hex(0x94A3B8),
            text_muted: Rgba8::from_hex(0x64748B),
            danger: Rgba8::from_hex(0xEF4444),
            success: Rgba8::from_hex(0x10B981),
            warning: Rgba8::from_hex(0xF59E0B),
            accent,
        }
    } else {
        ThemePalette {
            dark: false,
            window_bg: Rgba8::from_hex(0xF6F7FA),
            sidebar_bg: Rgba8::from_hex(0xEFF1F6),
            surface_bg: Rgba8::from_hex(0xFFFFFF),
            surface_elevated: Rgba8::from_hex(0xFAFBFD),
            surface_hover: Rgba8::from_hex(0xEEF2F8),
            input_bg: Rgba8::from_hex(0xFFFFFF),
            border_subtle: Rgba8::from_hex(0xE2E6EF),
            border_strong: Rgba8::from_hex(0xCBD3E1),
            text_primary: Rgba8::from_hex(0x0F172A),
            text_secondary: Rgba8::from_hex(0x475569),
            text_muted: Rgba8::from_hex(0x64748B),
            danger: Rgba8::from_hex(0xDC2626),
            success: Rgba8::from_hex(0x059669),
            warning: Rgba8::from_hex(0xD97706),
            accent,
        }
    }
}

/// 通过 Windows 原生 `GetUserDefaultUILanguage()` 精确映射当前系统显示语言到 16 官方语种代码。
#[cfg(windows)]
pub fn detect_windows_ui_locale() -> &'static str {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    map_windows_langid_to_locale(lang_id)
}

#[cfg(not(windows))]
pub fn detect_windows_ui_locale() -> &'static str {
    "en"
}

/// 将 Win32 LANGID 映射为 16 官方语种单一事实源代码（与 C++ UiI18n::detectSystemLanguage 100% 一致）
pub fn map_windows_langid_to_locale(lang_id: u16) -> &'static str {
    let primary = lang_id & 0x03FF;
    let sub = (lang_id >> 10) & 0x003F;
    match primary {
        0x04 => match sub {
            // 繁体中文 (台湾 / 香港 / 澳门)
            0x01 | 0x03 | 0x05 => "zh-TW",
            _ => "zh",
        },
        0x11 => "ja",
        0x12 => "ko",
        0x19 => "ru",
        0x16 => "pt-BR",
        0x0A => "es",
        0x07 => "de",
        0x0C => "fr",
        0x15 => "pl",
        0x1F => "tr",
        0x2A => "vi",
        0x10 => "it",
        0x21 => "id",
        0x01 => "ar",
        _ => "en",
    }
}

/// 16 语种规范化 (与顶层 i18n/locales/*.json 严格一一对应；支持 "auto"/"system"/"" 自动跟随 OS 语言)
pub fn normalize_locale_code(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase().replace('_', "-");
    if lower.is_empty() || lower == "auto" || lower == "system" {
        return detect_windows_ui_locale();
    }
    if lower.starts_with("zh-tw")
        || lower.starts_with("zh-hk")
        || lower.starts_with("zh-mo")
        || lower.starts_with("zh-hant")
    {
        return "zh-TW";
    }
    if lower.starts_with("zh") {
        return "zh";
    }
    if lower.starts_with("ja") {
        return "ja";
    }
    if lower.starts_with("ko") {
        return "ko";
    }
    if lower.starts_with("ru") {
        return "ru";
    }
    if lower.starts_with("pt") {
        return "pt-BR";
    }
    if lower.starts_with("es") {
        return "es";
    }
    if lower.starts_with("de") {
        return "de";
    }
    if lower.starts_with("fr") {
        return "fr";
    }
    if lower.starts_with("pl") {
        return "pl";
    }
    if lower.starts_with("tr") {
        return "tr";
    }
    if lower.starts_with("vi") {
        return "vi";
    }
    if lower.starts_with("it") {
        return "it";
    }
    if lower.starts_with("id") {
        return "id";
    }
    if lower.starts_with("ar") {
        return "ar";
    }
    "en"
}

/// 结合后端回传的 `resolvedLanguage` 精确解析最终生效语种代码（兼容 `"custom:<id>"` 扩展语言包）
pub fn resolve_locale_with_hint(configured: &str, resolved_hint: Option<&str>) -> &'static str {
    let trimmed = configured.trim();
    if trimmed.to_ascii_lowercase().starts_with("custom:") {
        if let Some(hint) = resolved_hint.map(str::trim).filter(|s| !s.is_empty()) {
            return normalize_locale_code(hint);
        }
        return "en";
    }
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.eq_ignore_ascii_case("system")
    {
        if let Some(hint) = resolved_hint.map(str::trim).filter(|s| !s.is_empty()) {
            return normalize_locale_code(hint);
        }
        return detect_windows_ui_locale();
    }
    normalize_locale_code(trimmed)
}

pub fn is_rtl_locale(code: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    lower == "ar" || lower.starts_with("ar-") || lower.starts_with("he") || lower.starts_with("fa")
}

/// 按 16 语种返回最匹配文字塑形与 ClearType 清晰度的首选 Windows 字族候选序列
pub fn preferred_font_stack_for_locale(code: &str) -> &'static [&'static str] {
    match normalize_locale_code(code) {
        "zh" => &[
            "Noto Sans SC",
            "Source Han Sans SC",
            "HarmonyOS Sans SC",
            "Microsoft YaHei UI",
            "Segoe UI Variable Text",
            "Segoe UI",
        ],
        "zh-TW" => &[
            "Noto Sans TC",
            "Noto Sans SC",
            "Microsoft JhengHei UI",
            "Source Han Sans SC",
            "Microsoft YaHei UI",
            "Segoe UI",
        ],
        "ja" => &[
            "Yu Gothic UI",
            "Meiryo UI",
            "Noto Sans JP",
            "Noto Sans SC",
            "Segoe UI Variable Text",
            "Segoe UI",
        ],
        "ko" => &[
            "Malgun Gothic",
            "Noto Sans KR",
            "Noto Sans SC",
            "Segoe UI Variable Text",
            "Segoe UI",
        ],
        "ar" => &[
            "Segoe UI",
            "Tahoma",
            "Segoe UI Variable Text",
            "Arial",
        ],
        _ => &[
            "Segoe UI Variable Text",
            "Segoe UI",
            "Noto Sans SC",
            "Microsoft YaHei UI",
        ],
    }
}

/// 阿语/越南语等含上下附加音标的文字适当放宽行高系数，彻底避免紧凑行中连写/音标截顶或重叠
pub fn locale_line_height_multiplier(code: &str) -> f32 {
    match normalize_locale_code(code) {
        "ar" => 1.15,
        "vi" => 1.06,
        _ => 1.0,
    }
}

/// 定位随安装目录/仓库内置的思源黑体 500 单文件字体（供 GPUI / Slint 共用）
pub fn find_bundled_noto_sans_sc_font() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut cur = exe.parent()?.to_path_buf();
    let rels = [
        "resources/fonts/noto-sans-sc-500.woff2",
        "resources/fonts/NotoSansSC-Medium.ttf",
        "resources/fonts/NotoSansSC-Medium.otf",
        "resources/fonts/NotoSansSC-Medium.woff2",
        "fonts/noto-sans-sc-500.woff2",
        "fonts/NotoSansSC-Medium.ttf",
        "fonts/NotoSansSC-Medium.woff2",
    ];
    for _ in 0..6 {
        for r in &rels {
            let cand = cur.join(r);
            if cand.is_file() {
                return Some(cand);
            }
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionTokens {
    pub reduced_motion: bool,
    pub fast_ms: u32,
    pub normal_ms: u32,
    pub smooth_ms: u32,
}

impl MotionTokens {
    pub const fn standard() -> Self {
        Self {
            reduced_motion: false,
            fast_ms: 110,
            normal_ms: 160,
            smooth_ms: 210,
        }
    }

    pub const fn reduced() -> Self {
        Self {
            reduced_motion: true,
            fast_ms: 0,
            normal_ms: 0,
            smooth_ms: 0,
        }
    }

    pub const fn from_flags(system_animations_enabled: bool, is_remote_session: bool) -> Self {
        if !system_animations_enabled || is_remote_session {
            Self::reduced()
        } else {
            Self::standard()
        }
    }
}

pub fn resolve_system_motion_tokens() -> MotionTokens {
    let mut anim_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut anim_enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    let system_enabled = if ok { anim_enabled != 0 } else { true };
    let is_rdp = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    MotionTokens::from_flags(system_enabled, is_rdp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_and_rtl_normalization_match_16_locales() {
        assert_eq!(normalize_locale_code("zh_CN"), "zh");
        assert_eq!(normalize_locale_code("zh-Hant-TW"), "zh-TW");
        assert_eq!(normalize_locale_code("pt_BR"), "pt-BR");
        assert_eq!(normalize_locale_code("ar-SA"), "ar");
        assert!(is_rtl_locale("ar"));
        assert!(!is_rtl_locale("zh"));
    }

    #[test]
    fn theme_palette_respects_dark_light_and_accent() {
        let light = resolve_theme_palette(false, "violet");
        let dark = resolve_theme_palette(true, "violet");
        assert!(!light.dark);
        assert!(dark.dark);
        assert_eq!(light.accent.id, "violet");
        assert_ne!(light.window_bg, dark.window_bg);
        assert_eq!(typography::MIN_FONT_WEIGHT, 500);
        assert!(typography::MIN_FONT_SIZE_PX >= 12.0);
    }

    #[test]
    fn motion_tokens_zero_out_under_rdp_or_reduced_motion() {
        assert_eq!(MotionTokens::from_flags(false, false).fast_ms, 0);
        assert_eq!(MotionTokens::from_flags(true, true).normal_ms, 0);
        assert_eq!(MotionTokens::from_flags(true, false).fast_ms, 110);
    }
}

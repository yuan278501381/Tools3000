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

pub mod responsive;
pub use responsive::{
    resolve_split_pane_layout, ContainerMetrics, ContainerSizeClass, SplitPaneLayout,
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

/// 全栈统一高分屏 UI 缩放策略（SSOT，与 C++ `core/utils/DpiUtils.h` 字节级等价）：
/// - 驱动 GPUI 全 8 窗、Slint 剪贴板、WindowKit 浮层与 C++ Direct2D 工具栏统一联动；
/// - `"auto"` 针对 2.5K/3K/4K 高分屏自动施加 1.08x~1.12x 舒适增益，1080p 保持 1.00x；
/// - 显式百分比 `"90"`..`"150"`（通用兼容 85..150）实时生效并强制保持字号 >= 12px 底线。
pub mod ui_scale {
    pub const DEFAULT_PREF: &str = "auto";
    pub const MIN_USER_SCALE: f32 = 0.85;
    pub const MAX_USER_SCALE: f32 = 1.50;
    pub const DEFAULT_USER_SCALE: f32 = 1.0;

    pub const AUTO_HIDPI_MIN_LONG_EDGE_PX: i32 = 2500;
    pub const AUTO_HIDPI_MIN_SHORT_EDGE_PX: i32 = 1400;
    pub const AUTO_HIDPI_MIN_DPI_SCALE: f32 = 1.49; // 150%+
    pub const AUTO_HIDPI_MAX_DPI_SCALE: f32 = 1.99; // < 200%（4K@200% 逻辑宽 1920，严防 224% 过度放大）
    pub const AUTO_HIDPI_LAPTOP_FACTOR: f32 = 1.08;

    pub const AUTO_LOGICAL_4K_RAW_LONG_DIP: f32 = 3400.0;
    pub const AUTO_LOGICAL_4K_RAW_SHORT_DIP: f32 = 1800.0;
    pub const AUTO_LOGICAL_4K_RAW_FACTOR: f32 = 1.18;

    pub const AUTO_LOGICAL_HIGH_LONG_DIP: f32 = 2400.0;
    pub const AUTO_LOGICAL_HIGH_SHORT_DIP: f32 = 1350.0;
    pub const AUTO_LOGICAL_HIGH_FACTOR: f32 = 1.12;

    pub const AUTO_LOGICAL_MID_LONG_DIP: f32 = 2000.0;
    pub const AUTO_LOGICAL_MID_SHORT_DIP: f32 = 1120.0;
    pub const AUTO_LOGICAL_MID_FACTOR: f32 = 1.08;

    pub const MIN_SYSTEM_TEXT_SCALE_PCT: u32 = 100;
    pub const MAX_SYSTEM_TEXT_SCALE_PCT: u32 = 225;
    pub const MAX_AUTO_TEXT_SCALE_BOOST: f32 = 1.30;

    /// 预设档位（供快捷键阶梯步进 `Ctrl+=` / `Ctrl+-` 与设置页下拉框共用）
    pub const STEP_PRESETS_PCT: &[i32] = &[90, 100, 110, 115, 125, 135, 150];

    #[inline]
    pub fn clamp_user_scale(scale: f32) -> f32 {
        if !scale.is_finite() {
            return DEFAULT_USER_SCALE;
        }
        scale.clamp(MIN_USER_SCALE, MAX_USER_SCALE)
    }

    /// 只读查询 Windows 系统辅助功能「文本大小 (TextScaleFactor)」百分比（100..=225，默认 100）
    pub fn query_system_text_scale_percent() -> u32 {
        #[cfg(windows)]
        {
            const HKEY_CURRENT_USER_RAW: isize = -2147483647_isize; // 0x80000001
            const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
            #[link(name = "advapi32")]
            unsafe extern "system" {
                fn RegGetValueW(
                    hkey: isize,
                    sub_key: *const u16,
                    value: *const u16,
                    flags: u32,
                    pdw_type: *mut u32,
                    pv_data: *mut core::ffi::c_void,
                    pcb_data: *mut u32,
                ) -> i32;
            }
            let sub_key: Vec<u16> = "Software\\Microsoft\\Accessibility\0"
                .encode_utf16()
                .collect();
            let val_name: Vec<u16> = "TextScaleFactor\0".encode_utf16().collect();
            let mut val: u32 = MIN_SYSTEM_TEXT_SCALE_PCT;
            let mut cb: u32 = core::mem::size_of::<u32>() as u32;
            let st = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER_RAW,
                    sub_key.as_ptr(),
                    val_name.as_ptr(),
                    RRF_RT_REG_DWORD,
                    core::ptr::null_mut(),
                    (&mut val as *mut u32).cast(),
                    &mut cb,
                )
            };
            if st == 0 && (MIN_SYSTEM_TEXT_SCALE_PCT..=MAX_SYSTEM_TEXT_SCALE_PCT).contains(&val) {
                return val;
            }
        }
        MIN_SYSTEM_TEXT_SCALE_PCT
    }

    /// 世界级高分屏 + Windows 缩放 + 系统文本大小自适应策略（与 C++ `DpiUtils.h` 字节级等价）
    #[inline]
    pub fn auto_scale_for_monitor_with_text_scale(
        phys_w: i32,
        phys_h: i32,
        dpi_scale: f32,
        system_text_scale_pct: u32,
    ) -> f32 {
        let safe_dpi = if dpi_scale.is_finite() {
            dpi_scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let long_edge = phys_w.max(phys_h);
        let short_edge = phys_w.min(phys_h);
        let logical_long = long_edge as f32 / safe_dpi;
        let logical_short = short_edge as f32 / safe_dpi;

        let display_scale =
            if logical_long >= AUTO_LOGICAL_4K_RAW_LONG_DIP
                && logical_short >= AUTO_LOGICAL_4K_RAW_SHORT_DIP
            {
                AUTO_LOGICAL_4K_RAW_FACTOR
            } else if logical_long >= AUTO_LOGICAL_HIGH_LONG_DIP
                && logical_short >= AUTO_LOGICAL_HIGH_SHORT_DIP
            {
                AUTO_LOGICAL_HIGH_FACTOR
            } else if logical_long >= AUTO_LOGICAL_MID_LONG_DIP
                && logical_short >= AUTO_LOGICAL_MID_SHORT_DIP
            {
                AUTO_LOGICAL_MID_FACTOR
            } else if long_edge >= AUTO_HIDPI_MIN_LONG_EDGE_PX
                && short_edge >= AUTO_HIDPI_MIN_SHORT_EDGE_PX
                && (AUTO_HIDPI_MIN_DPI_SCALE..AUTO_HIDPI_MAX_DPI_SCALE).contains(&safe_dpi)
            {
                AUTO_HIDPI_LAPTOP_FACTOR
            } else {
                DEFAULT_USER_SCALE
            };

        let safe_text_pct =
            system_text_scale_pct.clamp(MIN_SYSTEM_TEXT_SCALE_PCT, MAX_SYSTEM_TEXT_SCALE_PCT);
        let text_boost =
            (safe_text_pct as f32 / 100.0).clamp(DEFAULT_USER_SCALE, MAX_AUTO_TEXT_SCALE_BOOST);
        clamp_user_scale(display_scale.max(text_boost))
    }

    #[inline]
    pub fn auto_scale_for_monitor(phys_w: i32, phys_h: i32, dpi_scale: f32) -> f32 {
        auto_scale_for_monitor_with_text_scale(
            phys_w,
            phys_h,
            dpi_scale,
            MIN_SYSTEM_TEXT_SCALE_PCT,
        )
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct InvalidUiScalePrefError;

    /// 解析 `/general/uiScale` 配置项：`None` 表示 `"auto"`，`Some(factor)` 表示用户固定倍率
    pub fn parse_ui_scale_pref(raw: &str) -> Result<Option<f32>, InvalidUiScalePrefError> {
        let trimmed = raw.trim().trim_end_matches('%').trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("auto")
            || trimmed.eq_ignore_ascii_case("system")
            || trimmed.eq_ignore_ascii_case("default")
        {
            return Ok(None);
        }
        let val: f32 = trimmed.parse().map_err(|_| InvalidUiScalePrefError)?;
        if !val.is_finite() || val <= 0.0 {
            return Err(InvalidUiScalePrefError);
        }
        let ratio = if val > 3.0 { val / 100.0 } else { val };
        if ratio < MIN_USER_SCALE - 0.001 || ratio > MAX_USER_SCALE + 0.001 {
            return Err(InvalidUiScalePrefError);
        }
        Ok(Some(clamp_user_scale(ratio)))
    }

    pub fn normalize_ui_scale_pref(raw: &str) -> String {
        match parse_ui_scale_pref(raw) {
            Ok(Some(factor)) => {
                let pct = (factor * 100.0).round().clamp(85.0, 150.0) as i32;
                pct.to_string()
            }
            _ => DEFAULT_PREF.to_string(),
        }
    }

    #[inline]
    pub fn resolve_user_scale_with_text_scale(
        pref: &str,
        phys_w: i32,
        phys_h: i32,
        dpi_scale: f32,
        system_text_scale_pct: u32,
    ) -> f32 {
        match parse_ui_scale_pref(pref) {
            Ok(Some(fixed)) => fixed,
            _ => auto_scale_for_monitor_with_text_scale(
                phys_w,
                phys_h,
                dpi_scale,
                system_text_scale_pct,
            ),
        }
    }

    #[inline]
    pub fn resolve_user_scale(pref: &str, phys_w: i32, phys_h: i32, dpi_scale: f32) -> f32 {
        resolve_user_scale_with_text_scale(
            pref,
            phys_w,
            phys_h,
            dpi_scale,
            MIN_SYSTEM_TEXT_SCALE_PCT,
        )
    }

    /// 步进切换下一档位（`delta > 0` 放大，`delta < 0` 缩小）
    pub fn step_ui_scale_pref(current_resolved: f32, delta: i32) -> String {
        let cur_pct = (current_resolved * 100.0).round() as i32;
        if delta > 0 {
            for &p in STEP_PRESETS_PCT {
                if p > cur_pct + 2 {
                    return p.to_string();
                }
            }
            STEP_PRESETS_PCT[STEP_PRESETS_PCT.len() - 1].to_string()
        } else if delta < 0 {
            for &p in STEP_PRESETS_PCT.iter().rev() {
                if p < cur_pct - 2 {
                    return p.to_string();
                }
            }
            STEP_PRESETS_PCT[0].to_string()
        } else {
            DEFAULT_PREF.to_string()
        }
    }

    /// 整数像素对齐缩放（保障 DirectWrite 字形锐利且不产生小数像素 Atlas 碎片）
    #[inline]
    pub fn scale_font_px(base_px: f32, factor: f32) -> f32 {
        (base_px * clamp_user_scale(factor))
            .round()
            .max(super::typography::MIN_FONT_SIZE_PX)
    }

    #[inline]
    pub fn scale_dim_px(base_px: f32, factor: f32) -> f32 {
        (base_px * clamp_user_scale(factor)).round().max(1.0)
    }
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

pub const ACCENT_PRESET_IDS: &[&str] = t3k_color::ACCENT_PRESET_IDS;

/// 解析 6 档全局主题强调色（深海蓝 / 极光青 / 曜石金 / 薄荷绿 / 暮霞珊瑚 / 魅紫）。
///
/// 以 `t3k-color` 为唯一事实源：浅色态采用 600 精工主色，深色态采用 500 通透色阶，
/// 并向后兼容 `"emerald" -> "mint"`、`"rose" -> "coral"` 别名归一化。
pub fn resolve_accent_palette(accent_id: &str, dark: bool) -> AccentPalette {
    let spec = t3k_color::find_accent_spec(accent_id);
    let (primary_hex, hover_hex) = if dark {
        (spec.dark_hex, spec.dark_hover_hex)
    } else {
        (spec.hex, spec.hover_hex)
    };
    let primary = Rgba8::from_hex(primary_hex);
    let hover = Rgba8::from_hex(hover_hex);
    let lum = 0.2126 * (primary.r as f32 / 255.0)
        + 0.7152 * (primary.g as f32 / 255.0)
        + 0.0722 * (primary.b as f32 / 255.0);
    let on_primary = if lum > 0.68 {
        Rgba8::rgb(15, 23, 42)
    } else {
        Rgba8::rgb(255, 255, 255)
    };
    AccentPalette {
        id: spec.id,
        primary,
        hover,
        soft_bg: primary.with_alpha(if dark { 42 } else { 24 }),
        soft_border: primary.with_alpha(if dark { 112 } else { 86 }),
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

/// 通过 `t3k_i18n` 探测当前系统显示语言并返回 16 官方语种代码（与 `i18n/locales/*.json` 一一对应）。
#[inline]
pub fn detect_windows_ui_locale() -> &'static str {
    t3k_i18n::detect_system_ui_language().bundle_code()
}

/// 将 Win32 LANGID 映射为 16 官方语种单一事实源代码（收口至 `t3k_i18n::UiLanguage`）。
#[inline]
pub fn map_windows_langid_to_locale(lang_id: u16) -> &'static str {
    t3k_i18n::UiLanguage::from_windows_langid(lang_id).bundle_code()
}

/// 16 语种规范化 (收口至 `t3k_i18n::normalize_bundle_code`；支持 "auto"/"system"/"" 自动跟随 OS 语言)
#[inline]
pub fn normalize_locale_code(raw: &str) -> &'static str {
    t3k_i18n::normalize_bundle_code(raw)
}

/// 结合后端回传的 `resolvedLanguage` 精确解析最终生效语种代码（兼容 `"custom:<id>"` 扩展语言包）
pub fn resolve_locale_with_hint(configured: &str, resolved_hint: Option<&str>) -> &'static str {
    let trimmed = configured.trim();
    if t3k_i18n::is_custom_language_setting(trimmed) {
        if let Some(hint) = resolved_hint.map(str::trim).filter(|s| !s.is_empty()) {
            return normalize_locale_code(hint);
        }
        return "en";
    }
    if t3k_i18n::is_follow_system_setting(trimmed) {
        if let Some(hint) = resolved_hint.map(str::trim).filter(|s| !s.is_empty()) {
            return normalize_locale_code(hint);
        }
        return detect_windows_ui_locale();
    }
    normalize_locale_code(trimmed)
}

#[inline]
pub fn is_rtl_locale(code: &str) -> bool {
    t3k_i18n::is_rtl_language_tag(code)
}

/// 96 DPI 经典低分屏判定上限（收口至 `t3k_i18n::constants::LOW_DPI_HINTED_FONT_MAX_SCALE`）
pub const LOW_DPI_HINTED_FONT_MAX_SCALE: f32 = t3k_i18n::constants::LOW_DPI_HINTED_FONT_MAX_SCALE;

#[inline]
pub fn should_prefer_hinted_cjk_font(dpi_scale: f32, user_ui_scale: f32) -> bool {
    t3k_i18n::should_prefer_hinted_cjk_font(dpi_scale, user_ui_scale)
}

/// 按 16 语种与当前屏幕有效缩放倍率返回最匹配清晰度的 Windows 字族候选序列
#[inline]
pub fn preferred_font_stack_for_locale_and_scale(
    code: &str,
    prefer_hinted_cjk: bool,
) -> &'static [&'static str] {
    t3k_i18n::resolve_ui_language(code).preferred_font_stack(prefer_hinted_cjk)
}

/// 按 16 语种返回最匹配文字塑形与 ClearType 清晰度的首选 Windows 字族候选序列
#[inline]
pub fn preferred_font_stack_for_locale(code: &str) -> &'static [&'static str] {
    t3k_i18n::resolve_ui_language(code).preferred_font_stack(false)
}

/// 阿语/越南语等含上下附加音标的文字适当放宽行高系数，彻底避免紧凑行中连写/音标截顶或重叠
#[inline]
pub fn locale_line_height_multiplier(code: &str) -> f32 {
    t3k_i18n::resolve_ui_language(code).line_height_multiplier()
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
        assert_eq!(light.accent.primary, Rgba8::from_hex(0x7C3AED));
        assert_eq!(dark.accent.primary, Rgba8::from_hex(0x8B5CF6));
        assert_ne!(light.window_bg, dark.window_bg);
        const { assert!(typography::MIN_FONT_WEIGHT == 500) };
        const { assert!(typography::MIN_FONT_SIZE_PX >= 12.0) };

        assert_eq!(
            ACCENT_PRESET_IDS,
            &["blue", "cyan", "amber", "mint", "coral", "violet"]
        );
        let mint_light = resolve_accent_palette("emerald", false);
        let mint_dark = resolve_accent_palette("mint", true);
        assert_eq!(mint_light.id, "mint");
        assert_eq!(mint_light.primary, Rgba8::from_hex(0x059669));
        assert_eq!(mint_dark.primary, Rgba8::from_hex(0x10B981));

        let coral_light = resolve_accent_palette("rose", false);
        let coral_dark = resolve_accent_palette("coral", true);
        assert_eq!(coral_light.id, "coral");
        assert_eq!(coral_light.primary, Rgba8::from_hex(0xE11D48));
        assert_eq!(coral_dark.primary, Rgba8::from_hex(0xF43F5E));
    }

    #[test]
    fn motion_tokens_zero_out_under_rdp_or_reduced_motion() {
        assert_eq!(MotionTokens::from_flags(false, false).fast_ms, 0);
        assert_eq!(MotionTokens::from_flags(true, true).normal_ms, 0);
        assert_eq!(MotionTokens::from_flags(true, false).fast_ms, 110);
    }

    #[test]
    fn ui_scale_policy_auto_boosts_hidpi_and_respects_explicit_presets() {
        assert_eq!(ui_scale::normalize_ui_scale_pref("auto"), "auto");
        assert_eq!(ui_scale::normalize_ui_scale_pref("125%"), "125");
        assert_eq!(ui_scale::normalize_ui_scale_pref("1.15"), "115");
        assert_eq!(ui_scale::normalize_ui_scale_pref("999"), "auto");
        // 2560x1600 @ 150% 高分屏笔记本（#289）自动获得 1.08x 舒适放大
        assert!((ui_scale::resolve_user_scale("auto", 2560, 1600, 1.5) - 1.08).abs() < 0.001);
        // 2560x1440 @ 100%（逻辑 2560x1440 与 4K@150% 同构 -> 1.12x）；@ 125%（逻辑 2048x1152 -> 1.08x）
        assert!((ui_scale::resolve_user_scale("auto", 2560, 1440, 1.0) - 1.12).abs() < 0.001);
        assert!((ui_scale::resolve_user_scale("auto", 2560, 1440, 1.25) - 1.08).abs() < 0.001);
        // 4K @ 100% -> 1.18x，4K @ 150% -> 1.12x，4K @ 200%（逻辑 1920x1080）严防过度放大保持 1.00x
        assert!((ui_scale::resolve_user_scale("auto", 3840, 2160, 1.0) - 1.18).abs() < 0.001);
        assert!((ui_scale::resolve_user_scale("auto", 3840, 2160, 1.5) - 1.12).abs() < 0.001);
        assert!((ui_scale::resolve_user_scale("auto", 3840, 2160, 2.0) - 1.00).abs() < 0.001);
        // 1920x1080 @ 100% / 125% / 150% 均保持 1.00x
        assert!((ui_scale::resolve_user_scale("auto", 1920, 1080, 1.0) - 1.0).abs() < 0.001);
        assert!((ui_scale::resolve_user_scale("auto", 1920, 1080, 1.25) - 1.0).abs() < 0.001);
        // Windows 辅助功能「文本大小」在 auto 模式下温和融合并封顶 1.30x；显式手动档位不受叠加
        assert!(
            (ui_scale::resolve_user_scale_with_text_scale("auto", 1920, 1080, 1.0, 120) - 1.20)
                .abs()
                < 0.001
        );
        assert!(
            (ui_scale::resolve_user_scale_with_text_scale("auto", 1920, 1080, 1.0, 180) - 1.30)
                .abs()
                < 0.001
        );
        assert!(
            (ui_scale::resolve_user_scale_with_text_scale("100", 1920, 1080, 1.0, 150) - 1.00)
                .abs()
                < 0.001
        );
        // 用户显式设置 125% 时严格尊重
        assert!((ui_scale::resolve_user_scale("125", 1920, 1080, 1.0) - 1.25).abs() < 0.001);
        // 字号缩放严格不低于 12px 底线且整数像素对齐
        assert_eq!(ui_scale::scale_font_px(12.0, 0.9), 12.0);
        assert_eq!(ui_scale::scale_font_px(13.0, 1.15), 15.0);
        assert_eq!(ui_scale::step_ui_scale_pref(1.0, 1), "110");
        assert_eq!(ui_scale::step_ui_scale_pref(1.12, 1), "115");
        assert_eq!(ui_scale::step_ui_scale_pref(1.0, -1), "90");

        // 96 DPI (100%) 经典低分屏中文优先带 TrueType Hinting 的微软雅黑 / 正黑体，高分屏保持思源黑体
        assert!(should_prefer_hinted_cjk_font(1.0, 1.0));
        assert!(should_prefer_hinted_cjk_font(1.0, 0.9));
        assert!(!should_prefer_hinted_cjk_font(1.0, 1.12));
        assert!(!should_prefer_hinted_cjk_font(1.25, 1.0));
        assert!(!should_prefer_hinted_cjk_font(1.5, 1.08));
        assert_eq!(
            preferred_font_stack_for_locale_and_scale("zh", true)[0],
            "Microsoft YaHei UI"
        );
        assert_eq!(
            preferred_font_stack_for_locale_and_scale("zh-TW", true)[0],
            "Microsoft JhengHei UI"
        );
        assert_eq!(
            preferred_font_stack_for_locale_and_scale("zh", false)[0],
            "Noto Sans SC"
        );
    }
}

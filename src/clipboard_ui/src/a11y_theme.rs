// ─────────────────────────────────────────────────────────────────────────────
// a11y_theme.rs — Slint 剪贴板高对比度无障碍色板、强调色解析与 TextScaleFactor 协同缩放
// ─────────────────────────────────────────────────────────────────────────────

use slint::Color;

use crate::domain::parse_color_formats;

pub fn resolve_accent_color(accent: &str, dark: bool) -> Color {
    match accent.trim().to_ascii_lowercase().as_str() {
        "violet" => {
            if dark { Color::from_rgb_u8(0x8b, 0x5c, 0xf6) } else { Color::from_rgb_u8(0x7c, 0x3a, 0xed) }
        }
        "cyan" => {
            if dark { Color::from_rgb_u8(0x06, 0xb6, 0xd4) } else { Color::from_rgb_u8(0x08, 0x91, 0xb2) }
        }
        "amber" => {
            if dark { Color::from_rgb_u8(0xf5, 0x9e, 0x0b) } else { Color::from_rgb_u8(0xd9, 0x77, 0x06) }
        }
        "mint" => {
            if dark { Color::from_rgb_u8(0x10, 0xb9, 0x81) } else { Color::from_rgb_u8(0x05, 0x96, 0x69) }
        }
        "coral" => {
            if dark { Color::from_rgb_u8(0xf4, 0x3f, 0x5e) } else { Color::from_rgb_u8(0xe1, 0x1d, 0x48) }
        }
        "blue" | "" => {
            if dark { Color::from_rgb_u8(0x3b, 0x82, 0xf6) } else { Color::from_rgb_u8(0x25, 0x63, 0xeb) }
        }
        other => {
            if let Some(c) = parse_color_formats(other) {
                Color::from_argb_u8(c.a, c.r, c.g, c.b)
            } else if dark {
                Color::from_rgb_u8(0x3b, 0x82, 0xf6)
            } else {
                Color::from_rgb_u8(0x25, 0x63, 0xeb)
            }
        }
    }
}

/// 钳制用户 UI 视觉缩放乘数（与 C++ DpiUtils::MinUserUiScale/MaxUserUiScale 严格对齐：0.85..=1.50）
pub(crate) fn clamp_ui_scale(raw: f32) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        1.0
    } else {
        raw.clamp(0.85, 1.50)
    }
}

/// Windows 辅助功能「文本大小 (TextScaleFactor)」与 Slint 剪贴板 UI 缩放协同边界常量
/// （与 GPUI `typography.rs` 保持 100% 同源单调凹曲线与有界安全上限，杜绝撑爆紧凑卡片行高）
pub const CLIPBOARD_TEXT_SCALE_PASSTHROUGH_EPSILON: f32 = 1.01;
pub const CLIPBOARD_TEXT_SCALE_SYSTEM_MIN: f32 = 1.0;
pub const CLIPBOARD_TEXT_SCALE_SYSTEM_MAX: f32 = 2.25;
pub const CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX: f32 = 1.35;
const CLIPBOARD_TEXT_SCALE_CURVE_ALPHA: f32 = 2.5;
const CLIPBOARD_DEFAULT_USER_SCALE_EPSILON: f32 = 0.01;

/// 纯函数：协同用户剪贴板缩放因子与 Windows 辅助功能「文本大小 (TextScaleFactor)」。
pub fn resolve_clipboard_effective_ui_scale(
    user_scale_factor: f32,
    system_text_scale: f32,
) -> f32 {
    let base = clamp_ui_scale(user_scale_factor);
    if !system_text_scale.is_finite()
        || system_text_scale <= CLIPBOARD_TEXT_SCALE_PASSTHROUGH_EPSILON
    {
        return base;
    }
    if (base - 1.0).abs() > CLIPBOARD_DEFAULT_USER_SCALE_EPSILON {
        return base;
    }
    let clamped = system_text_scale.clamp(
        CLIPBOARD_TEXT_SCALE_SYSTEM_MIN,
        CLIPBOARD_TEXT_SCALE_SYSTEM_MAX,
    );
    let span = CLIPBOARD_TEXT_SCALE_SYSTEM_MAX - CLIPBOARD_TEXT_SCALE_SYSTEM_MIN;
    let t = ((clamped - CLIPBOARD_TEXT_SCALE_SYSTEM_MIN) / span).clamp(0.0, 1.0);
    let shaped = ((1.0 + CLIPBOARD_TEXT_SCALE_CURVE_ALPHA) * t)
        / (1.0 + CLIPBOARD_TEXT_SCALE_CURVE_ALPHA * t);
    let max_gain = CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX - 1.0;
    clamp_ui_scale((1.0 + max_gain * shaped).clamp(1.0, CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX))
}

/// 高对比度无障碍色板令牌单一事实源（与 `ui/tokens.slint` 中 `ThemeTokens` 高对比度分支 1:1 对齐）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardA11yTokens {
    pub bg_base: u32,
    pub bg_surface: u32,
    pub card_bg: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub border_outer: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub accent: u32,
    pub text_on_accent: u32,
    pub danger: u32,
    pub success: u32,
    pub warning: u32,
}

impl ClipboardA11yTokens {
    pub const DARK_HIGH_CONTRAST: Self = Self {
        bg_base: 0x000000,
        bg_surface: 0x0A0A0A,
        card_bg: 0x000000,
        text_primary: 0xFFFFFF,
        text_secondary: 0xF2F2F2,
        text_muted: 0xE0E0E0,
        border_outer: 0xFFFFFF,
        border_subtle: 0xD4D4D4,
        border_strong: 0xFFFFFF,
        accent: 0xFFE600,
        text_on_accent: 0x000000,
        danger: 0xFF7A7A,
        success: 0x3FF23F,
        warning: 0xFFE600,
    };

    pub const LIGHT_HIGH_CONTRAST: Self = Self {
        bg_base: 0xFFFFFF,
        bg_surface: 0xF5F5F5,
        card_bg: 0xFFFFFF,
        text_primary: 0x000000,
        text_secondary: 0x141414,
        text_muted: 0x262626,
        border_outer: 0x000000,
        border_subtle: 0x262626,
        border_strong: 0x000000,
        accent: 0x003399,
        text_on_accent: 0xFFFFFF,
        danger: 0x990000,
        success: 0x005A2B,
        warning: 0x7A3B00,
    };

    #[inline]
    pub const fn for_high_contrast(dark: bool) -> Self {
        if dark {
            Self::DARK_HIGH_CONTRAST
        } else {
            Self::LIGHT_HIGH_CONTRAST
        }
    }

    #[inline]
    pub fn accent_color(dark: bool) -> Color {
        let hex = Self::for_high_contrast(dark).accent;
        Color::from_rgb_u8(
            ((hex >> 16) & 0xFF) as u8,
            ((hex >> 8) & 0xFF) as u8,
            (hex & 0xFF) as u8,
        )
    }
}

/// 纯函数：解析当前剪贴板有效强调色（高对比度下切换为 WCAG AAA 实色，常规态 100% 复用 `resolve_accent_color`）
#[inline]
pub fn resolve_clipboard_accent_color(accent: &str, dark: bool, high_contrast: bool) -> Color {
    if high_contrast {
        ClipboardA11yTokens::accent_color(dark)
    } else {
        resolve_accent_color(accent, dark)
    }
}

/// 纯函数：计算 sRGB 十六进制色 (`0xRRGGBB`) 的 WCAG 2.1 相对亮度 (`0.0..=1.0`)
#[inline]
pub fn srgb_hex_relative_luminance(rgb: u32) -> f64 {
    let channel = |shift: u32| -> f64 {
        let c = ((rgb >> shift) & 0xFF) as f64 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// 纯函数：计算两个 sRGB 十六进制色 (`0xRRGGBB`) 之间的 WCAG 对比度 (`1.0..=21.0`)
#[inline]
pub fn srgb_hex_contrast_ratio(fg: u32, bg: u32) -> f64 {
    let l1 = srgb_hex_relative_luminance(fg);
    let l2 = srgb_hex_relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// 纯函数：校验指定明暗态的高对比度色板全部正文、边框、强调色与语义色均满足 WCAG AAA (`>= 7.0`)
pub fn verify_high_contrast_tokens_wcag_aaa(dark: bool) -> bool {
    const WCAG_AAA_MIN_CR: f64 = 7.0;
    let t = ClipboardA11yTokens::for_high_contrast(dark);
    let backgrounds = [t.bg_base, t.bg_surface, t.card_bg];
    let foregrounds = [
        t.text_primary,
        t.text_secondary,
        t.text_muted,
        t.border_outer,
        t.border_subtle,
        t.border_strong,
        t.accent,
        t.danger,
        t.success,
        t.warning,
    ];
    for bg in backgrounds {
        for fg in foregrounds {
            if srgb_hex_contrast_ratio(fg, bg) < WCAG_AAA_MIN_CR {
                return false;
            }
        }
    }
    srgb_hex_contrast_ratio(t.text_on_accent, t.accent) >= WCAG_AAA_MIN_CR
        && srgb_hex_contrast_ratio(t.text_on_accent, t.danger) >= WCAG_AAA_MIN_CR
}

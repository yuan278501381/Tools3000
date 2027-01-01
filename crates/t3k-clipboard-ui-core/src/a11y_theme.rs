// ─────────────────────────────────────────────────────────────────────────────
// a11y_theme.rs — 零 UI 框架耦合的高对比度无障碍色板、强调色解析与 TextScaleFactor 协同缩放
// ─────────────────────────────────────────────────────────────────────────────

use crate::domain::parse_color_formats;

/// 纯值类型 RGBA8 颜色（零 Slint / 零 GPUI 绑定，供任意渲染前端直接无损映射）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    #[inline]
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[inline]
    pub const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn from_rgb_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a: 255,
        }
    }

    #[inline]
    pub const fn to_rgb_hex(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    #[inline]
    pub const fn to_rgba_u32(self) -> u32 {
        ((self.r as u32) << 24)
            | ((self.g as u32) << 16)
            | ((self.b as u32) << 8)
            | (self.a as u32)
    }

    #[inline]
    pub const fn to_argb_u32(self) -> u32 {
        ((self.a as u32) << 24)
            | ((self.r as u32) << 16)
            | ((self.g as u32) << 8)
            | (self.b as u32)
    }
}

pub fn resolve_accent_color(accent: &str, dark: bool) -> Rgba8 {
    match accent.trim().to_ascii_lowercase().as_str() {
        "violet" => {
            if dark {
                Rgba8::from_rgb(0x8b, 0x5c, 0xf6)
            } else {
                Rgba8::from_rgb(0x7c, 0x3a, 0xed)
            }
        }
        "cyan" => {
            if dark {
                Rgba8::from_rgb(0x06, 0xb6, 0xd4)
            } else {
                Rgba8::from_rgb(0x08, 0x91, 0xb2)
            }
        }
        "amber" => {
            if dark {
                Rgba8::from_rgb(0xf5, 0x9e, 0x0b)
            } else {
                Rgba8::from_rgb(0xd9, 0x77, 0x06)
            }
        }
        "mint" => {
            if dark {
                Rgba8::from_rgb(0x10, 0xb9, 0x81)
            } else {
                Rgba8::from_rgb(0x05, 0x96, 0x69)
            }
        }
        "coral" => {
            if dark {
                Rgba8::from_rgb(0xf4, 0x3f, 0x5e)
            } else {
                Rgba8::from_rgb(0xe1, 0x1d, 0x48)
            }
        }
        "blue" | "" => {
            if dark {
                Rgba8::from_rgb(0x3b, 0x82, 0xf6)
            } else {
                Rgba8::from_rgb(0x25, 0x63, 0xeb)
            }
        }
        other => {
            if let Some(c) = parse_color_formats(other) {
                Rgba8::from_rgba(c.r, c.g, c.b, c.a)
            } else if dark {
                Rgba8::from_rgb(0x3b, 0x82, 0xf6)
            } else {
                Rgba8::from_rgb(0x25, 0x63, 0xeb)
            }
        }
    }
}

/// 钳制用户 UI 视觉缩放乘数（与 C++ DpiUtils::MinUserUiScale/MaxUserUiScale 严格对齐：0.85..=1.50）
pub fn clamp_ui_scale(raw: f32) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        1.0
    } else {
        raw.clamp(0.85, 1.50)
    }
}

/// Windows 辅助功能「文本大小 (TextScaleFactor)」与剪贴板 UI 缩放协同边界常量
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

/// 高对比度无障碍色板令牌单一事实源（全矩阵满足 WCAG AAA >= 7.0）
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
    pub const fn accent_color(dark: bool) -> Rgba8 {
        Rgba8::from_rgb_hex(Self::for_high_contrast(dark).accent)
    }
}

/// 纯函数：解析当前剪贴板有效强调色（高对比度下切换为 WCAG AAA 实色，常规态 100% 复用 `resolve_accent_color`）
#[inline]
pub fn resolve_clipboard_accent_color(accent: &str, dark: bool, high_contrast: bool) -> Rgba8 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin_order::density_row_height_logical;
    use crate::protocol::{AppearancePayload, ShowPayload};
    use crate::win32_policy::{
        should_notify_capabilities_refresh, theme_background_colorref,
        theme_background_colorref_for_contrast,
    };

    #[test]
    fn ui_scale_clamping_and_protocol_deserialization_enforce_ssot_bounds() {
        assert!((clamp_ui_scale(1.0) - 1.0).abs() < 1e-6);
        assert!((clamp_ui_scale(1.12) - 1.12).abs() < 1e-6);
        assert!((clamp_ui_scale(0.50) - 0.85).abs() < 1e-6);
        assert!((clamp_ui_scale(2.50) - 1.50).abs() < 1e-6);
        assert!((clamp_ui_scale(0.0) - 1.0).abs() < 1e-6);
        assert!((clamp_ui_scale(-1.0) - 1.0).abs() < 1e-6);
        assert!((clamp_ui_scale(f32::NAN) - 1.0).abs() < 1e-6);
        assert!((clamp_ui_scale(f32::INFINITY) - 1.0).abs() < 1e-6);

        let show: ShowPayload =
            serde_json::from_str(r#"{"dpi":144,"uiScale":1.12}"#).expect("show");
        assert_eq!(show.ui_scale, Some(1.12));
        let show_default: ShowPayload =
            serde_json::from_str(r#"{"dpi":96}"#).expect("show default");
        assert_eq!(show_default.ui_scale, None);

        let app: AppearancePayload =
            serde_json::from_str(r#"{"dark":true,"uiScale":1.25}"#).expect("app");
        assert_eq!(app.ui_scale, Some(1.25));
    }

    #[test]
    fn clipboard_a11y_effective_ui_scale_preserves_default_and_caps_system_text_scale() {
        for sys_ts in [0.5_f32, 1.0, 1.005, 1.01, f32::NAN, f32::INFINITY, -2.0] {
            assert!((resolve_clipboard_effective_ui_scale(1.0, sys_ts) - 1.0).abs() < 1e-6);
            assert!((resolve_clipboard_effective_ui_scale(0.85, sys_ts) - 0.85).abs() < 1e-6);
            assert!((resolve_clipboard_effective_ui_scale(1.12, sys_ts) - 1.12).abs() < 1e-6);
            assert!((resolve_clipboard_effective_ui_scale(1.25, sys_ts) - 1.25).abs() < 1e-6);
            assert!((resolve_clipboard_effective_ui_scale(1.50, sys_ts) - 1.50).abs() < 1e-6);
        }

        for user_scale in [0.85_f32, 0.90, 1.08, 1.12, 1.25, 1.50] {
            for sys_ts in [1.10_f32, 1.25, 1.50, 2.00, 2.25] {
                assert!(
                    (resolve_clipboard_effective_ui_scale(user_scale, sys_ts) - user_scale).abs()
                        < 1e-6,
                    "manual user_scale={user_scale} must not stack with system_text_scale={sys_ts}"
                );
            }
        }

        let s105 = resolve_clipboard_effective_ui_scale(1.0, 1.05);
        let s125 = resolve_clipboard_effective_ui_scale(1.0, 1.25);
        let s150 = resolve_clipboard_effective_ui_scale(1.0, 1.50);
        let s200 = resolve_clipboard_effective_ui_scale(1.0, 2.00);
        let s225 = resolve_clipboard_effective_ui_scale(1.0, 2.25);
        let s300 = resolve_clipboard_effective_ui_scale(1.0, 3.00);
        assert!(1.0 < s105 && s105 < s125 && s125 < s150 && s150 < s200 && s200 < s225);
        assert!((s225 - CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX).abs() < 1e-6);
        assert!((s300 - CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX).abs() < 1e-6);
        assert!(s225 <= 1.35 + 1e-6);

        assert!((resolve_clipboard_effective_ui_scale(0.0, 1.50) - s150).abs() < 1e-6);
        assert!((resolve_clipboard_effective_ui_scale(f32::NAN, 2.25) - 1.35).abs() < 1e-6);

        let max_compact_row = density_row_height_logical("compact", s225);
        assert!(
            (44.0..=48.0).contains(&max_compact_row),
            "compact card height under max system text scale should stay bounded, got {max_compact_row}"
        );
    }

    #[test]
    fn clipboard_high_contrast_tokens_satisfy_wcag_aaa_in_dark_and_light_modes() {
        assert_eq!(ClipboardA11yTokens::DARK_HIGH_CONTRAST.bg_base, 0x000000);
        assert_eq!(ClipboardA11yTokens::DARK_HIGH_CONTRAST.card_bg, 0x000000);
        assert_eq!(ClipboardA11yTokens::DARK_HIGH_CONTRAST.bg_surface, 0x0A0A0A);
        assert_eq!(ClipboardA11yTokens::LIGHT_HIGH_CONTRAST.bg_base, 0xFFFFFF);
        assert_eq!(ClipboardA11yTokens::LIGHT_HIGH_CONTRAST.card_bg, 0xFFFFFF);
        assert_eq!(
            ClipboardA11yTokens::LIGHT_HIGH_CONTRAST.bg_surface,
            0xF5F5F5
        );

        assert!(verify_high_contrast_tokens_wcag_aaa(true));
        assert!(verify_high_contrast_tokens_wcag_aaa(false));

        for dark in [false, true] {
            let t = ClipboardA11yTokens::for_high_contrast(dark);
            for (bg_name, bg) in [
                ("bg_base", t.bg_base),
                ("bg_surface", t.bg_surface),
                ("card_bg", t.card_bg),
            ] {
                for (fg_name, fg) in [
                    ("text_primary", t.text_primary),
                    ("text_secondary", t.text_secondary),
                    ("text_muted", t.text_muted),
                    ("border_outer", t.border_outer),
                    ("border_subtle", t.border_subtle),
                    ("border_strong", t.border_strong),
                    ("accent", t.accent),
                    ("danger", t.danger),
                    ("success", t.success),
                    ("warning", t.warning),
                ] {
                    let cr = srgb_hex_contrast_ratio(fg, bg);
                    assert!(
                        cr >= 7.0,
                        "high contrast dark={dark} {fg_name} (#{fg:06X}) vs {bg_name} (#{bg:06X}) CR={cr:.2} < 7.0"
                    );
                }
            }
            let cr_on_accent = srgb_hex_contrast_ratio(t.text_on_accent, t.accent);
            assert!(
                cr_on_accent >= 7.0,
                "high contrast dark={dark} text_on_accent vs accent CR={cr_on_accent:.2} < 7.0"
            );
            let cr_on_danger = srgb_hex_contrast_ratio(t.text_on_accent, t.danger);
            assert!(
                cr_on_danger >= 7.0,
                "high contrast dark={dark} text_on_accent vs danger CR={cr_on_danger:.2} < 7.0"
            );
        }

        for accent_id in ["blue", "violet", "cyan", "amber", "mint", "coral"] {
            for dark in [false, true] {
                assert_eq!(
                    resolve_clipboard_accent_color(accent_id, dark, false),
                    resolve_accent_color(accent_id, dark)
                );
                assert_eq!(
                    resolve_clipboard_accent_color(accent_id, dark, true),
                    ClipboardA11yTokens::accent_color(dark)
                );
            }
        }

        assert_eq!(
            resolve_accent_color("#123456", true),
            Rgba8::from_rgb(0x12, 0x34, 0x56)
        );
        assert_eq!(
            Rgba8::from_rgb(0x12, 0x34, 0x56).to_rgb_hex(),
            0x0012_3456
        );

        assert_eq!(
            theme_background_colorref_for_contrast(true, false),
            theme_background_colorref(true)
        );
        assert_eq!(
            theme_background_colorref_for_contrast(false, false),
            theme_background_colorref(false)
        );
        assert_eq!(
            theme_background_colorref_for_contrast(true, true),
            0x0000_0000
        );
        assert_eq!(
            theme_background_colorref_for_contrast(false, true),
            0x00FF_FFFF
        );
        assert!(!should_notify_capabilities_refresh(0, 0));
        assert!(!should_notify_capabilities_refresh(2, 2));
        assert!(should_notify_capabilities_refresh(0, 1));
        assert!(should_notify_capabilities_refresh(1, 2));
    }
}

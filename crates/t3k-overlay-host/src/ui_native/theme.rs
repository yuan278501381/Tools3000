// ─────────────────────────────────────────────────────────────────────────────
// ui_native/theme.rs — Tools3000 纯原生设计令牌单一事实源
//
// 1:1 移植原 WindowKit tokens（Studio Alabaster / Obsidian Atelier
// + vibeslop/AltTabio 比例色阶 + 动态强调色），并联动 WCAG AAA 高对比度深/浅实底色板
// （自动联动 t3k_system::RuntimeCapabilitiesHub::global().snapshot().high_contrast）。
// ─────────────────────────────────────────────────────────────────────────────

use t3k_system::RuntimeCapabilitiesHub;
use t3k_window_manager::core::config::parse_hex_color;
use t3k_window_manager::core::geometry::clamp_finite_f32;
use t3k_window_manager::core::ui_scale::clamp_user_ui_scale;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[inline]
pub const fn hex_rgba(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

#[inline]
pub const fn hex_rgb(rgb: u32) -> D2D1_COLOR_F {
    hex_rgba(rgb, 1.0)
}

#[inline]
pub fn with_alpha(c: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: clamp_finite_f32(alpha, 0.0, 1.0),
    }
}

/// 与 Slint `a.mix(b, factor)` 1:1 字节级等价：`a * factor + b * (1 - factor)`
#[inline]
pub fn mix_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F, factor: f32) -> D2D1_COLOR_F {
    let f = clamp_finite_f32(factor, 0.0, 1.0);
    let inv = 1.0 - f;
    D2D1_COLOR_F {
        r: clamp_finite_f32(a.r * f + b.r * inv, 0.0, 1.0),
        g: clamp_finite_f32(a.g * f + b.g * inv, 0.0, 1.0),
        b: clamp_finite_f32(a.b * f + b.b * inv, 0.0, 1.0),
        a: clamp_finite_f32(a.a * f + b.a * inv, 0.0, 1.0),
    }
}

#[inline]
pub fn brighter(c: D2D1_COLOR_F, factor: f32) -> D2D1_COLOR_F {
    let f = clamp_finite_f32(factor, 0.0, 1.0);
    D2D1_COLOR_F {
        r: clamp_finite_f32(c.r + (1.0 - c.r) * f, 0.0, 1.0),
        g: clamp_finite_f32(c.g + (1.0 - c.g) * f, 0.0, 1.0),
        b: clamp_finite_f32(c.b + (1.0 - c.b) * f, 0.0, 1.0),
        a: c.a,
    }
}

#[inline]
pub fn darker(c: D2D1_COLOR_F, factor: f32) -> D2D1_COLOR_F {
    let f = clamp_finite_f32(factor, 0.0, 1.0);
    let scale = 1.0 / (1.0 + f);
    D2D1_COLOR_F {
        r: clamp_finite_f32(c.r * scale, 0.0, 1.0),
        g: clamp_finite_f32(c.g * scale, 0.0, 1.0),
        b: clamp_finite_f32(c.b * scale, 0.0, 1.0),
        a: c.a,
    }
}

/// 统一缩放字号阶梯（严格守住 >= 12.0 DIP 可读性底线）
#[derive(Debug, Clone, Copy)]
pub struct ThemeFonts {
    pub ui_scale: f32,
    pub caption: f32,
    pub small: f32,
    pub body: f32,
    pub row_title: f32,
    pub title: f32,
    pub heading: f32,
    pub display: f32,
}

impl ThemeFonts {
    pub fn from_ui_scale(raw_scale: f32) -> Self {
        let s = clamp_user_ui_scale(raw_scale);
        Self {
            ui_scale: s,
            caption: (12.0 * s).max(12.0),
            small: (13.0 * s).max(12.0),
            body: (14.0 * s).max(12.0),
            row_title: (15.0 * s).max(12.0),
            title: (16.0 * s).max(13.0),
            heading: (17.0 * s).max(14.0),
            display: (20.0 * s).max(16.0),
        }
    }
}

/// 全量 50+ 色彩令牌（支持常规深/浅与 WCAG AAA 高对比度深/浅实底色板）
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct ThemePalette {
    pub dark: bool,
    pub high_contrast: bool,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_pressed: D2D1_COLOR_F,
    pub accent_soft_bg: D2D1_COLOR_F,
    pub accent_pill_bg: D2D1_COLOR_F,
    pub accent_subtle_border: D2D1_COLOR_F,
    pub canvas_bg: D2D1_COLOR_F,
    pub header_bg: D2D1_COLOR_F,
    pub card_bg: D2D1_COLOR_F,
    pub card_hover_bg: D2D1_COLOR_F,
    pub well_bg: D2D1_COLOR_F,
    pub input_bg: D2D1_COLOR_F,
    pub modal_bg: D2D1_COLOR_F,
    pub modal_scrim: D2D1_COLOR_F,
    pub menu_bg: D2D1_COLOR_F,
    pub border_subtle: D2D1_COLOR_F,
    pub border_strong: D2D1_COLOR_F,
    pub divider: D2D1_COLOR_F,
    pub zone_tile_bg: D2D1_COLOR_F,
    pub zone_tile_layer0: D2D1_COLOR_F,
    pub zone_tile_layer1: D2D1_COLOR_F,
    pub zone_tile_layer2: D2D1_COLOR_F,
    pub zone_tile_stroke: D2D1_COLOR_F,
    pub zone_tile_shadow: D2D1_COLOR_F,
    pub zone_tile_active_bg: D2D1_COLOR_F,
    pub zone_tile_active_layer0: D2D1_COLOR_F,
    pub zone_tile_active_layer1: D2D1_COLOR_F,
    pub zone_tile_active_layer2: D2D1_COLOR_F,
    pub zone_tile_active_stroke: D2D1_COLOR_F,
    pub btn_secondary_bg: D2D1_COLOR_F,
    pub btn_secondary_hover: D2D1_COLOR_F,
    pub btn_ghost_hover: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub text_on_accent: D2D1_COLOR_F,
    pub danger: D2D1_COLOR_F,
    pub danger_hover_bg: D2D1_COLOR_F,
    pub running_dot: D2D1_COLOR_F,
    pub qs_bg: D2D1_COLOR_F,
    pub qs_border: D2D1_COLOR_F,
    pub qs_divider: D2D1_COLOR_F,
    pub qs_selected_bg: D2D1_COLOR_F,
    pub qs_hover_bg: D2D1_COLOR_F,
    pub qs_close_hover: D2D1_COLOR_F,
    pub qs_search_bg: D2D1_COLOR_F,
    pub qs_search_idle_bg: D2D1_COLOR_F,
    pub qs_keycap_bg: D2D1_COLOR_F,
    pub qs_keycap_border: D2D1_COLOR_F,
    pub qs_keycap_active_bg: D2D1_COLOR_F,
    pub qs_preview_border: D2D1_COLOR_F,
    pub qs_badge_bg: D2D1_COLOR_F,
    pub card_shadow: D2D1_COLOR_F,
    pub modal_shadow: D2D1_COLOR_F,
}

impl ThemePalette {
    /// 读取实时系统高对比度能力并构建当前调色板
    pub fn for_runtime(dark: bool, accent_hex: &str) -> Self {
        let hc = RuntimeCapabilitiesHub::global().snapshot().high_contrast;
        Self::from_spec(dark, accent_hex, hc)
    }

    /// 纯函数：根据深浅色、强调色与高对比度开关确定性派生全部令牌
    pub fn from_spec(dark: bool, accent_hex: &str, high_contrast: bool) -> Self {
        if high_contrast {
            return Self::high_contrast_palette(dark);
        }

        let rgb = parse_hex_color(accent_hex, [0.231, 0.510, 0.965]);
        let accent = D2D1_COLOR_F {
            r: clamp_finite_f32(rgb[0], 0.0, 1.0),
            g: clamp_finite_f32(rgb[1], 0.0, 1.0),
            b: clamp_finite_f32(rgb[2], 0.0, 1.0),
            a: 1.0,
        };

        if dark {
            Self {
                dark: true,
                high_contrast: false,
                accent,
                accent_hover: brighter(accent, 0.14),
                accent_pressed: darker(accent, 0.10),
                accent_soft_bg: mix_color(accent, hex_rgb(0x111216), 0.36),
                accent_pill_bg: mix_color(accent, hex_rgb(0x14161b), 0.42),
                accent_subtle_border: with_alpha(accent, 0.55),
                canvas_bg: hex_rgb(0x111216),
                header_bg: hex_rgb(0x16181f),
                card_bg: hex_rgb(0x1a1c24),
                card_hover_bg: hex_rgb(0x222530),
                well_bg: hex_rgb(0x13151b),
                input_bg: hex_rgb(0x13151b),
                modal_bg: hex_rgb(0x1b1e27),
                modal_scrim: hex_rgba(0x000000, 0x88 as f32 / 255.0),
                menu_bg: hex_rgb(0x20232d),
                border_subtle: hex_rgba(0xffffff, 0x14 as f32 / 255.0),
                border_strong: hex_rgba(0xffffff, 0x24 as f32 / 255.0),
                divider: hex_rgba(0xffffff, 0x16 as f32 / 255.0),
                zone_tile_bg: hex_rgb(0x2d3242),
                zone_tile_layer0: hex_rgb(0x242836),
                zone_tile_layer1: hex_rgb(0x2e3344),
                zone_tile_layer2: hex_rgb(0x394055),
                zone_tile_stroke: hex_rgb(0x13151c),
                zone_tile_shadow: hex_rgba(0x000000, 0x60 as f32 / 255.0),
                zone_tile_active_bg: mix_color(accent, hex_rgb(0x262a37), 0.36),
                zone_tile_active_layer0: mix_color(accent, hex_rgb(0x1f2330), 0.26),
                zone_tile_active_layer1: mix_color(accent, hex_rgb(0x262b3a), 0.36),
                zone_tile_active_layer2: mix_color(accent, hex_rgb(0x30374b), 0.48),
                zone_tile_active_stroke: hex_rgb(0x141720),
                btn_secondary_bg: hex_rgb(0x252834),
                btn_secondary_hover: hex_rgb(0x2f3342),
                btn_ghost_hover: hex_rgba(0xffffff, 0x10 as f32 / 255.0),
                text_primary: hex_rgb(0xf4f4f6),
                text_secondary: hex_rgb(0xa8acb8),
                text_muted: hex_rgb(0x868b9b),
                text_on_accent: hex_rgb(0xffffff),
                danger: hex_rgb(0xf87171),
                danger_hover_bg: hex_rgba(0xf87171, 0x22 as f32 / 255.0),
                running_dot: hex_rgb(0x10b981),
                qs_bg: hex_rgb(0x111216),
                qs_border: hex_rgba(0xffffff, 0x1f as f32 / 255.0),
                qs_divider: hex_rgba(0xffffff, 0x18 as f32 / 255.0),
                qs_selected_bg: mix_color(accent, hex_rgb(0x141720), 0.44),
                qs_hover_bg: hex_rgba(0xffffff, 0x0d as f32 / 255.0),
                qs_close_hover: hex_rgba(0xffffff, 0x1c as f32 / 255.0),
                qs_search_bg: hex_rgb(0x1a1d26),
                qs_search_idle_bg: hex_rgb(0x171922),
                qs_keycap_bg: hex_rgba(0xffffff, 0x12 as f32 / 255.0),
                qs_keycap_border: hex_rgba(0xffffff, 0x1e as f32 / 255.0),
                qs_keycap_active_bg: mix_color(accent, hex_rgb(0x1a1d26), 0.45),
                qs_preview_border: hex_rgba(0xffffff, 0x22 as f32 / 255.0),
                qs_badge_bg: hex_rgba(0xffffff, 0x14 as f32 / 255.0),
                card_shadow: hex_rgba(0x000000, 0x55 as f32 / 255.0),
                modal_shadow: hex_rgba(0x000000, 0xaa as f32 / 255.0),
            }
        } else {
            Self {
                dark: false,
                high_contrast: false,
                accent,
                accent_hover: darker(accent, 0.10),
                accent_pressed: darker(accent, 0.18),
                accent_soft_bg: mix_color(accent, hex_rgb(0xffffff), 0.18),
                accent_pill_bg: mix_color(accent, hex_rgb(0xffffff), 0.22),
                accent_subtle_border: with_alpha(accent, 0.65),
                canvas_bg: hex_rgb(0xfafafa),
                header_bg: hex_rgb(0xf3f3f5),
                card_bg: hex_rgb(0xffffff),
                card_hover_bg: hex_rgb(0xf7f8fa),
                well_bg: hex_rgb(0xf2f3f5),
                input_bg: hex_rgb(0xffffff),
                modal_bg: hex_rgb(0xffffff),
                modal_scrim: hex_rgba(0x18181b, 0x38 as f32 / 255.0),
                menu_bg: hex_rgb(0xffffff),
                border_subtle: hex_rgba(0x18181b, 0x14 as f32 / 255.0),
                border_strong: hex_rgba(0x18181b, 0x24 as f32 / 255.0),
                divider: hex_rgb(0xd4d4d8),
                zone_tile_bg: hex_rgb(0xdcdde1),
                zone_tile_layer0: hex_rgb(0xe6e7eb),
                zone_tile_layer1: hex_rgb(0xdcdde2),
                zone_tile_layer2: hex_rgb(0xd1d4db),
                zone_tile_stroke: hex_rgb(0xffffff),
                zone_tile_shadow: hex_rgba(0x18181b, 0x18 as f32 / 255.0),
                zone_tile_active_bg: mix_color(accent, hex_rgb(0xe5e7eb), 0.28),
                zone_tile_active_layer0: mix_color(accent, hex_rgb(0xeef0f4), 0.20),
                zone_tile_active_layer1: mix_color(accent, hex_rgb(0xe4e7ee), 0.28),
                zone_tile_active_layer2: mix_color(accent, hex_rgb(0xd8dde8), 0.38),
                zone_tile_active_stroke: hex_rgb(0xffffff),
                btn_secondary_bg: hex_rgb(0xe8e9ec),
                btn_secondary_hover: hex_rgb(0xdcdee3),
                btn_ghost_hover: hex_rgba(0x18181b, 0x0c as f32 / 255.0),
                text_primary: hex_rgb(0x18181b),
                text_secondary: hex_rgb(0x52525b),
                text_muted: hex_rgb(0x71717a),
                text_on_accent: hex_rgb(0xffffff),
                danger: hex_rgb(0xdc2626),
                danger_hover_bg: hex_rgba(0xdc2626, 0x14 as f32 / 255.0),
                running_dot: hex_rgb(0x10b981),
                qs_bg: hex_rgb(0xf3f3f3),
                qs_border: hex_rgb(0xc8c8cc),
                qs_divider: hex_rgb(0xd0d0d0),
                qs_selected_bg: mix_color(accent, hex_rgb(0xffffff), 0.22),
                qs_hover_bg: hex_rgba(0x000000, 0x0a as f32 / 255.0),
                qs_close_hover: hex_rgba(0x000000, 0x14 as f32 / 255.0),
                qs_search_bg: hex_rgb(0xffffff),
                qs_search_idle_bg: hex_rgb(0xfafafb),
                qs_keycap_bg: hex_rgba(0x18181b, 0x0c as f32 / 255.0),
                qs_keycap_border: hex_rgba(0x18181b, 0x18 as f32 / 255.0),
                qs_keycap_active_bg: mix_color(accent, hex_rgb(0xffffff), 0.25),
                qs_preview_border: hex_rgb(0xb8b8be),
                qs_badge_bg: hex_rgba(0x18181b, 0x10 as f32 / 255.0),
                card_shadow: hex_rgba(0x18181b, 0x14 as f32 / 255.0),
                modal_shadow: hex_rgba(0x18181b, 0x2e as f32 / 255.0),
            }
        }
    }

    /// WCAG AAA 高对比度深/浅实底色板（全主/次/强调/危险色文本对比度 >= 7.0:1，零半透明模糊）
    fn high_contrast_palette(dark: bool) -> Self {
        if dark {
            let accent = hex_rgb(0x3ff2ff);
            Self {
                dark: true,
                high_contrast: true,
                accent,
                accent_hover: hex_rgb(0x80f8ff),
                accent_pressed: hex_rgb(0x1ad8e8),
                accent_soft_bg: hex_rgb(0x002b33),
                accent_pill_bg: hex_rgb(0x00333d),
                accent_subtle_border: accent,
                canvas_bg: hex_rgb(0x000000),
                header_bg: hex_rgb(0x080808),
                card_bg: hex_rgb(0x0a0a0a),
                card_hover_bg: hex_rgb(0x1c1c1c),
                well_bg: hex_rgb(0x050505),
                input_bg: hex_rgb(0x000000),
                modal_bg: hex_rgb(0x000000),
                modal_scrim: hex_rgba(0x000000, 0.85),
                menu_bg: hex_rgb(0x000000),
                border_subtle: hex_rgb(0xb8b8b8),
                border_strong: hex_rgb(0xffffff),
                divider: hex_rgb(0xffffff),
                zone_tile_bg: hex_rgb(0x2a2a2a),
                zone_tile_layer0: hex_rgb(0x1e1e1e),
                zone_tile_layer1: hex_rgb(0x303030),
                zone_tile_layer2: hex_rgb(0x454545),
                zone_tile_stroke: hex_rgb(0xffffff),
                zone_tile_shadow: hex_rgba(0x000000, 0.9),
                zone_tile_active_bg: hex_rgb(0x004d59),
                zone_tile_active_layer0: hex_rgb(0x003a44),
                zone_tile_active_layer1: hex_rgb(0x005260),
                zone_tile_active_layer2: hex_rgb(0x006c7e),
                zone_tile_active_stroke: accent,
                btn_secondary_bg: hex_rgb(0x161616),
                btn_secondary_hover: hex_rgb(0x2a2a2a),
                btn_ghost_hover: hex_rgb(0x262626),
                text_primary: hex_rgb(0xffffff),
                text_secondary: hex_rgb(0xe8e8e8),
                text_muted: hex_rgb(0xd0d0d0),
                text_on_accent: hex_rgb(0x000000),
                danger: hex_rgb(0xff8080),
                danger_hover_bg: hex_rgb(0x4a0000),
                running_dot: hex_rgb(0x3dff8b),
                qs_bg: hex_rgb(0x000000),
                qs_border: hex_rgb(0xffffff),
                qs_divider: hex_rgb(0xffffff),
                qs_selected_bg: hex_rgb(0x00333d),
                qs_hover_bg: hex_rgb(0x1f1f1f),
                qs_close_hover: hex_rgb(0x333333),
                qs_search_bg: hex_rgb(0x000000),
                qs_search_idle_bg: hex_rgb(0x080808),
                qs_keycap_bg: hex_rgb(0x141414),
                qs_keycap_border: hex_rgb(0xffffff),
                qs_keycap_active_bg: hex_rgb(0x00333d),
                qs_preview_border: hex_rgb(0xffffff),
                qs_badge_bg: hex_rgb(0x1a1a1a),
                card_shadow: hex_rgba(0x000000, 0.0),
                modal_shadow: hex_rgba(0x000000, 0.0),
            }
        } else {
            let accent = hex_rgb(0x003399);
            Self {
                dark: false,
                high_contrast: true,
                accent,
                accent_hover: hex_rgb(0x00246b),
                accent_pressed: hex_rgb(0x001a4d),
                accent_soft_bg: hex_rgb(0xdbe8ff),
                accent_pill_bg: hex_rgb(0xd0e2ff),
                accent_subtle_border: accent,
                canvas_bg: hex_rgb(0xffffff),
                header_bg: hex_rgb(0xf4f4f4),
                card_bg: hex_rgb(0xffffff),
                card_hover_bg: hex_rgb(0xe8e8e8),
                well_bg: hex_rgb(0xf0f0f0),
                input_bg: hex_rgb(0xffffff),
                modal_bg: hex_rgb(0xffffff),
                modal_scrim: hex_rgba(0x000000, 0.55),
                menu_bg: hex_rgb(0xffffff),
                border_subtle: hex_rgb(0x404040),
                border_strong: hex_rgb(0x000000),
                divider: hex_rgb(0x000000),
                zone_tile_bg: hex_rgb(0xd4d4d4),
                zone_tile_layer0: hex_rgb(0xe0e0e0),
                zone_tile_layer1: hex_rgb(0xc8c8c8),
                zone_tile_layer2: hex_rgb(0xb0b0b0),
                zone_tile_stroke: hex_rgb(0x000000),
                zone_tile_shadow: hex_rgba(0x000000, 0.0),
                zone_tile_active_bg: hex_rgb(0xbcd3ff),
                zone_tile_active_layer0: hex_rgb(0xd2e1ff),
                zone_tile_active_layer1: hex_rgb(0xb5ceff),
                zone_tile_active_layer2: hex_rgb(0x96b8ff),
                zone_tile_active_stroke: accent,
                btn_secondary_bg: hex_rgb(0xeaeaea),
                btn_secondary_hover: hex_rgb(0xd4d4d4),
                btn_ghost_hover: hex_rgb(0xe0e0e0),
                text_primary: hex_rgb(0x000000),
                text_secondary: hex_rgb(0x18181b),
                text_muted: hex_rgb(0x27272a),
                text_on_accent: hex_rgb(0xffffff),
                danger: hex_rgb(0x990000),
                danger_hover_bg: hex_rgb(0xffd6d6),
                running_dot: hex_rgb(0x006622),
                qs_bg: hex_rgb(0xffffff),
                qs_border: hex_rgb(0x000000),
                qs_divider: hex_rgb(0x000000),
                qs_selected_bg: hex_rgb(0xdbe8ff),
                qs_hover_bg: hex_rgb(0xe8e8e8),
                qs_close_hover: hex_rgb(0xd4d4d4),
                qs_search_bg: hex_rgb(0xffffff),
                qs_search_idle_bg: hex_rgb(0xf8f8f8),
                qs_keycap_bg: hex_rgb(0xeeeeee),
                qs_keycap_border: hex_rgb(0x000000),
                qs_keycap_active_bg: hex_rgb(0xd0e2ff),
                qs_preview_border: hex_rgb(0x000000),
                qs_badge_bg: hex_rgb(0xeaeaea),
                card_shadow: hex_rgba(0x000000, 0.0),
                modal_shadow: hex_rgba(0x000000, 0.0),
            }
        }
    }
}

/// WCAG 2.1 sRGB 相对亮度 (0.0..=1.0)
#[allow(dead_code)]
pub fn relative_luminance(c: D2D1_COLOR_F) -> f64 {
    fn channel(v: f32) -> f64 {
        let s = clamp_finite_f32(v, 0.0, 1.0) as f64;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// WCAG 2.1 两色对比度 (1.0..=21.0)
#[allow(dead_code)]
pub fn contrast_ratio(fg: D2D1_COLOR_F, bg: D2D1_COLOR_F) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_palettes_meet_wcag_aa_and_primary_aaa_contrast() {
        for dark in [false, true] {
            let p = ThemePalette::from_spec(dark, "#3b82f6", false);
            assert!(
                contrast_ratio(p.text_primary, p.canvas_bg) >= 12.0,
                "primary text on canvas_bg dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_primary, p.qs_bg) >= 12.0,
                "primary text on qs_bg dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_secondary, p.card_bg) >= 6.0,
                "secondary text on card_bg dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_muted, p.card_bg) >= 4.5,
                "muted text on card_bg dark={dark}"
            );
        }
    }

    #[test]
    fn high_contrast_palettes_meet_strict_wcag_aaa_thresholds() {
        for dark in [false, true] {
            let p = ThemePalette::from_spec(dark, "#3b82f6", true);
            assert!(p.high_contrast);
            assert!(
                contrast_ratio(p.text_primary, p.canvas_bg) >= 20.0,
                "HC primary text must be near 21:1 dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_secondary, p.card_bg) >= 14.0,
                "HC secondary text must pass AAA dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_muted, p.card_bg) >= 10.0,
                "HC muted text must pass AAA dark={dark}"
            );
            assert!(
                contrast_ratio(p.accent, p.canvas_bg) >= 10.0,
                "HC accent on canvas must pass AAA dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_on_accent, p.accent) >= 10.0,
                "HC text on accent must pass AAA dark={dark}"
            );
            assert!(
                contrast_ratio(p.danger, p.card_bg) >= 7.0,
                "HC danger on card must pass AAA dark={dark}"
            );
            assert!(
                contrast_ratio(p.text_primary, p.qs_selected_bg) >= 10.0,
                "HC selected row must pass AAA dark={dark}"
            );
        }
    }

    #[test]
    fn theme_fonts_enforce_minimum_12px_readability_floor() {
        let small = ThemeFonts::from_ui_scale(0.85);
        assert!(small.caption >= 12.0);
        assert!(small.small >= 12.0);
        assert!(small.body >= 12.0);
        assert!(small.row_title >= 12.0);

        let large = ThemeFonts::from_ui_scale(1.50);
        assert!(large.body >= 20.0);
        assert!(large.display >= 29.0);
    }

    #[test]
    fn accent_hex_parsing_handles_custom_and_invalid_inputs_gracefully() {
        let custom = ThemePalette::from_spec(true, "#10b981", false);
        assert!(!custom.high_contrast);
        assert!((custom.accent.g - (0xB9 as f32 / 255.0)).abs() < 0.02);

        let fallback = ThemePalette::from_spec(false, "not-a-color", false);
        assert!(contrast_ratio(fallback.text_on_accent, fallback.accent) >= 3.0);
    }
}

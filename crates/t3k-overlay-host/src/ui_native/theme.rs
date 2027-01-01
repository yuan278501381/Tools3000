// ─────────────────────────────────────────────────────────────────────────────
// ui_native/theme.rs — Tools3000 WindowKit 纯原生设计令牌单一事实源
//
// 100% 收口至 `OverlayThemeHub` 与 `t3k_graphics` 全局视觉中枢：
//   1. 支持 5 档正交表面材质（纯净瓷纸 `Solid` / 护眼暖纸 `Warm` / 云母轻透 `Mica` /
//      深层云母 `MicaAlt` / 磨砂亚克力 `Acrylic`），Win11 硬件半透明透出 + Win10/RDP 自动优雅实底降级；
//   2. 6 款现代宝石主题强调色 + 任意 `#RRGGBB` 自定义色（直连 `t3k_graphics::resolve_accent_color` SSOT）；
//   3. WCAG AAA 高对比度深/浅实底色板 + Windows `TextScaleFactor` 无障碍字号缩放联动。
// ─────────────────────────────────────────────────────────────────────────────

use crate::theme_sync::{DwmBackdropMode, OverlayThemeHub, resolve_window_backdrop_mode};
use t3k_graphics::resolve_accent_color;
use t3k_system::{
    RawRuntimeEnvironment, RuntimeCapabilitiesSnapshot, RuntimeChaosOverrides, SurfaceMaterialKind,
    VisualThemeSnapshot, clamp_text_scale_factor, resolve_runtime_capabilities,
};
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

/// 统一缩放字号阶梯（严格守住 >= 12.0 DIP 可读性底线，并自动联动 Windows `TextScaleFactor`）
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
        let text_scale = OverlayThemeHub::global().capabilities().text_scale_factor;
        Self::from_ui_scale_and_text_scale(raw_scale, text_scale)
    }

    pub fn from_ui_scale_and_text_scale(raw_scale: f32, text_scale_factor: f32) -> Self {
        let s = clamp_user_ui_scale(raw_scale);
        let ts = clamp_text_scale_factor(text_scale_factor).clamp(1.0, 1.5);
        let fs = s * ts;
        Self {
            ui_scale: s,
            caption: (12.0 * fs).max(12.0),
            small: (13.0 * fs).max(12.0),
            body: (14.0 * fs).max(12.0),
            row_title: (15.0 * fs).max(12.0),
            title: (16.0 * fs).max(13.0),
            heading: (17.0 * fs).max(14.0),
            display: (20.0 * fs).max(16.0),
        }
    }
}

/// 全量 50+ 色彩令牌（支持 5 档材质 × 深/浅主题 × 6 色/自定义强调色 × WCAG AAA 高对比度）
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct ThemePalette {
    pub dark: bool,
    pub high_contrast: bool,
    /// 当前是否启用 Win11 硬件 DWM 半透明底板（`Mica` / `MicaAlt` / `Acrylic`）；
    /// 为 `true` 时窗口表面走 `D2D1_ALPHA_MODE_PREMULTIPLIED` 并以全透明清屏，透出底层真实硬件云母/亚克力。
    pub translucent_backdrop: bool,
    pub surface_material: SurfaceMaterialKind,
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

fn resolve_accent_d2d(accent_spec: &str, dark: bool) -> D2D1_COLOR_F {
    let trimmed = accent_spec.trim();
    let effective = if trimmed.is_empty() { "blue" } else { trimmed };
    let c = resolve_accent_color(effective, dark);
    D2D1_COLOR_F {
        r: clamp_finite_f32(c.r, 0.0, 1.0),
        g: clamp_finite_f32(c.g, 0.0, 1.0),
        b: clamp_finite_f32(c.b, 0.0, 1.0),
        a: 1.0,
    }
}

impl ThemePalette {
    /// 读取 `OverlayThemeHub` 全局视觉快照并构建当前权威调色板；
    /// 已连接主宿主时 100% 跟随全局主题/主题色/五档材质实时热更新，独立无宿主模式优雅回退传入参数。
    pub fn for_runtime(fallback_dark: bool, fallback_accent_hex: &str) -> Self {
        let hub = OverlayThemeHub::global();
        let mut snap = hub.snapshot();
        if !hub.has_host_theme_snapshot() {
            snap.effective_dark = fallback_dark;
            if !fallback_accent_hex.trim().is_empty() {
                snap.accent_id = fallback_accent_hex.trim().to_string();
            }
        }
        Self::from_visual_snapshot(&snap)
    }

    /// 纯函数：从权威 `VisualThemeSnapshot` 确定性派生五档材质 × 深浅 × 强调色 × WCAG AAA 调色板。
    pub fn from_visual_snapshot(snap: &VisualThemeSnapshot) -> Self {
        Self::from_spec_with_material(
            snap.effective_dark,
            &snap.accent_id,
            snap.surface_material,
            &snap.capabilities,
        )
    }

    /// 纯函数（向后兼容旧签名）：以纯净瓷纸实底派生深/浅/高对比度调色板。
    #[allow(dead_code)]
    pub fn from_spec(dark: bool, accent_hex: &str, high_contrast: bool) -> Self {
        let caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment {
                high_contrast,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        Self::from_spec_with_material(dark, accent_hex, SurfaceMaterialKind::Solid, &caps)
    }

    /// 纯函数：按深浅色、强调色（预设 ID 或 `#RRGGBB`）、五档表面材质与运行期能力派生完整令牌。
    pub fn from_spec_with_material(
        dark: bool,
        accent_spec: &str,
        material: SurfaceMaterialKind,
        caps: &RuntimeCapabilitiesSnapshot,
    ) -> Self {
        if caps.high_contrast {
            return Self::high_contrast_palette(dark);
        }

        let accent = resolve_accent_d2d(accent_spec, dark);
        let backdrop_mode = resolve_window_backdrop_mode(material, caps);
        let translucent_backdrop = backdrop_mode != DwmBackdropMode::None;

        let mut pal = match material {
            SurfaceMaterialKind::Warm => Self::warm_paper_palette(dark, accent),
            _ => Self::solid_porcelain_palette(dark, accent),
        };
        pal.surface_material = material;

        if translucent_backdrop {
            pal.translucent_backdrop = true;
            Self::apply_translucent_material_layer(&mut pal, dark, material, accent);
        }
        pal
    }

    fn apply_translucent_material_layer(
        pal: &mut Self,
        dark: bool,
        material: SurfaceMaterialKind,
        accent: D2D1_COLOR_F,
    ) {
        // 底板采用极轻量表面色膜，使 Win11 硬件 Mica / MicaAlt / Acrylic 完整透出；
        // 内部卡片/输入框/选中胶囊用微晶玻璃层叠保证文字清晰高对比。
        let (surface_tint, header_tint, card_tint, card_hover, well_tint, search_active, search_idle) =
            if dark {
                let bg = match material {
                    SurfaceMaterialKind::Acrylic => hex_rgba(0x121620, 0.22),
                    SurfaceMaterialKind::MicaAlt => hex_rgba(0x141824, 0.24),
                    _ => hex_rgba(0x161A24, 0.28), // Mica
                };
                (
                    bg,
                    hex_rgba(0x1D2230, 0.44),
                    hex_rgba(0x222736, 0.64),
                    hex_rgba(0x2B3144, 0.78),
                    hex_rgba(0x181C27, 0.50),
                    hex_rgba(0x232938, 0.76),
                    hex_rgba(0x1C202D, 0.54),
                )
            } else {
                let bg = match material {
                    SurfaceMaterialKind::Acrylic => hex_rgba(0xFAFCFF, 0.16),
                    SurfaceMaterialKind::MicaAlt => hex_rgba(0xF4F7FC, 0.18),
                    _ => hex_rgba(0xFCFDFF, 0.24), // Mica
                };
                (
                    bg,
                    hex_rgba(0xFFFFFF, 0.46),
                    hex_rgba(0xFFFFFF, 0.74),
                    hex_rgba(0xFFFFFF, 0.88),
                    hex_rgba(0xF2F5FA, 0.58),
                    hex_rgba(0xFFFFFF, 0.84),
                    hex_rgba(0xFFFFFF, 0.58),
                )
            };

        pal.canvas_bg = surface_tint;
        pal.qs_bg = surface_tint;
        pal.header_bg = header_tint;
        pal.card_bg = card_tint;
        pal.card_hover_bg = card_hover;
        pal.well_bg = well_tint;
        pal.input_bg = search_active;
        pal.modal_bg = if dark {
            hex_rgba(0x1A1E2A, 0.76)
        } else {
            hex_rgba(0xFFFFFF, 0.80)
        };
        pal.menu_bg = if dark {
            hex_rgba(0x1F2432, 0.92)
        } else {
            hex_rgba(0xFFFFFF, 0.94)
        };
        pal.qs_search_bg = search_active;
        pal.qs_search_idle_bg = search_idle;

        if dark {
            pal.qs_border = hex_rgba(0xFFFFFF, 0.20);
            pal.qs_divider = hex_rgba(0xFFFFFF, 0.15);
            pal.qs_preview_border = hex_rgba(0xFFFFFF, 0.22);
            pal.qs_selected_bg = with_alpha(mix_color(accent, hex_rgb(0x1B2130), 0.48), 0.82);
            pal.qs_hover_bg = hex_rgba(0xFFFFFF, 0.10);
            pal.btn_secondary_bg = hex_rgba(0xFFFFFF, 0.10);
            pal.btn_secondary_hover = hex_rgba(0xFFFFFF, 0.16);
            pal.text_primary = hex_rgb(0xF8FAFC);
            pal.text_secondary = hex_rgb(0xCBD5E1);
            pal.text_muted = hex_rgb(0x94A3B8);
        } else {
            pal.qs_border = hex_rgba(0x18181B, 0.16);
            pal.qs_divider = hex_rgba(0x18181B, 0.12);
            pal.qs_preview_border = hex_rgba(0x18181B, 0.16);
            pal.qs_selected_bg = with_alpha(mix_color(accent, hex_rgb(0xFFFFFF), 0.26), 0.86);
            pal.qs_hover_bg = hex_rgba(0x18181B, 0.07);
            pal.btn_secondary_bg = hex_rgba(0x18181B, 0.08);
            pal.btn_secondary_hover = hex_rgba(0x18181B, 0.14);
            pal.text_primary = hex_rgb(0x0F172A);
            pal.text_secondary = hex_rgb(0x334155);
            pal.text_muted = hex_rgb(0x475569);
        }
    }

    /// 护眼暖纸实底色板（米杏宣纸 / 暖炭咖啡，与 GPUI `WarmPaper` 视觉同源）
    fn warm_paper_palette(dark: bool, accent: D2D1_COLOR_F) -> Self {
        let mut pal = Self::solid_porcelain_palette(dark, accent);
        pal.surface_material = SurfaceMaterialKind::Warm;
        if dark {
            pal.accent_soft_bg = mix_color(accent, hex_rgb(0x211C1A), 0.36);
            pal.accent_pill_bg = mix_color(accent, hex_rgb(0x26201D), 0.42);
            pal.canvas_bg = hex_rgb(0x1E1A18);
            pal.header_bg = hex_rgb(0x26211E);
            pal.card_bg = hex_rgb(0x2A2421);
            pal.card_hover_bg = hex_rgb(0x332C28);
            pal.well_bg = hex_rgb(0x221D1B);
            pal.input_bg = hex_rgb(0x231E1C);
            pal.modal_bg = hex_rgb(0x28221F);
            pal.menu_bg = hex_rgb(0x2D2723);
            pal.border_subtle = hex_rgba(0xFFF3E6, 0.12);
            pal.border_strong = hex_rgba(0xFFF3E6, 0.22);
            pal.divider = hex_rgba(0xFFF3E6, 0.13);
            pal.btn_secondary_bg = hex_rgb(0x342D29);
            pal.btn_secondary_hover = hex_rgb(0x3F3732);
            pal.text_primary = hex_rgb(0xF5EFE8);
            pal.text_secondary = hex_rgb(0xC2B7AB);
            pal.text_muted = hex_rgb(0xA19589);
            pal.qs_bg = hex_rgb(0x211C1A);
            pal.qs_border = hex_rgba(0xFFF3E6, 0.18);
            pal.qs_divider = hex_rgba(0xFFF3E6, 0.14);
            pal.qs_selected_bg = mix_color(accent, hex_rgb(0x28221F), 0.44);
            pal.qs_search_bg = hex_rgb(0x2C2622);
            pal.qs_search_idle_bg = hex_rgb(0x26211E);
            pal.qs_preview_border = hex_rgba(0xFFF3E6, 0.20);
        } else {
            pal.accent_soft_bg = mix_color(accent, hex_rgb(0xFFFDF8), 0.18);
            pal.accent_pill_bg = mix_color(accent, hex_rgb(0xFFFDF8), 0.22);
            pal.canvas_bg = hex_rgb(0xF8F3E8);
            pal.header_bg = hex_rgb(0xEFE8D8);
            pal.card_bg = hex_rgb(0xFFFDF8);
            pal.card_hover_bg = hex_rgb(0xF5EFE2);
            pal.well_bg = hex_rgb(0xEFE8D9);
            pal.input_bg = hex_rgb(0xFFFDF8);
            pal.modal_bg = hex_rgb(0xFFFDF8);
            pal.menu_bg = hex_rgb(0xFFFDF8);
            pal.border_subtle = hex_rgba(0x3B2F23, 0.13);
            pal.border_strong = hex_rgba(0x3B2F23, 0.22);
            pal.divider = hex_rgb(0xDDD2C0);
            pal.btn_secondary_bg = hex_rgb(0xEBE3D3);
            pal.btn_secondary_hover = hex_rgb(0xE0D6C3);
            pal.text_primary = hex_rgb(0x241E19);
            pal.text_secondary = hex_rgb(0x574C41);
            pal.text_muted = hex_rgb(0x6E6255);
            pal.qs_bg = hex_rgb(0xF6F0E4);
            pal.qs_border = hex_rgb(0xD3C7B3);
            pal.qs_divider = hex_rgb(0xDDD2C0);
            pal.qs_selected_bg = mix_color(accent, hex_rgb(0xFFFDF8), 0.22);
            pal.qs_search_bg = hex_rgb(0xFFFDF8);
            pal.qs_search_idle_bg = hex_rgb(0xFAF5EA);
            pal.qs_preview_border = hex_rgb(0xCBBFA9);
        }
        pal
    }

    /// 纯净瓷纸实底色板（Studio Alabaster / Obsidian Atelier）
    fn solid_porcelain_palette(dark: bool, accent: D2D1_COLOR_F) -> Self {
        if dark {
            Self {
                dark: true,
                high_contrast: false,
                translucent_backdrop: false,
                surface_material: SurfaceMaterialKind::Solid,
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
                translucent_backdrop: false,
                surface_material: SurfaceMaterialKind::Solid,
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
                translucent_backdrop: false,
                surface_material: SurfaceMaterialKind::Solid,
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
                translucent_backdrop: false,
                surface_material: SurfaceMaterialKind::Solid,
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
            assert!(!p.translucent_backdrop);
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
    fn five_surface_materials_drive_translucent_and_warm_paper_palettes_consistently() {
        let win11_caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment {
                os_build: 22_631,
                dwm_composition_enabled: true,
                transparency_enabled: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        let win10_caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment {
                os_build: 19_045,
                dwm_composition_enabled: true,
                transparency_enabled: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );

        for dark in [false, true] {
            let solid = ThemePalette::from_spec_with_material(
                dark,
                "violet",
                SurfaceMaterialKind::Solid,
                &win11_caps,
            );
            assert!(!solid.translucent_backdrop);
            assert_eq!(solid.qs_bg.a, 1.0);

            let warm = ThemePalette::from_spec_with_material(
                dark,
                "amber",
                SurfaceMaterialKind::Warm,
                &win11_caps,
            );
            assert!(!warm.translucent_backdrop);
            assert_eq!(warm.qs_bg.a, 1.0);
            // 护眼暖纸红通道应暖于蓝通道，且与纯净瓷纸可区分
            assert!(warm.qs_bg.r > warm.qs_bg.b);
            assert!(contrast_ratio(warm.text_primary, warm.qs_bg) >= 12.0);
            assert!(contrast_ratio(warm.text_secondary, warm.card_bg) >= 6.0);
            assert!(contrast_ratio(warm.text_muted, warm.card_bg) >= 4.5);

            for mat in [
                SurfaceMaterialKind::Mica,
                SurfaceMaterialKind::MicaAlt,
                SurfaceMaterialKind::Acrylic,
            ] {
                let win11_p =
                    ThemePalette::from_spec_with_material(dark, "cyan", mat, &win11_caps);
                assert!(
                    win11_p.translucent_backdrop,
                    "Win11 {mat:?} dark={dark} must enable translucent backdrop"
                );
                assert!(
                    win11_p.qs_bg.a < 0.35,
                    "Win11 {mat:?} dark={dark} qs_bg alpha {} should reveal DWM material",
                    win11_p.qs_bg.a
                );
                assert!(win11_p.card_bg.a > win11_p.qs_bg.a);

                // Win10 必须安全降级为不透明底板
                let win10_p =
                    ThemePalette::from_spec_with_material(dark, "cyan", mat, &win10_caps);
                assert!(!win10_p.translucent_backdrop);
                assert_eq!(win10_p.qs_bg.a, 1.0);
            }
        }
    }

    #[test]
    fn high_contrast_palettes_meet_strict_wcag_aaa_thresholds() {
        for dark in [false, true] {
            let p = ThemePalette::from_spec(dark, "#3b82f6", true);
            assert!(p.high_contrast);
            assert!(!p.translucent_backdrop);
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
        let small = ThemeFonts::from_ui_scale_and_text_scale(0.85, 1.0);
        assert!(small.caption >= 12.0);
        assert!(small.small >= 12.0);
        assert!(small.body >= 12.0);
        assert!(small.row_title >= 12.0);

        let large = ThemeFonts::from_ui_scale_and_text_scale(1.50, 1.0);
        assert!(large.body >= 20.0);
        assert!(large.display >= 29.0);

        let accessible = ThemeFonts::from_ui_scale_and_text_scale(1.0, 1.25);
        assert!(accessible.body >= 17.0);
    }

    #[test]
    fn accent_hex_parsing_handles_custom_and_invalid_inputs_gracefully() {
        let custom = ThemePalette::from_spec(true, "#10b981", false);
        assert!(!custom.high_contrast);
        assert!((custom.accent.g - (0xB9 as f32 / 255.0)).abs() < 0.02);

        let preset = ThemePalette::from_spec(false, "violet", false);
        assert!(preset.accent.b > preset.accent.g);

        let fallback = ThemePalette::from_spec(false, "not-a-color", false);
        assert!(contrast_ratio(fallback.text_on_accent, fallback.accent) >= 3.0);
    }
}

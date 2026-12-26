//! 微晶玻璃 5 档材质调色板、WCAG AAA 高对比度自动切换、6 款宝石强调色与 HUD 视觉令牌 (SSOT)。
//!
//! 100% 保留 `FloatingGlassBar.{h,cpp}`、`CaptureHudPalette.h`、`CaptureHudRimStyle.h`、
//! `ShortcutHintStyle.h` 与 `src/color/accents.rs` 全部历史光学配方，并联动 `t3k-system::capabilities`。

use serde::{Deserialize, Serialize};
use t3k_system::RuntimeCapabilitiesSnapshot;

use crate::types::ColorF;

/// 标准 96 DPI 基准常量。
pub const STANDARD_DPI: f32 = 96.0;
/// WCAG 2.1 AAA 正常文本对比度红线。
pub const WCAG_AAA_CONTRAST_RATIO: f32 = 7.0;
/// 常规主题下强调文字对最不利底板的最低对比度红线。
pub const DEFAULT_ACCENT_TEXT_MIN_CONTRAST: f32 = 5.5;

/// 5 档全局表面材质枚举（与配置键 `/general/surfaceMaterial` 1:1 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceMaterial {
    /// 纯净瓷纸实底（`"solid"`）
    PurePorcelain,
    /// 护眼暖纸实底（`"warm"`）
    WarmPaper,
    /// Windows 11 Mica 轻透材质（`"mica"`）
    #[default]
    Mica,
    /// Windows 11 Mica Alt 深层材质（`"mica_alt"`）
    MicaAlt,
    /// 亚克力光学磨砂材质（`"acrylic"`）
    Acrylic,
}

impl SurfaceMaterial {
    pub const ALL: [Self; 5] = [
        Self::PurePorcelain,
        Self::WarmPaper,
        Self::Mica,
        Self::MicaAlt,
        Self::Acrylic,
    ];

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "solid" | "pure_porcelain" | "porcelain" => Self::PurePorcelain,
            "warm" | "warm_paper" => Self::WarmPaper,
            "mica_alt" | "micaalt" => Self::MicaAlt,
            "acrylic" => Self::Acrylic,
            _ => Self::Mica,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PurePorcelain => "solid",
            Self::WarmPaper => "warm",
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
        }
    }

    /// 返回该材质在明/暗主题下的标准基底色（与 `FloatingGlassBar::surfaceTint` 1:1 对齐）。
    pub const fn surface_tint(self, is_dark: bool) -> ColorF {
        match self {
            Self::PurePorcelain => {
                if is_dark {
                    ColorF::from_hex(0x181A20, 1.0)
                } else {
                    ColorF::from_hex(0xFFFFFF, 1.0)
                }
            }
            Self::WarmPaper => {
                if is_dark {
                    ColorF::from_hex(0x26211F, 1.0)
                } else {
                    ColorF::from_hex(0xFFFDF8, 1.0)
                }
            }
            Self::MicaAlt => {
                if is_dark {
                    ColorF::from_hex(0x161921, 0.955)
                } else {
                    ColorF::from_hex(0xF4F7FC, 0.955)
                }
            }
            Self::Acrylic => {
                if is_dark {
                    ColorF::from_hex(0x151820, 0.905)
                } else {
                    ColorF::from_hex(0xFAFCFF, 0.905)
                }
            }
            Self::Mica => {
                if is_dark {
                    ColorF::from_hex(0x181A20, 0.945)
                } else {
                    ColorF::from_hex(0xFCFDFF, 0.945)
                }
            }
        }
    }

    /// 是否要求不透明窗口表面（解锁 3x ClearType 并防止实底透穿）。
    #[inline]
    pub const fn requires_opaque_window_surface(self) -> bool {
        matches!(self, Self::PurePorcelain | Self::WarmPaper)
    }
}

/// 高频浮层工具栏与右键菜单底板风格枚举（默认 `Solid` 极净实底，可选 `Frosted` 轻磨砂透光）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloatingOverlayStyle {
    #[default]
    Solid,
    Frosted,
}

impl FloatingOverlayStyle {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("frosted") {
            Self::Frosted
        } else {
            Self::Solid
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Frosted => "frosted",
        }
    }
}

/// 纯策略：裁决当前高频浮层是否应构建并折射实时轻磨砂毛玻璃背板。
///
/// 仅当 `!high_contrast && transparency_enabled && overlay_style == Frosted && material != PurePorcelain` 时返回 `true`。
#[inline]
pub const fn should_use_frosted_backdrop(
    overlay_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    high_contrast: bool,
    transparency_enabled: bool,
) -> bool {
    if high_contrast || !transparency_enabled {
        return false;
    }
    if !matches!(overlay_style, FloatingOverlayStyle::Frosted) {
        return false;
    }
    !matches!(material, SurfaceMaterial::PurePorcelain)
}

// ── 6 款现代宝石强调色 SSOT（完整收编 src/color/accents.rs） ──────────────────

/// 强调色预设元数据（在 Per-Monitor ICC 变换前的标准 sRGB 权威真值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccentSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub swatch_hex: u32,
    pub hex: u32,
    pub hover_hex: u32,
    pub light_text_hex: u32,
    pub dark_hex: u32,
    pub dark_hover_hex: u32,
    pub dark_text_hex: u32,
}

pub const ACCENT_PRESETS: &[AccentSpec] = &[
    AccentSpec {
        id: "blue",
        label_zh: "深海蓝",
        swatch_hex: 0x3B82F6,
        hex: 0x2563EB,
        hover_hex: 0x1D4ED8,
        light_text_hex: 0x2563EB,
        dark_hex: 0x3B82F6,
        dark_hover_hex: 0x60A5FA,
        dark_text_hex: 0x60A5FA,
    },
    AccentSpec {
        id: "cyan",
        label_zh: "极光青",
        swatch_hex: 0x06B6D4,
        hex: 0x0891B2,
        hover_hex: 0x0E7490,
        light_text_hex: 0x0891B2,
        dark_hex: 0x06B6D4,
        dark_hover_hex: 0x22D3EE,
        dark_text_hex: 0x22D3EE,
    },
    AccentSpec {
        id: "amber",
        label_zh: "曜石金",
        swatch_hex: 0xF59E0B,
        hex: 0xD97706,
        hover_hex: 0xB45309,
        light_text_hex: 0xB45309,
        dark_hex: 0xF59E0B,
        dark_hover_hex: 0xFBBF24,
        dark_text_hex: 0xFBBF24,
    },
    AccentSpec {
        id: "mint",
        label_zh: "薄荷绿",
        swatch_hex: 0x10B981,
        hex: 0x059669,
        hover_hex: 0x047857,
        light_text_hex: 0x059669,
        dark_hex: 0x10B981,
        dark_hover_hex: 0x34D399,
        dark_text_hex: 0x34D399,
    },
    AccentSpec {
        id: "coral",
        label_zh: "暮霞珊瑚",
        swatch_hex: 0xF43F5E,
        hex: 0xE11D48,
        hover_hex: 0xBE123C,
        light_text_hex: 0xE11D48,
        dark_hex: 0xF43F5E,
        dark_hover_hex: 0xFB7185,
        dark_text_hex: 0xFB7185,
    },
    AccentSpec {
        id: "violet",
        label_zh: "魅紫",
        swatch_hex: 0x8B5CF6,
        hex: 0x7C3AED,
        hover_hex: 0x6D28D9,
        light_text_hex: 0x7C3AED,
        dark_hex: 0x8B5CF6,
        dark_hover_hex: 0xA78BFA,
        dark_text_hex: 0xA78BFA,
    },
];

/// 将历史强调色别名归一为权威 ID（`emerald` -> `mint`, `rose` -> `coral` 等）。
pub fn normalize_accent_id(id: &str) -> &'static str {
    match id.trim().to_ascii_lowercase().as_str() {
        "blue" => "blue",
        "cyan" => "cyan",
        "violet" | "purple" => "violet",
        "mint" | "emerald" | "green" => "mint",
        "amber" | "gold" | "orange" => "amber",
        "coral" | "rose" | "red" => "coral",
        _ => "blue",
    }
}

pub fn find_accent_spec(id: &str) -> AccentSpec {
    let canonical = normalize_accent_id(id);
    ACCENT_PRESETS
        .iter()
        .copied()
        .find(|a| a.id == canonical)
        .unwrap_or(ACCENT_PRESETS[0])
}

/// 解析 `#RRGGBB` 或 `RRGGBB` 十六进制颜色文本为 `ColorF`。
pub fn parse_hex_color(raw: &str) -> Option<ColorF> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let val = u32::from_str_radix(hex, 16).ok()?;
    Some(ColorF::from_hex(val, 1.0))
}

/// 解析强调色预设 ID 或 `#RRGGBB` 自定义色。
pub fn resolve_accent_color(accent_id_or_hex: &str, is_dark: bool) -> ColorF {
    let trimmed = accent_id_or_hex.trim();
    if trimmed.starts_with('#')
        && let Some(c) = parse_hex_color(trimmed)
    {
        return c;
    }
    let spec = find_accent_spec(trimmed);
    let hex = if is_dark { spec.dark_hex } else { spec.hex };
    ColorF::from_hex(hex, 1.0)
}

// ── WCAG 2.1 sRGB 相对亮度与对比度数学引擎 ───────────────────────────────────

#[inline]
pub fn srgb_channel_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
pub fn srgb_relative_luminance(c: ColorF) -> f32 {
    0.2126 * srgb_channel_to_linear(c.r)
        + 0.7152 * srgb_channel_to_linear(c.g)
        + 0.0722 * srgb_channel_to_linear(c.b)
}

/// 将带透明度的前景色按标准 Porter-Duff Source-Over 合成至不透明背景色上。
#[inline]
pub fn composite_over(fg: ColorF, bg: ColorF) -> ColorF {
    let a = fg.a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    ColorF::rgba(
        (fg.r * a + bg.r * inv).clamp(0.0, 1.0),
        (fg.g * a + bg.g * inv).clamp(0.0, 1.0),
        (fg.b * a + bg.b * inv).clamp(0.0, 1.0),
        1.0,
    )
}

/// 计算两个 sRGB 颜色间的 WCAG 2.1 对比度比值（范围 `1.0..=21.0`）。
#[inline]
pub fn wcag_contrast_ratio(a: ColorF, b: ColorF) -> f32 {
    let la = srgb_relative_luminance(a);
    let lb = srgb_relative_luminance(b);
    let hi = la.max(lb);
    let lo = la.min(lb);
    (hi + 0.05) / (lo + 0.05)
}

/// 为任意背景色选择高可读性纯黑/纯白文字墨水色。
#[inline]
pub fn contrasting_ink(bg: ColorF) -> ColorF {
    if srgb_relative_luminance(bg) > 0.32 {
        ColorF::BLACK
    } else {
        ColorF::WHITE
    }
}

/// 保障任意品牌或自定义强调字色在目标底板上恒定达到 WCAG 目标对比度（默认 `>= 5.5:1`）。
pub fn ensure_accessible_accent_text(
    accent: ColorF,
    surface_bg: ColorF,
    is_dark: bool,
    min_contrast: f32,
) -> ColorF {
    let target = min_contrast.clamp(1.0, 21.0);
    let alpha = if accent.a > 0.0 {
        accent.a.clamp(0.0, 1.0)
    } else {
        0.98
    };
    let bg = surface_bg.clamped().with_alpha(1.0);
    let base = accent.clamped().with_alpha(alpha);

    if wcag_contrast_ratio(base, bg) >= target {
        return base;
    }

    let blend_at = |t: f32| -> ColorF {
        if is_dark {
            ColorF::rgba(
                (base.r + (1.0 - base.r) * t).clamp(0.0, 1.0),
                (base.g + (1.0 - base.g) * t).clamp(0.0, 1.0),
                (base.b + (1.0 - base.b) * t).clamp(0.0, 1.0),
                alpha,
            )
        } else {
            let keep = 1.0 - t;
            ColorF::rgba(
                (base.r * keep).clamp(0.0, 1.0),
                (base.g * keep).clamp(0.0, 1.0),
                (base.b * keep).clamp(0.0, 1.0),
                alpha,
            )
        }
    };

    if wcag_contrast_ratio(blend_at(1.0), bg) < target {
        return contrasting_ink(bg).with_alpha(alpha);
    }

    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        if wcag_contrast_ratio(blend_at(mid), bg) >= target {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend_at(hi)
}

// ── CaptureHudPalette 双层语义静态令牌 (1:1 对齐 CaptureHudPalette.h) ─────────

/// 截图与录屏全域双层语义微晶视觉令牌常量集。
pub struct CaptureHudPalette;

impl CaptureHudPalette {
    pub const PANEL_BG: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 1.0);
    pub const PANEL_OUTER_BORDER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.12);
    pub const PANEL_INNER_HIGHLIGHT: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.92);

    pub const GRIP_DOT_IDLE: ColorF = ColorF::rgba(0.392, 0.455, 0.545, 0.56);
    pub const GRIP_DOT_HOVER: ColorF = ColorF::rgba(0.118, 0.161, 0.231, 0.88);

    pub const SIZE_HUD_BG: ColorF = ColorF::rgba(0.992, 0.994, 0.998, 0.96);
    pub const SIZE_HUD_HOVER_BG: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.99);
    pub const SIZE_HUD_BORDER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.14);
    pub const SIZE_HUD_HOVER_BORDER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.26);
    pub const SIZE_HUD_DIVIDER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.11);

    pub const LOUPE_INFO_BG: ColorF = ColorF::rgba(0.047, 0.055, 0.075, 0.91);
    pub const LOUPE_CROSSHAIR_BAND: ColorF = ColorF::rgba(0.231, 0.510, 0.965, 0.34);
    pub const LOUPE_PRIMARY_TEXT: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.98);
    pub const LOUPE_SECONDARY_TEXT: ColorF = ColorF::rgba(0.910, 0.930, 0.965, 0.92);
    pub const LOUPE_KEYCAP_BG: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.96);
    pub const LOUPE_KEYCAP_TEXT: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 1.0);
    pub const MINT_TOAST_BG: ColorF = ColorF::rgba(0.063, 0.725, 0.506, 0.30);
    pub const MINT_TOAST_BORDER: ColorF = ColorF::rgba(0.133, 0.827, 0.596, 0.68);
    pub const MINT_TOAST_TEXT: ColorF = ColorF::rgba(0.720, 0.980, 0.855, 1.0);

    pub const SHORTCUT_PANEL_BG: ColorF = ColorF::rgb_u8(11, 13, 17, 0.90);
    pub const SHORTCUT_PANEL_OUTER_BORDER: ColorF = ColorF::rgba(0.0, 0.0, 0.0, 0.52);
    pub const SHORTCUT_PANEL_BORDER: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.14);
    pub const SHORTCUT_KEY_BG: ColorF = ColorF::rgb_u8(30, 34, 42, 0.96);
    pub const SHORTCUT_KEY_BEVEL: ColorF = ColorF::rgba(0.0, 0.0, 0.0, 0.55);
    pub const SHORTCUT_KEY_BORDER: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.22);
    pub const SHORTCUT_KEY_TEXT: ColorF = ColorF::WHITE;
    pub const SHORTCUT_LABEL_TEXT: ColorF = ColorF::rgb_u8(248, 250, 252, 0.96);
    pub const SHORTCUT_DIVIDER: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.18);

    pub const PRIMARY_TEXT: ColorF = ColorF::rgb_u8(20, 20, 24, 0.99);
    pub const SECONDARY_TEXT: ColorF = ColorF::rgb_u8(51, 65, 85, 0.96);
    pub const MUTED_TEXT: ColorF = ColorF::rgb_u8(82, 82, 91, 0.92);

    pub const CHIP_ACCENT_BG: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.08);
    pub const CHIP_HOVER_BG: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.13);
    pub const CHIP_ACCENT_BORDER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.15);
    pub const CHIP_HOVER_BORDER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.24);
    pub const CHIP_ACCENT_TEXT: ColorF = ColorF::rgba(0.118, 0.161, 0.231, 0.96);
    pub const TOGGLE_ON_BG: ColorF = ColorF::rgba(0.118, 0.161, 0.231, 0.95);
    pub const TOGGLE_OFF_BG: ColorF = ColorF::rgba(0.796, 0.835, 0.882, 0.92);

    pub const SELECTION_SOFT_HALO: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.13);
    pub const SELECTION_OUTER_FRAME: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.27);
    pub const SELECTION_INNER_FRAME: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.97);
    pub const HANDLE_SHADOW: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.19);
    pub const HANDLE_FILL: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.99);
    pub const HANDLE_BORDER: ColorF = ColorF::rgba(0.118, 0.161, 0.231, 0.56);
    pub const HANDLE_BORDER_HOVER: ColorF = ColorF::rgba(0.059, 0.090, 0.165, 0.84);
    pub const SMART_ALIGNMENT_GUIDE: ColorF = ColorF::rgba(0.231, 0.510, 0.965, 0.78);

    pub const RECORD_CORAL_PRIMARY: ColorF = ColorF::rgba(0.937, 0.267, 0.267, 0.98);
    pub const RECORD_CORAL_HOVER: ColorF = ColorF::rgba(0.863, 0.149, 0.149, 1.0);
    pub const RECORD_CORAL_SOFT_BG: ColorF = ColorF::rgba(0.937, 0.267, 0.267, 0.12);
}

// ── 全天候明暗自适应双层微晶白边令牌 (1:1 对齐 CaptureHudRimStyle.h) ──────────

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CaptureHudRimTokens {
    pub outer_offset: f32,
    pub outer_stroke: f32,
    pub outer_hairline_color: ColorF,
    pub inner_inset: f32,
    pub inner_stroke: f32,
    pub inner_top_white: ColorF,
    pub inner_mid_white: ColorF,
    pub inner_bottom_white: ColorF,
}

impl CaptureHudRimTokens {
    pub const fn for_loupe() -> Self {
        Self {
            outer_offset: 0.58,
            outer_stroke: 1.00,
            outer_hairline_color: ColorF::rgb_u8(15, 23, 42, 0.25),
            inner_inset: 0.45,
            inner_stroke: 1.25,
            inner_top_white: ColorF::rgba(1.0, 1.0, 1.0, 0.97),
            inner_mid_white: ColorF::rgba(1.0, 1.0, 1.0, 0.92),
            inner_bottom_white: ColorF::rgb_u8(244, 247, 252, 0.86),
        }
    }

    pub const fn for_dark_hud(emphasized: bool) -> Self {
        Self {
            outer_offset: 0.55,
            outer_stroke: 0.95,
            outer_hairline_color: ColorF::rgb_u8(15, 23, 42, 0.22),
            inner_inset: 0.42,
            inner_stroke: if emphasized { 1.25 } else { 1.15 },
            inner_top_white: ColorF::rgba(1.0, 1.0, 1.0, if emphasized { 0.96 } else { 0.86 }),
            inner_mid_white: ColorF::rgb_u8(248, 250, 252, if emphasized { 0.86 } else { 0.72 }),
            inner_bottom_white: ColorF::rgb_u8(232, 238, 246, if emphasized { 0.78 } else { 0.62 }),
        }
    }

    pub const fn for_glass_bar(is_dark: bool) -> Self {
        if is_dark {
            return Self::for_dark_hud(false);
        }
        Self {
            outer_offset: 0.52,
            outer_stroke: 0.90,
            outer_hairline_color: ColorF::rgb_u8(71, 85, 105, 0.20),
            inner_inset: 0.45,
            inner_stroke: 1.15,
            inner_top_white: ColorF::rgba(1.0, 1.0, 1.0, 0.98),
            inner_mid_white: ColorF::rgba(1.0, 1.0, 1.0, 0.92),
            inner_bottom_white: ColorF::rgb_u8(248, 250, 252, 0.86),
        }
    }
}

// ── 快捷键指引逻辑度量 SSOT (1:1 对齐 ShortcutHintStyle.h) ─────────────────────

/// 快捷键指引 96-DPI 逻辑像素度量常量集。
pub struct ShortcutHintMetrics;

impl ShortcutHintMetrics {
    pub const BASE_KEY_FONT: f32 = 15.0;
    pub const BASE_LABEL_FONT: f32 = 15.5;
    pub const BASE_HEADER_FONT: f32 = 15.0;
    pub const BASE_BADGE_FONT: f32 = 12.0;
    pub const BASE_KEY_HEIGHT: f32 = 32.0;
    pub const COMPACT_KEY_FONT: f32 = 14.0;
    pub const COMPACT_LABEL_FONT: f32 = 14.5;
    pub const COMPACT_KEY_HEIGHT: f32 = 26.0;
    pub const COMPACT_KEY_MIN_WIDTH: f32 = 26.0;
    pub const COMPACT_KEY_PAD_X: f32 = 8.0;
    pub const COMPACT_KEY_CORNER_RADIUS: f32 = 6.0;
    pub const COMPACT_PAD_X: f32 = 15.0;
    pub const COMPACT_PAD_Y: f32 = 8.0;
    pub const COMPACT_CORNER_RADIUS: f32 = 12.0;
    pub const COMPACT_LABEL_GAP: f32 = 6.5;
    pub const COMPACT_ITEM_GAP: f32 = 16.0;
    pub const COMPACT_DOT_RADIUS: f32 = 1.6;
    pub const COMPACT_TOGGLE_GAP: f32 = 11.0;
    pub const COMPACT_CHIP_PAD_X: f32 = 8.0;
    pub const COMPACT_CHIP_HEIGHT: f32 = 26.0;
    pub const COMPACT_CHIP_CORNER_RADIUS: f32 = 7.0;
    pub const COMPACT_SHADOW_PADDING: f32 = 8.0;
    pub const BASE_KEY_MIN_WIDTH: f32 = 50.0;
    pub const BASE_HEADER_HEIGHT: f32 = 28.0;
    pub const BASE_HEADER_BOTTOM_GAP: f32 = 14.0;
    pub const BASE_HORIZONTAL_PADDING: f32 = 20.0;
    pub const BASE_VERTICAL_PADDING: f32 = 18.0;
    pub const BASE_KEY_HORIZONTAL_PADDING: f32 = 16.0;
    pub const BASE_ITEM_GAP: f32 = 16.0;
    pub const BASE_LABEL_GAP: f32 = 16.0;
    pub const BASE_ROW_GAP: f32 = 12.0;
    pub const BASE_COLUMN_GAP: f32 = 30.0;
    pub const BASE_CORNER_RADIUS: f32 = 16.0;
    pub const BASE_KEY_CORNER_RADIUS: f32 = 8.0;
    pub const BASE_SCREEN_MARGIN: f32 = 24.0;
    pub const BASE_SHADOW_PADDING: f32 = 12.0;
    pub const TWO_COLUMN_MIN_ITEMS: usize = 5;

    #[inline]
    pub fn scale_for_dpi(dpi: u32) -> f32 {
        if dpi == 0 {
            1.0
        } else {
            ((dpi as f32) / STANDARD_DPI).clamp(1.0, 5.0)
        }
    }
}

// ── 动态微晶调色板 ThemePalette（5 档材质 + WCAG AAA 高对比度自动切换）─────────

/// 全仓微晶玻璃浮层统一语义调色板（1:1 对齐 `FloatingGlassBar::ThemePalette`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub is_high_contrast: bool,
    pub material: SurfaceMaterial,
    pub accent: ColorF,
    pub on_accent: ColorF,
    pub accent_soft_bg: ColorF,
    pub accent_hover_bg: ColorF,
    pub accent_border: ColorF,
    pub accent_text: ColorF,
    pub panel_bg: ColorF,
    pub panel_hover_bg: ColorF,
    pub panel_border: ColorF,
    pub panel_outer_border: ColorF,
    pub panel_hover_border: ColorF,
    pub panel_inner_highlight: ColorF,
    pub primary_text: ColorF,
    pub secondary_text: ColorF,
    pub muted_text: ColorF,
    pub icon_default: ColorF,
    pub icon_hover: ColorF,
    pub divider: ColorF,
    pub hover_bg: ColorF,
    pub press_bg: ColorF,
    pub danger_soft_bg: ColorF,
    pub danger_text: ColorF,
    pub chip_bg: ColorF,
    pub chip_hover_bg: ColorF,
    pub chip_border: ColorF,
    pub chip_hover_border: ColorF,
    pub chip_text: ColorF,
    pub grip_dot_idle: ColorF,
    pub grip_dot_hover: ColorF,
    pub toggle_on_bg: ColorF,
    pub toggle_off_bg: ColorF,
}

impl ThemePalette {
    /// 联动 `t3k-system::RuntimeCapabilitiesSnapshot` 自动推导当前调色板（高对比度自动切换 WCAG AAA）。
    pub fn resolve_with_capabilities(
        is_dark: bool,
        caps: &RuntimeCapabilitiesSnapshot,
        material: SurfaceMaterial,
        accent_id_or_hex: &str,
    ) -> Self {
        Self::resolve_for_state(is_dark, caps.high_contrast, material, accent_id_or_hex)
    }

    /// 离线确定性调色板推导入口（支持 5 档材质 × 深浅主题 × WCAG AAA 高对比度 × 任意品牌/自定义强调色）。
    pub fn resolve_for_state(
        is_dark: bool,
        high_contrast: bool,
        material: SurfaceMaterial,
        accent_id_or_hex: &str,
    ) -> Self {
        if high_contrast {
            return if is_dark {
                Self {
                    is_dark: true,
                    is_high_contrast: true,
                    material: SurfaceMaterial::PurePorcelain,
                    accent: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    on_accent: ColorF::BLACK,
                    accent_soft_bg: ColorF::rgba(0.22, 0.20, 0.0, 1.0),
                    accent_hover_bg: ColorF::rgba(0.32, 0.28, 0.0, 1.0),
                    accent_border: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    accent_text: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    panel_bg: ColorF::BLACK,
                    panel_hover_bg: ColorF::rgba(0.14, 0.14, 0.14, 1.0),
                    panel_border: ColorF::WHITE,
                    panel_outer_border: ColorF::WHITE,
                    panel_hover_border: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    panel_inner_highlight: ColorF::WHITE,
                    primary_text: ColorF::WHITE,
                    secondary_text: ColorF::rgba(0.90, 0.90, 0.90, 1.0),
                    muted_text: ColorF::rgba(0.80, 0.80, 0.80, 1.0),
                    icon_default: ColorF::WHITE,
                    icon_hover: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    divider: ColorF::WHITE,
                    hover_bg: ColorF::rgba(0.18, 0.18, 0.18, 1.0),
                    press_bg: ColorF::rgba(0.26, 0.26, 0.26, 1.0),
                    danger_soft_bg: ColorF::rgba(0.30, 0.0, 0.0, 1.0),
                    danger_text: ColorF::rgba(1.0, 0.45, 0.45, 1.0),
                    chip_bg: ColorF::BLACK,
                    chip_hover_bg: ColorF::rgba(0.18, 0.18, 0.18, 1.0),
                    chip_border: ColorF::WHITE,
                    chip_hover_border: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    chip_text: ColorF::WHITE,
                    grip_dot_idle: ColorF::rgba(0.85, 0.85, 0.85, 1.0),
                    grip_dot_hover: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    toggle_on_bg: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                    toggle_off_bg: ColorF::rgba(0.25, 0.25, 0.25, 1.0),
                }
            } else {
                Self {
                    is_dark: false,
                    is_high_contrast: true,
                    material: SurfaceMaterial::PurePorcelain,
                    accent: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    on_accent: ColorF::WHITE,
                    accent_soft_bg: ColorF::rgba(0.88, 0.92, 1.0, 1.0),
                    accent_hover_bg: ColorF::rgba(0.80, 0.87, 1.0, 1.0),
                    accent_border: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    accent_text: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    panel_bg: ColorF::WHITE,
                    panel_hover_bg: ColorF::rgba(0.90, 0.90, 0.90, 1.0),
                    panel_border: ColorF::BLACK,
                    panel_outer_border: ColorF::BLACK,
                    panel_hover_border: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    panel_inner_highlight: ColorF::BLACK,
                    primary_text: ColorF::BLACK,
                    secondary_text: ColorF::rgba(0.12, 0.12, 0.12, 1.0),
                    muted_text: ColorF::rgba(0.20, 0.20, 0.20, 1.0),
                    icon_default: ColorF::BLACK,
                    icon_hover: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    divider: ColorF::BLACK,
                    hover_bg: ColorF::rgba(0.88, 0.88, 0.88, 1.0),
                    press_bg: ColorF::rgba(0.80, 0.80, 0.80, 1.0),
                    danger_soft_bg: ColorF::rgba(1.0, 0.88, 0.88, 1.0),
                    danger_text: ColorF::rgba(0.60, 0.0, 0.0, 1.0),
                    chip_bg: ColorF::WHITE,
                    chip_hover_bg: ColorF::rgba(0.88, 0.88, 0.88, 1.0),
                    chip_border: ColorF::BLACK,
                    chip_hover_border: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    chip_text: ColorF::BLACK,
                    grip_dot_idle: ColorF::rgba(0.20, 0.20, 0.20, 1.0),
                    grip_dot_hover: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    toggle_on_bg: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
                    toggle_off_bg: ColorF::rgba(0.75, 0.75, 0.75, 1.0),
                }
            };
        }

        let accent = resolve_accent_color(accent_id_or_hex, is_dark);
        let panel_bg = material.surface_tint(is_dark);
        let on_accent = contrasting_ink(accent);

        // 双向最不利走廊底色保底校验：深色按压纯白网页最亮上界 #282B33，浅色按压纯黑幕布最暗下界 #E6E9EE
        let corridor_worst = if is_dark {
            ColorF::from_hex(0x282B33, 1.0)
        } else {
            ColorF::from_hex(0xE6E9EE, 1.0)
        };
        let accent_ref_bg = if (is_dark
            && srgb_relative_luminance(corridor_worst) > srgb_relative_luminance(panel_bg))
            || (!is_dark
                && srgb_relative_luminance(corridor_worst) < srgb_relative_luminance(panel_bg))
        {
            corridor_worst
        } else {
            panel_bg
        };

        if is_dark {
            let lifted_accent = ColorF::rgba(
                (accent.r * 0.62 + 0.38).min(1.0),
                (accent.g * 0.62 + 0.38).min(1.0),
                (accent.b * 0.62 + 0.38).min(1.0),
                0.98,
            );
            let accent_text = ensure_accessible_accent_text(
                lifted_accent,
                accent_ref_bg,
                true,
                DEFAULT_ACCENT_TEXT_MIN_CONTRAST,
            );
            let panel_border = ColorF::rgba(1.0, 1.0, 1.0, 0.11);
            Self {
                is_dark: true,
                is_high_contrast: false,
                material,
                accent,
                on_accent,
                accent_soft_bg: accent.with_alpha(0.20),
                accent_hover_bg: accent.with_alpha(0.30),
                accent_border: accent.with_alpha(0.56),
                accent_text,
                panel_bg,
                panel_hover_bg: ColorF::rgb_u8(31, 34, 44, 0.98),
                panel_border,
                panel_outer_border: panel_border,
                panel_hover_border: ColorF::rgba(1.0, 1.0, 1.0, 0.22),
                panel_inner_highlight: ColorF::rgba(1.0, 1.0, 1.0, 0.18),
                primary_text: ColorF::rgb_u8(248, 250, 252, 0.98),
                secondary_text: ColorF::rgb_u8(203, 213, 225, 0.92),
                muted_text: ColorF::rgb_u8(166, 180, 200, 0.92),
                icon_default: ColorF::rgb_u8(228, 232, 240, 0.92),
                icon_hover: ColorF::WHITE,
                divider: ColorF::rgba(1.0, 1.0, 1.0, 0.14),
                hover_bg: ColorF::rgba(1.0, 1.0, 1.0, 0.095),
                press_bg: ColorF::rgba(1.0, 1.0, 1.0, 0.16),
                danger_soft_bg: ColorF::rgb_u8(244, 63, 94, 0.22),
                danger_text: ColorF::rgb_u8(254, 180, 190, 0.98),
                chip_bg: ColorF::rgba(1.0, 1.0, 1.0, 0.075),
                chip_hover_bg: ColorF::rgba(1.0, 1.0, 1.0, 0.135),
                chip_border: ColorF::rgba(1.0, 1.0, 1.0, 0.14),
                chip_hover_border: ColorF::rgba(1.0, 1.0, 1.0, 0.26),
                chip_text: ColorF::rgb_u8(241, 245, 249, 0.96),
                grip_dot_idle: ColorF::rgb_u8(160, 170, 188, 0.44),
                grip_dot_hover: ColorF::rgb_u8(248, 250, 252, 0.90),
                toggle_on_bg: accent.with_alpha(0.95),
                toggle_off_bg: ColorF::rgb_u8(66, 74, 90, 0.90),
            }
        } else {
            let accent_text = ensure_accessible_accent_text(
                accent.with_alpha(0.98),
                accent_ref_bg,
                false,
                DEFAULT_ACCENT_TEXT_MIN_CONTRAST,
            );
            let panel_border = CaptureHudPalette::PANEL_OUTER_BORDER;
            Self {
                is_dark: false,
                is_high_contrast: false,
                material,
                accent,
                on_accent,
                accent_soft_bg: accent.with_alpha(0.13),
                accent_hover_bg: accent.with_alpha(0.20),
                accent_border: accent.with_alpha(0.44),
                accent_text,
                panel_bg,
                panel_hover_bg: CaptureHudPalette::SIZE_HUD_HOVER_BG,
                panel_border,
                panel_outer_border: panel_border,
                panel_hover_border: CaptureHudPalette::SIZE_HUD_HOVER_BORDER,
                panel_inner_highlight: CaptureHudPalette::PANEL_INNER_HIGHLIGHT,
                primary_text: CaptureHudPalette::PRIMARY_TEXT,
                secondary_text: CaptureHudPalette::SECONDARY_TEXT,
                muted_text: CaptureHudPalette::MUTED_TEXT,
                icon_default: ColorF::rgb_u8(24, 24, 27, 0.95),
                icon_hover: ColorF::rgb_u8(9, 9, 11, 1.0),
                divider: ColorF::rgb_u8(15, 23, 42, 0.145),
                hover_bg: ColorF::rgb_u8(15, 23, 42, 0.068),
                press_bg: ColorF::rgb_u8(15, 23, 42, 0.12),
                danger_soft_bg: ColorF::rgb_u8(239, 68, 68, 0.12),
                danger_text: ColorF::rgb_u8(185, 28, 28, 0.98),
                chip_bg: CaptureHudPalette::CHIP_ACCENT_BG,
                chip_hover_bg: CaptureHudPalette::CHIP_HOVER_BG,
                chip_border: CaptureHudPalette::CHIP_ACCENT_BORDER,
                chip_hover_border: CaptureHudPalette::CHIP_HOVER_BORDER,
                chip_text: CaptureHudPalette::CHIP_ACCENT_TEXT,
                grip_dot_idle: CaptureHudPalette::GRIP_DOT_IDLE,
                grip_dot_hover: CaptureHudPalette::GRIP_DOT_HOVER,
                toggle_on_bg: accent.with_alpha(0.95),
                toggle_off_bg: CaptureHudPalette::TOGGLE_OFF_BG,
            }
        }
    }

    /// 供每屏 ICC 色彩管线批量读取/写回 UI 语义 RGB 槽位（绝不改变 Alpha）。
    pub(crate) fn ui_color_slots_mut(&mut self) -> [&mut ColorF; 29] {
        [
            &mut self.accent,
            &mut self.accent_text,
            &mut self.accent_soft_bg,
            &mut self.accent_hover_bg,
            &mut self.accent_border,
            &mut self.on_accent,
            &mut self.primary_text,
            &mut self.secondary_text,
            &mut self.muted_text,
            &mut self.icon_default,
            &mut self.icon_hover,
            &mut self.panel_bg,
            &mut self.panel_hover_bg,
            &mut self.toggle_on_bg,
            &mut self.toggle_off_bg,
            &mut self.chip_text,
            &mut self.danger_text,
            &mut self.danger_soft_bg,
            &mut self.panel_border,
            &mut self.panel_hover_border,
            &mut self.panel_inner_highlight,
            &mut self.divider,
            &mut self.hover_bg,
            &mut self.press_bg,
            &mut self.chip_bg,
            &mut self.chip_hover_bg,
            &mut self.chip_border,
            &mut self.chip_hover_border,
            &mut self.grip_dot_idle,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_system::{RawRuntimeEnvironment, RuntimeChaosOverrides, resolve_runtime_capabilities};

    #[test]
    fn high_contrast_palettes_strictly_meet_wcag_aaa_seven_to_one_contrast() {
        let raw = RawRuntimeEnvironment {
            high_contrast: true,
            ..Default::default()
        };
        let hc_caps = resolve_runtime_capabilities(&raw, &RuntimeChaosOverrides::default());

        for is_dark in [false, true] {
            for material in SurfaceMaterial::ALL {
                let pal = ThemePalette::resolve_with_capabilities(is_dark, &hc_caps, material, "amber");
                assert!(pal.is_high_contrast);
                assert_eq!(pal.panel_bg.a, 1.0);

                let checks = [
                    ("primary_text", pal.primary_text, pal.panel_bg),
                    ("secondary_text", pal.secondary_text, pal.panel_bg),
                    ("muted_text", pal.muted_text, pal.panel_bg),
                    ("icon_default", pal.icon_default, pal.panel_bg),
                    ("icon_hover", pal.icon_hover, pal.panel_bg),
                    ("accent_text", pal.accent_text, pal.panel_bg),
                    ("danger_text", pal.danger_text, pal.panel_bg),
                    ("chip_text", pal.chip_text, pal.chip_bg),
                    ("on_accent", pal.on_accent, pal.accent),
                    ("panel_border", pal.panel_border, pal.panel_bg),
                ];

                for (name, fg, bg) in checks {
                    let ratio = wcag_contrast_ratio(fg, bg);
                    assert!(
                        ratio >= WCAG_AAA_CONTRAST_RATIO,
                        "WCAG AAA violated for {name} (dark={is_dark}, material={material:?}): ratio={ratio:.2} < 7.0"
                    );
                }
            }
        }
    }

    #[test]
    fn all_five_materials_and_six_accents_meet_accessible_accent_contrast() {
        for is_dark in [false, true] {
            for material in SurfaceMaterial::ALL {
                for spec in ACCENT_PRESETS {
                    let pal = ThemePalette::resolve_for_state(is_dark, false, material, spec.id);
                    let ratio = wcag_contrast_ratio(pal.accent_text, pal.panel_bg);
                    assert!(
                        ratio >= DEFAULT_ACCENT_TEXT_MIN_CONTRAST - 0.05,
                        "accent={} dark={} material={:?} contrast={ratio:.2}",
                        spec.id,
                        is_dark,
                        material
                    );
                }
                // 极端亮黄自定义强调色也必须被自动拉回高对比度
                let extreme = ThemePalette::resolve_for_state(is_dark, false, material, "#FFFF00");
                assert!(
                    wcag_contrast_ratio(extreme.accent_text, extreme.panel_bg)
                        >= DEFAULT_ACCENT_TEXT_MIN_CONTRAST - 0.05
                );
            }
        }
    }

    #[test]
    fn frosted_backdrop_policy_respects_high_contrast_and_solid_material() {
        assert!(!should_use_frosted_backdrop(
            FloatingOverlayStyle::Solid,
            SurfaceMaterial::Mica,
            false,
            true
        ));
        assert!(!should_use_frosted_backdrop(
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::PurePorcelain,
            false,
            true
        ));
        assert!(!should_use_frosted_backdrop(
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::Acrylic,
            true,
            true
        ));
        assert!(!should_use_frosted_backdrop(
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::Acrylic,
            false,
            false
        ));
        assert!(should_use_frosted_backdrop(
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::Acrylic,
            false,
            true
        ));
    }
}

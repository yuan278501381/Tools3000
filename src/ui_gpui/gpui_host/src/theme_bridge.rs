// ─────────────────────────────────────────────────────────────────────────────
// theme_bridge.rs — 『Luminous Craft 澄澈工坊』世界级双主题材质色板与 GPUI Kit 桥接
//
// 视觉准则：
//   - 浅色『Alabaster Atelier』：温润雾灰画布 (#F3F4F8) + 丝绒石板侧栏 (#EAEDF3)
//     + 纯白浮起卡片 (#FFFFFF) 配合真实双层弥散阴影，彻底告别死白惨白与硬框噪音；
//   - 深色『Obsidian Glass』：深邃碳蓝夜空 (#0B0E14) + 微亮石墨侧栏 (#0F131C)
//     + 浮雕微晶卡片 (#141A26) 配合顶部 1px 微光高光边与环境深投影；
//   - 每次切换主题/强调色强制执行 `theme.tokens = ThemeTokens::from(&theme.colors)`，
//     确保全套 gpui-component 0.13 控件 100% 同步零漂移。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{hsla, rgb, rgba, App, Hsla, SharedString, Window};
use tools3000_design_tokens::{find_bundled_noto_sans_sc_font, typography};

#[derive(Debug, Clone, Copy)]
pub struct AccentSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub hex: u32,
    pub hover_hex: u32,
    pub grad_end_hex: u32,
}

pub const ACCENT_PRESETS: &[AccentSpec] = &[
    AccentSpec { id: "blue",    label_zh: "深海蓝", hex: 0x2563EB, hover_hex: 0x1D4ED8, grad_end_hex: 0x4F46E5 },
    AccentSpec { id: "cyan",    label_zh: "冰川青", hex: 0x0891B2, hover_hex: 0x0E7490, grad_end_hex: 0x0284C7 },
    AccentSpec { id: "violet",  label_zh: "极光紫", hex: 0x7C3AED, hover_hex: 0x6D28D9, grad_end_hex: 0x4F46E5 },
    AccentSpec { id: "emerald", label_zh: "翡翠绿", hex: 0x059669, hover_hex: 0x047857, grad_end_hex: 0x0D9488 },
    AccentSpec { id: "amber",   label_zh: "琥珀橙", hex: 0xD97706, hover_hex: 0xB45309, grad_end_hex: 0xEA580C },
    AccentSpec { id: "rose",    label_zh: "绯红玫", hex: 0xE11D48, hover_hex: 0xBE123C, grad_end_hex: 0xDB2777 },
];

pub fn find_accent_spec(id: &str) -> AccentSpec {
    ACCENT_PRESETS
        .iter()
        .copied()
        .find(|a| a.id.eq_ignore_ascii_case(id))
        .unwrap_or(ACCENT_PRESETS[0])
}

#[inline]
pub fn hex_alpha(hex: u32, alpha_u8: u8) -> Hsla {
    Hsla::from(rgba((hex << 8) | (alpha_u8 as u32)))
}

#[derive(Debug, Clone, Copy)]
pub struct GpuiPalette {
    pub dark: bool,
    pub window_bg: Hsla,
    pub titlebar_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub surface_bg: Hsla,
    pub surface_elevated: Hsla,
    pub surface_hover: Hsla,
    pub input_bg: Hsla,
    pub border_hairline: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    #[allow(dead_code)]
    pub highlight_top: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent_hex: u32,
    pub accent_grad_end_hex: u32,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_grad_end: Hsla,
    pub accent_soft: Hsla,
    #[allow(dead_code)]
    pub accent_glow: Hsla,
    pub accent_border: Hsla,
    pub on_accent: Hsla,
    pub kbd_bg: Hsla,
    pub kbd_border: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

impl GpuiPalette {
    pub fn from_tokens(dark: bool, accent_id: &str) -> Self {
        let spec = find_accent_spec(accent_id);
        let accent_hex = if dark {
            match spec.id {
                "blue" => 0x3B82F6,
                "cyan" => 0x06B6D4,
                "violet" => 0x8B5CF6,
                "emerald" => 0x10B981,
                "amber" => 0xF59E0B,
                "rose" => 0xF43F5E,
                _ => 0x3B82F6,
            }
        } else {
            spec.hex
        };
        let accent_hover_hex = if dark {
            match spec.id {
                "blue" => 0x2563EB,
                "cyan" => 0x0891B2,
                "violet" => 0x7C3AED,
                "emerald" => 0x059669,
                "amber" => 0xD97706,
                "rose" => 0xE11D48,
                _ => 0x2563EB,
            }
        } else {
            spec.hover_hex
        };

        let accent = Hsla::from(rgb(accent_hex));
        let accent_hover = Hsla::from(rgb(accent_hover_hex));
        let accent_grad_end = Hsla::from(rgb(spec.grad_end_hex));
        let on_accent = Hsla::from(rgb(0xFFFFFF));

        if dark {
            Self {
                dark: true,
                window_bg: Hsla::from(rgb(0x0B0E14)),
                titlebar_bg: Hsla::from(rgb(0x0D1119)),
                sidebar_bg: Hsla::from(rgb(0x0F131C)),
                surface_bg: Hsla::from(rgb(0x151B27)),
                surface_elevated: Hsla::from(rgb(0x1C2333)),
                surface_hover: Hsla::from(rgb(0x21293B)),
                input_bg: Hsla::from(rgb(0x111622)),
                border_hairline: hsla(0.6, 0.25, 0.85, 0.06),
                border_subtle: hsla(0.6, 0.25, 0.85, 0.09),
                border_strong: hsla(0.6, 0.25, 0.85, 0.16),
                highlight_top: hsla(0.0, 0.0, 1.0, 0.07),
                text_primary: Hsla::from(rgb(0xF1F5F9)),
                text_secondary: Hsla::from(rgb(0x9AA6BC)),
                text_muted: Hsla::from(rgb(0x69768D)),
                accent_hex,
                accent_grad_end_hex: spec.grad_end_hex,
                accent,
                accent_hover,
                accent_grad_end,
                accent_soft: hex_alpha(accent_hex, 0x26),
                accent_glow: hex_alpha(accent_hex, 0x1A),
                accent_border: hex_alpha(accent_hex, 0x66),
                on_accent,
                kbd_bg: Hsla::from(rgb(0x1D2536)),
                kbd_border: hsla(0.6, 0.25, 0.85, 0.18),
                success: Hsla::from(rgb(0x22C55E)),
                warning: Hsla::from(rgb(0xF59E0B)),
                danger: Hsla::from(rgb(0xF43F5E)),
            }
        } else {
            Self {
                dark: false,
                window_bg: Hsla::from(rgb(0xF3F5F9)),
                titlebar_bg: Hsla::from(rgb(0xECEFF5)),
                sidebar_bg: Hsla::from(rgb(0xECEFF5)),
                surface_bg: Hsla::from(rgb(0xFFFFFF)),
                surface_elevated: Hsla::from(rgb(0xF6F8FB)),
                surface_hover: Hsla::from(rgb(0xE8ECF4)),
                input_bg: Hsla::from(rgb(0xFFFFFF)),
                border_hairline: hsla(0.61, 0.35, 0.15, 0.06),
                border_subtle: hsla(0.61, 0.35, 0.15, 0.09),
                border_strong: hsla(0.61, 0.35, 0.15, 0.16),
                highlight_top: hsla(0.0, 0.0, 1.0, 0.9),
                text_primary: Hsla::from(rgb(0x0F172A)),
                text_secondary: Hsla::from(rgb(0x475569)),
                text_muted: Hsla::from(rgb(0x64748B)),
                accent_hex,
                accent_grad_end_hex: spec.grad_end_hex,
                accent,
                accent_hover,
                accent_grad_end,
                accent_soft: hex_alpha(accent_hex, 0x18),
                accent_glow: hex_alpha(accent_hex, 0x12),
                accent_border: hex_alpha(accent_hex, 0x52),
                on_accent,
                kbd_bg: Hsla::from(rgb(0xF8FAFC)),
                kbd_border: hsla(0.61, 0.30, 0.20, 0.18),
                success: Hsla::from(rgb(0x10B981)),
                warning: Hsla::from(rgb(0xD97706)),
                danger: Hsla::from(rgb(0xE11D48)),
            }
        }
    }
}

/// 探测当前 Windows 系统应用是否处于深色模式（读取注册表 AppsUseLightTheme）
pub fn detect_system_dark_mode() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok()
    };
    if ok { data == 0 } else { false }
}

/// 向 GPUI DirectWrite 文本系统注册内置思源黑体 500 单文件字体（若存在）
pub fn register_bundled_fonts(cx: &App) -> Option<String> {
    let path = find_bundled_noto_sans_sc_font()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "ttf" || ext == "otf" {
        if let Ok(bytes) = std::fs::read(&path) {
            let _ = cx.text_system().add_fonts(vec![bytes.into()]);
            return Some(path.display().to_string());
        }
    }
    None
}

/// 将 Tools3000 高定深浅主题与 6 色强调色同步应用到 gpui-kit 全局 Theme 与 ThemeTokens
pub fn apply_gpui_theme(dark: bool, accent_id: &str, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, window, cx);

    let pal = GpuiPalette::from_tokens(dark, accent_id);
    let theme = Theme::global_mut(cx);
    theme.colors.background = pal.window_bg;
    theme.colors.foreground = pal.text_primary;
    theme.colors.popover = pal.surface_bg;
    theme.colors.popover_foreground = pal.text_primary;
    theme.colors.muted = pal.surface_hover;
    theme.colors.muted_foreground = pal.text_secondary;
    theme.colors.secondary = pal.surface_elevated;
    theme.colors.secondary_foreground = pal.text_primary;
    theme.colors.secondary_hover = pal.surface_hover;
    theme.colors.secondary_active = pal.surface_hover;
    theme.colors.button = pal.surface_bg;
    theme.colors.button_foreground = pal.text_primary;
    theme.colors.button_hover = pal.surface_hover;
    theme.colors.button_active = pal.surface_elevated;
    theme.colors.primary = pal.accent;
    theme.colors.primary_hover = pal.accent_hover;
    theme.colors.primary_active = pal.accent_hover;
    theme.colors.primary_foreground = pal.on_accent;
    theme.colors.button_primary = pal.accent;
    theme.colors.button_primary_hover = pal.accent_hover;
    theme.colors.button_primary_active = pal.accent_hover;
    theme.colors.button_primary_foreground = pal.on_accent;
    theme.colors.sidebar_primary = pal.accent;
    theme.colors.sidebar_primary_foreground = pal.on_accent;
    theme.colors.accent = pal.accent_soft;
    theme.colors.accent_foreground = pal.accent;
    theme.colors.ring = pal.accent;
    theme.colors.caret = pal.accent;
    theme.colors.border = pal.border_subtle;
    theme.colors.input = pal.border_strong;
    theme.colors.list = pal.input_bg;
    theme.colors.list_active = pal.accent_soft;
    theme.colors.list_active_border = pal.accent_border;
    theme.colors.list_hover = pal.surface_hover;
    theme.colors.switch = pal.border_strong;
    theme.colors.switch_thumb = pal.on_accent;
    theme.colors.sidebar = pal.sidebar_bg;
    theme.colors.sidebar_foreground = pal.text_primary;
    theme.colors.sidebar_border = pal.border_subtle;
    theme.colors.sidebar_accent = pal.accent_soft;
    theme.colors.sidebar_accent_foreground = pal.accent;
    theme.colors.title_bar = pal.titlebar_bg;
    theme.colors.title_bar_border = pal.border_hairline;
    theme.colors.danger = pal.danger;
    theme.colors.success = pal.success;
    theme.colors.warning = pal.warning;
    // 同步刷新 gpui-component 0.13 全部语义 tokens
    theme.tokens = ThemeTokens::from(&theme.colors);
    theme.font_family = SharedString::from(format!(
        "{}, Microsoft YaHei UI, Segoe UI Variable Text",
        typography::PRIMARY_SANS_FAMILY
    ));
    theme.mono_font_family = SharedString::from(format!(
        "{}, Consolas, Microsoft YaHei UI",
        typography::PRIMARY_MONO_FAMILY
    ));
}

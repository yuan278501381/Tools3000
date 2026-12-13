// ─────────────────────────────────────────────────────────────────────────────
// theme_bridge.rs — 将 tools3000_design_tokens (SSOT) 精准桥接至 gpui-kit Theme
//
// 铁律:
//   - 全量对齐 Obsidian Atelier (深色) / Studio Alabaster (浅色) 与 6 色强调色；
//   - 加载内置思源黑体 500 单文件字体，保障字号 >= 12px、字重 >= 500、清晰锐利；
//   - 实时切换深浅主题与强调色零闪烁、全窗口同步响应。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{App, Hsla, Rgba, SharedString, Window};
use tools3000_design_tokens::{
    find_bundled_noto_sans_sc_font, resolve_theme_palette, typography, Rgba8, ThemePalette,
};

#[inline]
pub fn rgba8_to_hsla(c: Rgba8) -> Hsla {
    let [r, g, b, a] = c.to_f32_rgba();
    Hsla::from(Rgba { r, g, b, a })
}

#[derive(Debug, Clone, Copy)]
pub struct GpuiPalette {
    pub dark: bool,
    pub window_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub surface_bg: Hsla,
    pub surface_elevated: Hsla,
    pub surface_hover: Hsla,
    pub input_bg: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,
    pub on_accent: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

impl GpuiPalette {
    pub fn from_tokens(dark: bool, accent_id: &str) -> Self {
        let p: ThemePalette = resolve_theme_palette(dark, accent_id);
        Self {
            dark: p.dark,
            window_bg: rgba8_to_hsla(p.window_bg),
            sidebar_bg: rgba8_to_hsla(p.sidebar_bg),
            surface_bg: rgba8_to_hsla(p.surface_bg),
            surface_elevated: rgba8_to_hsla(p.surface_elevated),
            surface_hover: rgba8_to_hsla(p.surface_hover),
            input_bg: rgba8_to_hsla(p.input_bg),
            border_subtle: rgba8_to_hsla(p.border_subtle),
            border_strong: rgba8_to_hsla(p.border_strong),
            text_primary: rgba8_to_hsla(p.text_primary),
            text_secondary: rgba8_to_hsla(p.text_secondary),
            text_muted: rgba8_to_hsla(p.text_muted),
            accent: rgba8_to_hsla(p.accent.primary),
            accent_hover: rgba8_to_hsla(p.accent.hover),
            accent_soft: rgba8_to_hsla(p.accent.soft_bg),
            accent_border: rgba8_to_hsla(p.accent.soft_border),
            on_accent: rgba8_to_hsla(p.accent.on_primary),
            success: rgba8_to_hsla(p.success),
            warning: rgba8_to_hsla(p.warning),
            danger: rgba8_to_hsla(p.danger),
        }
    }
}

/// 探测当前 Windows 系统应用是否处于深色模式（读取注册表 AppsUseLightTheme）
pub fn detect_system_dark_mode() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
    };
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
    if ok {
        data == 0
    } else {
        false
    }
}

/// 向 GPUI DirectWrite 文本系统注册内置思源黑体 500 单文件字体（若存在）
pub fn register_bundled_fonts(cx: &App) -> Option<String> {
    let path = find_bundled_noto_sans_sc_font()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // DirectWrite / font-kit 原生支持 .ttf / .otf，.woff2 交给系统字体栈无缝回退
    if ext == "ttf" || ext == "otf" {
        if let Ok(bytes) = std::fs::read(&path) {
            let _ = cx.text_system().add_fonts(vec![bytes.into()]);
            return Some(path.display().to_string());
        }
    }
    None
}

/// 将 Tools3000 深浅主题与 6 色强调色同步应用到 gpui-kit 全局 Theme
pub fn apply_gpui_theme(dark: bool, accent_id: &str, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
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
    theme.colors.title_bar = pal.sidebar_bg;
    theme.colors.title_bar_border = pal.border_subtle;
    theme.colors.danger = pal.danger;
    theme.colors.success = pal.success;
    theme.colors.warning = pal.warning;
    // 关键：同步刷新 gpui-component 0.13 的 ThemeTokens，杜绝深/浅色主题下 Button::primary() 退化为黑白默认色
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

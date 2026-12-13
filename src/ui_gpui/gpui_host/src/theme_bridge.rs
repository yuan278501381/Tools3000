// ─────────────────────────────────────────────────────────────────────────────
// theme_bridge.rs — 『Quiet Precision 静谧精密』双主题中性色板与 GPUI Kit 桥接
//
// 审美基准（对标 Arke / Argus / GPUI Kit 旗舰桌面应用）：
//   - 浅色『Warm Paper』：纯中性暖灰外框/侧栏 (#F3F3F3) + 嵌入式纯净纸张 (#FBFBFB)
//     + 纯白扁平分组面 (#FFFFFF) + 单一温润深墨 (#1B1B1B) 透明度派生线条与悬停；
//     100% 消除廉价冷蓝偏色，信号色面积严格控制在 < 5%。
//   - 深色『Carbon Paper』：纯中性石墨黑外框/侧栏 (#101012) + 内页纸张 (#18191B)
//     + 卡片面 (#1E2024) + 低眩光柔白墨水 (#D8DBE0) + 白色极细透明线。
//   - 字体引擎零失真：严禁向 DirectWrite 传递 CSS 逗号字体栈；以 O(1) 探针锁定单一
//     已安装系统字族（Segoe UI Variable Text / Microsoft YaHei UI + Cascadia Mono），
//     并经 Theme::update 原子同步 Theme::colors / Theme::tokens / Base Scrollbar 投影。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::OnceLock;

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{font, hsla, px, rgb, rgba, App, Hsla, SharedString, Window};
use tools3000_design_tokens::find_bundled_noto_sans_sc_font;

#[derive(Debug, Clone, Copy)]
pub struct AccentSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub hex: u32,
    pub hover_hex: u32,
    pub dark_hex: u32,
    pub dark_hover_hex: u32,
    pub dark_text_hex: u32,
    pub grad_end_hex: u32,
}

/// 6 款 WCAG >= 4.5:1 沉稳工程级主题强调色（向下兼容全部既有 accent id）
pub const ACCENT_PRESETS: &[AccentSpec] = &[
    AccentSpec {
        id: "blue",
        label_zh: "沉静蓝",
        hex: 0x0067C0,
        hover_hex: 0x005A9E,
        dark_hex: 0x2B7DE9,
        dark_hover_hex: 0x1F6FD8,
        dark_text_hex: 0x60B5FF,
        grad_end_hex: 0x2563EB,
    },
    AccentSpec {
        id: "cyan",
        label_zh: "青瓷绿",
        hex: 0x0E8A8A,
        hover_hex: 0x0B7070,
        dark_hex: 0x0D9488,
        dark_hover_hex: 0x0F766E,
        dark_text_hex: 0x2DD4BF,
        grad_end_hex: 0x0284C7,
    },
    AccentSpec {
        id: "violet",
        label_zh: "靛青紫",
        hex: 0x5B5FC7,
        hover_hex: 0x4B4FB5,
        dark_hex: 0x6B6FE0,
        dark_hover_hex: 0x5B5FC7,
        dark_text_hex: 0x9CA3FF,
        grad_end_hex: 0x4F46E5,
    },
    AccentSpec {
        id: "emerald",
        label_zh: "松影绿",
        hex: 0x1E7E45,
        hover_hex: 0x166534,
        dark_hex: 0x16A34A,
        dark_hover_hex: 0x15803D,
        dark_text_hex: 0x4ADE80,
        grad_end_hex: 0x0D9488,
    },
    AccentSpec {
        id: "amber",
        label_zh: "琥珀金",
        hex: 0xB45309,
        hover_hex: 0x92400E,
        dark_hex: 0xD97706,
        dark_hover_hex: 0xB45309,
        dark_text_hex: 0xFBBF24,
        grad_end_hex: 0xD97706,
    },
    AccentSpec {
        id: "rose",
        label_zh: "绯红玫",
        hex: 0xBE123C,
        hover_hex: 0x9F1239,
        dark_hex: 0xE11D48,
        dark_hover_hex: 0xBE123C,
        dark_text_hex: 0xFB7185,
        grad_end_hex: 0xDB2777,
    },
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
    /// 外壳底色（与标题栏、侧栏无缝一体）
    pub window_bg: Hsla,
    pub titlebar_bg: Hsla,
    pub sidebar_bg: Hsla,
    /// Arke 式嵌入式主内容区纸张底色
    pub paper_bg: Hsla,
    /// 底部 24px 极细状态栏底色
    pub status_bar_bg: Hsla,
    /// 卡片 / 分组框纯净平面
    pub surface_bg: Hsla,
    /// 次级微抬平面（键帽/次级徽章/空态）
    pub surface_elevated: Hsla,
    /// 柔和中性悬停面（零冷青偏）
    pub surface_hover: Hsla,
    /// 浮层弹窗面（下拉/弹窗/超级面板/托盘）
    #[allow(dead_code)]
    pub overlay_bg: Hsla,
    /// 输入框平面
    pub input_bg: Hsla,
    /// 分段控制器中性底槽（Arke / Argus / OneAsr 同款）
    pub control_track: Hsla,
    /// 分段控制器激活块纯净底面
    pub control_active: Hsla,
    /// 极轻中性洗色（hover / 弱激活）
    pub wash: Hsla,
    /// 强中性洗色（pressed / 侧栏激活底）
    pub wash_strong: Hsla,
    /// 极细隔线（行间/状态栏边）
    pub divider: Hsla,
    pub border_hairline: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    #[allow(dead_code)]
    pub highlight_top: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent_hex: u32,
    #[allow(dead_code)]
    pub accent_grad_end_hex: u32,
    /// 主强调色（用于 Switch、3px 指示条、唯一主确认按钮）
    pub accent: Hsla,
    pub accent_hover: Hsla,
    /// 文字态强调色（深色下更高可读性）
    #[allow(dead_code)]
    pub accent_text: Hsla,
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
        let accent_hex = if dark { spec.dark_hex } else { spec.hex };
        let accent_hover_hex = if dark { spec.dark_hover_hex } else { spec.hover_hex };
        let accent_text_hex = if dark { spec.dark_text_hex } else { spec.hex };

        let accent = Hsla::from(rgb(accent_hex));
        let accent_hover = Hsla::from(rgb(accent_hover_hex));
        let accent_text = Hsla::from(rgb(accent_text_hex));
        let accent_grad_end = Hsla::from(rgb(spec.grad_end_hex));
        let on_accent = Hsla::from(rgb(0xFFFFFF));

        if dark {
            Self {
                dark: true,
                window_bg: Hsla::from(rgb(0x101012)),
                titlebar_bg: Hsla::from(rgb(0x101012)),
                sidebar_bg: Hsla::from(rgb(0x101012)),
                paper_bg: Hsla::from(rgb(0x18191B)),
                status_bar_bg: Hsla::from(rgb(0x101012)),
                surface_bg: Hsla::from(rgb(0x1F2024)),
                surface_elevated: Hsla::from(rgb(0x26282D)),
                surface_hover: hsla(0.0, 0.0, 1.0, 0.055),
                overlay_bg: Hsla::from(rgb(0x222429)),
                input_bg: Hsla::from(rgb(0x151619)),
                control_track: hsla(0.0, 0.0, 1.0, 0.065),
                control_active: Hsla::from(rgb(0x2C2E34)),
                wash: hsla(0.0, 0.0, 1.0, 0.045),
                wash_strong: hsla(0.0, 0.0, 1.0, 0.085),
                divider: hsla(0.0, 0.0, 1.0, 0.065),
                border_hairline: hsla(0.0, 0.0, 1.0, 0.07),
                border_subtle: hsla(0.0, 0.0, 1.0, 0.11),
                border_strong: hsla(0.0, 0.0, 1.0, 0.19),
                highlight_top: hsla(0.0, 0.0, 1.0, 0.06),
                text_primary: Hsla::from(rgb(0xD8DBE0)),
                text_secondary: Hsla::from(rgb(0x9CA0AA)),
                text_muted: Hsla::from(rgb(0x70747F)),
                accent_hex,
                accent_grad_end_hex: spec.grad_end_hex,
                accent,
                accent_hover,
                accent_text,
                accent_grad_end,
                accent_soft: hex_alpha(accent_hex, 0x24),
                accent_glow: hex_alpha(accent_hex, 0x16),
                accent_border: hex_alpha(accent_text_hex, 0x58),
                on_accent,
                kbd_bg: Hsla::from(rgb(0x25272C)),
                kbd_border: hsla(0.0, 0.0, 1.0, 0.14),
                success: Hsla::from(rgb(0x34D399)),
                warning: Hsla::from(rgb(0xFBBF24)),
                danger: Hsla::from(rgb(0xFB7185)),
            }
        } else {
            // 纯中性暖纸体系（Arke × Argus 黄金比例：零冷蓝偏色，全由单一墨水 #1B1B1B 派生）
            Self {
                dark: false,
                window_bg: Hsla::from(rgb(0xF3F3F3)),
                titlebar_bg: Hsla::from(rgb(0xF3F3F3)),
                sidebar_bg: Hsla::from(rgb(0xF3F3F3)),
                paper_bg: Hsla::from(rgb(0xFBFBFB)),
                status_bar_bg: Hsla::from(rgb(0xF3F3F3)),
                surface_bg: Hsla::from(rgb(0xFFFFFF)),
                surface_elevated: Hsla::from(rgb(0xF5F5F5)),
                surface_hover: hex_alpha(0x1B1B1B, 0x0C),
                overlay_bg: Hsla::from(rgb(0xFFFFFF)),
                input_bg: Hsla::from(rgb(0xFFFFFF)),
                control_track: hex_alpha(0x1B1B1B, 0x0D),
                control_active: Hsla::from(rgb(0xFFFFFF)),
                wash: hex_alpha(0x1B1B1B, 0x0A),
                wash_strong: hex_alpha(0x1B1B1B, 0x14),
                divider: hex_alpha(0x1B1B1B, 0x10),
                border_hairline: hex_alpha(0x1B1B1B, 0x13),
                border_subtle: hex_alpha(0x1B1B1B, 0x1D),
                border_strong: hex_alpha(0x1B1B1B, 0x32),
                highlight_top: hsla(0.0, 0.0, 1.0, 0.90),
                text_primary: Hsla::from(rgb(0x1B1B1B)),
                text_secondary: Hsla::from(rgb(0x525252)),
                text_muted: Hsla::from(rgb(0x737373)),
                accent_hex,
                accent_grad_end_hex: spec.grad_end_hex,
                accent,
                accent_hover,
                accent_text,
                accent_grad_end,
                accent_soft: hex_alpha(accent_hex, 0x14),
                accent_glow: hex_alpha(accent_hex, 0x0D),
                accent_border: hex_alpha(accent_hex, 0x44),
                on_accent,
                kbd_bg: Hsla::from(rgb(0xF5F5F5)),
                kbd_border: hex_alpha(0x1B1B1B, 0x24),
                success: Hsla::from(rgb(0x16803C)),
                warning: Hsla::from(rgb(0xB45309)),
                danger: Hsla::from(rgb(0xC81E3A)),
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

/// 向 GPUI DirectWrite 文本系统注册内置单文件字体（仅支持原生 TTF/OTF，不传无效 WOFF2）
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

/// O(1) DirectWrite 字体存在性探测：与不可能存在的哨兵名对比解析 ID，避免全盘枚举耗时
fn family_is_installed(cx: &App, family: &str) -> bool {
    let ts = cx.text_system();
    let sentinel = ts.resolve_font(&font("__tools3000_nonexistent_font_sentinel__"));
    let probed = ts.resolve_font(&font(family));
    probed != sentinel
}

/// 解析全局唯一合法 UI 字体名（严禁 CSS 逗号拼接栈导致 DirectWrite 回退失真）
pub fn resolved_ui_font_family(cx: &App) -> SharedString {
    static UI_FONT: OnceLock<SharedString> = OnceLock::new();
    UI_FONT
        .get_or_init(|| {
            // 优先匹配已安装的原生 Win11 可变体或清晰中文字族，DirectWrite 自动完成精准 CJK 回退
            for candidate in [
                "Segoe UI Variable Text",
                "Microsoft YaHei UI",
                "Segoe UI",
                "Noto Sans SC",
            ] {
                if family_is_installed(cx, candidate) {
                    return SharedString::from(candidate);
                }
            }
            SharedString::from(".SystemUIFont")
        })
        .clone()
}

/// 解析全局唯一合法等宽字体名（用于键帽、路径、PID、数据指标）
pub fn resolved_mono_font_family(cx: &App) -> SharedString {
    static MONO_FONT: OnceLock<SharedString> = OnceLock::new();
    MONO_FONT
        .get_or_init(|| {
            for candidate in ["Cascadia Mono", "Cascadia Code", "Consolas"] {
                if family_is_installed(cx, candidate) {
                    return SharedString::from(candidate);
                }
            }
            SharedString::from("Consolas")
        })
        .clone()
}

/// 将 Tools3000 静谧精密双主题与强调色原子同步至 gpui-kit Theme / ThemeTokens / Base Scrollbar
pub fn apply_gpui_theme(dark: bool, accent_id: &str, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, window, cx);

    let pal = GpuiPalette::from_tokens(dark, accent_id);
    let ui_font = resolved_ui_font_family(cx);
    let mono_font = resolved_mono_font_family(cx);

    // 经 Theme::update 原子写入：自动 reconcile tokens、sync_base（同步滚动条与输入焦点）并刷新全部窗口
    Theme::update(cx, |theme| {
        theme.colors.background = pal.window_bg;
        theme.colors.foreground = pal.text_primary;
        theme.colors.popover = pal.overlay_bg;
        theme.colors.popover_foreground = pal.text_primary;
        theme.colors.muted = pal.control_track;
        theme.colors.muted_foreground = pal.text_secondary;
        theme.colors.secondary = pal.surface_elevated;
        theme.colors.secondary_foreground = pal.text_primary;
        theme.colors.secondary_hover = pal.wash_strong;
        theme.colors.secondary_active = pal.wash_strong;
        theme.colors.button = pal.surface_bg;
        theme.colors.button_foreground = pal.text_primary;
        theme.colors.button_hover = pal.surface_hover;
        theme.colors.button_active = pal.wash_strong;
        theme.colors.primary = pal.accent;
        theme.colors.primary_hover = pal.accent_hover;
        theme.colors.primary_active = pal.accent_hover;
        theme.colors.primary_foreground = pal.on_accent;
        theme.colors.button_primary = pal.accent;
        theme.colors.button_primary_hover = pal.accent_hover;
        theme.colors.button_primary_active = pal.accent_hover;
        theme.colors.button_primary_foreground = pal.on_accent;
        theme.colors.sidebar = pal.sidebar_bg;
        theme.colors.sidebar_foreground = pal.text_primary;
        theme.colors.sidebar_border = pal.border_hairline;
        theme.colors.sidebar_accent = pal.wash_strong;
        theme.colors.sidebar_accent_foreground = pal.text_primary;
        theme.colors.sidebar_primary = pal.accent;
        theme.colors.sidebar_primary_foreground = pal.on_accent;
        theme.colors.accent = pal.wash;
        theme.colors.accent_foreground = pal.text_primary;
        theme.colors.ring = pal.accent;
        theme.colors.caret = pal.accent;
        theme.colors.border = pal.border_subtle;
        theme.colors.input = pal.border_strong;
        theme.colors.group_box = pal.surface_bg;
        theme.colors.group_box_foreground = pal.text_primary;
        theme.colors.list = pal.paper_bg;
        theme.colors.list_active = pal.wash_strong;
        theme.colors.list_active_border = pal.border_subtle;
        theme.colors.list_hover = pal.wash;
        theme.colors.switch = if dark {
            hsla(0.0, 0.0, 1.0, 0.20)
        } else {
            hex_alpha(0x1B1B1B, 0x36)
        };
        theme.colors.switch_thumb = pal.on_accent;
        theme.colors.tab_bar = pal.control_track;
        theme.colors.tab_bar_segmented = pal.control_track;
        theme.colors.tab = hsla(0.0, 0.0, 0.0, 0.0);
        theme.colors.tab_foreground = pal.text_secondary;
        theme.colors.tab_active = pal.control_active;
        theme.colors.tab_active_foreground = pal.text_primary;
        theme.colors.title_bar = pal.titlebar_bg;
        theme.colors.title_bar_border = pal.border_hairline;
        theme.colors.status_bar = pal.status_bar_bg;
        theme.colors.status_bar_border = pal.border_hairline;
        theme.colors.scrollbar = hsla(0.0, 0.0, 0.0, 0.0);
        theme.colors.scrollbar_thumb = if dark {
            hsla(0.0, 0.0, 1.0, 0.16)
        } else {
            hex_alpha(0x1B1B1B, 0x24)
        };
        theme.colors.scrollbar_thumb_hover = if dark {
            hsla(0.0, 0.0, 1.0, 0.28)
        } else {
            hex_alpha(0x1B1B1B, 0x3E)
        };
        theme.colors.danger = pal.danger;
        theme.colors.success = pal.success;
        theme.colors.warning = pal.warning;

        // 精密桌面排版与微尺度（对标 Arke 13px / r_6 / r_8 / 无多余投影）
        theme.font_family = ui_font;
        theme.mono_font_family = mono_font;
        theme.font_size = px(13.0);
        theme.mono_font_size = px(12.0);
        theme.radius = px(6.0);
        theme.radius_lg = px(8.0);
        theme.shadow = false;
        theme.focus_ring = false;
        theme.scrollbar_mode = ScrollbarMode::Scrolling;
    });
}

//! Canonical sRGB preset values before per-display conversion.
#[derive(Debug, Clone, Copy)]
pub struct AccentSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    /// 选色盘色珠 / 预览点色阶（500 通透色阶，与 WebView2 TitleBar.tsx 色珠 1:1 一致）
    pub swatch_hex: u32,
    /// 亮色主控件填充色（与 WebView2 index.css `[data-theme="light"] --primary` 600 精工色阶 1:1 一致；
    /// 经 Per-Monitor Windows ICC 自动校准后在广色域屏上呈现温润高级质感，在 sRGB 屏上保持清晰对比）
    pub hex: u32,
    pub hover_hex: u32,
    /// 亮色文字态强调色（600 高对比色阶，保障白底文字 WCAG AA 清晰度）
    pub light_text_hex: u32,
    pub dark_hex: u32,
    pub dark_hover_hex: u32,
    pub dark_text_hex: u32,
}

/// 6 款 1:1 对齐 WebView2 `index.css` 的现代宝石强调色（浅色 600 精工主色 + 深色/色珠 500 通透色阶）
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

/// 将历史强调色别名归一为权威 ID（emerald -> mint, rose -> coral）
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

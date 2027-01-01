//! 全局现代宝石主题强调色单一事实源 (SSOT)。
//!
//! 在 Per-Monitor ICC 色彩校准前定义标准 sRGB 预设（浅色 600 精工填充色 + 深色/色珠 500 通透色阶），
//! 统一服务于 `gpui_host`、`t3k-graphics` 与 `tools3000_design_tokens`。

use serde::{Deserialize, Serialize};

/// 强调色预设元数据（在 Per-Monitor ICC 变换前的标准 sRGB 权威真值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccentSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    /// 选色盘色珠 / 预览点色阶（500 通透色阶）。
    pub swatch_hex: u32,
    /// 亮色主控件填充色（600 精工色阶）。
    pub hex: u32,
    pub hover_hex: u32,
    /// 亮色文字态强调色（600 高对比色阶，保障白底文字 WCAG AA 清晰度）。
    pub light_text_hex: u32,
    /// 深色主控件填充色（500 通透色阶）。
    pub dark_hex: u32,
    pub dark_hover_hex: u32,
    pub dark_text_hex: u32,
}

/// 6 款权威全局强调色预设唯一 ID 列表。
pub const ACCENT_PRESET_IDS: &[&str] = &["blue", "cyan", "amber", "mint", "coral", "violet"];

/// 6 款现代宝石强调色完整光学配方表（浅色 600 精工主色 + 深色/色珠 500 通透色阶）。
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

/// 解析强调色 ID 或历史别名并归一化为权威 ID（`normalize_accent_id` 等价语义别名）。
#[inline]
pub fn parse_accent_id(id: &str) -> &'static str {
    normalize_accent_id(id)
}

pub fn find_accent_spec(id: &str) -> AccentSpec {
    let canonical = normalize_accent_id(id);
    ACCENT_PRESETS
        .iter()
        .copied()
        .find(|a| a.id == canonical)
        .unwrap_or(ACCENT_PRESETS[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_ids_and_legacy_aliases_resolve_consistently() {
        assert_eq!(ACCENT_PRESETS.len(), 6);
        assert_eq!(ACCENT_PRESET_IDS.len(), 6);
        for spec in ACCENT_PRESETS {
            assert!(ACCENT_PRESET_IDS.contains(&spec.id));
            assert_eq!(parse_accent_id(spec.id), spec.id);
            assert_eq!(find_accent_spec(spec.id).id, spec.id);
        }
        assert_eq!(parse_accent_id("emerald"), "mint");
        assert_eq!(parse_accent_id("green"), "mint");
        assert_eq!(parse_accent_id("rose"), "coral");
        assert_eq!(parse_accent_id("red"), "coral");
        assert_eq!(parse_accent_id("purple"), "violet");
        assert_eq!(parse_accent_id("unknown"), "blue");

        let mint = find_accent_spec("emerald");
        assert_eq!(mint.id, "mint");
        assert_eq!(mint.hex, 0x059669);
        assert_eq!(mint.dark_hex, 0x10B981);

        let coral = find_accent_spec("rose");
        assert_eq!(coral.id, "coral");
        assert_eq!(coral.hex, 0xE11D48);
        assert_eq!(coral.dark_hex, 0xF43F5E);
    }
}

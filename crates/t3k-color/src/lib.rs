//! `t3k-color` — Tools3000 全仓色彩光学与显示校准单一事实源 (SSOT)。
//!
//! 统一收口：
//! - `accents`：6 款现代宝石主题强调色（规范 ID `"blue"` / `"cyan"` / `"amber"` / `"mint"` / `"coral"` / `"violet"`，
//!   向后兼容 `"emerald" -> "mint"`、`"rose" -> "coral"` 别名归一）；
//! - `display`：Per-Monitor ICC v2/v4 解析器、6 重 Fail-Closed 合法性守卫与 Windows CCD (ACM/HDR) 探针。

pub mod accents;
pub mod display;

pub use accents::{
    ACCENT_PRESETS, ACCENT_PRESET_IDS, AccentSpec, find_accent_spec, normalize_accent_id,
    parse_accent_id,
};
pub use display::{
    DisplayColorTransform, IccTrc, is_os_advanced_color_active, parse_icc_display_transform,
    resolve_transform_for_device,
};

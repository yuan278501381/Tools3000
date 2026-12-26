// ─────────────────────────────────────────────────────────────────────────────
// search/seasonal_decorations.rs — 全局搜索栏离线节日点缀引擎与微晶材质氛围层 (SSOT)
//
// 方案 B（Apple / Linear / Raycast / Antigravity Frost Vignette 极简去卡通路线）：
//   1. 与 C++ `src/core/utils/SeasonalDecorations.cpp` 100% 算法同构（2024–2035 农历锚点 +
//      文化中立 16 语种分层，纯离线 0 联网、0 隐私请求）；
//   2. 100% 鼠标穿透（Zero Hit-Test Interference）：绝不调用 `.occlude()` 或绑定鼠标事件；
//   3. 彻底移除具象卡通挂件与深色硬描边，视觉权重 <= 4%：
//      - 层 1：零硬描边柔光顶棱 / 柔雾雪韵（水平两端与竖向双向羽化渐隐）；
//      - 层 2：右上角（RTL 自动镜像至左上角）细腻玻璃结霜微纹理 / 香槟星芒 / 现代单线祥云 /
//        银月细线水印，严格裁剪在搜索栏边界内侧，绝不压住搜索放大镜图标或任何按钮文字；
//      - 层 3：3 档可配置动效（`static` / `entrance` / `gentle_snow`），系统开启「减少动画」
//        时自动优雅降级为纯静态；窗口隐藏立即 0 CPU。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Duration;

use chrono::Datelike;
use gpui_kit::{
    canvas, div, fill, hsla, linear_color_stop, linear_gradient, point, px, rgb, size, Animation,
    AnimationExt as _, AnyElement, Bounds, Hsla, IntoElement, LineCap, LineJoin,
    ParentElement as _, PathBuilder, PathStyle, Pixels, SharedString, StrokeOptions, Styled as _,
    Window,
};
use serde_json::Value;

use crate::i18n;
use crate::theme_bridge::{GpuiPalette, SurfaceMaterial};

/// ============================================================================
/// 开发者调试预览控制开关（代码级写死常量，与 C++ 侧单一事实源严格同义）
///   - true  : 在常规设置 UI 中展示「调试预览氛围」选项，且允许 seasonalPreviewTheme 覆写；
///   - false : 彻底隐藏设置页中的调试预览选项，并将非测试环境下的 seasonalPreviewTheme 视为 "auto"。
/// 【正式发版前必改】：发布公开正式版前请将本常量与 C++ 侧
///   `src/core/utils/SeasonalDecorations.h::EXPOSE_SEASONAL_DEBUG_CONTROLS`
///   同步修改为 false！
/// ============================================================================
pub const EXPOSE_SEASONAL_DEBUG_CONTROLS: bool = false;

/// 极低频微飘雪步进间隔（76ms ≈ 13.1 FPS，窗口隐藏立即停止 0 CPU）
pub const GENTLE_SNOW_TICK_MS: u64 = 76;

/// 呼窗轻入场动画时长（480ms 后静定 0 CPU）
pub const ENTRANCE_ANIMATION_MS: u64 = 480;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeasonalTheme {
    None,
    Christmas,
    WinterSnow,
    NewYear,
    SpringFestival,
    MidAutumn,
}

impl SeasonalTheme {
    #[allow(dead_code)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Christmas => "christmas",
            Self::WinterSnow => "winter_snow",
            Self::NewYear => "new_year",
            Self::SpringFestival => "spring_festival",
            Self::MidAutumn => "mid_autumn",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "christmas" => Self::Christmas,
            "winter_snow" => Self::WinterSnow,
            "new_year" => Self::NewYear,
            "spring_festival" => Self::SpringFestival,
            "mid_autumn" => Self::MidAutumn,
            _ => Self::None,
        }
    }

    #[allow(dead_code)]
    pub fn localized_label(self) -> String {
        match self {
            Self::None => i18n::tr_zh_str("按节气自动呈现"),
            Self::Christmas => i18n::tr_zh_str("圣诞初雪"),
            Self::WinterSnow => i18n::tr_zh_str("冬日初雪"),
            Self::NewYear => i18n::tr_zh_str("元旦跨年"),
            Self::SpringFestival => i18n::tr_zh_str("农历春节"),
            Self::MidAutumn => i18n::tr_zh_str("中秋月华"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeasonalDecorationsMode {
    Auto,
    Off,
}

impl SeasonalDecorationsMode {
    #[allow(dead_code)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "false" | "0" | "disabled" | "none" => Self::Off,
            _ => Self::Auto,
        }
    }

    pub fn parse_json(val: &Value) -> Self {
        if let Some(b) = val.as_bool() {
            return if b { Self::Auto } else { Self::Off };
        }
        if let Some(s) = val.as_str() {
            return Self::parse_str(s);
        }
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeasonalMotionMode {
    Static,
    Entrance,
    GentleSnow,
}

impl SeasonalMotionMode {
    #[allow(dead_code)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Entrance => "entrance",
            Self::GentleSnow => "gentle_snow",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "static" => Self::Static,
            "gentle_snow" => Self::GentleSnow,
            _ => Self::Entrance,
        }
    }

    #[allow(dead_code)]
    pub fn localized_label(self) -> String {
        match self {
            Self::Static => i18n::tr_zh_str("纯静态"),
            Self::Entrance => i18n::tr_zh_str("呼窗轻入场"),
            Self::GentleSnow => i18n::tr_zh_str("极低频微飘雪"),
        }
    }

    /// 结合 Windows 系统「减少动画」状态求取实际生效动效档位
    pub const fn effective(self, reduced_motion: bool) -> Self {
        if reduced_motion {
            Self::Static
        } else {
            self
        }
    }
}

/// 统一节日配置快照（与 /general/seasonal* 三键严格 1:1 对齐）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonalConfig {
    pub decorations_mode: SeasonalDecorationsMode,
    pub motion_mode: SeasonalMotionMode,
    pub preview_theme: String, // "auto" | 5 个主题 ID 之一
}

impl Default for SeasonalConfig {
    fn default() -> Self {
        Self {
            decorations_mode: SeasonalDecorationsMode::Auto,
            motion_mode: SeasonalMotionMode::Entrance,
            preview_theme: "auto".to_string(),
        }
    }
}

impl SeasonalConfig {
    #[allow(dead_code)]
    pub fn from_general_json(val: Option<&Value>) -> Self {
        let mut cfg = Self::default();
        if let Some(v) = val {
            cfg.apply_from_json(v);
        }
        cfg
    }

    /// 从 general.getSettings / appearance:changed / search.getSettings 回包增量同步，返回是否有字段变化
    pub fn apply_from_json(&mut self, val: &Value) -> bool {
        let Some(obj) = val.as_object() else {
            return false;
        };
        let mut changed = false;
        if let Some(raw) = obj.get("seasonalDecorations") {
            let next = SeasonalDecorationsMode::parse_json(raw);
            if self.decorations_mode != next {
                self.decorations_mode = next;
                changed = true;
            }
        }
        if let Some(raw) = obj.get("seasonalMotionMode").and_then(Value::as_str) {
            let next = SeasonalMotionMode::parse(raw);
            if self.motion_mode != next {
                self.motion_mode = next;
                changed = true;
            }
        }
        if let Some(raw) = obj.get("seasonalPreviewTheme").and_then(Value::as_str) {
            let next = normalize_preview_theme_id(raw).to_string();
            if self.preview_theme != next {
                self.preview_theme = next;
                changed = true;
            }
        }
        changed
    }
}

pub fn normalize_preview_theme_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "christmas" => "christmas",
        "winter_snow" => "winter_snow",
        "new_year" => "new_year",
        "spring_festival" => "spring_festival",
        "mid_autumn" => "mid_autumn",
        _ => "auto",
    }
}

#[allow(dead_code)]
pub fn localized_preview_option_label(id: &str) -> String {
    match normalize_preview_theme_id(id) {
        "christmas" => i18n::tr_zh_str("圣诞初雪"),
        "winter_snow" => i18n::tr_zh_str("冬日初雪"),
        "new_year" => i18n::tr_zh_str("元旦跨年"),
        "spring_festival" => i18n::tr_zh_str("农历春节"),
        "mid_autumn" => i18n::tr_zh_str("中秋月华"),
        _ => i18n::tr_zh_str("自动按日期"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeasonalDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct SeasonalResolveInput<'a> {
    pub local_date: SeasonalDate,
    pub language_tag: &'a str,
    pub resolved_region: &'a str,
    pub decorations_mode: SeasonalDecorationsMode,
    pub preview_theme: &'a str,
    pub allow_debug_preview: bool,
}

/// 2024–2035 农历正月初一（春节）与八月十五（中秋）公历锚点（与 C++ 100% 逐日同构）
const LUNAR_ANCHORS: &[(i32, u32, u32, u32, u32)] = &[
    (2024, 2, 10, 9, 17),
    (2025, 1, 29, 10, 6),
    (2026, 2, 17, 9, 25),
    (2027, 2, 6, 9, 15),
    (2028, 1, 26, 10, 3),
    (2029, 2, 13, 9, 22),
    (2030, 2, 3, 9, 12),
    (2031, 1, 23, 10, 1),
    (2032, 2, 11, 9, 19),
    (2033, 1, 31, 9, 8),
    (2034, 2, 19, 9, 27),
    (2035, 2, 8, 9, 16),
];

fn extract_primary_lang(tag: &str) -> String {
    let lower = tag.trim().to_ascii_lowercase();
    match lower.find(['-', '_']) {
        Some(idx) => lower[..idx].to_string(),
        None => lower,
    }
}

fn is_valid_civil_date(d: SeasonalDate) -> bool {
    if !(1970..=2100).contains(&d.year) || !(1..=12).contains(&d.month) || d.day == 0 {
        return false;
    }
    let leap = (d.year % 4 == 0 && d.year % 100 != 0) || (d.year % 400 == 0);
    let max_day = match d.month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => 0,
    };
    d.day <= max_day
}

/// Howard Hinnant 纯整数公历转历元天数
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = (year as i64) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as i64;
    let doy = ((153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + (day as i64) - 1) as u64;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

pub fn is_non_christmas_culture(language_tag: &str) -> bool {
    matches!(extract_primary_lang(language_tag).as_str(), "ar" | "tr" | "id")
}

pub fn is_east_asian_lunar_culture(language_tag: &str, resolved_region: &str) -> bool {
    if matches!(
        extract_primary_lang(language_tag).as_str(),
        "zh" | "ko" | "vi"
    ) {
        return true;
    }
    matches!(
        resolved_region.trim().to_ascii_lowercase().as_str(),
        "cn" | "tw" | "hk" | "mo" | "sg" | "kr" | "vn"
    )
}

/// 纯离线声明式节日解析函数（与 C++ `resolveSeasonalTheme` 100% 同构）
pub fn resolve_seasonal_theme(input: SeasonalResolveInput<'_>) -> SeasonalTheme {
    if input.decorations_mode == SeasonalDecorationsMode::Off {
        return SeasonalTheme::None;
    }

    if input.allow_debug_preview {
        let preview = SeasonalTheme::parse(input.preview_theme);
        if preview != SeasonalTheme::None {
            return preview;
        }
    }

    if !is_valid_civil_date(input.local_date) {
        return SeasonalTheme::None;
    }

    let SeasonalDate { year, month, day } = input.local_date;

    // 1. 圣诞窗口（12-23 ~ 12-26）
    if month == 12 && (23..=26).contains(&day) {
        return if is_non_christmas_culture(input.language_tag) {
            SeasonalTheme::WinterSnow
        } else {
            SeasonalTheme::Christmas
        };
    }

    // 2. 跨年窗口（12-31 ~ 01-02）
    if (month == 12 && day == 31) || (month == 1 && (day == 1 || day == 2)) {
        return SeasonalTheme::NewYear;
    }

    // 3. 农历春节（除夕 ~ 正月初七）与中秋（八月十四 ~ 八月十六）
    if is_east_asian_lunar_culture(input.language_tag, input.resolved_region) {
        let cur_days = days_from_civil(year, month, day);
        for &(ay, cm, cd, mm, md) in LUNAR_ANCHORS {
            if ay != year {
                continue;
            }
            let cny_delta = cur_days - days_from_civil(ay, cm, cd);
            if (-1..=6).contains(&cny_delta) {
                return SeasonalTheme::SpringFestival;
            }
            let mid_delta = cur_days - days_from_civil(ay, mm, md);
            if (-1..=1).contains(&mid_delta) {
                return SeasonalTheme::MidAutumn;
            }
            break;
        }
    }

    SeasonalTheme::None
}

/// 纯离线读取当前本地日期
pub fn current_local_date() -> SeasonalDate {
    let today = chrono::Local::now().date_naive();
    SeasonalDate {
        year: today.year(),
        month: today.month(),
        day: today.day(),
    }
}

/// 便捷解析当前系统与配置下的有效节日主题
pub fn resolve_active_theme_for_config(
    config: &SeasonalConfig,
    language_tag: &str,
    resolved_region: &str,
) -> SeasonalTheme {
    resolve_seasonal_theme(SeasonalResolveInput {
        local_date: current_local_date(),
        language_tag,
        resolved_region,
        decorations_mode: config.decorations_mode,
        preview_theme: &config.preview_theme,
        allow_debug_preview: EXPOSE_SEASONAL_DEBUG_CONTROLS,
    })
}

/// 探测是否应启用减少动画（统一委托 `tools3000_win32_shell::runtime_capabilities()` 单一事实源，
/// 贯通 Windows「减少动画」辅助功能、RDP 远程会话自动降动画与 `TOOLS3000_SIMULATE_REDUCED_MOTION=1` 仿真开关）
pub fn system_prefers_reduced_motion() -> bool {
    tools3000_win32_shell::runtime_capabilities().reduced_motion
}

// ─────────────────────────────────────────────────────────────────────────────
// 深浅双主题 + 5 档材质自适应微晶氛围色板 & RTL 几何计算（与 C++ 100% 视觉同源）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct SeasonalGpuiPalette {
    pub rim_core: Hsla,
    pub rim_edge: Hsla,
    pub rim_feather: Hsla,
    pub corner_mist_a: Hsla,
    pub corner_mist_b: Hsla,
    pub motif_primary: Hsla,
    pub motif_dust: Hsla,
    pub glint_a: Hsla,
    pub glint_b: Hsla,
    pub glint_c: Hsla,
    pub particle_primary: Hsla,
    pub particle_secondary: Hsla,
}

fn rgb_a(hex: u32, alpha: f32) -> Hsla {
    let base = Hsla::from(rgb(hex));
    hsla(base.h, base.s, base.l, alpha.clamp(0.0, 1.0))
}

fn scale_alpha(c: Hsla, mul: f32) -> Hsla {
    hsla(c.h, c.s, c.l, (c.a * mul).clamp(0.0, 1.0))
}

/// 根据深浅模式与 5 档表面材质求解微晶氛围色板（零灰黑硬描边，浅色清冽天青不发脏）
pub fn resolve_gpui_palette(
    theme: SeasonalTheme,
    dark: bool,
    material: SurfaceMaterial,
) -> SeasonalGpuiPalette {
    // 纯净瓷纸 / 护眼暖纸上略微增强清透冷光与微纹权重；云母/亚克力上轻微增强通透霜感
    let light_boost = if !dark && matches!(material, SurfaceMaterial::Solid | SurfaceMaterial::Warm) {
        1.12_f32
    } else {
        1.0_f32
    };
    let glass_boost = if matches!(
        material,
        SurfaceMaterial::Mica | SurfaceMaterial::MicaAlt | SurfaceMaterial::Acrylic
    ) {
        1.08_f32
    } else {
        1.0_f32
    };

    match theme {
        SeasonalTheme::Christmas => {
            if dark {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xF0F9FF, 0.54 * glass_boost),
                    rim_edge: rgb_a(0xBAE6FD, 0.34 * glass_boost),
                    rim_feather: rgb_a(0xBAE6FD, 0.22 * glass_boost),
                    corner_mist_a: rgb_a(0xBAE6FD, 0.14 * glass_boost),
                    corner_mist_b: rgb_a(0xF8FAFC, 0.08 * glass_boost),
                    motif_primary: rgb_a(0xE0F2FE, 0.34 * glass_boost),
                    motif_dust: rgb_a(0xF8FAFC, 0.42 * glass_boost),
                    glint_a: rgb_a(0xF87171, 0.46), // 克制圣诞暖绯红散景微光
                    glint_b: rgb_a(0x34D399, 0.42), // 克制松林绿散景微光
                    glint_c: rgb_a(0xFDE68A, 0.44), // 克制香槟暖金散景微光
                    particle_primary: rgb_a(0xF0F9FF, 0.36),
                    particle_secondary: rgb_a(0xBAE6FD, 0.26),
                }
            } else {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0x38BDF8, (0.44 * light_boost).min(0.56)),
                    rim_edge: rgb_a(0x7DD3FC, (0.30 * light_boost).min(0.40)),
                    rim_feather: rgb_a(0x38BDF8, (0.19 * light_boost).min(0.26)),
                    corner_mist_a: rgb_a(0x38BDF8, (0.13 * light_boost).min(0.18)),
                    corner_mist_b: rgb_a(0xBAE6FD, (0.12 * light_boost).min(0.16)),
                    motif_primary: rgb_a(0x0284C7, (0.29 * light_boost).min(0.38)),
                    motif_dust: rgb_a(0x0EA5E9, (0.34 * light_boost).min(0.42)),
                    glint_a: rgb_a(0xEF4444, 0.40),
                    glint_b: rgb_a(0x10B981, 0.36),
                    glint_c: rgb_a(0xD97706, 0.38),
                    particle_primary: rgb_a(0x0EA5E9, 0.30),
                    particle_secondary: rgb_a(0x38BDF8, 0.22),
                }
            }
        }
        SeasonalTheme::WinterSnow => {
            if dark {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xE0F2FE, 0.56 * glass_boost),
                    rim_edge: rgb_a(0x7DD3FC, 0.36 * glass_boost),
                    rim_feather: rgb_a(0x7DD3FC, 0.24 * glass_boost),
                    corner_mist_a: rgb_a(0x7DD3FC, 0.15 * glass_boost),
                    corner_mist_b: rgb_a(0xE0F2FE, 0.09 * glass_boost),
                    motif_primary: rgb_a(0xBAE6FD, 0.36 * glass_boost),
                    motif_dust: rgb_a(0xF0F9FF, 0.44 * glass_boost),
                    glint_a: rgb_a(0x7DD3FC, 0.46), // 纯粹冷冽冰蓝微晶高光
                    glint_b: rgb_a(0xE0F2FE, 0.40), // 冰川白微晶折射点
                    glint_c: rgb_a(0x38BDF8, 0.34),
                    particle_primary: rgb_a(0xE0F2FE, 0.36),
                    particle_secondary: rgb_a(0x7DD3FC, 0.26),
                }
            } else {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0x0EA5E9, (0.46 * light_boost).min(0.58)),
                    rim_edge: rgb_a(0x38BDF8, (0.32 * light_boost).min(0.42)),
                    rim_feather: rgb_a(0x38BDF8, (0.20 * light_boost).min(0.28)),
                    corner_mist_a: rgb_a(0x0EA5E9, (0.13 * light_boost).min(0.18)),
                    corner_mist_b: rgb_a(0xBAE6FD, (0.12 * light_boost).min(0.16)),
                    motif_primary: rgb_a(0x0369A1, (0.30 * light_boost).min(0.40)),
                    motif_dust: rgb_a(0x0284C7, (0.35 * light_boost).min(0.44)),
                    glint_a: rgb_a(0x0284C7, 0.40),
                    glint_b: rgb_a(0x38BDF8, 0.38),
                    glint_c: rgb_a(0x0EA5E9, 0.32),
                    particle_primary: rgb_a(0x0284C7, 0.30),
                    particle_secondary: rgb_a(0x38BDF8, 0.22),
                }
            }
        }
        SeasonalTheme::NewYear => {
            if dark {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xFEF3C7, 0.56 * glass_boost),
                    rim_edge: rgb_a(0xF59E0B, 0.34 * glass_boost),
                    rim_feather: rgb_a(0xFBBF24, 0.21 * glass_boost),
                    corner_mist_a: rgb_a(0xFBBF24, 0.14 * glass_boost),
                    corner_mist_b: rgb_a(0xFEF3C7, 0.08 * glass_boost),
                    motif_primary: rgb_a(0xFDE68A, 0.36 * glass_boost),
                    motif_dust: rgb_a(0xFEF9C3, 0.44 * glass_boost),
                    glint_a: rgb_a(0xFEF9C3, 0.50),
                    glint_b: rgb_a(0xFBBF24, 0.40),
                    glint_c: rgb_a(0xFDE68A, 0.36),
                    particle_primary: rgb_a(0xFEF3C7, 0.34),
                    particle_secondary: rgb_a(0xF59E0B, 0.24),
                }
            } else {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xD97706, (0.42 * light_boost).min(0.54)),
                    rim_edge: rgb_a(0xF59E0B, (0.28 * light_boost).min(0.38)),
                    rim_feather: rgb_a(0xF59E0B, (0.18 * light_boost).min(0.24)),
                    corner_mist_a: rgb_a(0xF59E0B, (0.12 * light_boost).min(0.16)),
                    corner_mist_b: rgb_a(0xFDE68A, (0.10 * light_boost).min(0.14)),
                    motif_primary: rgb_a(0xB45309, (0.31 * light_boost).min(0.40)),
                    motif_dust: rgb_a(0xD97706, (0.36 * light_boost).min(0.44)),
                    glint_a: rgb_a(0xD97706, 0.42),
                    glint_b: rgb_a(0xF59E0B, 0.36),
                    glint_c: rgb_a(0xB45309, 0.32),
                    particle_primary: rgb_a(0xD97706, 0.28),
                    particle_secondary: rgb_a(0xF59E0B, 0.20),
                }
            }
        }
        SeasonalTheme::SpringFestival => {
            if dark {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xFDE68A, 0.54 * glass_boost),
                    rim_edge: rgb_a(0xEF4444, 0.32 * glass_boost),
                    rim_feather: rgb_a(0xF59E0B, 0.18 * glass_boost),
                    corner_mist_a: rgb_a(0xEF4444, 0.11 * glass_boost),
                    corner_mist_b: rgb_a(0xFDE68A, 0.10 * glass_boost),
                    motif_primary: rgb_a(0xFDE68A, 0.32 * glass_boost),
                    motif_dust: rgb_a(0xFEF08A, 0.40 * glass_boost),
                    glint_a: rgb_a(0xF87171, 0.36),
                    glint_b: rgb_a(0xFDE68A, 0.44),
                    glint_c: rgb_a(0xF59E0B, 0.34),
                    particle_primary: rgb_a(0xFDE68A, 0.32),
                    particle_secondary: rgb_a(0xF87171, 0.22),
                }
            } else {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xD97706, (0.42 * light_boost).min(0.54)),
                    rim_edge: rgb_a(0xDC2626, (0.28 * light_boost).min(0.38)),
                    rim_feather: rgb_a(0xEF4444, (0.15 * light_boost).min(0.22)),
                    corner_mist_a: rgb_a(0xDC2626, (0.09 * light_boost).min(0.14)),
                    corner_mist_b: rgb_a(0xF59E0B, (0.10 * light_boost).min(0.14)),
                    motif_primary: rgb_a(0xB45309, (0.28 * light_boost).min(0.36)),
                    motif_dust: rgb_a(0xD97706, (0.34 * light_boost).min(0.42)),
                    glint_a: rgb_a(0xDC2626, 0.32),
                    glint_b: rgb_a(0xD97706, 0.38),
                    glint_c: rgb_a(0xB45309, 0.30),
                    particle_primary: rgb_a(0xD97706, 0.26),
                    particle_secondary: rgb_a(0xDC2626, 0.18),
                }
            }
        }
        SeasonalTheme::MidAutumn => {
            if dark {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xFEF9C3, 0.50 * glass_boost),
                    rim_edge: rgb_a(0xCBD5E1, 0.30 * glass_boost),
                    rim_feather: rgb_a(0xE2E8F0, 0.18 * glass_boost),
                    corner_mist_a: rgb_a(0xCBD5E1, 0.12 * glass_boost),
                    corner_mist_b: rgb_a(0xFEF08A, 0.09 * glass_boost),
                    motif_primary: rgb_a(0xFEF08A, 0.27 * glass_boost),
                    motif_dust: rgb_a(0xF8FAFC, 0.38 * glass_boost),
                    glint_a: rgb_a(0xFEF9C3, 0.42),
                    glint_b: rgb_a(0xE2E8F0, 0.34),
                    glint_c: rgb_a(0xCBD5E1, 0.28),
                    particle_primary: rgb_a(0xFEF9C3, 0.30),
                    particle_secondary: rgb_a(0xCBD5E1, 0.22),
                }
            } else {
                SeasonalGpuiPalette {
                    rim_core: rgb_a(0xB45309, (0.36 * light_boost).min(0.46)),
                    rim_edge: rgb_a(0x64748B, (0.24 * light_boost).min(0.32)),
                    rim_feather: rgb_a(0x94A3B8, (0.16 * light_boost).min(0.22)),
                    corner_mist_a: rgb_a(0x94A3B8, (0.11 * light_boost).min(0.16)),
                    corner_mist_b: rgb_a(0xF59E0B, (0.08 * light_boost).min(0.12)),
                    motif_primary: rgb_a(0x92400E, (0.24 * light_boost).min(0.30)),
                    motif_dust: rgb_a(0x475569, (0.30 * light_boost).min(0.38)),
                    glint_a: rgb_a(0xB45309, 0.34),
                    glint_b: rgb_a(0x64748B, 0.28),
                    glint_c: rgb_a(0x94A3B8, 0.24),
                    particle_primary: rgb_a(0xB45309, 0.24),
                    particle_secondary: rgb_a(0x64748B, 0.18),
                }
            }
        }
        SeasonalTheme::None => {
            let zero = hsla(0.0, 0.0, 0.0, 0.0);
            SeasonalGpuiPalette {
                rim_core: zero,
                rim_edge: zero,
                rim_feather: zero,
                corner_mist_a: zero,
                corner_mist_b: zero,
                motif_primary: zero,
                motif_dust: zero,
                glint_a: zero,
                glint_b: zero,
                glint_c: zero,
                particle_primary: zero,
                particle_secondary: zero,
            }
        }
    }
}

/// 搜索栏内嵌微晶氛围层的 RTL 自适应几何锚点（纯数学函数，供渲染与单测共享）
/// - 主霜花/微纹理锚定于右端内角（RTL 自动镜像至左端内角），向内自然舒展衰减；
/// - 远端左肩角仅做极淡 11px 内呼应微光，物理让开搜索放大镜图标（x = 18..38px）与所有文字。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchBarSeasonalGeometry {
    pub primary_x: f32,
    pub primary_y: f32,
    pub primary_dir_x: f32,
    pub shoulder_x: f32,
    pub shoulder_y: f32,
    pub shoulder_dir_x: f32,
    pub mirrored_rtl: bool,
    pub draw_shoulder: bool,
}

pub fn compute_search_bar_seasonal_geometry(
    x0: f32,
    y0: f32,
    width: f32,
    _height: f32,
    scale: f32,
    rtl: bool,
) -> SearchBarSeasonalGeometry {
    let s = scale.max(0.75);
    let draw_shoulder = width >= 240.0 * s;
    if rtl {
        SearchBarSeasonalGeometry {
            primary_x: x0,
            primary_y: y0,
            primary_dir_x: 1.0,
            shoulder_x: x0 + width,
            shoulder_y: y0,
            shoulder_dir_x: -1.0,
            mirrored_rtl: true,
            draw_shoulder,
        }
    } else {
        SearchBarSeasonalGeometry {
            primary_x: x0 + width,
            primary_y: y0,
            primary_dir_x: -1.0,
            shoulder_x: x0,
            shoulder_y: y0,
            shoulder_dir_x: 1.0,
            mirrored_rtl: false,
            draw_shoulder,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// GPU 矢量微晶氛围层绘制原语（PathBuilder + GPU linear_gradient + 零硬描边）
// ─────────────────────────────────────────────────────────────────────────────

fn make_stroke(width: f32) -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width.max(0.55),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn corner_pt(origin_x: f32, origin_y: f32, dir_x: f32, dx: f32, dy: f32, unit: f32) -> (f32, f32) {
    (origin_x + dir_x * dx * unit, origin_y + dy * unit)
}

fn paint_ellipse_fill(window: &mut Window, cx: f32, cy: f32, rx: f32, ry: f32, color: Hsla) {
    if rx <= 0.1 || ry <= 0.1 || color.a <= 0.0015 {
        return;
    }
    let kx = rx * 0.552_284_8;
    let ky = ry * 0.552_284_8;
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(cx), px(cy - ry)));
    pb.cubic_bezier_to(
        point(px(cx + rx), px(cy)),
        point(px(cx + kx), px(cy - ry)),
        point(px(cx + rx), px(cy - ky)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy + ry)),
        point(px(cx + rx), px(cy + ky)),
        point(px(cx + kx), px(cy + ry)),
    );
    pb.cubic_bezier_to(
        point(px(cx - rx), px(cy)),
        point(px(cx - kx), px(cy + ry)),
        point(px(cx - rx), px(cy + ky)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy - ry)),
        point(px(cx - rx), px(cy - ky)),
        point(px(cx - kx), px(cy - ry)),
    );
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// 8 层同心平滑衰减柔雾角晕（模拟真实 GPU 径向羽化光雾，零边缘阶梯）
fn paint_radial_corner_mist(
    window: &mut Window,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    peak_color: Hsla,
    layers: usize,
) {
    if rx <= 1.0 || ry <= 1.0 || peak_color.a <= 0.002 || layers == 0 {
        return;
    }
    let denom = layers as f32;
    let per_layer_base = peak_color.a / (denom * 0.56);
    for i in 0..layers {
        let t = i as f32 / denom;
        let frac = 1.0 - t * 0.82;
        let weight = 0.26 + 0.74 * t * t;
        let layer_alpha = (per_layer_base * weight).min(peak_color.a);
        paint_ellipse_fill(
            window,
            cx,
            cy,
            rx * frac,
            ry * frac,
            hsla(peak_color.h, peak_color.s, peak_color.l, layer_alpha),
        );
    }
}

/// 绘制极克制的双层散景微光点（外柔光晕 + 内微亮核）
fn paint_bokeh_micro_glint(
    window: &mut Window,
    cx: f32,
    cy: f32,
    halo_r: f32,
    core_r: f32,
    color: Hsla,
) {
    paint_radial_corner_mist(window, cx, cy, halo_r, halo_r, scale_alpha(color, 0.34), 4);
    paint_ellipse_fill(window, cx, cy, core_r, core_r, color);
}

/// 水平 4 段无缝 GPU 硬件渐隐柔光带（0 -> edge_tint -> center_tint -> edge_tint -> 0，零硬描边）
fn paint_horizontal_fade_band(
    window: &mut Window,
    x0: f32,
    x1: f32,
    y0: f32,
    h: f32,
    edge_tint: Hsla,
    center_tint: Hsla,
) {
    let span = x1 - x0;
    if span < 12.0 || h <= 0.1 {
        return;
    }
    let clear = scale_alpha(edge_tint, 0.0);
    let x_a = x0 + span * 0.20;
    let x_mid = x0 + span * 0.50;
    let x_b = x0 + span * 0.80;

    let segs = [
        (x0, x_a - x0, clear, edge_tint),
        (x_a, x_mid - x_a, edge_tint, center_tint),
        (x_mid, x_b - x_mid, center_tint, edge_tint),
        (x_b, x1 - x_b, edge_tint, clear),
    ];
    for (sx, sw, c0, c1) in segs {
        if sw <= 0.2 {
            continue;
        }
        window.paint_quad(fill(
            Bounds::new(point(px(sx), px(y0)), size(px(sw), px(h))),
            linear_gradient(90.0, linear_color_stop(c0, 0.0), linear_color_stop(c1, 1.0)),
        ));
    }
}

/// 层 1：零硬描边柔光顶棱 / 柔雾雪韵（水平两端与竖向双向羽化渐隐，完全融入玻璃顶缘）
fn paint_soft_luminous_top_edge(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    s: f32,
    theme: SeasonalTheme,
    pal: SeasonalGpuiPalette,
) {
    let inset = (6.0 * s).min(w * 0.04);
    let left = x0 + inset;
    let right = x0 + w - inset;
    let span = right - left;
    if span < 48.0 * s {
        return;
    }

    let is_winter = matches!(theme, SeasonalTheme::Christmas | SeasonalTheme::WinterSnow);
    let feather_h = if is_winter {
        3.8 * s
    } else if theme == SeasonalTheme::NewYear {
        2.6 * s
    } else {
        3.1 * s
    };

    // 竖向 3 层双向柔羽化光带（由厚至薄递增核心清晰度，彻底零硬描边）
    paint_horizontal_fade_band(
        window,
        left,
        right,
        y0,
        feather_h,
        scale_alpha(pal.rim_feather, 0.34),
        scale_alpha(pal.rim_feather, 0.56),
    );
    paint_horizontal_fade_band(
        window,
        left + span * 0.04,
        right - span * 0.04,
        y0,
        feather_h * 0.56,
        scale_alpha(pal.rim_edge, 0.58),
        scale_alpha(pal.rim_core, 0.48),
    );

    // 核心极细玻璃顶棱折射高光线（1.15~1.45px）
    let core_h = if theme == SeasonalTheme::NewYear {
        1.45 * s
    } else {
        1.15 * s
    };
    paint_horizontal_fade_band(
        window,
        left + span * 0.06,
        right - span * 0.06,
        y0,
        core_h,
        scale_alpha(pal.rim_edge, 0.72),
        scale_alpha(pal.rim_core, 0.92),
    );

    // 元旦跨年：顶棱 2 枚极微香槟金芒高光折射点
    if theme == SeasonalTheme::NewYear {
        for frac in [0.28_f32, 0.74_f32] {
            let hx = left + span * frac;
            let hy = y0 + 0.9 * s;
            paint_radial_corner_mist(
                window,
                hx,
                hy,
                14.0 * s,
                2.2 * s,
                scale_alpha(pal.glint_a, 0.40),
                4,
            );
            paint_ellipse_fill(window, hx, hy, 1.05 * s, 1.05 * s, scale_alpha(pal.glint_a, 0.68));
        }
    }
}

/// 精密几何四角星芒微印记（极细弧线轮廓 + 内部十字微芒 + 极轻压印内透）
#[allow(clippy::too_many_arguments)]
fn paint_fine_four_point_star(
    window: &mut Window,
    cx: f32,
    cy: f32,
    outer_r: f32,
    inner_r: f32,
    stroke_w: f32,
    line_color: Hsla,
) {
    let mut fill_pb = PathBuilder::fill();
    fill_pb.move_to(point(px(cx), px(cy - outer_r)));
    fill_pb.curve_to(point(px(cx + outer_r), px(cy)), point(px(cx + inner_r), px(cy - inner_r)));
    fill_pb.curve_to(point(px(cx), px(cy + outer_r)), point(px(cx + inner_r), px(cy + inner_r)));
    fill_pb.curve_to(point(px(cx - outer_r), px(cy)), point(px(cx - inner_r), px(cy + inner_r)));
    fill_pb.curve_to(point(px(cx), px(cy - outer_r)), point(px(cx - inner_r), px(cy - inner_r)));
    fill_pb.close();
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, scale_alpha(line_color, 0.22));
    }

    let mut line_pb = make_stroke(stroke_w);
    line_pb.move_to(point(px(cx), px(cy - outer_r)));
    line_pb.curve_to(point(px(cx + outer_r), px(cy)), point(px(cx + inner_r), px(cy - inner_r)));
    line_pb.curve_to(point(px(cx), px(cy + outer_r)), point(px(cx + inner_r), px(cy + inner_r)));
    line_pb.curve_to(point(px(cx - outer_r), px(cy)), point(px(cx - inner_r), px(cy + inner_r)));
    line_pb.curve_to(point(px(cx), px(cy - outer_r)), point(px(cx - inner_r), px(cy - inner_r)));
    line_pb.close();
    if let Ok(path) = line_pb.build() {
        window.paint_path(path, line_color);
    }

    let axis_r = outer_r * 0.72;
    let mut h_pb = make_stroke(stroke_w * 0.72);
    h_pb.move_to(point(px(cx - axis_r), px(cy)));
    h_pb.line_to(point(px(cx + axis_r), px(cy)));
    if let Ok(path) = h_pb.build() {
        window.paint_path(path, line_color);
    }
    let mut v_pb = make_stroke(stroke_w * 0.72);
    v_pb.move_to(point(px(cx), px(cy - axis_r)));
    v_pb.line_to(point(px(cx), px(cy + axis_r)));
    if let Ok(path) = v_pb.build() {
        window.paint_path(path, line_color);
    }
}

/// 层 2A：圣诞 & 冬日初雪 — Antigravity 同款细腻边缘玻璃霜花 (Corner Frost Vignette)
#[allow(clippy::too_many_arguments)]
fn paint_winter_frost_vignette(
    window: &mut Window,
    w: f32,
    h: f32,
    s: f32,
    geom: SearchBarSeasonalGeometry,
    is_christmas: bool,
    pal: SeasonalGpuiPalette,
) {
    let unit = (h * 0.88).min(46.0 * s) / 42.0;
    let ox = geom.primary_x;
    let oy = geom.primary_y;
    let dx = geom.primary_dir_x;

    // 1. 主角双层柔雾径向角晕
    let (mx1, my1) = corner_pt(ox, oy, dx, 2.0, 2.0, unit);
    paint_radial_corner_mist(
        window,
        mx1,
        my1,
        (w * 0.22).min(96.0 * unit),
        (h * 0.96).min(46.0 * unit),
        pal.corner_mist_a,
        8,
    );
    let (mx2, my2) = corner_pt(ox, oy, dx, 3.0, 3.0, unit);
    paint_radial_corner_mist(
        window,
        mx2,
        my2,
        (w * 0.10).min(34.0 * unit),
        (h * 0.64).min(23.0 * unit),
        pal.corner_mist_b,
        5,
    );

    // 2. 15 根纤细枝状微冰晶霜丝（0.60~0.84px，向内迅速衰减透明）
    const FILAMENTS: &[(f32, f32, f32, f32, f32, f32)] = &[
        // 脉络 A：沿顶缘内侧轻盈伸展
        (2.8, 2.2, 18.2, 4.4, 1.00, 0.84),
        (18.2, 4.4, 35.6, 7.4, 0.64, 0.72),
        (35.6, 7.4, 53.0, 5.2, 0.30, 0.62),
        (11.6, 3.5, 19.4, 1.5, 0.78, 0.68),
        (18.2, 4.4, 25.4, 11.0, 0.64, 0.68),
        (29.0, 6.3, 37.5, 12.2, 0.42, 0.64),
        (41.8, 6.8, 48.2, 10.6, 0.26, 0.60),
        // 脉络 B：35° 斜向内角核心结晶枝
        (2.5, 3.0, 14.4, 12.0, 0.94, 0.82),
        (14.4, 12.0, 26.2, 20.0, 0.56, 0.70),
        (26.2, 20.0, 34.8, 23.2, 0.26, 0.60),
        (14.4, 12.0, 22.8, 13.6, 0.62, 0.66),
        (14.4, 12.0, 16.0, 20.2, 0.56, 0.66),
        // 脉络 C：沿侧缘向下自然延展的短霜枝
        (3.2, 5.0, 7.2, 19.2, 0.84, 0.78),
        (7.2, 19.2, 5.0, 30.8, 0.44, 0.64),
        (7.2, 19.2, 13.6, 24.8, 0.46, 0.64),
    ];
    for &(ax, ay, bx, by, amul, sw) in FILAMENTS {
        let (p0x, p0y) = corner_pt(ox, oy, dx, ax, ay, unit);
        let (p1x, p1y) = corner_pt(ox, oy, dx, bx, by, unit);
        let mut pb = make_stroke(sw * s);
        pb.move_to(point(px(p0x), px(p0y)));
        pb.line_to(point(px(p1x), px(p1y)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, scale_alpha(pal.motif_primary, amul));
        }
    }

    // 霜脉核心交汇处极微缩六角线框冰晶核（半径仅 3.1u，绝非卡通粗雪花）
    let (ncx, ncy) = corner_pt(ox, oy, dx, 14.4, 12.0, unit);
    let nr = 3.1 * unit;
    for k in 0..3 {
        let ang = (k as f32) * (std::f32::consts::PI / 3.0);
        let vx = ang.cos() * nr;
        let vy = ang.sin() * nr;
        let mut pb = make_stroke(0.64 * s);
        pb.move_to(point(px(ncx - vx), px(ncy - vy)));
        pb.line_to(point(px(ncx + vx), px(ncy + vy)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, scale_alpha(pal.motif_primary, 0.58));
        }
    }

    // 3. 16 颗极细微霜尘微点（0.58~1.05px，越靠角越密越亮、向内衰减）
    const DUST: &[(f32, f32, f32, f32)] = &[
        (5.2, 6.8, 1.05, 0.94),
        (9.8, 2.8, 0.85, 0.88),
        (11.4, 8.6, 0.72, 0.80),
        (4.2, 13.5, 0.94, 0.82),
        (16.8, 7.2, 0.76, 0.72),
        (22.0, 3.6, 0.88, 0.68),
        (19.4, 15.6, 0.68, 0.62),
        (10.6, 17.4, 0.82, 0.66),
        (27.4, 9.4, 0.76, 0.54),
        (33.0, 4.2, 0.66, 0.50),
        (24.6, 22.8, 0.64, 0.42),
        (8.2, 26.6, 0.74, 0.48),
        (39.2, 8.5, 0.70, 0.36),
        (46.4, 4.8, 0.62, 0.28),
        (31.4, 17.0, 0.60, 0.32),
        (55.5, 7.0, 0.58, 0.22),
    ];
    for &(px_d, py_d, r, amul) in DUST {
        let (cx, cy) = corner_pt(ox, oy, dx, px_d, py_d, unit);
        paint_ellipse_fill(window, cx, cy, r * s, r * s, scale_alpha(pal.motif_dust, amul));
    }

    // 4. Christmas vs WinterSnow 精致分化
    if is_christmas {
        let (g1x, g1y) = corner_pt(ox, oy, dx, 10.6, 9.2, unit);
        let (g2x, g2y) = corner_pt(ox, oy, dx, 21.8, 6.2, unit);
        let (g3x, g3y) = corner_pt(ox, oy, dx, 16.0, 17.4, unit);
        paint_bokeh_micro_glint(window, g1x, g1y, 2.8 * unit, 1.10 * unit, pal.glint_a);
        paint_bokeh_micro_glint(window, g2x, g2y, 2.5 * unit, 1.00 * unit, pal.glint_b);
        paint_bokeh_micro_glint(window, g3x, g3y, 2.3 * unit, 0.92 * unit, pal.glint_c);
    } else {
        let (g1x, g1y) = corner_pt(ox, oy, dx, 11.2, 9.0, unit);
        let (g2x, g2y) = corner_pt(ox, oy, dx, 22.4, 7.4, unit);
        paint_bokeh_micro_glint(window, g1x, g1y, 2.6 * unit, 1.02 * unit, pal.glint_a);
        paint_bokeh_micro_glint(window, g2x, g2y, 2.2 * unit, 0.88 * unit, pal.glint_b);
    }

    // 5. 远端左肩极淡呼应冷雾 + 3 根超短微霜丝（严格止步于 <= 10.4u，0 触碰搜索放大镜图标）
    if geom.draw_shoulder {
        let sox = geom.shoulder_x;
        let soy = geom.shoulder_y;
        let sdx = geom.shoulder_dir_x;
        let (smx, smy) = corner_pt(sox, soy, sdx, 2.0, 2.0, unit);
        paint_radial_corner_mist(
            window,
            smx,
            smy,
            (w * 0.06).min(28.0 * unit),
            (h * 0.50).min(20.0 * unit),
            scale_alpha(pal.corner_mist_a, 0.42),
            5,
        );
        const SHOULDER_FILAMENTS: &[(f32, f32, f32, f32, f32, f32)] = &[
            (2.2, 2.2, 9.6, 4.0, 0.46, 0.66),
            (2.0, 3.4, 7.0, 8.6, 0.38, 0.62),
            (5.8, 3.2, 10.4, 7.4, 0.26, 0.58),
        ];
        for &(ax, ay, bx, by, amul, sw) in SHOULDER_FILAMENTS {
            let (p0x, p0y) = corner_pt(sox, soy, sdx, ax, ay, unit);
            let (p1x, p1y) = corner_pt(sox, soy, sdx, bx, by, unit);
            let mut pb = make_stroke(sw * s);
            pb.move_to(point(px(p0x), px(p0y)));
            pb.line_to(point(px(p1x), px(p1y)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, scale_alpha(pal.motif_primary, amul));
            }
        }
    }
}

/// 层 2B：元旦跨年 — 香槟金角晕 + 精密几何四角星芒微印记 + 稀疏微金尘
fn paint_new_year_vignette(
    window: &mut Window,
    w: f32,
    h: f32,
    s: f32,
    geom: SearchBarSeasonalGeometry,
    pal: SeasonalGpuiPalette,
) {
    let unit = (h * 0.88).min(46.0 * s) / 42.0;
    let ox = geom.primary_x;
    let oy = geom.primary_y;
    let dx = geom.primary_dir_x;

    let (m1x, m1y) = corner_pt(ox, oy, dx, 4.0, 3.0, unit);
    paint_radial_corner_mist(
        window,
        m1x,
        m1y,
        (w * 0.22).min(88.0 * unit),
        (h * 0.94).min(44.0 * unit),
        pal.corner_mist_a,
        8,
    );
    let (m2x, m2y) = corner_pt(ox, oy, dx, 12.0, 10.0, unit);
    paint_radial_corner_mist(
        window,
        m2x,
        m2y,
        (w * 0.10).min(36.0 * unit),
        (h * 0.62).min(24.0 * unit),
        pal.corner_mist_b,
        5,
    );

    let sw = (0.72 * s).max(0.62);
    let (s1x, s1y) = corner_pt(ox, oy, dx, 15.5, 12.0, unit);
    let (s2x, s2y) = corner_pt(ox, oy, dx, 30.2, 7.2, unit);
    let (s3x, s3y) = corner_pt(ox, oy, dx, 24.4, 21.4, unit);
    paint_fine_four_point_star(
        window,
        s1x,
        s1y,
        6.0 * unit,
        1.35 * unit,
        sw,
        scale_alpha(pal.motif_primary, 0.92),
    );
    paint_fine_four_point_star(
        window,
        s2x,
        s2y,
        3.7 * unit,
        0.85 * unit,
        sw * 0.92,
        scale_alpha(pal.motif_primary, 0.64),
    );
    paint_fine_four_point_star(
        window,
        s3x,
        s3y,
        2.5 * unit,
        0.60 * unit,
        sw * 0.85,
        scale_alpha(pal.motif_primary, 0.46),
    );

    const GOLD_DUST: &[(f32, f32, f32, f32)] = &[
        (6.2, 5.4, 1.10, 0.90),
        (9.0, 16.2, 0.82, 0.76),
        (21.2, 4.4, 0.92, 0.74),
        (19.5, 17.5, 0.72, 0.64),
        (27.6, 14.2, 0.84, 0.56),
        (36.8, 5.6, 0.78, 0.48),
        (35.2, 15.8, 0.66, 0.42),
        (12.4, 24.8, 0.70, 0.46),
        (43.5, 9.4, 0.72, 0.36),
        (49.0, 5.2, 0.62, 0.28),
        (30.5, 25.0, 0.60, 0.30),
        (55.5, 8.2, 0.58, 0.22),
    ];
    for &(px_d, py_d, r, amul) in GOLD_DUST {
        let (cx, cy) = corner_pt(ox, oy, dx, px_d, py_d, unit);
        paint_ellipse_fill(window, cx, cy, r * s, r * s, scale_alpha(pal.motif_dust, amul));
    }

    if geom.draw_shoulder {
        let (smx, smy) = corner_pt(geom.shoulder_x, geom.shoulder_y, geom.shoulder_dir_x, 2.0, 2.0, unit);
        paint_radial_corner_mist(
            window,
            smx,
            smy,
            (w * 0.06).min(26.0 * unit),
            (h * 0.48).min(18.0 * unit),
            scale_alpha(pal.corner_mist_a, 0.38),
            4,
        );
    }
}

/// 层 2C：农历春节 — 温润朱砂暖金角晕 + 2 缕极简现代单线祥云几何细纹 + 微金点
fn paint_spring_festival_vignette(
    window: &mut Window,
    w: f32,
    h: f32,
    s: f32,
    geom: SearchBarSeasonalGeometry,
    pal: SeasonalGpuiPalette,
) {
    let unit = (h * 0.88).min(46.0 * s) / 42.0;
    let ox = geom.primary_x;
    let oy = geom.primary_y;
    let dx = geom.primary_dir_x;

    let (m1x, m1y) = corner_pt(ox, oy, dx, 4.0, 4.0, unit);
    paint_radial_corner_mist(
        window,
        m1x,
        m1y,
        (w * 0.22).min(90.0 * unit),
        (h * 0.96).min(46.0 * unit),
        pal.corner_mist_a,
        8,
    );
    let (m2x, m2y) = corner_pt(ox, oy, dx, 14.0, 9.0, unit);
    paint_radial_corner_mist(
        window,
        m2x,
        m2y,
        (w * 0.12).min(44.0 * unit),
        (h * 0.66).min(25.0 * unit),
        pal.corner_mist_b,
        5,
    );

    let pt = |px_l: f32, py_l: f32| {
        let (cx, cy) = corner_pt(ox, oy, dx, px_l, py_l, unit);
        point(px(cx), px(cy))
    };

    // 注意：gpui PathBuilder::cubic_bezier_to 参数顺序为 (to, control_a, control_b)
    let mut cloud1 = make_stroke((0.88 * s).max(0.74));
    cloud1.move_to(pt(3.5, 11.2));
    cloud1.cubic_bezier_to(pt(25.5, 8.8), pt(9.5, 3.2), pt(18.5, 15.8));
    cloud1.cubic_bezier_to(pt(44.5, 7.6), pt(30.8, 3.8), pt(37.5, 11.8));
    if let Ok(path) = cloud1.build() {
        window.paint_path(path, scale_alpha(pal.motif_primary, 0.88));
    }

    let mut cloud2 = make_stroke((0.74 * s).max(0.64));
    cloud2.move_to(pt(6.8, 22.0));
    cloud2.cubic_bezier_to(pt(28.5, 19.6), pt(13.5, 15.6), pt(21.0, 25.8));
    cloud2.cubic_bezier_to(pt(43.0, 18.2), pt(33.2, 15.8), pt(38.8, 20.4));
    if let Ok(path) = cloud2.build() {
        window.paint_path(path, scale_alpha(pal.glint_a, 0.56));
    }

    const GOLD_PTS: &[(f32, f32, f32, f32)] = &[
        (7.8, 5.2, 0.96, 0.84),
        (15.4, 13.6, 0.80, 0.72),
        (21.0, 5.8, 0.86, 0.68),
        (11.2, 24.4, 0.76, 0.62),
        (29.6, 12.2, 0.82, 0.54),
        (35.8, 6.2, 0.70, 0.44),
        (24.6, 24.8, 0.68, 0.42),
        (41.2, 13.4, 0.66, 0.34),
        (48.0, 7.2, 0.62, 0.28),
        (18.2, 28.0, 0.60, 0.30),
    ];
    for &(px_d, py_d, r, amul) in GOLD_PTS {
        let (cx, cy) = corner_pt(ox, oy, dx, px_d, py_d, unit);
        paint_ellipse_fill(window, cx, cy, r * s, r * s, scale_alpha(pal.motif_dust, amul));
    }

    if geom.draw_shoulder {
        let (smx, smy) = corner_pt(geom.shoulder_x, geom.shoulder_y, geom.shoulder_dir_x, 2.0, 2.0, unit);
        paint_radial_corner_mist(
            window,
            smx,
            smy,
            (w * 0.06).min(26.0 * unit),
            (h * 0.48).min(18.0 * unit),
            scale_alpha(pal.corner_mist_b, 0.40),
            4,
        );
    }
}

/// 层 2D：中秋月华 — 柔和银月光晕 + 极淡现代几何弦月细线水印 + 轻云微星
fn paint_mid_autumn_vignette(
    window: &mut Window,
    w: f32,
    h: f32,
    s: f32,
    geom: SearchBarSeasonalGeometry,
    pal: SeasonalGpuiPalette,
) {
    let unit = (h * 0.88).min(46.0 * s) / 42.0;
    let ox = geom.primary_x;
    let oy = geom.primary_y;
    let dx = geom.primary_dir_x;

    let (m1x, m1y) = corner_pt(ox, oy, dx, 14.0, 12.0, unit);
    paint_radial_corner_mist(
        window,
        m1x,
        m1y,
        (w * 0.22).min(86.0 * unit),
        (h * 0.94).min(44.0 * unit),
        pal.corner_mist_a,
        8,
    );
    let (m2x, m2y) = corner_pt(ox, oy, dx, 17.0, 14.0, unit);
    paint_radial_corner_mist(
        window,
        m2x,
        m2y,
        (w * 0.10).min(28.0 * unit),
        (h * 0.62).min(22.0 * unit),
        pal.corner_mist_b,
        5,
    );

    let mp = |lx: f32, ly: f32| {
        let (cx, cy) = corner_pt(ox, oy, dx, 16.8 + lx, 14.6 + ly, unit);
        point(px(cx), px(cy))
    };

    // 极淡现代几何弦月细线水印（单线低透明压印感，绝非实心黄块）
    let mut moon_fill = PathBuilder::fill();
    moon_fill.move_to(mp(-2.8, -7.2));
    moon_fill.cubic_bezier_to(mp(-2.4, 6.8), mp(5.8, -7.4), mp(7.8, 5.4));
    moon_fill.cubic_bezier_to(mp(-2.8, -7.2), mp(2.6, 3.6), mp(1.9, -4.0));
    moon_fill.close();
    if let Ok(path) = moon_fill.build() {
        window.paint_path(path, scale_alpha(pal.motif_primary, 0.22));
    }

    let mut moon_line = make_stroke((0.86 * s).max(0.74));
    moon_line.move_to(mp(-2.8, -7.2));
    moon_line.cubic_bezier_to(mp(-2.4, 6.8), mp(5.8, -7.4), mp(7.8, 5.4));
    moon_line.cubic_bezier_to(mp(-2.8, -7.2), mp(2.6, 3.6), mp(1.9, -4.0));
    moon_line.close();
    if let Ok(path) = moon_line.build() {
        window.paint_path(path, scale_alpha(pal.motif_primary, 0.96));
    }

    // 月下极淡流云细丝
    let pt = |px_l: f32, py_l: f32| {
        let (cx, cy) = corner_pt(ox, oy, dx, px_l, py_l, unit);
        point(px(cx), px(cy))
    };
    let mut mist = make_stroke((0.72 * s).max(0.64));
    mist.move_to(pt(7.5, 24.4));
    mist.cubic_bezier_to(pt(36.5, 23.0), pt(16.5, 21.4), pt(25.0, 27.0));
    if let Ok(path) = mist.build() {
        window.paint_path(path, scale_alpha(pal.motif_dust, 0.42));
    }

    // 1 枚极细微星芒 + 4 颗月畔微星光点
    let (stx, sty) = corner_pt(ox, oy, dx, 28.6, 8.6, unit);
    paint_fine_four_point_star(
        window,
        stx,
        sty,
        2.8 * unit,
        0.65 * unit,
        (0.64 * s).max(0.58),
        scale_alpha(pal.glint_a, 0.76),
    );
    const STARS: &[(f32, f32, f32, f32)] = &[
        (9.4, 7.8, 0.88, 0.78),
        (34.5, 15.2, 0.72, 0.56),
        (42.0, 7.4, 0.64, 0.40),
        (24.2, 19.2, 0.66, 0.48),
    ];
    for &(px_d, py_d, r, amul) in STARS {
        let (cx, cy) = corner_pt(ox, oy, dx, px_d, py_d, unit);
        paint_ellipse_fill(window, cx, cy, r * s, r * s, scale_alpha(pal.motif_dust, amul));
    }

    if geom.draw_shoulder {
        let (smx, smy) = corner_pt(geom.shoulder_x, geom.shoulder_y, geom.shoulder_dir_x, 2.0, 2.0, unit);
        paint_radial_corner_mist(
            window,
            smx,
            smy,
            (w * 0.06).min(26.0 * unit),
            (h * 0.48).min(18.0 * unit),
            scale_alpha(pal.corner_mist_a, 0.38),
            4,
        );
    }
}

/// 层 3：极低频微飘雪 / 香槟微尘（16 颗纤细柔粒，四向柔羽化淡入淡出，0 堆分配，仅 gentle_snow 启用）
#[allow(clippy::too_many_arguments)]
fn paint_gentle_particles(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    s: f32,
    tick: u64,
    rtl: bool,
    pal: SeasonalGpuiPalette,
) {
    if w < 120.0 || h < 20.0 {
        return;
    }
    // (base_x_frac, phase_y, speed_y, radius_dip, sway_phase, drift_x_speed)
    const PARTICLE_SEEDS: &[(f32, f32, f32, f32, f32, f32)] = &[
        (0.08, 0.14, 0.0085, 0.85, 0.2, 0.0005),
        (0.14, 0.62, 0.0072, 0.68, 1.4, 0.0004),
        (0.21, 0.33, 0.0096, 1.08, 2.5, 0.0006),
        (0.28, 0.78, 0.0078, 0.74, 0.8, 0.0004),
        (0.35, 0.22, 0.0090, 0.96, 3.2, 0.0005),
        (0.42, 0.56, 0.0068, 0.64, 1.9, 0.0003),
        (0.49, 0.39, 0.0102, 1.15, 4.1, 0.0006),
        (0.56, 0.84, 0.0075, 0.78, 2.7, 0.0004),
        (0.63, 0.18, 0.0088, 0.92, 0.6, 0.0005),
        (0.69, 0.66, 0.0070, 0.70, 3.9, 0.0004),
        (0.75, 0.44, 0.0094, 1.12, 1.6, 0.0005),
        (0.81, 0.27, 0.0080, 0.82, 4.8, 0.0004),
        (0.86, 0.73, 0.0074, 0.76, 2.1, 0.0004),
        (0.90, 0.12, 0.0092, 1.05, 5.3, 0.0005),
        (0.94, 0.52, 0.0076, 0.84, 0.9, 0.0003),
        (0.97, 0.36, 0.0068, 0.66, 3.5, 0.0003),
    ];

    let t = tick as f32;
    for (idx, &(base_x, phase_y, speed_y, rad, sway_phase, drift_x)) in
        PARTICLE_SEEDS.iter().enumerate()
    {
        let ny = (phase_y + t * speed_y) % 1.0;
        let nx_raw = (base_x + t * drift_x) % 1.0;
        let nx = if rtl { 1.0 - nx_raw } else { nx_raw };
        let sway = ((t * 0.052) + sway_phase).sin() * (4.2 * s);
        let px_pos = x0 + (nx * w) + sway;
        let py_pos = y0 + (2.0 * s) + ny * (h - 4.0 * s);

        // 上下左右四向柔羽化，且在搜索图标所在起始区柔和减淡至 32%，绝不干扰识别
        let v_fade = (ny / 0.22).min(1.0) * ((1.0 - ny) / 0.26).min(1.0);
        let h_edge_fade = (nx / 0.06).min(1.0) * ((1.0 - nx) / 0.06).min(1.0);
        let icon_zone_dist = if rtl { 1.0 - nx } else { nx };
        let icon_soften = if icon_zone_dist < 0.085 { 0.32 } else { 1.0 };
        let alpha_mul = v_fade * h_edge_fade * icon_soften;
        if alpha_mul <= 0.02 {
            continue;
        }

        let base_col = if idx % 2 == 0 {
            pal.particle_primary
        } else {
            pal.particle_secondary
        };
        let col = scale_alpha(base_col, alpha_mul);
        let r = rad * s;
        // 较大微粒附带极淡柔光晕，营造浅景深冰晶微尘漂浮感
        if rad >= 0.95 {
            paint_ellipse_fill(window, px_pos, py_pos, r * 2.15, r * 2.15, scale_alpha(col, 0.22));
        }
        paint_ellipse_fill(window, px_pos, py_pos, r, r, col);
    }
}

/// 渲染搜索栏非侵入微晶材质节日氛围层（100% 鼠标穿透，严格裁剪在顶栏内侧，绝不遮挡图标与文字）
#[allow(clippy::too_many_arguments)]
pub fn render_search_bar_seasonal_overlay(
    theme: SeasonalTheme,
    motion_mode: SeasonalMotionMode,
    reduced_motion: bool,
    entrance_epoch: u64,
    snow_tick: u64,
    pal: GpuiPalette,
    surface_material: SurfaceMaterial,
    rtl: bool,
) -> Option<AnyElement> {
    if theme == SeasonalTheme::None {
        return None;
    }

    let effective_motion = motion_mode.effective(reduced_motion);
    let seasonal_pal = resolve_gpui_palette(theme, pal.dark, surface_material);
    let draw_particles = effective_motion == SeasonalMotionMode::GentleSnow;
    let ui_scale = crate::typography::current_ui_scale_factor();

    let layer = div()
        .absolute()
        .inset_0()
        .size_full()
        .overflow_hidden()
        .child(
            canvas(
                |_bounds, _w, _cx| (),
                move |bounds: Bounds<Pixels>, _, window, _cx| {
                    let x0 = f32::from(bounds.origin.x);
                    let y0 = f32::from(bounds.origin.y);
                    let w = f32::from(bounds.size.width).max(1.0);
                    let h = f32::from(bounds.size.height).max(1.0);
                    let s = ui_scale.max(0.75);
                    let geom = compute_search_bar_seasonal_geometry(x0, y0, w, h, s, rtl);

                    // 1. 细腻边缘霜花 / 主题微晶氛围纹理（严格裁剪在内侧，视觉权重 <= 4%）
                    match theme {
                        SeasonalTheme::Christmas => {
                            paint_winter_frost_vignette(window, w, h, s, geom, true, seasonal_pal);
                        }
                        SeasonalTheme::WinterSnow => {
                            paint_winter_frost_vignette(window, w, h, s, geom, false, seasonal_pal);
                        }
                        SeasonalTheme::NewYear => {
                            paint_new_year_vignette(window, w, h, s, geom, seasonal_pal);
                        }
                        SeasonalTheme::SpringFestival => {
                            paint_spring_festival_vignette(window, w, h, s, geom, seasonal_pal);
                        }
                        SeasonalTheme::MidAutumn => {
                            paint_mid_autumn_vignette(window, w, h, s, geom, seasonal_pal);
                        }
                        SeasonalTheme::None => {}
                    }

                    // 2. 零硬描边柔光顶棱 / 柔雾雪韵（水平与竖向双向羽化渐隐）
                    paint_soft_luminous_top_edge(window, x0, y0, w, s, theme, seasonal_pal);

                    // 3. 极低频微飘雪 / 柔光微尘（仅 gentle_snow 且系统未开启减少动画时渲染）
                    if draw_particles {
                        paint_gentle_particles(window, x0, y0, w, h, s, snow_tick, rtl, seasonal_pal);
                    }
                },
            )
            .size_full(),
        );

    if effective_motion == SeasonalMotionMode::Entrance {
        let anim_id: SharedString = format!("search-seasonal-enter-{entrance_epoch}").into();
        Some(
            layer
                .with_animation(
                    anim_id,
                    Animation::new(Duration::from_millis(ENTRANCE_ANIMATION_MS)).with_max_fps(60.0),
                    |el, delta| {
                        // Ease-out cubic：480ms 如微霜凝结般轻盈渐显落定后静定 0 CPU
                        let eased = 1.0 - (1.0 - delta).powi(3);
                        let dy = -2.0 * (1.0 - eased);
                        el.top(px(dy)).opacity(eased)
                    },
                )
                .into_any_element(),
        )
    } else {
        Some(layer.into_any_element())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// SearchAppView 节日点缀配置同步、动效调度与就地关闭桥接（高内聚单模块承载）
// ─────────────────────────────────────────────────────────────────────────────

impl super::SearchAppView {
    pub(super) fn fetch_general_seasonal_settings(&mut self, cx: &mut gpui_kit::Context<Self>) {
        if !crate::host_router::is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        tools3000_ipc_client::call_rpc(
            "search",
            "general.getSettings",
            serde_json::json!({}),
            move |val| {
                if val.is_object() {
                    Self::push_async(&q, super::AsyncUiUpdate::GeneralSeasonalLoaded(val));
                }
            },
        );
    }

    pub(super) fn apply_general_seasonal_payload(
        &mut self,
        val: &Value,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        if !val.is_object() {
            return;
        }
        let mut changed = false;
        if let Some(reg) = val
            .get("resolvedRegion")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if self.seasonal_region_code != reg {
                self.seasonal_region_code = reg.to_string();
                changed = true;
            }
            self.region = tools3000_settings_model::region::RegionProfile::from_general(Some(val));
        }
        if self.settings.seasonal.apply_from_json(val) {
            changed = true;
        }
        if changed {
            self.seasonal_entrance_epoch = self.seasonal_entrance_epoch.wrapping_add(1);
            self.sync_seasonal_motion_loop(cx);
        }
    }

    pub(super) fn active_seasonal_theme(&self) -> SeasonalTheme {
        let lang = i18n::locale_code();
        let region = if !self.seasonal_region_code.is_empty() {
            self.seasonal_region_code.as_str()
        } else {
            match self.region {
                tools3000_settings_model::region::RegionProfile::MainlandChina => "CN",
                tools3000_settings_model::region::RegionProfile::Japan => "JP",
                tools3000_settings_model::region::RegionProfile::Global => "global",
            }
        };
        resolve_active_theme_for_config(&self.settings.seasonal, &lang, region)
    }

    pub(super) fn dismiss_seasonal_decorations_in_place(
        &mut self,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.settings.seasonal.decorations_mode = SeasonalDecorationsMode::Off;
        if crate::host_router::is_ipc_connected() {
            tools3000_ipc_client::call_rpc_fire_and_forget(
                "search",
                "general.updateSettings",
                serde_json::json!({ "seasonalDecorations": "off" }),
            );
        }
        self.action_notice = Some(i18n::tr_zh_str(
            "已关闭节日性点缀，随时可在常规设置重新开启",
        ));
        cx.notify();
    }

    pub(super) fn sync_seasonal_motion_loop(&mut self, cx: &mut gpui_kit::Context<Self>) {
        let active = self.active_seasonal_theme() != SeasonalTheme::None;
        let effective = self
            .settings
            .seasonal
            .motion_mode
            .effective(self.seasonal_reduced_motion);
        if !self.window_visible
            || !active
            || effective != SeasonalMotionMode::GentleSnow
            || self.seasonal_snow_loop_active
        {
            return;
        }
        self.seasonal_snow_loop_active = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(GENTLE_SNOW_TICK_MS))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        let visible = view.window_visible
                            && crate::window_shell::is_own_window_visible(
                                super::SEARCH_WINDOW_TITLE,
                            );
                        let still_active = view.active_seasonal_theme() != SeasonalTheme::None;
                        let still_snow = view
                            .settings
                            .seasonal
                            .motion_mode
                            .effective(view.seasonal_reduced_motion)
                            == SeasonalMotionMode::GentleSnow;
                        if !visible || !still_active || !still_snow {
                            view.seasonal_snow_loop_active = false;
                            return false;
                        }
                        view.seasonal_snow_tick = view.seasonal_snow_tick.wrapping_add(1);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn eval(
        year: i32,
        month: u32,
        day: u32,
        lang: &str,
        region: &str,
        mode: SeasonalDecorationsMode,
        preview: &str,
        allow_debug: bool,
    ) -> SeasonalTheme {
        resolve_seasonal_theme(SeasonalResolveInput {
            local_date: SeasonalDate { year, month, day },
            language_tag: lang,
            resolved_region: region,
            decorations_mode: mode,
            preview_theme: preview,
            allow_debug_preview: allow_debug,
        })
    }

    #[test]
    fn christmas_window_and_cultural_neutrality_split() {
        assert_eq!(
            eval(2026, 12, 22, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::None
        );
        assert_eq!(
            eval(2026, 12, 23, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::Christmas
        );
        assert_eq!(
            eval(2026, 12, 25, "en-US", "global", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::Christmas
        );
        assert_eq!(
            eval(2026, 12, 26, "ja-JP", "JP", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::Christmas
        );
        assert_eq!(
            eval(2026, 12, 27, "en-US", "global", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::None
        );

        // 非圣诞文化圈自动降级为无宗教符号冬日初雪
        for lang in ["ar", "ar-SA", "tr", "tr-TR", "id", "id-ID"] {
            assert_eq!(
                eval(2026, 12, 25, lang, "global", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::WinterSnow,
                "lang={lang} should resolve to WinterSnow"
            );
        }
    }

    #[test]
    fn new_year_global_window() {
        assert_eq!(
            eval(2026, 12, 30, "en-US", "global", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::None
        );
        assert_eq!(
            eval(2026, 12, 31, "ar-SA", "global", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::NewYear
        );
        assert_eq!(
            eval(2027, 1, 1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::NewYear
        );
        assert_eq!(
            eval(2027, 1, 2, "de-DE", "global", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::NewYear
        );
        assert_eq!(
            eval(2027, 1, 3, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
            SeasonalTheme::None
        );
    }

    #[test]
    fn lunar_spring_festival_and_mid_autumn_2024_to_2035() {
        let spring_cases = [
            (2024, (2, 8), (2, 9), (2, 10), (2, 16), (2, 17)),
            (2025, (1, 27), (1, 28), (1, 29), (2, 4), (2, 5)),
            (2026, (2, 15), (2, 16), (2, 17), (2, 23), (2, 24)),
            (2028, (1, 24), (1, 25), (1, 26), (2, 1), (2, 2)),
            (2031, (1, 21), (1, 22), (1, 23), (1, 29), (1, 30)),
            (2033, (1, 29), (1, 30), (1, 31), (2, 6), (2, 7)),
            (2035, (2, 6), (2, 7), (2, 8), (2, 14), (2, 15)),
        ];
        for (y, pre, eve, cny, d7, d8) in spring_cases {
            assert_eq!(
                eval(y, pre.0, pre.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::None
            );
            assert_eq!(
                eval(y, eve.0, eve.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::SpringFestival
            );
            assert_eq!(
                eval(y, cny.0, cny.1, "ko-KR", "global", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::SpringFestival
            );
            assert_eq!(
                eval(y, cny.0, cny.1, "en-US", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::SpringFestival
            );
            assert_eq!(
                eval(y, d7.0, d7.1, "zh-TW", "global", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::SpringFestival
            );
            assert_eq!(
                eval(y, d8.0, d8.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::None
            );
            assert_eq!(
                eval(y, cny.0, cny.1, "en-US", "global", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::None
            );
        }

        let mid_cases = [
            (2024, (9, 15), (9, 16), (9, 17), (9, 18), (9, 19)),
            (2025, (10, 4), (10, 5), (10, 6), (10, 7), (10, 8)),
            (2026, (9, 23), (9, 24), (9, 25), (9, 26), (9, 27)),
            (2031, (9, 29), (9, 30), (10, 1), (10, 2), (10, 3)),
            (2035, (9, 14), (9, 15), (9, 16), (9, 17), (9, 18)),
        ];
        for (y, d13, d14, d15, d16, d17) in mid_cases {
            assert_eq!(
                eval(y, d13.0, d13.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::None
            );
            assert_eq!(
                eval(y, d14.0, d14.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::MidAutumn
            );
            assert_eq!(
                eval(y, d15.0, d15.1, "vi-VN", "global", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::MidAutumn
            );
            assert_eq!(
                eval(y, d16.0, d16.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::MidAutumn
            );
            assert_eq!(
                eval(y, d17.0, d17.1, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::None
            );
            assert_eq!(
                eval(y, d15.0, d15.1, "fr-FR", "global", SeasonalDecorationsMode::Auto, "auto", true),
                SeasonalTheme::None
            );
        }
    }

    #[test]
    fn off_mode_preview_guard_and_bool_compat() {
        assert_eq!(
            eval(2026, 12, 25, "zh-CN", "CN", SeasonalDecorationsMode::Off, "christmas", true),
            SeasonalTheme::None
        );
        assert_eq!(
            eval(2026, 6, 15, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "christmas", true),
            SeasonalTheme::Christmas
        );
        assert_eq!(
            eval(2026, 6, 15, "zh-CN", "CN", SeasonalDecorationsMode::Auto, "christmas", false),
            SeasonalTheme::None
        );

        let mut cfg = SeasonalConfig::default();
        assert!(cfg.apply_from_json(&json!({
            "seasonalDecorations": false,
            "seasonalMotionMode": "gentle_snow",
            "seasonalPreviewTheme": "mid_autumn"
        })));
        assert_eq!(cfg.decorations_mode, SeasonalDecorationsMode::Off);
        assert_eq!(cfg.motion_mode, SeasonalMotionMode::GentleSnow);
        assert_eq!(cfg.preview_theme, "mid_autumn");

        let cfg_from_json = SeasonalConfig::from_general_json(Some(&json!({
            "seasonalDecorations": "auto",
            "seasonalMotionMode": "static",
            "seasonalPreviewTheme": "winter_snow"
        })));
        assert_eq!(cfg_from_json.decorations_mode.as_str(), "auto");
        assert_eq!(cfg_from_json.motion_mode.as_str(), "static");
        assert_eq!(SeasonalTheme::WinterSnow.as_str(), "winter_snow");
        assert!(!SeasonalTheme::Christmas.localized_label().is_empty());
        assert!(!SeasonalMotionMode::Entrance.localized_label().is_empty());
        assert!(!localized_preview_option_label("auto").is_empty());
    }

    #[test]
    fn reduced_motion_forces_static_and_rtl_mirrors_ambient_vignette_corners() {
        assert_eq!(
            SeasonalMotionMode::GentleSnow.effective(true),
            SeasonalMotionMode::Static
        );
        assert_eq!(
            SeasonalMotionMode::Entrance.effective(true),
            SeasonalMotionMode::Static
        );
        assert_eq!(
            SeasonalMotionMode::GentleSnow.effective(false),
            SeasonalMotionMode::GentleSnow
        );

        let ltr = compute_search_bar_seasonal_geometry(0.0, 0.0, 800.0, 54.0, 1.0, false);
        let rtl = compute_search_bar_seasonal_geometry(0.0, 0.0, 800.0, 54.0, 1.0, true);
        assert!(!ltr.mirrored_rtl);
        assert!(rtl.mirrored_rtl);
        assert!(ltr.draw_shoulder);
        assert!(rtl.draw_shoulder);
        // LTR 主霜花在右端内角向左舒展；RTL 精确镜像至左端内角向右舒展
        assert!((ltr.primary_x - 800.0).abs() < 0.01);
        assert!(ltr.primary_dir_x < 0.0);
        assert!((rtl.primary_x - 0.0).abs() < 0.01);
        assert!(rtl.primary_dir_x > 0.0);
        // 远端肩角对称锚定在对侧外角
        assert!((ltr.shoulder_x - 0.0).abs() < 0.01);
        assert!((rtl.shoulder_x - 800.0).abs() < 0.01);
        assert_eq!(ltr.primary_y, 0.0);
        assert_eq!(rtl.primary_y, 0.0);

        // system_prefers_reduced_motion 与 RuntimeCapabilities 单一事实源 1:1 贯通
        assert_eq!(
            system_prefers_reduced_motion(),
            tools3000_win32_shell::runtime_capabilities().reduced_motion
        );
        let sim_reduced = tools3000_win32_shell::resolve_runtime_capabilities(
            &tools3000_win32_shell::RawRuntimeEnv::default(),
            &tools3000_win32_shell::RuntimeChaosOverrides::from_lookup(|k| {
                (k == "TOOLS3000_SIMULATE_REDUCED_MOTION").then(|| "1".to_string())
            }),
        );
        assert!(sim_reduced.reduced_motion);
        assert_eq!(
            SeasonalMotionMode::GentleSnow.effective(sim_reduced.reduced_motion),
            SeasonalMotionMode::Static
        );
        let rdp_reduced = tools3000_win32_shell::resolve_runtime_capabilities(
            &tools3000_win32_shell::RawRuntimeEnv {
                is_remote_session: true,
                ..Default::default()
            },
            &tools3000_win32_shell::RuntimeChaosOverrides::default(),
        );
        assert!(rdp_reduced.reduced_motion);
        assert_eq!(
            SeasonalMotionMode::Entrance.effective(rdp_reduced.reduced_motion),
            SeasonalMotionMode::Static
        );
    }

    #[test]
    fn ambient_glass_palette_stays_luminous_and_restrained_across_all_materials() {
        for mat in [
            SurfaceMaterial::Mica,
            SurfaceMaterial::MicaAlt,
            SurfaceMaterial::Acrylic,
            SurfaceMaterial::Solid,
            SurfaceMaterial::Warm,
        ] {
            for dark in [false, true] {
                let p_xmas = resolve_gpui_palette(SeasonalTheme::Christmas, dark, mat);
                let p_snow = resolve_gpui_palette(SeasonalTheme::WinterSnow, dark, mat);
                let p_moon = resolve_gpui_palette(SeasonalTheme::MidAutumn, dark, mat);

                // 柔光顶棱清晰可见且克制（无高饱和硬边）
                assert!(
                    (0.30..=0.65).contains(&p_xmas.rim_core.a),
                    "christmas rim_core alpha out of range on dark={dark}, mat={mat:?}"
                );
                assert!(
                    (0.30..=0.65).contains(&p_snow.rim_core.a),
                    "winter_snow rim_core alpha out of range on dark={dark}, mat={mat:?}"
                );
                // 霜花纹理与中秋弦月水印严格控制在克制低透明区间
                assert!((0.20..=0.45).contains(&p_xmas.motif_primary.a));
                assert!((0.20..=0.45).contains(&p_snow.motif_primary.a));
                assert!((0.20..=0.32).contains(&p_moon.motif_primary.a));
                // Christmas 具备暖红/松绿散景微光，与纯粹冷冽冰蓝的 WinterSnow 明显分化
                assert!((p_xmas.glint_a.h - p_snow.glint_a.h).abs() > 0.15);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// search/seasonal_decorations.rs — 全局搜索栏离线节日点缀引擎与 GPU 矢量渲染 (SSOT)
//
// 架构准则：
//   1. 与 C++ `src/core/utils/SeasonalDecorations.cpp` 100% 算法同构（2024–2035 农历锚点 +
//      文化中立 16 语种分层，纯离线 0 联网、0 隐私请求）；
//   2. 100% 鼠标穿透（Zero Hit-Test Interference）：绝不调用 `.occlude()` 或绑定鼠标事件；
//   3. 视觉权重 <= 5%：左上（RTL 自动镜像至右上）挂件 + 顶边 2~3px 自然起伏微雪线/光棱 +
//      远端角落极淡冰霜/金箔/祥云/月华纹理；深浅双主题 + 5 档材质自适应绝不隐身；
//   4. 3 档可配置动效（`static` / `entrance` / `gentle_snow`），系统开启「减少动画」时
//      自动优雅降级为纯静态；窗口隐藏立即 0 CPU。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Duration;

use chrono::Datelike;
use gpui_kit::{
    canvas, div, hsla, point, px, rgb, Animation, AnimationExt as _, AnyElement, Bounds, Hsla,
    IntoElement, LineCap, LineJoin, ParentElement as _, PathBuilder, PathStyle, Pixels,
    SharedString, StrokeOptions, Styled as _, Window,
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
pub const EXPOSE_SEASONAL_DEBUG_CONTROLS: bool = true;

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

/// 探测 Windows 系统是否关闭了客户端区域动画（「减少动画」辅助功能）
pub fn system_prefers_reduced_motion() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut enabled: i32 = 1;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut enabled as *mut i32 as *mut core::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
        };
        if ok && enabled == 0 {
            return true;
        }
    }
    false
}

// ─────────────────────────────────────────────────────────────────────────────
// 深浅双主题 + 5 档材质自适应色板 & RTL 几何计算
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct SeasonalGpuiPalette {
    pub trim_fill: Hsla,
    pub trim_stroke: Hsla,
    pub texture: Hsla,
    pub accent_primary: Hsla,
    pub accent_secondary: Hsla,
    pub highlight: Hsla,
    pub soft_shadow: Hsla,
    pub particle_primary: Hsla,
    pub particle_secondary: Hsla,
}

fn rgb_a(hex: u32, alpha: f32) -> Hsla {
    let base = Hsla::from(rgb(hex));
    hsla(base.h, base.s, base.l, alpha.clamp(0.0, 1.0))
}

/// 根据深浅模式与 5 档表面材质求解高质感、零隐身色板（浅色积雪采用淡冰蓝 + 冷灰描边）
pub fn resolve_gpui_palette(
    theme: SeasonalTheme,
    dark: bool,
    material: SurfaceMaterial,
) -> SeasonalGpuiPalette {
    // 纯净瓷纸 / 护眼暖纸上略微增强雪线与描边对比度，确保绝对不隐身
    let light_boost = if !dark && matches!(material, SurfaceMaterial::Solid | SurfaceMaterial::Warm) {
        1.14_f32
    } else {
        1.0_f32
    };
    let tex_boost = if matches!(material, SurfaceMaterial::Mica | SurfaceMaterial::MicaAlt | SurfaceMaterial::Acrylic) {
        1.10_f32
    } else {
        1.0_f32
    };

    match theme {
        SeasonalTheme::Christmas => {
            if dark {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xF1F5F9, 0.86),
                    trim_stroke: rgb_a(0xBAE6FD, 0.44),
                    texture: rgb_a(0xBAE6FD, 0.16 * tex_boost),
                    accent_primary: rgb_a(0xDC2626, 0.96),
                    accent_secondary: rgb_a(0x991B1B, 0.96),
                    highlight: rgb_a(0xF8FAFC, 0.96),
                    soft_shadow: rgb_a(0x020617, 0.34),
                    particle_primary: rgb_a(0xF8FAFC, 0.42),
                    particle_secondary: rgb_a(0xBAE6FD, 0.30),
                }
            } else {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xE0F2FE, (0.90 * light_boost).min(0.98)),
                    trim_stroke: rgb_a(0x64748B, (0.44 * light_boost).min(0.60)),
                    texture: rgb_a(0x0284C7, 0.15 * tex_boost),
                    accent_primary: rgb_a(0xDC2626, 0.95),
                    accent_secondary: rgb_a(0xB91C1C, 0.95),
                    highlight: rgb_a(0xF8FAFC, 0.98),
                    soft_shadow: rgb_a(0x0F172A, 0.16),
                    particle_primary: rgb_a(0x38BDF8, 0.34),
                    particle_secondary: rgb_a(0x64748B, 0.24),
                }
            }
        }
        SeasonalTheme::WinterSnow => {
            if dark {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xE0F2FE, 0.86),
                    trim_stroke: rgb_a(0x7DD3FC, 0.46),
                    texture: rgb_a(0x7DD3FC, 0.18 * tex_boost),
                    accent_primary: rgb_a(0x38BDF8, 0.94),
                    accent_secondary: rgb_a(0x0EA5E9, 0.90),
                    highlight: rgb_a(0xF0F9FF, 0.96),
                    soft_shadow: rgb_a(0x020617, 0.30),
                    particle_primary: rgb_a(0xE0F2FE, 0.42),
                    particle_secondary: rgb_a(0x7DD3FC, 0.30),
                }
            } else {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xE0F2FE, (0.90 * light_boost).min(0.98)),
                    trim_stroke: rgb_a(0x64748B, (0.46 * light_boost).min(0.62)),
                    texture: rgb_a(0x0284C7, 0.17 * tex_boost),
                    accent_primary: rgb_a(0x0284C7, 0.92),
                    accent_secondary: rgb_a(0x0369A1, 0.92),
                    highlight: rgb_a(0xF0F9FF, 0.98),
                    soft_shadow: rgb_a(0x0F172A, 0.15),
                    particle_primary: rgb_a(0x0EA5E9, 0.34),
                    particle_secondary: rgb_a(0x64748B, 0.24),
                }
            }
        }
        SeasonalTheme::NewYear => {
            if dark {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xFDE68A, 0.78),
                    trim_stroke: rgb_a(0xF59E0B, 0.42),
                    texture: rgb_a(0xFBBF24, 0.20 * tex_boost),
                    accent_primary: rgb_a(0xFBBF24, 0.95),
                    accent_secondary: rgb_a(0xF59E0B, 0.90),
                    highlight: rgb_a(0xFEF9C3, 0.96),
                    soft_shadow: rgb_a(0x020617, 0.30),
                    particle_primary: rgb_a(0xFDE68A, 0.40),
                    particle_secondary: rgb_a(0xF59E0B, 0.28),
                }
            } else {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xF59E0B, (0.68 * light_boost).min(0.84)),
                    trim_stroke: rgb_a(0xB45309, (0.40 * light_boost).min(0.55)),
                    texture: rgb_a(0xB45309, 0.17 * tex_boost),
                    accent_primary: rgb_a(0xD97706, 0.94),
                    accent_secondary: rgb_a(0xB45309, 0.92),
                    highlight: rgb_a(0xFEF3C7, 0.96),
                    soft_shadow: rgb_a(0x0F172A, 0.14),
                    particle_primary: rgb_a(0xD97706, 0.30),
                    particle_secondary: rgb_a(0xF59E0B, 0.22),
                }
            }
        }
        SeasonalTheme::SpringFestival => {
            if dark {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xFDE68A, 0.76),
                    trim_stroke: rgb_a(0xEF4444, 0.44),
                    texture: rgb_a(0xFBBF24, 0.17 * tex_boost),
                    accent_primary: rgb_a(0xDC2626, 0.96),
                    accent_secondary: rgb_a(0xF59E0B, 0.94),
                    highlight: rgb_a(0xFEF08A, 0.95),
                    soft_shadow: rgb_a(0x020617, 0.32),
                    particle_primary: rgb_a(0xFDE68A, 0.38),
                    particle_secondary: rgb_a(0xF87171, 0.26),
                }
            } else {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xF59E0B, (0.70 * light_boost).min(0.86)),
                    trim_stroke: rgb_a(0xDC2626, (0.42 * light_boost).min(0.56)),
                    texture: rgb_a(0xDC2626, 0.14 * tex_boost),
                    accent_primary: rgb_a(0xDC2626, 0.95),
                    accent_secondary: rgb_a(0xD97706, 0.95),
                    highlight: rgb_a(0xFEF3C7, 0.96),
                    soft_shadow: rgb_a(0x0F172A, 0.15),
                    particle_primary: rgb_a(0xD97706, 0.30),
                    particle_secondary: rgb_a(0xDC2626, 0.22),
                }
            }
        }
        SeasonalTheme::MidAutumn => {
            if dark {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xFEF08A, 0.72),
                    trim_stroke: rgb_a(0xCBD5E1, 0.38),
                    texture: rgb_a(0xFDE68A, 0.15 * tex_boost),
                    accent_primary: rgb_a(0xFCD34D, 0.94),
                    accent_secondary: rgb_a(0xF59E0B, 0.86),
                    highlight: rgb_a(0xFEFCE8, 0.94),
                    soft_shadow: rgb_a(0x020617, 0.28),
                    particle_primary: rgb_a(0xFEF08A, 0.36),
                    particle_secondary: rgb_a(0xE2E8F0, 0.24),
                }
            } else {
                SeasonalGpuiPalette {
                    trim_fill: rgb_a(0xD97706, (0.60 * light_boost).min(0.76)),
                    trim_stroke: rgb_a(0x94A3B8, (0.42 * light_boost).min(0.56)),
                    texture: rgb_a(0x92400E, 0.14 * tex_boost),
                    accent_primary: rgb_a(0xD97706, 0.92),
                    accent_secondary: rgb_a(0xB45309, 0.88),
                    highlight: rgb_a(0xFEF3C7, 0.95),
                    soft_shadow: rgb_a(0x0F172A, 0.14),
                    particle_primary: rgb_a(0xD97706, 0.28),
                    particle_secondary: rgb_a(0x94A3B8, 0.22),
                }
            }
        }
        SeasonalTheme::None => SeasonalGpuiPalette {
            trim_fill: hsla(0.0, 0.0, 0.0, 0.0),
            trim_stroke: hsla(0.0, 0.0, 0.0, 0.0),
            texture: hsla(0.0, 0.0, 0.0, 0.0),
            accent_primary: hsla(0.0, 0.0, 0.0, 0.0),
            accent_secondary: hsla(0.0, 0.0, 0.0, 0.0),
            highlight: hsla(0.0, 0.0, 0.0, 0.0),
            soft_shadow: hsla(0.0, 0.0, 0.0, 0.0),
            particle_primary: hsla(0.0, 0.0, 0.0, 0.0),
            particle_secondary: hsla(0.0, 0.0, 0.0, 0.0),
        },
    }
}

/// 搜索栏节日挂件与角落纹理的 RTL 自适应几何锚点（纯数学函数，供渲染与单测共享）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchBarSeasonalGeometry {
    pub badge_x: f32,
    pub badge_y: f32,
    pub badge_mirror_x: bool,
    pub texture_x: f32,
    pub texture_y: f32,
    pub texture_dir_x: f32,
}

pub fn compute_search_bar_seasonal_geometry(
    x0: f32,
    y0: f32,
    width: f32,
    height: f32,
    scale: f32,
    rtl: bool,
) -> SearchBarSeasonalGeometry {
    let s = scale.max(0.75);
    let badge_offset_x = 12.5 * s;
    let badge_y = y0 + (10.5 * s).min(height * 0.28);
    let tex_offset_x = 16.0 * s;
    let tex_y = y0 + (height - 10.5 * s).max(height * 0.68);
    if rtl {
        SearchBarSeasonalGeometry {
            badge_x: x0 + width - badge_offset_x,
            badge_y,
            badge_mirror_x: true,
            texture_x: x0 + tex_offset_x,
            texture_y: tex_y,
            texture_dir_x: 1.0,
        }
    } else {
        SearchBarSeasonalGeometry {
            badge_x: x0 + badge_offset_x,
            badge_y,
            badge_mirror_x: false,
            texture_x: x0 + width - tex_offset_x,
            texture_y: tex_y,
            texture_dir_x: -1.0,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// GPU 矢量绘制原语（PathBuilder + Window::paint_path）
// ─────────────────────────────────────────────────────────────────────────────

fn make_stroke(width: f32) -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width.max(0.75),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn paint_ellipse_fill(window: &mut Window, cx: f32, cy: f32, rx: f32, ry: f32, color: Hsla) {
    if rx <= 0.1 || ry <= 0.1 || color.a <= 0.002 {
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

fn paint_ellipse_stroke(
    window: &mut Window,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    stroke_w: f32,
    color: Hsla,
) {
    if rx <= 0.1 || ry <= 0.1 || color.a <= 0.002 {
        return;
    }
    let kx = rx * 0.552_284_8;
    let ky = ry * 0.552_284_8;
    let mut pb = make_stroke(stroke_w);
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

fn paint_top_snow_drift(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    s: f32,
    pal: SeasonalGpuiPalette,
) {
    let inset = (10.0 * s).min(w * 0.08);
    let left = x0 + inset;
    let right = x0 + w - inset;
    let span = right - left;
    if span < 40.0 * s {
        return;
    }

    let waves = ((span / (78.0 * s)) as usize).clamp(4, 9);
    let ridge_h = 2.9 * s;
    let mut fill_pb = PathBuilder::fill();
    fill_pb.move_to(point(px(left), px(y0)));
    fill_pb.line_to(point(px(right), px(y0)));
    fill_pb.line_to(point(px(right), px(y0 + 0.8 * s)));
    // 下缘自然起伏波浪曲线
    for i in (0..waves).rev() {
        let t0 = (i as f32) / (waves as f32);
        let t1 = ((i + 1) as f32) / (waves as f32);
        let sx0 = left + span * t0;
        let sx1 = left + span * t1;
        let mid = (sx0 + sx1) * 0.5;
        let amp = if i % 2 == 0 { 1.0 } else { 0.66 };
        let bottom_y = y0 + ridge_h * amp;
        let next_y = if i == 0 {
            y0 + 0.8 * s
        } else {
            y0 + ridge_h * 0.45
        };
        fill_pb.cubic_bezier_to(
            point(px(sx0), px(next_y)),
            point(px(sx1 - (sx1 - mid) * 0.42), px(bottom_y)),
            point(px(mid - (mid - sx0) * 0.42), px(bottom_y)),
        );
    }
    fill_pb.close();
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, pal.trim_fill);
    }

    // 下缘极细描边（浅色模式下冷灰描边保障积雪绝不隐身）
    let mut stroke_pb = make_stroke(0.85 * s);
    stroke_pb.move_to(point(px(right), px(y0 + 0.8 * s)));
    for i in (0..waves).rev() {
        let t0 = (i as f32) / (waves as f32);
        let t1 = ((i + 1) as f32) / (waves as f32);
        let sx0 = left + span * t0;
        let sx1 = left + span * t1;
        let mid = (sx0 + sx1) * 0.5;
        let amp = if i % 2 == 0 { 1.0 } else { 0.66 };
        let bottom_y = y0 + ridge_h * amp;
        let next_y = if i == 0 {
            y0 + 0.8 * s
        } else {
            y0 + ridge_h * 0.45
        };
        stroke_pb.cubic_bezier_to(
            point(px(sx0), px(next_y)),
            point(px(sx1 - (sx1 - mid) * 0.42), px(bottom_y)),
            point(px(mid - (mid - sx0) * 0.42), px(bottom_y)),
        );
    }
    if let Ok(path) = stroke_pb.build() {
        window.paint_path(path, pal.trim_stroke);
    }
}

fn paint_top_luminous_ribbon(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    s: f32,
    theme: SeasonalTheme,
    pal: SeasonalGpuiPalette,
) {
    let inset = (14.0 * s).min(w * 0.10);
    let left = x0 + inset;
    let right = x0 + w - inset;
    let span = right - left;
    if span < 36.0 * s {
        return;
    }

    // 3 段同心渐隐光带模拟香槟金 / 祥云 / 月华微光渐弱
    let thickness = if theme == SeasonalTheme::SpringFestival {
        2.1 * s
    } else {
        1.8 * s
    };
    let segments = [
        (0.0_f32, 1.0_f32, 0.30_f32),
        (0.14_f32, 0.86_f32, 0.65_f32),
        (0.30_f32, 0.70_f32, 1.00_f32),
    ];
    for (f0, f1, mul) in segments {
        let sx0 = left + span * f0;
        let sx1 = left + span * f1;
        let mut pb = PathBuilder::fill();
        pb.move_to(point(px(sx0), px(y0)));
        pb.line_to(point(px(sx1), px(y0)));
        pb.line_to(point(px(sx1), px(y0 + thickness)));
        pb.line_to(point(px(sx0), px(y0 + thickness)));
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(
                path,
                hsla(
                    pal.trim_fill.h,
                    pal.trim_fill.s,
                    pal.trim_fill.l,
                    (pal.trim_fill.a * mul * 0.65).min(0.88),
                ),
            );
        }
    }
}

fn paint_corner_texture(
    window: &mut Window,
    geom: SearchBarSeasonalGeometry,
    s: f32,
    theme: SeasonalTheme,
    pal: SeasonalGpuiPalette,
) {
    let rx = geom.texture_x;
    let ry = geom.texture_y;
    let dx = geom.texture_dir_x;
    match theme {
        SeasonalTheme::Christmas | SeasonalTheme::WinterSnow => {
            for (ox, oy, rad) in [(0.0_f32, 0.0_f32, 4.6_f32), (13.0, -5.0, 3.0)] {
                let cx = rx + dx * ox * s;
                let cy = ry + oy * s;
                let r = rad * s;
                for k in 0..3 {
                    let ang = (k as f32) * (std::f32::consts::PI / 3.0);
                    let vx = ang.cos() * r;
                    let vy = ang.sin() * r;
                    let mut pb = make_stroke(0.85 * s);
                    pb.move_to(point(px(cx - vx), px(cy - vy)));
                    pb.line_to(point(px(cx + vx), px(cy + vy)));
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, pal.texture);
                    }
                }
            }
        }
        SeasonalTheme::NewYear => {
            for (ox, oy, rad) in [
                (0.0_f32, 0.0_f32, 1.35_f32),
                (9.0, -4.0, 1.05),
                (17.0, 1.5, 1.45),
                (26.0, -3.0, 0.95),
                (6.0, 5.0, 0.90),
            ] {
                paint_ellipse_fill(window, rx + dx * ox * s, ry + oy * s, rad * s, rad * s, pal.texture);
            }
        }
        SeasonalTheme::SpringFestival | SeasonalTheme::MidAutumn => {
            let mut pb = make_stroke(1.0 * s);
            let c0x = rx + dx * 2.0 * s;
            let c0y = ry;
            pb.move_to(point(px(c0x), px(c0y)));
            pb.cubic_bezier_to(
                point(px(c0x + dx * 22.0 * s), px(c0y - 1.2 * s)),
                point(px(c0x + dx * 7.0 * s), px(c0y - 3.6 * s)),
                point(px(c0x + dx * 15.0 * s), px(c0y + 3.0 * s)),
            );
            if let Ok(path) = pb.build() {
                window.paint_path(path, pal.texture);
            }
        }
        SeasonalTheme::None => {}
    }
}

fn paint_badge(
    window: &mut Window,
    geom: SearchBarSeasonalGeometry,
    s: f32,
    theme: SeasonalTheme,
    pal: SeasonalGpuiPalette,
) {
    let ax = geom.badge_x;
    let ay = geom.badge_y;
    let mx = if geom.badge_mirror_x { -1.0_f32 } else { 1.0_f32 };
    let pt = |lx: f32, ly: f32| point(px(ax + lx * mx * s), px(ay + ly * s));

    match theme {
        SeasonalTheme::Christmas => {
            // 柔和底影
            paint_ellipse_fill(window, ax + 0.5 * mx * s, ay + 3.4 * s, 6.8 * s, 1.9 * s, pal.soft_shadow);
            // 绒面红帽身
            let mut hat = PathBuilder::fill();
            hat.move_to(pt(-5.6, 2.3));
            hat.cubic_bezier_to(pt(7.2, -4.1), pt(-4.2, -5.2), pt(1.4, -8.3));
            hat.cubic_bezier_to(pt(5.4, 2.2), pt(5.6, -2.8), pt(4.2, -1.3));
            hat.line_to(pt(-5.6, 2.3));
            hat.close();
            if let Ok(path) = hat.build() {
                window.paint_path(path, pal.accent_primary);
            }
            let mut hat_rim = make_stroke(0.78 * s);
            hat_rim.move_to(pt(-5.6, 2.3));
            hat_rim.cubic_bezier_to(pt(7.2, -4.1), pt(-4.2, -5.2), pt(1.4, -8.3));
            hat_rim.cubic_bezier_to(pt(5.4, 2.2), pt(5.6, -2.8), pt(4.2, -1.3));
            hat_rim.close();
            if let Ok(path) = hat_rim.build() {
                window.paint_path(path, pal.accent_secondary);
            }
            // 三段蓬松白毛边 + 冷灰细腻轮廓
            for (px_l, py_l, rx, ry) in [
                (-3.8_f32, 2.4_f32, 2.7_f32, 1.75_f32),
                (0.1, 2.1, 3.2, 1.9),
                (3.9, 2.3, 2.6, 1.7),
            ] {
                let cx = ax + px_l * mx * s;
                let cy = ay + py_l * s;
                paint_ellipse_fill(window, cx, cy, rx * s, ry * s, pal.highlight);
                paint_ellipse_stroke(window, cx, cy, rx * s, ry * s, 0.7 * s, pal.trim_stroke);
            }
            // 帽尖绒球
            let pom_x = ax + 7.4 * mx * s;
            let pom_y = ay - 3.4 * s;
            paint_ellipse_fill(window, pom_x, pom_y, 2.0 * s, 2.0 * s, pal.highlight);
            paint_ellipse_stroke(window, pom_x, pom_y, 2.0 * s, 2.0 * s, 0.7 * s, pal.trim_stroke);
        }
        SeasonalTheme::WinterSnow => {
            let r = 6.6 * s;
            paint_ellipse_fill(window, ax, ay + 0.8 * s, r * 0.78, r * 0.78, pal.soft_shadow);
            for i in 0..6 {
                let ang = (i as f32) * (std::f32::consts::PI / 3.0) - std::f32::consts::FRAC_PI_2;
                let ca = ang.cos();
                let sa = ang.sin();
                let mut arm = make_stroke(1.35 * s);
                arm.move_to(point(px(ax), px(ay)));
                arm.line_to(point(px(ax + ca * r), px(ay + sa * r)));
                if let Ok(path) = arm.build() {
                    window.paint_path(path, pal.accent_primary);
                }
                let mid_x = ax + ca * r * 0.56;
                let mid_y = ay + sa * r * 0.56;
                let br = r * 0.34;
                for side in [-0.58_f32, 0.58_f32] {
                    let bang = ang + side;
                    let mut b_pb = make_stroke(0.95 * s);
                    b_pb.move_to(point(px(mid_x), px(mid_y)));
                    b_pb.line_to(point(px(mid_x + bang.cos() * br), px(mid_y + bang.sin() * br)));
                    if let Ok(path) = b_pb.build() {
                        window.paint_path(path, pal.accent_primary);
                    }
                }
            }
            paint_ellipse_fill(window, ax, ay, 2.0 * s, 2.0 * s, pal.highlight);
            paint_ellipse_stroke(window, ax, ay, 2.0 * s, 2.0 * s, 0.9 * s, pal.accent_primary);
        }
        SeasonalTheme::NewYear => {
            let draw_star4 = |window: &mut Window, cx: f32, cy: f32, outer: f32, inner: f32, fill: Hsla, rim: Hsla| {
                let mut pb = PathBuilder::fill();
                pb.move_to(point(px(cx), px(cy - outer)));
                pb.curve_to(point(px(cx + outer), px(cy)), point(px(cx + inner), px(cy - inner)));
                pb.curve_to(point(px(cx), px(cy + outer)), point(px(cx + inner), px(cy + inner)));
                pb.curve_to(point(px(cx - outer), px(cy)), point(px(cx - inner), px(cy + inner)));
                pb.curve_to(point(px(cx), px(cy - outer)), point(px(cx - inner), px(cy - inner)));
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, fill);
                }
                let mut rpb = make_stroke(0.7 * s);
                rpb.move_to(point(px(cx), px(cy - outer)));
                rpb.curve_to(point(px(cx + outer), px(cy)), point(px(cx + inner), px(cy - inner)));
                rpb.curve_to(point(px(cx), px(cy + outer)), point(px(cx + inner), px(cy + inner)));
                rpb.curve_to(point(px(cx - outer), px(cy)), point(px(cx - inner), px(cy + inner)));
                rpb.curve_to(point(px(cx), px(cy - outer)), point(px(cx - inner), px(cy - inner)));
                rpb.close();
                if let Ok(path) = rpb.build() {
                    window.paint_path(path, rim);
                }
            };
            draw_star4(window, ax - 0.6 * mx * s, ay + 0.4 * s, 6.4 * s, 1.55 * s, pal.accent_primary, pal.accent_secondary);
            draw_star4(window, ax + 5.2 * mx * s, ay - 3.6 * s, 3.2 * s, 0.80 * s, pal.highlight, pal.accent_secondary);
        }
        SeasonalTheme::SpringFestival => {
            let cy = ay + 1.4 * s;
            paint_ellipse_fill(window, ax, cy + 0.8 * s, 5.6 * s, 4.6 * s, pal.soft_shadow);
            // 提绳
            let mut rope = make_stroke(1.0 * s);
            rope.move_to(point(px(ax), px(cy - 7.0 * s)));
            rope.line_to(point(px(ax), px(cy - 4.4 * s)));
            if let Ok(path) = rope.build() {
                window.paint_path(path, pal.accent_secondary);
            }
            // 主体红灯笼
            paint_ellipse_fill(window, ax, cy, 5.2 * s, 4.3 * s, pal.accent_primary);
            paint_ellipse_stroke(window, ax, cy, 5.2 * s, 4.3 * s, 0.8 * s, pal.accent_secondary);
            paint_ellipse_stroke(window, ax, cy, 2.3 * s, 4.2 * s, 0.72 * s, pal.accent_secondary);
            // 上下金扣 + 垂穗
            let mut cap_top = make_stroke(1.7 * s);
            cap_top.move_to(point(px(ax - 2.0 * s), px(cy - 4.3 * s)));
            cap_top.line_to(point(px(ax + 2.0 * s), px(cy - 4.3 * s)));
            if let Ok(path) = cap_top.build() {
                window.paint_path(path, pal.accent_secondary);
            }
            let mut cap_bot = make_stroke(1.6 * s);
            cap_bot.move_to(point(px(ax - 1.8 * s), px(cy + 4.3 * s)));
            cap_bot.line_to(point(px(ax + 1.8 * s), px(cy + 4.3 * s)));
            if let Ok(path) = cap_bot.build() {
                window.paint_path(path, pal.accent_secondary);
            }
            let mut tassel = make_stroke(1.0 * s);
            tassel.move_to(point(px(ax), px(cy + 4.6 * s)));
            tassel.line_to(point(px(ax), px(cy + 7.8 * s)));
            if let Ok(path) = tassel.build() {
                window.paint_path(path, pal.accent_secondary);
            }
            paint_ellipse_fill(window, ax - 1.5 * s, cy - 1.3 * s, 0.95 * s, 0.70 * s, pal.highlight);
        }
        SeasonalTheme::MidAutumn => {
            let mut moon = PathBuilder::fill();
            moon.move_to(pt(2.3, -5.4));
            moon.cubic_bezier_to(pt(1.9, 5.2), pt(-4.4, -5.6), pt(-5.8, 4.2));
            moon.cubic_bezier_to(pt(2.3, -5.4), pt(-1.9, 2.6), pt(-1.4, -3.0));
            moon.close();
            if let Ok(path) = moon.build() {
                window.paint_path(path, pal.accent_primary);
            }
            let mut moon_rim = make_stroke(0.7 * s);
            moon_rim.move_to(pt(2.3, -5.4));
            moon_rim.cubic_bezier_to(pt(1.9, 5.2), pt(-4.4, -5.6), pt(-5.8, 4.2));
            moon_rim.cubic_bezier_to(pt(2.3, -5.4), pt(-1.9, 2.6), pt(-1.4, -3.0));
            moon_rim.close();
            if let Ok(path) = moon_rim.build() {
                window.paint_path(path, pal.accent_secondary);
            }
            paint_ellipse_fill(window, ax + 3.4 * mx * s, ay - 1.3 * s, 1.2 * s, 1.2 * s, pal.highlight);
            paint_ellipse_fill(window, ax + 5.2 * mx * s, ay + 1.5 * s, 0.85 * s, 0.85 * s, pal.highlight);
        }
        SeasonalTheme::None => {}
    }
}

/// 极低频微飘雪 / 微光粒（12 颗确定性伪随机柔粒，0 堆分配，仅 gentle_snow 启用）
fn paint_gentle_particles(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    s: f32,
    tick: u64,
    pal: SeasonalGpuiPalette,
) {
    if w < 120.0 || h < 20.0 {
        return;
    }
    const PARTICLE_SEEDS: &[(f32, f32, f32, f32, f32)] = &[
        (0.07, 0.12, 0.011, 1.35, 0.0),
        (0.15, 0.58, 0.009, 1.05, 1.2),
        (0.24, 0.31, 0.013, 1.45, 2.4),
        (0.33, 0.74, 0.010, 1.15, 0.7),
        (0.42, 0.19, 0.012, 1.30, 3.1),
        (0.51, 0.62, 0.008, 1.00, 1.9),
        (0.60, 0.41, 0.014, 1.50, 4.2),
        (0.69, 0.83, 0.010, 1.10, 2.7),
        (0.77, 0.25, 0.012, 1.35, 0.5),
        (0.84, 0.67, 0.009, 1.05, 3.8),
        (0.91, 0.48, 0.011, 1.25, 1.5),
        (0.96, 0.16, 0.013, 1.15, 5.0),
    ];

    let t = tick as f32;
    for (idx, &(base_x, phase_y, speed_y, rad, sway_phase)) in PARTICLE_SEEDS.iter().enumerate() {
        let ny = (phase_y + t * speed_y) % 1.0;
        let sway = ((t * 0.065) + sway_phase).sin() * (5.5 * s);
        let px_pos = x0 + (base_x * w) + sway;
        let py_pos = y0 + (2.0 * s) + ny * (h - 4.0 * s);
        // 顶部与底部柔和淡入淡出，彻底避免生硬跳变
        let edge_fade = (ny / 0.18).min(1.0) * ((1.0 - ny) / 0.22).min(1.0);
        let base_col = if idx % 2 == 0 {
            pal.particle_primary
        } else {
            pal.particle_secondary
        };
        let col = hsla(base_col.h, base_col.s, base_col.l, base_col.a * edge_fade);
        paint_ellipse_fill(window, px_pos, py_pos, rad * s, rad * s, col);
    }
}

/// 渲染搜索栏非侵入节日点缀层（100% 鼠标穿透，无 `.occlude()`，无任何鼠标事件拦截）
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

                    // 1. 极低频微飘雪 / 微光粒（仅 gentle_snow 模式且非减少动画时渲染）
                    if draw_particles {
                        paint_gentle_particles(window, x0, y0, w, h, s, snow_tick, seasonal_pal);
                    }

                    // 2. 远端角落极淡纹理
                    paint_corner_texture(window, geom, s, theme, seasonal_pal);

                    // 3. 顶边 2~3px 自然起伏积雪线 / 微光带
                    match theme {
                        SeasonalTheme::Christmas | SeasonalTheme::WinterSnow => {
                            paint_top_snow_drift(window, x0, y0, w, s, seasonal_pal);
                        }
                        SeasonalTheme::NewYear
                        | SeasonalTheme::SpringFestival
                        | SeasonalTheme::MidAutumn => {
                            paint_top_luminous_ribbon(window, x0, y0, w, s, theme, seasonal_pal);
                        }
                        SeasonalTheme::None => {}
                    }

                    // 4. 起始角精致微挂件（RTL 下自动镜像至右上角）
                    paint_badge(window, geom, s, theme, seasonal_pal);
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
                        // Ease-out cubic：480ms 轻盈入场渐显落定后静定 0 CPU
                        let eased = 1.0 - (1.0 - delta).powi(3);
                        let dy = -3.0 * (1.0 - eased);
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
    fn reduced_motion_forces_static_and_rtl_mirrors_badge_anchor() {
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
        assert!(!ltr.badge_mirror_x);
        assert!(rtl.badge_mirror_x);
        assert!(ltr.badge_x < 40.0);
        assert!(rtl.badge_x > 760.0);
        assert!(((ltr.badge_x - 0.0) - (800.0 - rtl.badge_x)).abs() < 0.01);
        assert!(ltr.texture_x > 760.0);
        assert!(rtl.texture_x < 40.0);
    }

    #[test]
    fn light_mode_snow_keeps_visible_outline_on_solid_and_warm_surfaces() {
        for mat in [
            SurfaceMaterial::Mica,
            SurfaceMaterial::MicaAlt,
            SurfaceMaterial::Acrylic,
            SurfaceMaterial::Solid,
            SurfaceMaterial::Warm,
        ] {
            let p_xmas = resolve_gpui_palette(SeasonalTheme::Christmas, false, mat);
            let p_snow = resolve_gpui_palette(SeasonalTheme::WinterSnow, false, mat);
            assert!(p_xmas.trim_stroke.a >= 0.40, "light mode snow outline too faint on {mat:?}");
            assert!(p_snow.trim_stroke.a >= 0.42, "light mode winter snow outline too faint on {mat:?}");
        }
    }
}

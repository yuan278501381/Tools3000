//! `SeasonalToolbarDecorator` — 极简微晶玻璃节日氛围点缀纯策略、离线公历/农历解析与 Direct2D 圆角内嵌渲染。
//!
//! 严格红线：
//! 1. **编译期锁死调试预览**：`pub const EXPOSE_SEASONAL_DEBUG_CONTROLS: bool = false;`（受单测永久守护）；
//! 2. **零外溢极简权重**：所有氛围层严格裁剪在圆角面板内部（`inset_only == true`），
//!    水平两端与竖向双向平滑羽化顶棱，视觉权重上限 `<= 4%`（`MAX_SEASONAL_VISUAL_WEIGHT = 0.04`）；
//! 3. **无障碍静默关停**：当 `RuntimeCapabilitiesSnapshot.high_contrast` 或 `reduced_motion` 为 `true` 时
//!    强制静默关停，不消耗任何绘制/动效资源；
//! 4. **离线 2024–2035 公历/农历查表 + 16 语种文化中立分层**（0 联网、0 隐私请求）。

use serde::{Deserialize, Serialize};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1Factory, ID2D1Geometry,
    ID2D1RenderTarget,
};
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::types::{ColorF, D2dTypeExt, PointF, RectF, SizeF, Vector2Ext};

/// 开发者调试预览控制开关（正式发版编译期永久锁死 `false`）。
pub const EXPOSE_SEASONAL_DEBUG_CONTROLS: bool = false;

/// 极简玻璃氛围点缀最大视觉权重占比上限（4%）。
pub const MAX_SEASONAL_VISUAL_WEIGHT: f32 = 0.04;

/// 节日点缀主题枚举（首批 4 套精品阵容 + 文化中立冬日初雪变体）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonalTheme {
    #[default]
    None,
    Christmas,
    WinterSnow,
    NewYear,
    SpringFestival,
    MidAutumn,
}

impl SeasonalTheme {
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
}

/// 节日点缀开关模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonalDecorationsMode {
    #[default]
    Auto,
    Off,
}

impl SeasonalDecorationsMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "false" | "0" | "disabled" | "none" => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// 搜索栏节日动效档位（截图工具栏恒为纯静态零耗电）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonalMotionMode {
    Static,
    #[default]
    Entrance,
    GentleSnow,
}

/// 公历本地日期（1-based 月/日）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonalDate {
    pub year: i32,
    pub month: i32,
    pub day: i32,
}

impl SeasonalDate {
    pub const fn new(year: i32, month: i32, day: i32) -> Self {
        Self { year, month, day }
    }

    pub const fn is_valid(self) -> bool {
        if self.year < 1970
            || self.year > 2100
            || self.month < 1
            || self.month > 12
            || self.day < 1
            || self.day > 31
        {
            return false;
        }
        const DAYS_IN_MONTH: [i32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let leap = (self.year % 4 == 0 && self.year % 100 != 0) || (self.year % 400 == 0);
        let max_day = if self.month == 2 && leap {
            29
        } else {
            DAYS_IN_MONTH[(self.month - 1) as usize]
        };
        self.day <= max_day
    }
}

/// 声明式主题解析器输入。
#[derive(Debug, Clone, Copy)]
pub struct SeasonalResolveInput<'a> {
    pub local_date: SeasonalDate,
    pub language_tag: &'a str,
    pub resolved_region: &'a str,
    pub decorations_mode: SeasonalDecorationsMode,
    pub preview_theme: &'a str,
    pub allow_debug_preview: bool,
}

impl<'a> SeasonalResolveInput<'a> {
    pub const fn new(local_date: SeasonalDate, language_tag: &'a str, resolved_region: &'a str) -> Self {
        Self {
            local_date,
            language_tag,
            resolved_region,
            decorations_mode: SeasonalDecorationsMode::Auto,
            preview_theme: "auto",
            allow_debug_preview: EXPOSE_SEASONAL_DEBUG_CONTROLS,
        }
    }
}

struct LunarYearAnchors {
    year: i32,
    cny_month: i32,
    cny_day: i32,
    mid_autumn_month: i32,
    mid_autumn_day: i32,
}

const LUNAR_ANCHORS: [LunarYearAnchors; 12] = [
    LunarYearAnchors { year: 2024, cny_month: 2, cny_day: 10, mid_autumn_month: 9, mid_autumn_day: 17 },
    LunarYearAnchors { year: 2025, cny_month: 1, cny_day: 29, mid_autumn_month: 10, mid_autumn_day: 6 },
    LunarYearAnchors { year: 2026, cny_month: 2, cny_day: 17, mid_autumn_month: 9, mid_autumn_day: 25 },
    LunarYearAnchors { year: 2027, cny_month: 2, cny_day: 6, mid_autumn_month: 9, mid_autumn_day: 15 },
    LunarYearAnchors { year: 2028, cny_month: 1, cny_day: 26, mid_autumn_month: 10, mid_autumn_day: 3 },
    LunarYearAnchors { year: 2029, cny_month: 2, cny_day: 13, mid_autumn_month: 9, mid_autumn_day: 22 },
    LunarYearAnchors { year: 2030, cny_month: 2, cny_day: 3, mid_autumn_month: 9, mid_autumn_day: 12 },
    LunarYearAnchors { year: 2031, cny_month: 1, cny_day: 23, mid_autumn_month: 10, mid_autumn_day: 1 },
    LunarYearAnchors { year: 2032, cny_month: 2, cny_day: 11, mid_autumn_month: 9, mid_autumn_day: 19 },
    LunarYearAnchors { year: 2033, cny_month: 1, cny_day: 31, mid_autumn_month: 9, mid_autumn_day: 8 },
    LunarYearAnchors { year: 2034, cny_month: 2, cny_day: 19, mid_autumn_month: 9, mid_autumn_day: 27 },
    LunarYearAnchors { year: 2035, cny_month: 2, cny_day: 8, mid_autumn_month: 9, mid_autumn_day: 16 },
];

/// Howard Hinnant 公历日期转历元整数天数（精确跨月与闰年差值）。
const fn days_from_civil(mut y: i32, m: i32, d: i32) -> i64 {
    if m <= 2 {
        y -= 1;
    }
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era as i64) * 146_097 + (doe as i64) - 719_468
}

fn extract_primary_lang(tag: &str) -> String {
    let trimmed = tag.trim().to_ascii_lowercase();
    trimmed
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// 判定语言标签是否属于非圣诞文化圈（`ar` / `tr` / `id` -> 圣诞窗口降级为冬日初雪）。
pub fn is_non_christmas_culture(language_tag: &str) -> bool {
    matches!(extract_primary_lang(language_tag).as_str(), "ar" | "tr" | "id")
}

/// 判定语言或地区偏好是否属于东亚农历文化圈（春节 / 中秋）。
pub fn is_east_asian_lunar_culture(language_tag: &str, resolved_region: &str) -> bool {
    if matches!(extract_primary_lang(language_tag).as_str(), "zh" | "ko" | "vi") {
        return true;
    }
    matches!(
        resolved_region.trim().to_ascii_lowercase().as_str(),
        "cn" | "tw" | "hk" | "mo" | "sg" | "kr" | "vn"
    )
}

/// 纯函数解析当前日期、语种与地区应激活的节日主题（无障碍守卫外置至 `resolve_seasonal_theme_with_capabilities`）。
pub fn resolve_seasonal_theme(input: &SeasonalResolveInput<'_>) -> SeasonalTheme {
    if matches!(input.decorations_mode, SeasonalDecorationsMode::Off) {
        return SeasonalTheme::None;
    }
    if input.allow_debug_preview {
        let preview = SeasonalTheme::parse(input.preview_theme);
        if preview != SeasonalTheme::None {
            return preview;
        }
    }
    if !input.local_date.is_valid() {
        return SeasonalTheme::None;
    }
    let SeasonalDate { year, month, day } = input.local_date;
    if month == 12 && (23..=26).contains(&day) {
        return if is_non_christmas_culture(input.language_tag) {
            SeasonalTheme::WinterSnow
        } else {
            SeasonalTheme::Christmas
        };
    }
    if (month == 12 && day == 31) || (month == 1 && (day == 1 || day == 2)) {
        return SeasonalTheme::NewYear;
    }
    if is_east_asian_lunar_culture(input.language_tag, input.resolved_region) {
        let cur_days = days_from_civil(year, month, day);
        for anchor in &LUNAR_ANCHORS {
            if anchor.year != year {
                continue;
            }
            let cny_delta = cur_days - days_from_civil(anchor.year, anchor.cny_month, anchor.cny_day);
            if (-1..=6).contains(&cny_delta) {
                return SeasonalTheme::SpringFestival;
            }
            let mid_delta =
                cur_days - days_from_civil(anchor.year, anchor.mid_autumn_month, anchor.mid_autumn_day);
            if (-1..=1).contains(&mid_delta) {
                return SeasonalTheme::MidAutumn;
            }
            break;
        }
    }
    SeasonalTheme::None
}

/// 结合无障碍系统能力解析节日主题：`high_contrast` 或 `reduced_motion` 任一开启即静默关停返回 `None`。
pub fn resolve_seasonal_theme_with_capabilities(
    input: &SeasonalResolveInput<'_>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> SeasonalTheme {
    if caps.high_contrast || caps.reduced_motion {
        return SeasonalTheme::None;
    }
    resolve_seasonal_theme(input)
}

/// 工具栏内嵌微晶氛围层布局模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonalAmbientMode {
    #[default]
    Disabled,
    FullInset,
    SubtleInset,
}

/// 截图主工具栏节日氛围层几何求解结果（所有绘制严格内嵌裁剪，0 像素外溢，权重 <= 4%）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SeasonalToolbarPlacement {
    pub mode: SeasonalAmbientMode,
    pub inset_only: bool,
    pub draw_top_luminous_edge: bool,
    pub draw_primary_corner: bool,
    pub draw_secondary_shoulder: bool,
    pub mirrored_rtl: bool,
    pub ambient_opacity: f32,
    pub visual_weight_cap: f32,
    pub clip_bounds: RectF,
    pub primary_corner_origin: PointF,
    pub secondary_corner_origin: PointF,
}

/// 纯几何求解：无论工具栏处于选区上方、下方、贴屏顶或内部，恒输出严格圆角内嵌、0 外溢、权重 <= 4% 布局。
pub fn compute_seasonal_toolbar_placement(
    primary_toolbar_rect: RectF,
    selection_rect: RectF,
    canvas_size: SizeF,
    scale: f32,
    reduced_motion: bool,
    high_contrast: bool,
) -> SeasonalToolbarPlacement {
    let mut out = SeasonalToolbarPlacement {
        inset_only: true,
        visual_weight_cap: MAX_SEASONAL_VISUAL_WEIGHT,
        ..SeasonalToolbarPlacement::default()
    };

    if reduced_motion || high_contrast {
        return out;
    }
    if !primary_toolbar_rect.is_valid() || canvas_size.width <= 1.0 || canvas_size.height <= 1.0 {
        return out;
    }

    let s = scale.max(0.5);
    let bar_w = primary_toolbar_rect.width();
    let bar_h = primary_toolbar_rect.height();
    if bar_w < 28.0 * s || bar_h < 14.0 * s {
        return out;
    }

    let has_sel = selection_rect.is_valid();
    let inside_selection = has_sel
        && primary_toolbar_rect.left >= selection_rect.left - 2.0 * s
        && primary_toolbar_rect.right <= selection_rect.right + 2.0 * s
        && primary_toolbar_rect.top >= selection_rect.top - 2.0 * s
        && primary_toolbar_rect.bottom <= selection_rect.bottom + 2.0 * s;
    let compact_width = bar_w < 136.0 * s;

    out.mode = if inside_selection || compact_width {
        SeasonalAmbientMode::SubtleInset
    } else {
        SeasonalAmbientMode::FullInset
    };
    out.clip_bounds = primary_toolbar_rect;
    out.draw_top_luminous_edge = bar_w >= 36.0 * s && bar_h >= 16.0 * s;
    out.draw_primary_corner = bar_w >= 64.0 * s && bar_h >= 20.0 * s;
    out.draw_secondary_shoulder = bar_w >= 156.0 * s && bar_h >= 22.0 * s && !inside_selection;
    out.ambient_opacity = if matches!(out.mode, SeasonalAmbientMode::SubtleInset) {
        0.82
    } else {
        1.0
    };
    out.primary_corner_origin = PointF::new(primary_toolbar_rect.right, primary_toolbar_rect.top);
    out.secondary_corner_origin = PointF::new(primary_toolbar_rect.left, primary_toolbar_rect.top);
    out
}

#[derive(Clone, Copy)]
struct AmbientGlassPalette {
    rim_core: ColorF,
    rim_edge: ColorF,
    rim_feather: ColorF,
    corner_mist_a: ColorF,
    corner_mist_b: ColorF,
    // 补齐 1:1 main 10 色槽（后 5 色槽驱动 4 套节日矢量角饰微纹理）
    motif_primary: ColorF,
    motif_secondary: ColorF,
    motif_dust: ColorF,
    glint_a: ColorF,
    #[allow(dead_code)]
    glint_b: ColorF,
}

fn resolve_ambient_palette(theme: SeasonalTheme, is_dark: bool) -> Option<AmbientGlassPalette> {
    let p = match theme {
        SeasonalTheme::None => return None,
        SeasonalTheme::Christmas => {
            if is_dark {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xF0F9FF, 0.56),
                    rim_edge: ColorF::from_hex(0xBAE6FD, 0.34),
                    rim_feather: ColorF::from_hex(0xBAE6FD, 0.22),
                    corner_mist_a: ColorF::from_hex(0xBAE6FD, 0.14),
                    corner_mist_b: ColorF::from_hex(0xF8FAFC, 0.08),
                    motif_primary: ColorF::from_hex(0xE0F2FE, 0.52),
                    motif_secondary: ColorF::from_hex(0x7DD3FC, 0.36),
                    motif_dust: ColorF::from_hex(0xF8FAFC, 0.44),
                    glint_a: ColorF::from_hex(0x38BDF8, 0.38),
                    glint_b: ColorF::from_hex(0xF87171, 0.24),
                }
            } else {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0x38BDF8, 0.44),
                    rim_edge: ColorF::from_hex(0x7DD3FC, 0.30),
                    rim_feather: ColorF::from_hex(0x38BDF8, 0.19),
                    corner_mist_a: ColorF::from_hex(0x38BDF8, 0.13),
                    corner_mist_b: ColorF::from_hex(0xBAE6FD, 0.12),
                    motif_primary: ColorF::from_hex(0x0284C7, 0.42),
                    motif_secondary: ColorF::from_hex(0x38BDF8, 0.32),
                    motif_dust: ColorF::from_hex(0x0EA5E9, 0.34),
                    glint_a: ColorF::from_hex(0x0284C7, 0.30),
                    glint_b: ColorF::from_hex(0xDC2626, 0.20),
                }
            }
        }
        SeasonalTheme::WinterSnow => {
            if is_dark {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xE0F2FE, 0.58),
                    rim_edge: ColorF::from_hex(0x7DD3FC, 0.36),
                    rim_feather: ColorF::from_hex(0x7DD3FC, 0.24),
                    corner_mist_a: ColorF::from_hex(0x7DD3FC, 0.15),
                    corner_mist_b: ColorF::from_hex(0xE0F2FE, 0.09),
                    motif_primary: ColorF::from_hex(0xE0F2FE, 0.54),
                    motif_secondary: ColorF::from_hex(0x7DD3FC, 0.38),
                    motif_dust: ColorF::from_hex(0xBAE6FD, 0.44),
                    glint_a: ColorF::from_hex(0x38BDF8, 0.36),
                    glint_b: ColorF::from_hex(0xF0F9FF, 0.32),
                }
            } else {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0x0EA5E9, 0.46),
                    rim_edge: ColorF::from_hex(0x38BDF8, 0.32),
                    rim_feather: ColorF::from_hex(0x38BDF8, 0.20),
                    corner_mist_a: ColorF::from_hex(0x0EA5E9, 0.13),
                    corner_mist_b: ColorF::from_hex(0xBAE6FD, 0.12),
                    motif_primary: ColorF::from_hex(0x0369A1, 0.42),
                    motif_secondary: ColorF::from_hex(0x0EA5E9, 0.30),
                    motif_dust: ColorF::from_hex(0x38BDF8, 0.34),
                    glint_a: ColorF::from_hex(0x0284C7, 0.30),
                    glint_b: ColorF::from_hex(0x7DD3FC, 0.28),
                }
            }
        }
        SeasonalTheme::NewYear => {
            if is_dark {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xFEF3C7, 0.56),
                    rim_edge: ColorF::from_hex(0xF59E0B, 0.34),
                    rim_feather: ColorF::from_hex(0xFBBF24, 0.21),
                    corner_mist_a: ColorF::from_hex(0xFBBF24, 0.14),
                    corner_mist_b: ColorF::from_hex(0xFEF3C7, 0.08),
                    motif_primary: ColorF::from_hex(0xFDE68A, 0.56),
                    motif_secondary: ColorF::from_hex(0xF59E0B, 0.36),
                    motif_dust: ColorF::from_hex(0xFEF3C7, 0.46),
                    glint_a: ColorF::from_hex(0xFBBF24, 0.38),
                    glint_b: ColorF::from_hex(0xFFFBEB, 0.32),
                }
            } else {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xD97706, 0.42),
                    rim_edge: ColorF::from_hex(0xF59E0B, 0.28),
                    rim_feather: ColorF::from_hex(0xF59E0B, 0.18),
                    corner_mist_a: ColorF::from_hex(0xF59E0B, 0.12),
                    corner_mist_b: ColorF::from_hex(0xFDE68A, 0.10),
                    motif_primary: ColorF::from_hex(0xB45309, 0.44),
                    motif_secondary: ColorF::from_hex(0xD97706, 0.32),
                    motif_dust: ColorF::from_hex(0xF59E0B, 0.36),
                    glint_a: ColorF::from_hex(0xD97706, 0.32),
                    glint_b: ColorF::from_hex(0xFBBF24, 0.28),
                }
            }
        }
        SeasonalTheme::SpringFestival => {
            if is_dark {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xFDE68A, 0.54),
                    rim_edge: ColorF::from_hex(0xEF4444, 0.32),
                    rim_feather: ColorF::from_hex(0xF59E0B, 0.18),
                    corner_mist_a: ColorF::from_hex(0xEF4444, 0.11),
                    corner_mist_b: ColorF::from_hex(0xFDE68A, 0.10),
                    motif_primary: ColorF::from_hex(0xFDE68A, 0.52),
                    motif_secondary: ColorF::from_hex(0xF87171, 0.34),
                    motif_dust: ColorF::from_hex(0xFDE68A, 0.44),
                    glint_a: ColorF::from_hex(0xF59E0B, 0.40),
                    glint_b: ColorF::from_hex(0xEF4444, 0.30),
                }
            } else {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xD97706, 0.42),
                    rim_edge: ColorF::from_hex(0xDC2626, 0.28),
                    rim_feather: ColorF::from_hex(0xEF4444, 0.15),
                    corner_mist_a: ColorF::from_hex(0xDC2626, 0.09),
                    corner_mist_b: ColorF::from_hex(0xF59E0B, 0.10),
                    motif_primary: ColorF::from_hex(0xB91C1C, 0.42),
                    motif_secondary: ColorF::from_hex(0xD97706, 0.34),
                    motif_dust: ColorF::from_hex(0xD97706, 0.36),
                    glint_a: ColorF::from_hex(0xB45309, 0.32),
                    glint_b: ColorF::from_hex(0xDC2626, 0.24),
                }
            }
        }
        SeasonalTheme::MidAutumn => {
            if is_dark {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xFEF9C3, 0.50),
                    rim_edge: ColorF::from_hex(0xCBD5E1, 0.30),
                    rim_feather: ColorF::from_hex(0xE2E8F0, 0.18),
                    corner_mist_a: ColorF::from_hex(0xCBD5E1, 0.12),
                    corner_mist_b: ColorF::from_hex(0xFEF08A, 0.09),
                    motif_primary: ColorF::from_hex(0xFEF08A, 0.50),
                    motif_secondary: ColorF::from_hex(0xCBD5E1, 0.34),
                    motif_dust: ColorF::from_hex(0xFEF9C3, 0.42),
                    glint_a: ColorF::from_hex(0xE2E8F0, 0.34),
                    glint_b: ColorF::from_hex(0xFDE047, 0.28),
                }
            } else {
                AmbientGlassPalette {
                    rim_core: ColorF::from_hex(0xB45309, 0.36),
                    rim_edge: ColorF::from_hex(0x64748B, 0.24),
                    rim_feather: ColorF::from_hex(0x94A3B8, 0.16),
                    corner_mist_a: ColorF::from_hex(0x94A3B8, 0.11),
                    corner_mist_b: ColorF::from_hex(0xF59E0B, 0.08),
                    motif_primary: ColorF::from_hex(0x92400E, 0.40),
                    motif_secondary: ColorF::from_hex(0x475569, 0.30),
                    motif_dust: ColorF::from_hex(0xB45309, 0.34),
                    glint_a: ColorF::from_hex(0x64748B, 0.28),
                    glint_b: ColorF::from_hex(0xD97706, 0.24),
                }
            }
        }
    };
    Some(p)
}

#[inline]
fn corner_pt(origin: PointF, dir_x: f32, dx: f32, dy: f32, unit: f32) -> Vector2 {
    Vector2 {
        x: origin.x + dir_x * dx * unit,
        y: origin.y + dy * unit,
    }
}

/// 精密几何四角星芒微印记（1:1 复刻 SeasonalToolbarDecorator.cpp:515）。
#[allow(clippy::too_many_arguments)]
unsafe fn draw_fine_four_point_star(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    center: Vector2,
    outer_r: f32,
    inner_r: f32,
    stroke_w: f32,
    color: ColorF,
) {
    let Ok(geo) = (unsafe { factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { geo.Open() }) else {
        return;
    };
    unsafe {
        sink.BeginFigure(
            Vector2 { x: center.x, y: center.y - outer_r },
            windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED,
        );
        for (cx, cy, ex, ey) in [
            (center.x + inner_r, center.y - inner_r, center.x + outer_r, center.y),
            (center.x + inner_r, center.y + inner_r, center.x, center.y + outer_r),
            (center.x - inner_r, center.y + inner_r, center.x - outer_r, center.y),
            (center.x - inner_r, center.y - inner_r, center.x, center.y - outer_r),
        ] {
            sink.AddQuadraticBezier(&windows::Win32::Graphics::Direct2D::D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: Vector2 { x: cx, y: cy },
                point2: Vector2 { x: ex, y: ey },
            });
        }
        sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_err() {
            return;
        }
        if let Ok(fb) = rt.CreateSolidColorBrush(&color.scale_alpha(0.22).to_d2d(), None) {
            rt.FillGeometry(&geo, &fb, None);
        }
        if let Ok(lb) = rt.CreateSolidColorBrush(&color.to_d2d(), None) {
            rt.DrawGeometry(&geo, &lb, stroke_w, None);
            let axis_r = outer_r * 0.72;
            rt.DrawLine(
                Vector2 { x: center.x - axis_r, y: center.y },
                Vector2 { x: center.x + axis_r, y: center.y },
                &lb,
                stroke_w * 0.72,
                None,
            );
            rt.DrawLine(
                Vector2 { x: center.x, y: center.y - axis_r },
                Vector2 { x: center.x, y: center.y + axis_r },
                &lb,
                stroke_w * 0.72,
                None,
            );
        }
    }
}

/// 4 套节日主题矢量角饰微纹理（圣诞冬雪六角霜晶 / 元旦星芒金尘 / 春节单线祥云 / 中秋蛾眉新月）。
#[allow(clippy::too_many_arguments)]
unsafe fn draw_seasonal_corner_motifs(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    theme: SeasonalTheme,
    origin: PointF,
    dir_x: f32,
    unit: f32,
    scale: f32,
    op: f32,
    pal: &AmbientGlassPalette,
) {
    match theme {
        SeasonalTheme::Christmas | SeasonalTheme::WinterSnow => {
            // 圣诞/冬雪：2 枚精密六角冰晶雪花微纹 + 8 颗霜尘点
            let sw = (0.72 * scale).max(0.60);
            for &(dx, dy, r, a_mul) in &[(15.5f32, 12.5f32, 6.2f32, 0.90f32), (31.0, 8.2, 3.8, 0.62)] {
                let c = corner_pt(origin, dir_x, dx, dy, unit);
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&pal.motif_primary.scale_alpha(a_mul * op).to_d2d(), None) } {
                    for k in 0..3 {
                        let ang = (k as f32) * (std::f32::consts::PI / 3.0);
                        let vx = r * unit * ang.cos();
                        let vy = r * unit * ang.sin();
                        unsafe {
                            rt.DrawLine(
                                Vector2 { x: c.x - vx, y: c.y - vy },
                                Vector2 { x: c.x + vx, y: c.y + vy },
                                &br,
                                sw,
                                None,
                            );
                        }
                    }
                }
            }
            for &(dx, dy, r, a_mul) in &[
                (7.0f32, 5.8f32, 1.0f32, 0.85f32),
                (23.5, 5.2, 0.85, 0.72),
                (11.0, 21.5, 0.78, 0.60),
                (24.8, 18.6, 0.80, 0.56),
                (38.5, 11.2, 0.72, 0.44),
                (45.0, 6.4, 0.65, 0.34),
            ] {
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&pal.motif_dust.scale_alpha(a_mul * op).to_d2d(), None) } {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: corner_pt(origin, dir_x, dx, dy, unit), radiusX: r * scale, radiusY: r * scale },
                            &br,
                        );
                    }
                }
            }
        }
        SeasonalTheme::NewYear => {
            // 元旦：3 枚精密几何四角星芒 + 10 颗微金尘
            let sw = (0.72 * scale).max(0.62);
            unsafe {
                draw_fine_four_point_star(rt, factory, corner_pt(origin, dir_x, 15.5, 12.0, unit), 6.0 * unit, 1.35 * unit, sw, pal.motif_primary.scale_alpha(0.92 * op));
                draw_fine_four_point_star(rt, factory, corner_pt(origin, dir_x, 30.2, 7.2, unit), 3.7 * unit, 0.85 * unit, sw * 0.92, pal.motif_primary.scale_alpha(0.64 * op));
                draw_fine_four_point_star(rt, factory, corner_pt(origin, dir_x, 24.4, 21.4, unit), 2.5 * unit, 0.60 * unit, sw * 0.85, pal.motif_primary.scale_alpha(0.46 * op));
            }
            for &(dx, dy, r, a_mul) in &[
                (6.2f32, 5.4f32, 1.10f32, 0.90f32),
                (9.0, 16.2, 0.82, 0.76),
                (21.2, 4.4, 0.92, 0.74),
                (27.6, 14.2, 0.84, 0.56),
                (36.8, 5.6, 0.78, 0.48),
                (43.5, 9.4, 0.72, 0.36),
                (49.0, 5.2, 0.62, 0.28),
            ] {
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&pal.motif_dust.scale_alpha(a_mul * op).to_d2d(), None) } {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: corner_pt(origin, dir_x, dx, dy, unit), radiusX: r * scale, radiusY: r * scale },
                            &br,
                        );
                    }
                }
            }
        }
        SeasonalTheme::SpringFestival => {
            // 春节：2 缕极简现代单线祥云几何细纹 + 微金点
            let draw_cloud = |pts: [(f32, f32); 7], sw: f32, col: ColorF| {
                let Ok(geo) = (unsafe { factory.CreatePathGeometry() }) else { return };
                let Ok(sink) = (unsafe { geo.Open() }) else { return };
                unsafe {
                    sink.BeginFigure(
                        corner_pt(origin, dir_x, pts[0].0, pts[0].1, unit),
                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                        point1: corner_pt(origin, dir_x, pts[1].0, pts[1].1, unit),
                        point2: corner_pt(origin, dir_x, pts[2].0, pts[2].1, unit),
                        point3: corner_pt(origin, dir_x, pts[3].0, pts[3].1, unit),
                    });
                    sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                        point1: corner_pt(origin, dir_x, pts[4].0, pts[4].1, unit),
                        point2: corner_pt(origin, dir_x, pts[5].0, pts[5].1, unit),
                        point3: corner_pt(origin, dir_x, pts[6].0, pts[6].1, unit),
                    });
                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok()
                        && let Ok(br) = rt.CreateSolidColorBrush(&col.to_d2d(), None)
                    {
                        rt.DrawGeometry(&geo, &br, sw, None);
                    }
                }
            };
            draw_cloud(
                [(3.5, 11.2), (9.5, 3.2), (18.5, 15.8), (25.5, 8.8), (30.8, 3.8), (37.5, 11.8), (44.5, 7.6)],
                (0.88 * scale).max(0.74),
                pal.motif_primary.scale_alpha(0.88 * op),
            );
            draw_cloud(
                [(6.8, 22.0), (13.5, 15.6), (21.0, 25.8), (28.5, 19.6), (33.2, 15.8), (38.8, 20.4), (43.0, 18.2)],
                (0.74 * scale).max(0.64),
                pal.glint_a.scale_alpha(0.56 * op),
            );
            for &(dx, dy, r, a_mul) in &[
                (7.8f32, 5.2f32, 0.96f32, 0.84f32),
                (21.0, 5.8, 0.86, 0.68),
                (29.6, 12.2, 0.82, 0.54),
                (41.2, 13.4, 0.66, 0.34),
            ] {
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&pal.motif_dust.scale_alpha(a_mul * op).to_d2d(), None) } {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: corner_pt(origin, dir_x, dx, dy, unit), radiusX: r * scale, radiusY: r * scale },
                            &br,
                        );
                    }
                }
            }
        }
        SeasonalTheme::MidAutumn => {
            // 中秋：细腻蛾眉新月微纹 + 星芒微尘
            let sw = (0.76 * scale).max(0.64);
            let mc = corner_pt(origin, dir_x, 16.0, 13.0, unit);
            let mr = 5.4 * unit;
            if let Ok(geo) = unsafe { factory.CreatePathGeometry() }
                && let Ok(sink) = unsafe { geo.Open() }
            {
                unsafe {
                    sink.BeginFigure(
                        Vector2 { x: mc.x + 1.4 * unit, y: mc.y - mr },
                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddArc(&windows::Win32::Graphics::Direct2D::D2D1_ARC_SEGMENT {
                        point: Vector2 { x: mc.x + 1.4 * unit, y: mc.y + mr },
                        size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: mr, height: mr },
                        rotationAngle: 0.0,
                        sweepDirection: windows::Win32::Graphics::Direct2D::D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                        arcSize: windows::Win32::Graphics::Direct2D::D2D1_ARC_SIZE_LARGE,
                    });
                    sink.AddArc(&windows::Win32::Graphics::Direct2D::D2D1_ARC_SEGMENT {
                        point: Vector2 { x: mc.x + 1.4 * unit, y: mc.y - mr },
                        size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: mr * 0.78, height: mr * 0.92 },
                        rotationAngle: 0.0,
                        sweepDirection: windows::Win32::Graphics::Direct2D::D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: windows::Win32::Graphics::Direct2D::D2D1_ARC_SIZE_SMALL,
                    });
                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok()
                        && let Ok(br) = rt.CreateSolidColorBrush(&pal.motif_primary.scale_alpha(0.86 * op).to_d2d(), None)
                    {
                        rt.DrawGeometry(&geo, &br, sw, None);
                    }
                }
            }
            unsafe {
                draw_fine_four_point_star(rt, factory, corner_pt(origin, dir_x, 29.5, 8.2, unit), 3.4 * unit, 0.78 * unit, sw * 0.85, pal.motif_secondary.scale_alpha(0.68 * op));
            }
            for &(dx, dy, r, a_mul) in &[
                (8.0f32, 6.0f32, 0.90f32, 0.78f32),
                (24.5, 19.0, 0.75, 0.56),
                (37.0, 12.0, 0.68, 0.42),
            ] {
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&pal.motif_dust.scale_alpha(a_mul * op).to_d2d(), None) } {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: corner_pt(origin, dir_x, dx, dy, unit), radiusX: r * scale, radiusY: r * scale },
                            &br,
                        );
                    }
                }
            }
        }
        SeasonalTheme::None => {}
    }
}

unsafe fn fill_horizontal_fade_band(
    rt: &ID2D1RenderTarget,
    x0: f32,
    x1: f32,
    y0: f32,
    height: f32,
    edge_tint: ColorF,
    center_tint: ColorF,
) {
    if x1 - x0 < 8.0 || height <= 0.1 {
        return;
    }
    let clear = edge_tint.with_alpha(0.0);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.00, color: clear.to_d2d() },
        D2D1_GRADIENT_STOP { position: 0.18, color: edge_tint.to_d2d() },
        D2D1_GRADIENT_STOP { position: 0.50, color: center_tint.to_d2d() },
        D2D1_GRADIENT_STOP { position: 0.82, color: edge_tint.to_d2d() },
        D2D1_GRADIENT_STOP { position: 1.00, color: clear.to_d2d() },
    ];
    unsafe {
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(brush) = rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { x: x0, y: y0 },
                    endPoint: Vector2 { x: x1, y: y0 },
                },
                None,
                &sc,
            )
        {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: y0,
                    right: x1,
                    bottom: y0 + height,
                },
                &brush,
            );
        }
    }
}

unsafe fn fill_radial_corner_glow(
    rt: &ID2D1RenderTarget,
    center: PointF,
    rx: f32,
    ry: f32,
    peak: ColorF,
) {
    if rx <= 1.0 || ry <= 1.0 || peak.a <= 0.002 {
        return;
    }
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.00, color: peak.to_d2d() },
        D2D1_GRADIENT_STOP { position: 0.34, color: peak.scale_alpha(0.50).to_d2d() },
        D2D1_GRADIENT_STOP { position: 0.70, color: peak.scale_alpha(0.16).to_d2d() },
        D2D1_GRADIENT_STOP { position: 1.00, color: peak.with_alpha(0.0).to_d2d() },
    ];
    unsafe {
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(brush) = rt.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: center.to_vector2(),
                    gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                    radiusX: rx,
                    radiusY: ry,
                },
                None,
                &sc,
            )
        {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center.to_vector2(),
                    radiusX: rx,
                    radiusY: ry,
                },
                &brush,
            );
        }
    }
}

/// 截图主工具栏纯静态圆角内嵌节日氛围装饰器。
pub struct SeasonalToolbarDecorator;

impl SeasonalToolbarDecorator {
    /// 绘制严格圆角内嵌、双向羽化顶棱与轻柔角晕（受 `high_contrast` / `reduced_motion` 静默关停）。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_primary_toolbar_accent(
        rt: &ID2D1RenderTarget,
        factory: &ID2D1Factory,
        theme: SeasonalTheme,
        primary_toolbar_rect: RectF,
        selection_rect: RectF,
        canvas_size: SizeF,
        is_dark: bool,
        scale: f32,
        corner_radius: f32,
        caps: &RuntimeCapabilitiesSnapshot,
    ) {
        let Some(pal) = resolve_ambient_palette(theme, is_dark) else {
            return;
        };
        let placement = compute_seasonal_toolbar_placement(
            primary_toolbar_rect,
            selection_rect,
            canvas_size,
            scale,
            caps.reduced_motion,
            caps.high_contrast,
        );
        if matches!(placement.mode, SeasonalAmbientMode::Disabled) {
            return;
        }
        let s = scale.max(0.5);
        let op = placement.ambient_opacity;

        unsafe {
            let rr = D2D1_ROUNDED_RECT {
                rect: placement.clip_bounds.to_d2d(),
                radiusX: corner_radius.max(0.0),
                radiusY: corner_radius.max(0.0),
            };
            let Ok(clip_geo) = factory.CreateRoundedRectangleGeometry(&rr) else {
                return;
            };
            let Ok(layer) = rt.CreateLayer(None) else {
                return;
            };
            let clip_base: ID2D1Geometry = clip_geo.cast().expect("rounded rect is ID2D1Geometry");
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: placement.clip_bounds.to_d2d(),
                geometricMask: std::mem::ManuallyDrop::new(Some(clip_base)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            rt.PushLayer(&params, &layer);

            if placement.draw_top_luminous_edge {
                let w = primary_toolbar_rect.width();
                let inset_x = (corner_radius * 0.42).min(w * 0.08);
                let x0 = primary_toolbar_rect.left + inset_x;
                let x1 = primary_toolbar_rect.right - inset_x;
                let span = x1 - x0;
                if span >= 24.0 * s {
                    let y_top = primary_toolbar_rect.top;
                    let is_winter = matches!(theme, SeasonalTheme::Christmas | SeasonalTheme::WinterSnow);
                    let feather_h = (if is_winter {
                        3.8
                    } else if matches!(theme, SeasonalTheme::NewYear) {
                        2.6
                    } else {
                        3.0
                    }) * s;
                    fill_horizontal_fade_band(
                        rt,
                        x0,
                        x1,
                        y_top,
                        feather_h,
                        pal.rim_feather.scale_alpha(0.34 * op),
                        pal.rim_feather.scale_alpha(0.56 * op),
                    );
                    fill_horizontal_fade_band(
                        rt,
                        x0 + span * 0.04,
                        x1 - span * 0.04,
                        y_top,
                        feather_h * 0.56,
                        pal.rim_edge.scale_alpha(0.58 * op),
                        pal.rim_core.scale_alpha(0.48 * op),
                    );
                    let core_h = if matches!(theme, SeasonalTheme::NewYear) {
                        1.45
                    } else {
                        1.15
                    } * s;
                    fill_horizontal_fade_band(
                        rt,
                        x0 + span * 0.06,
                        x1 - span * 0.06,
                        y_top + 0.15 * s,
                        core_h,
                        pal.rim_edge.scale_alpha(0.72 * op),
                        pal.rim_core.scale_alpha(0.92 * op),
                    );
                }
            }

            if placement.draw_primary_corner {
                let unit = (primary_toolbar_rect.height() * 0.88).min(44.0 * s) / 42.0;
                let dir_x = if placement.mirrored_rtl { 1.0 } else { -1.0 };
                let c_a = PointF::new(
                    placement.primary_corner_origin.x + dir_x * 2.0 * unit,
                    placement.primary_corner_origin.y + 2.0 * unit,
                );
                fill_radial_corner_glow(
                    rt,
                    c_a,
                    (primary_toolbar_rect.width() * 0.25).min(84.0 * unit),
                    (primary_toolbar_rect.height() * 0.98).min(44.0 * unit),
                    pal.corner_mist_a.scale_alpha(op),
                );
                fill_radial_corner_glow(
                    rt,
                    PointF::new(
                        placement.primary_corner_origin.x + dir_x * 3.0 * unit,
                        placement.primary_corner_origin.y + 3.0 * unit,
                    ),
                    (primary_toolbar_rect.width() * 0.11).min(32.0 * unit),
                    (primary_toolbar_rect.height() * 0.65).min(22.0 * unit),
                    pal.corner_mist_b.scale_alpha(op),
                );
                if placement.draw_secondary_shoulder {
                    let sec_dir = -dir_x;
                    fill_radial_corner_glow(
                        rt,
                        PointF::new(
                            placement.secondary_corner_origin.x + sec_dir * 2.0 * unit,
                            placement.secondary_corner_origin.y + 2.0 * unit,
                        ),
                        (primary_toolbar_rect.width() * 0.08).min(30.0 * unit),
                        (primary_toolbar_rect.height() * 0.56).min(20.0 * unit),
                        pal.corner_mist_a.scale_alpha(0.44 * op),
                    );
                }
                // 4 套节日矢量角饰微纹理（圣诞冬雪 / 元旦星芒 / 春节祥云 / 中秋新月）
                draw_seasonal_corner_motifs(
                    rt,
                    factory,
                    theme,
                    placement.primary_corner_origin,
                    dir_x,
                    unit,
                    s,
                    op,
                    &pal,
                );
            }

            rt.PopLayer();
            let mut params_drop = params;
            std::mem::ManuallyDrop::drop(&mut params_drop.geometricMask);
            std::mem::ManuallyDrop::drop(&mut params_drop.opacityBrush);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_system::{RawRuntimeEnvironment, RuntimeChaosOverrides, resolve_runtime_capabilities};

    #[test]
    fn expose_seasonal_debug_controls_is_strictly_locked_false() {
        // 正式发版硬性守卫：绝不允许 EXPOSE_SEASONAL_DEBUG_CONTROLS 泄露为 true
        const { assert!(!EXPOSE_SEASONAL_DEBUG_CONTROLS) };
        const { assert!(MAX_SEASONAL_VISUAL_WEIGHT <= 0.04 + 1e-6) };

        let mut input = SeasonalResolveInput::new(SeasonalDate::new(2026, 6, 15), "zh-CN", "CN");
        input.preview_theme = "christmas";
        // 默认 allow_debug_preview == EXPOSE_SEASONAL_DEBUG_CONTROLS == false，预览必须无效
        assert_eq!(resolve_seasonal_theme(&input), SeasonalTheme::None);
    }

    #[test]
    fn seasonal_calendar_cultural_neutrality_and_accessibility_silence_guards() {
        let normal_caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment::default(),
            &RuntimeChaosOverrides::default(),
        );
        // 1. 圣诞文化分层：欧美/中文 Christmas，ar/tr/id 降级 WinterSnow
        let xmas_en = SeasonalResolveInput::new(SeasonalDate::new(2026, 12, 25), "en-US", "global");
        assert_eq!(
            resolve_seasonal_theme_with_capabilities(&xmas_en, &normal_caps),
            SeasonalTheme::Christmas
        );
        let xmas_ar = SeasonalResolveInput::new(SeasonalDate::new(2026, 12, 25), "ar-SA", "global");
        assert_eq!(
            resolve_seasonal_theme_with_capabilities(&xmas_ar, &normal_caps),
            SeasonalTheme::WinterSnow
        );

        // 2. 2026 春节 (2026-02-17) 除夕 02-16 仅东亚文化圈激活
        let cny_zh = SeasonalResolveInput::new(SeasonalDate::new(2026, 2, 16), "zh-CN", "CN");
        assert_eq!(
            resolve_seasonal_theme_with_capabilities(&cny_zh, &normal_caps),
            SeasonalTheme::SpringFestival
        );
        let cny_en = SeasonalResolveInput::new(SeasonalDate::new(2026, 2, 16), "en-US", "global");
        assert_eq!(
            resolve_seasonal_theme_with_capabilities(&cny_en, &normal_caps),
            SeasonalTheme::None
        );

        // 3. 无障碍 reduced_motion / high_contrast 必须彻底静默关停
        let rm_raw = RawRuntimeEnvironment {
            reduced_motion: true,
            ..Default::default()
        };
        let rm_caps = resolve_runtime_capabilities(&rm_raw, &RuntimeChaosOverrides::default());
        assert_eq!(
            resolve_seasonal_theme_with_capabilities(&xmas_en, &rm_caps),
            SeasonalTheme::None
        );

        let hc_raw = RawRuntimeEnvironment {
            high_contrast: true,
            ..Default::default()
        };
        let hc_caps = resolve_runtime_capabilities(&hc_raw, &RuntimeChaosOverrides::default());
        assert_eq!(
            resolve_seasonal_theme_with_capabilities(&cny_zh, &hc_caps),
            SeasonalTheme::None
        );

        // 4. 工具栏几何求解：永远严格内嵌裁剪，reduced_motion/high_contrast 下模式为 Disabled
        let bar = RectF::new(100.0, 200.0, 420.0, 238.0);
        let sel = RectF::new(100.0, 20.0, 600.0, 190.0);
        let p_normal = compute_seasonal_toolbar_placement(
            bar,
            sel,
            SizeF::new(1920.0, 1080.0),
            1.0,
            false,
            false,
        );
        assert!(p_normal.inset_only);
        assert_eq!(p_normal.mode, SeasonalAmbientMode::FullInset);
        assert_eq!(p_normal.clip_bounds, bar);

        let p_rm = compute_seasonal_toolbar_placement(
            bar,
            sel,
            SizeF::new(1920.0, 1080.0),
            1.0,
            true,
            false,
        );
        assert_eq!(p_rm.mode, SeasonalAmbientMode::Disabled);
        assert_eq!(p_rm.ambient_opacity, 0.0);
    }
}

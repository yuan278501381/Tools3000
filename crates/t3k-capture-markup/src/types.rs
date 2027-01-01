//! 截图矢量标注核心领域模型、图元几何与完整 Undo/Redo 命令栈。
//!
//! 严格零 OpenCV、零 Emoji，所有结构支持 `serde` 无损往返序列化（用于 `#464` Sidecar 持久化）。

use serde::{Deserialize, Serialize};
use t3k_system::{ColorF, RectI};

use crate::constants::{
    DEFAULT_TEXT_LOGICAL_FONT_SIZE, MAGNIFIER_CALLOUT_OFFSET_THRESHOLD_PX, MAGNIFIER_MAX_RADIUS,
    MAGNIFIER_MIN_RADIUS, MAX_UNDO_HISTORY_DEPTH,
};
#[cfg(feature = "windows-pal")]
use crate::constants::{MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_SCALE};

/// 整数像素二维坐标点（用于矢量标注控制点与轨迹点，兼容负坐标扩展画布）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PointI {
    pub x: i32,
    pub y: i32,
}

impl PointI {
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    #[inline]
    pub const fn offset(self, dx: i32, dy: i32) -> Self {
        Self {
            x: self.x.saturating_add(dx),
            y: self.y.saturating_add(dy),
        }
    }
}

/// 标注工具完整枚举（覆盖全部矢量图形、隐私打码、文字/曲面文字、智能消除与原位改字）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkupTool {
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Line,
    Arrow,
    CurvedArrow,
    DashedLine,
    Pen,
    Highlight,
    Number,
    Spotlight,
    Mosaic,
    Blur,
    Text,
    CurvedText,
    Inpaint,
    TextReplace,
    Magnifier,
    Watermark,
    Eraser,
}

/// 截图标注工具参数隔离族（杜绝跨工具族颜色与线宽互串）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkupToolFamily {
    /// 矩形/圆角矩形/椭圆/直线/虚线/箭头/曲线箭头/画笔/序号/聚光灯/水印。
    ShapeLine,
    /// 智能划词荧光笔/波浪线/下划线/矩形高亮。
    Highlight,
    /// 马赛克/高斯模糊/智能消除/橡皮擦。
    PrivacyBrush,
    /// 普通文字/曲面文字/原位改字。
    Text,
    /// 局部放大镜。
    Magnifier,
}

impl MarkupTool {
    /// 解析该工具所属的参数隔离族。
    #[inline]
    pub const fn family(self) -> MarkupToolFamily {
        match self {
            Self::Highlight => MarkupToolFamily::Highlight,
            Self::Mosaic | Self::Blur | Self::Inpaint | Self::Eraser => {
                MarkupToolFamily::PrivacyBrush
            }
            Self::Text | Self::CurvedText | Self::TextReplace => MarkupToolFamily::Text,
            Self::Magnifier => MarkupToolFamily::Magnifier,
            _ => MarkupToolFamily::ShapeLine,
        }
    }

    /// 是否支持 `#551` 独立工具填充风格槽位（矩形族 / 椭圆 / 序号）。
    #[inline]
    pub const fn has_independent_fill_slot(self) -> bool {
        matches!(
            self,
            Self::Rectangle | Self::RoundedRectangle | Self::Ellipse | Self::Number
        )
    }

    /// 是否支持绕图元中心自由旋转（1:1 对齐 `main` 8 类真值表：矩形/圆角/椭圆/聚光灯/马赛克/模糊/消除/文字/高亮；不含序号 `Number`）。
    #[inline]
    pub const fn supports_rotation(self) -> bool {
        matches!(
            self,
            Self::Rectangle
                | Self::RoundedRectangle
                | Self::Ellipse
                | Self::Spotlight
                | Self::Mosaic
                | Self::Blur
                | Self::Inpaint
                | Self::Text
                | Self::Highlight
        )
    }
}

/// 线条样式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    #[default]
    Solid = 0,
    Dashed = 1,
    Dotted = 2,
    DashDot = 3,
    Wavy = 4,
}

impl LineStyle {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Dashed,
            2 => Self::Dotted,
            3 => Self::DashDot,
            4 => Self::Wavy,
            _ => Self::Solid,
        }
    }
}

/// 箭头样式（8 种经典/现代/流线/锥形箭头）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowStyle {
    Standard = 0,
    Thin = 1,
    #[default]
    Tech = 2,
    DoubleEnded = 3,
    SweepFade = 4,
    CubicRibbon = 5,
    HollowTapered = 6,
    SolidTapered = 7,
}

impl ArrowStyle {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Standard,
            1 => Self::Thin,
            3 => Self::DoubleEnded,
            4 => Self::SweepFade,
            5 => Self::CubicRibbon,
            6 => Self::HollowTapered,
            7 => Self::SolidTapered,
            _ => Self::Tech,
        }
    }

    #[inline]
    pub const fn is_tapered(self) -> bool {
        matches!(self, Self::HollowTapered | Self::SolidTapered)
    }
}

/// 线条起点/终点独立端点样式（10 种端点系统）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineCapStyle {
    #[default]
    None = 0,
    OpenArrow = 1,
    SolidTriangle = 2,
    HollowTriangle = 3,
    StealthArrow = 4,
    SolidCircle = 5,
    HollowCircle = 6,
    SolidDiamond = 7,
    HollowDiamond = 8,
    BarStop = 9,
}

impl LineCapStyle {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::OpenArrow,
            2 => Self::SolidTriangle,
            3 => Self::HollowTriangle,
            4 => Self::StealthArrow,
            5 => Self::SolidCircle,
            6 => Self::HollowCircle,
            7 => Self::SolidDiamond,
            8 => Self::HollowDiamond,
            9 => Self::BarStop,
            _ => Self::None,
        }
    }
}

/// 文字多行水平对齐方式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left = 0,
    Center = 1,
    Right = 2,
}

impl TextAlign {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Center,
            2 => Self::Right,
            _ => Self::Left,
        }
    }
}

/// 文字工具四通道独立配色目标。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextColorTarget {
    #[default]
    Text = 0,
    Outline = 1,
    BoxBorder = 2,
    BoxFill = 3,
}

/// 智能文字批注子模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextMarkupMode {
    #[default]
    Highlight = 0,
    WavyUnderline = 1,
    StraightUnderline = 2,
    RectRegion = 3,
}

impl TextMarkupMode {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::WavyUnderline,
            2 => Self::StraightUnderline,
            3 => Self::RectRegion,
            _ => Self::Highlight,
        }
    }
}

/// 序号标号形状。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberBadgeShape {
    #[default]
    Circle = 0,
    RoundedSquare = 1,
}

impl NumberBadgeShape {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::RoundedSquare,
            _ => Self::Circle,
        }
    }
}

/// 序号编号制式（阿拉伯数字 / 大小写字母 / 罗马数字 / 中文数字）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberFormat {
    #[default]
    Arabic = 0,
    UpperAlpha = 1,
    LowerAlpha = 2,
    Roman = 3,
    Chinese = 4,
}

impl NumberFormat {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::UpperAlpha,
            2 => Self::LowerAlpha,
            3 => Self::Roman,
            4 => Self::Chinese,
            _ => Self::Arabic,
        }
    }

    /// 格式化序号值（1-based）为展示文本。
    pub fn format_value(self, value: i32) -> String {
        let n = value.max(1);
        match self {
            Self::Arabic => n.to_string(),
            Self::UpperAlpha => format_alpha(n, b'A'),
            Self::LowerAlpha => format_alpha(n, b'a'),
            Self::Roman => format_roman(n),
            Self::Chinese => format_chinese(n),
        }
    }
}

fn format_alpha(mut n: i32, base: u8) -> String {
    let mut chars = Vec::new();
    while n > 0 {
        n -= 1;
        chars.push((base + (n % 26) as u8) as char);
        n /= 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn format_roman(mut n: i32) -> String {
    const TABLE: &[(i32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(val, sym) in TABLE {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    out
}

fn format_chinese(n: i32) -> String {
    const DIGITS: &[&str] = &["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    if n >= 1000 {
        return n.to_string();
    }
    if n < 10 {
        return DIGITS[n as usize].to_string();
    }
    if n < 20 {
        return if n == 10 {
            "十".to_string()
        } else {
            format!("十{}", DIGITS[(n - 10) as usize])
        };
    }
    if n < 100 {
        let tens = (n / 10) as usize;
        let ones = (n % 10) as usize;
        return if ones == 0 {
            format!("{}十", DIGITS[tens])
        } else {
            format!("{}十{}", DIGITS[tens], DIGITS[ones])
        };
    }
    // 100 ~ 999（1:1 对齐 main:NumberBadgeFormatter.h:97-115）
    let hundreds = (n / 100) as usize;
    let rem = n % 100;
    let mut out = format!("{}百", DIGITS[hundreds]);
    if rem == 0 {
        return out;
    }
    if rem < 10 {
        out.push('零');
        out.push_str(DIGITS[rem as usize]);
        return out;
    }
    let tens = (rem / 10) as usize;
    let ones = (rem % 10) as usize;
    out.push_str(DIGITS[tens]);
    out.push('十');
    if ones > 0 {
        out.push_str(DIGITS[ones]);
    }
    out
}

/// 局部放大镜引出线样式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MagnifierCalloutStyle {
    TangentFrustum = 0,
    ElbowLeader = 1,
    #[default]
    DashedDirect = 2,
    CenterPointer = 3,
}

impl MagnifierCalloutStyle {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::TangentFrustum,
            1 => Self::ElbowLeader,
            3 => Self::CenterPointer,
            _ => Self::DashedDirect,
        }
    }
}

/// 标注颜色（RGBA 8-bit；`a == 0` 语义表示 `Auto` 自适应反色/高对比）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MarkupColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for MarkupColor {
    fn default() -> Self {
        Self::RED
    }
}

impl MarkupColor {
    pub const RED: Self = Self::rgba(244, 63, 94, 255);
    pub const ORANGE: Self = Self::rgba(245, 158, 11, 255);
    pub const YELLOW: Self = Self::rgba(234, 179, 8, 255);
    pub const GREEN: Self = Self::rgba(16, 185, 129, 255);
    pub const BLUE: Self = Self::rgba(59, 130, 246, 255);
    pub const BLACK: Self = Self::rgba(30, 41, 59, 255);
    pub const WHITE: Self = Self::rgba(255, 255, 255, 255);
    pub const PURPLE: Self = Self::rgba(139, 92, 246, 255);
    pub const DEFAULT_SHAPE_FILL: Self = Self::rgba(254, 243, 199, 255);
    pub const DEFAULT_HIGHLIGHT: Self = Self::rgba(250, 204, 21, 255);
    pub const AUTO: Self = Self::rgba(0, 0, 0, 0);
}

/// 7 枚经典高频快捷色板唯一单一事实源（供快捷键 `1..7` 与二级属性栏 100% 共享对齐，根治 D-21 错位）。
pub const QUICK_PALETTE_COLORS: [MarkupColor; 7] = [
    MarkupColor::RED,
    MarkupColor::ORANGE,
    MarkupColor::YELLOW,
    MarkupColor::GREEN,
    MarkupColor::BLUE,
    MarkupColor::BLACK,
    MarkupColor::WHITE,
];

impl MarkupColor {

    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn is_auto(self) -> bool {
        self.a == 0
    }

    #[inline]
    pub const fn to_bgra(self) -> [u8; 4] {
        [self.b, self.g, self.r, self.a]
    }

    #[inline]
    pub fn to_color_f(self) -> ColorF {
        ColorF::rgb_u8(self.r, self.g, self.b, self.a as f32 / 255.0)
    }

    /// 序列化为 `#rrggbb` / `#rrggbbaa` / `"auto"`（与 C++ `formatMarkupColorRgbaHex` 100% 一致）。
    pub fn to_rgba_hex(self) -> String {
        if self.is_auto() {
            return "auto".to_string();
        }
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// 解析颜色字符串，兼容 `"auto"` / `"black"` / `"white"` / `#rrggbb` / `#rrggbbaa`。
    pub fn parse_rgba_hex(raw: &str, fallback: Self, allow_auto: bool) -> Self {
        let s = raw.trim();
        if s.is_empty() {
            return fallback;
        }
        if s.eq_ignore_ascii_case("auto") {
            return if allow_auto { Self::AUTO } else { fallback };
        }
        if s.eq_ignore_ascii_case("black") {
            return Self::BLACK;
        }
        if s.eq_ignore_ascii_case("white") {
            return Self::WHITE;
        }
        let bytes = s.as_bytes();
        if bytes[0] == b'#' && (bytes.len() == 7 || bytes.len() == 9) {
            let parse_u8 = |off: usize| -> Option<u8> {
                let hi = (bytes[off] as char).to_digit(16)?;
                let lo = (bytes[off + 1] as char).to_digit(16)?;
                Some(((hi << 4) | lo) as u8)
            };
            if let (Some(r), Some(g), Some(b)) = (parse_u8(1), parse_u8(3), parse_u8(5)) {
                let mut a = 255u8;
                if bytes.len() == 9 {
                    let Some(parsed_a) = parse_u8(7) else {
                        return fallback;
                    };
                    a = if parsed_a == 0 && !allow_auto {
                        255
                    } else {
                        parsed_a
                    };
                }
                return Self::rgba(r, g, b, a);
            }
        }
        fallback
    }
}

/// 原位改字字体族分类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextReplaceFontClass {
    #[default]
    UiSans = 0,
    Monospace = 1,
    Serif = 2,
}

/// 原位改字背景擦除模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextReplaceBgMode {
    #[default]
    Auto = 0,
    CleanPlane = 1,
    AiInpaint = 2,
}

/// 单个矢量标注图元完整数据结构（SSOT，直接支持 JSON Sidecar 无损持久化）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkupElement {
    pub id: u64,
    pub tool: MarkupTool,
    pub color: MarkupColor,
    pub thickness: f32,
    pub line_style: LineStyle,
    pub fill: bool,
    pub shape_border_enabled: bool,
    pub shape_fill_color: MarkupColor,
    pub shape_border_width: f32,
    pub shape_border_color: MarkupColor,
    pub corner_radius: f32,
    pub arrow_style: ArrowStyle,
    pub arrow_shadow: bool,
    pub arrow_outline_width: f32,
    pub arrow_outline_color: MarkupColor,
    pub smooth_curve: bool,
    pub start_cap: LineCapStyle,
    pub end_cap: LineCapStyle,
    /// 是否显式启用了起终点端帽（普通直线默认 `false` 不绘端帽，1:1 对齐 `main`）。
    #[serde(default)]
    pub has_custom_caps: bool,
    /// 是否为多点折线图元（`pen_points` 存储全部折线锚点）。
    #[serde(default)]
    pub is_multi_point: bool,
    /// 是否由用户手动拖拽设定了文本框宽度（控制软换行宽度锁定）。
    #[serde(default)]
    pub has_custom_text_width: bool,

    /// 起点 / 终点（矩形、圆角矩形、椭圆、直线、箭头、聚光灯、放大镜等）。
    pub start_pt: PointI,
    pub end_pt: PointI,
    /// 顺时针旋转角度（度，范围 `(-180, 180]`）。
    pub rotation_deg: f32,

    /// 自由画笔 / 曲线箭头 / 曲面文字贝塞尔控制点 `[P0, C1, C2, P3]` / 自由涂抹路径。
    pub pen_points: Vec<PointI>,
    /// 多行流式文字批注跨度（荧光笔 / 波浪线 / 直线下划线）。
    pub text_spans: Vec<RectI>,
    pub text_markup_mode: TextMarkupMode,

    /// 文字四通道高定样式与曲线文字属性。
    pub text: String,
    pub font_size: f32,
    pub font_family: String,
    pub font_bold: bool,
    pub font_italic: bool,
    pub font_underline: bool,
    pub text_align: TextAlign,
    pub text_max_width: f32,
    pub text_outline: bool,
    pub text_outline_color: MarkupColor,
    pub outline_thickness: f32,
    pub text_box_border: bool,
    pub text_box_border_color: MarkupColor,
    pub text_box_border_width: f32,
    pub text_box_border_style: LineStyle,
    pub text_box_corner_radius: f32,
    pub text_box_fill: bool,
    pub text_box_fill_color: MarkupColor,
    pub text_shadow: bool,
    pub is_curved_text: bool,
    pub curved_text_show_path: bool,
    pub curved_text_show_end_dots: bool,
    pub curved_text_path_style: LineStyle,

    /// 序号标号参数。
    pub number_value: i32,
    pub dpi_scale: f32,
    pub number_size_scale: f32,
    pub number_shape: NumberBadgeShape,
    pub number_format: NumberFormat,
    pub hide_number_label: bool,
    pub has_leader_arrow: bool,

    /// 马赛克 / 高斯模糊 / 智能消除参数。
    pub mosaic_block_size: i32,
    pub blur_radius: f32,
    pub effect_freehand_mode: bool,
    pub effect_brush_width: i32,
    pub inpaint_strength: i32,

    /// 聚光灯参数。
    pub spotlight_dim_alpha: f32,
    pub spotlight_ellipse: bool,
    pub spotlight_border: bool,

    /// 局部放大镜参数。
    pub magnifier_scale: f32,
    pub magnifier_radius: i32,
    pub magnifier_radius_y: i32,
    pub magnifier_callout_mode: bool,
    pub magnifier_callout_style: MagnifierCalloutStyle,
    pub magnifier_show_badge: bool,

    /// 原位无痕改字参数。
    pub replace_original_text: String,
    pub replace_char_boxes: Vec<RectI>,
    pub replace_font_class: TextReplaceFontClass,
    pub replace_bg_mode: TextReplaceBgMode,
}

impl Default for MarkupElement {
    fn default() -> Self {
        Self::new(0, MarkupTool::Rectangle)
    }
}

impl MarkupElement {
    /// 创建一个具备安全默认值的标注图元。
    pub fn new(id: u64, tool: MarkupTool) -> Self {
        let default_line_style = if tool == MarkupTool::DashedLine {
            LineStyle::Dashed
        } else {
            LineStyle::Solid
        };
        let default_fill = tool == MarkupTool::Number;
        let default_corner = if tool == MarkupTool::RoundedRectangle {
            12.0
        } else {
            0.0
        };
        let default_curved = tool == MarkupTool::CurvedText;
        let default_arrow_style = if tool == MarkupTool::CurvedArrow {
            ArrowStyle::SweepFade
        } else {
            ArrowStyle::Tech
        };
        Self {
            id,
            tool,
            color: if tool == MarkupTool::Highlight {
                MarkupColor::DEFAULT_HIGHLIGHT
            } else {
                MarkupColor::RED
            },
            thickness: 4.0,
            line_style: default_line_style,
            fill: default_fill,
            shape_border_enabled: true,
            shape_fill_color: MarkupColor::DEFAULT_SHAPE_FILL,
            shape_border_width: 4.0,
            shape_border_color: MarkupColor::AUTO,
            corner_radius: default_corner,
            arrow_style: default_arrow_style,
            arrow_shadow: false,
            arrow_outline_width: 0.0,
            arrow_outline_color: MarkupColor::WHITE,
            smooth_curve: tool == MarkupTool::CurvedArrow,
            start_cap: LineCapStyle::None,
            end_cap: if matches!(tool, MarkupTool::Arrow | MarkupTool::CurvedArrow) {
                LineCapStyle::StealthArrow
            } else {
                LineCapStyle::None
            },
            has_custom_caps: false,
            is_multi_point: false,
            has_custom_text_width: false,
            start_pt: PointI::default(),
            end_pt: PointI::default(),
            rotation_deg: 0.0,
            pen_points: Vec::new(),
            text_spans: Vec::new(),
            text_markup_mode: TextMarkupMode::Highlight,
            text: String::new(),
            font_size: DEFAULT_TEXT_LOGICAL_FONT_SIZE,
            font_family: String::new(),
            font_bold: true,
            font_italic: false,
            font_underline: false,
            text_align: TextAlign::Left,
            text_max_width: 0.0,
            text_outline: false,
            text_outline_color: MarkupColor::AUTO,
            outline_thickness: 2.0,
            text_box_border: false,
            text_box_border_color: MarkupColor::RED,
            text_box_border_width: 2.0,
            text_box_border_style: LineStyle::Solid,
            text_box_corner_radius: 6.0,
            text_box_fill: false,
            text_box_fill_color: MarkupColor::WHITE,
            text_shadow: false,
            is_curved_text: default_curved,
            curved_text_show_path: true,
            curved_text_show_end_dots: true,
            curved_text_path_style: LineStyle::DashDot,
            number_value: 1,
            dpi_scale: 1.0,
            number_size_scale: 0.0,
            number_shape: NumberBadgeShape::Circle,
            number_format: NumberFormat::Arabic,
            hide_number_label: false,
            has_leader_arrow: false,
            mosaic_block_size: 12,
            blur_radius: 10.0,
            effect_freehand_mode: false,
            effect_brush_width: 24,
            inpaint_strength: 12,
            spotlight_dim_alpha: 0.55,
            spotlight_ellipse: false,
            spotlight_border: false,
            magnifier_scale: 2.0,
            magnifier_radius: 60,
            magnifier_radius_y: 0,
            magnifier_callout_mode: true,
            magnifier_callout_style: MagnifierCalloutStyle::DashedDirect,
            magnifier_show_badge: true,
            replace_original_text: String::new(),
            replace_char_boxes: Vec::new(),
            replace_font_class: TextReplaceFontClass::UiSans,
            replace_bg_mode: TextReplaceBgMode::Auto,
        }
    }

    /// 是否支持旋转控制（1:1 对齐 `main:MarkupEngine.h:362-377` 8 类可旋转真值表）。
    #[inline]
    pub fn supports_rotation(&self) -> bool {
        match self.tool {
            MarkupTool::Rectangle
            | MarkupTool::RoundedRectangle
            | MarkupTool::Ellipse
            | MarkupTool::Spotlight => true,
            MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => {
                !self.effect_freehand_mode
            }
            MarkupTool::Text => !self.is_curved_text,
            MarkupTool::Highlight => {
                self.text_spans.is_empty()
                    && !self.effect_freehand_mode
                    && self.pen_points.is_empty()
            }
            _ => false,
        }
    }

    /// 是否支持内角圆角拖拽手柄（矩形 / 圆角矩形 / 矩形聚光灯；椭圆聚光灯不含圆角柄）。
    #[inline]
    pub fn supports_corner_radius_handles(&self) -> bool {
        matches!(
            self.tool,
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle
        ) || (self.tool == MarkupTool::Spotlight && !self.spotlight_ellipse)
    }

    /// 局部放大镜是否处于「分离引出态」（`magnifier_callout_mode` 开启且镜面中心距采样源超过阈值）。
    #[inline]
    pub fn is_magnifier_offset_callout(&self) -> bool {
        if self.tool != MarkupTool::Magnifier || !self.magnifier_callout_mode {
            return false;
        }
        let lc = self.magnifier_lens_center();
        let dist = ((lc.x - self.start_pt.x) as f32).hypot((lc.y - self.start_pt.y) as f32);
        dist > MAGNIFIER_CALLOUT_OFFSET_THRESHOLD_PX
    }

    /// 计算放大镜物理像素半轴 `(rx, ry)`（严格按 `dpi_scale` 缩放，1:1 对齐 `main`）。
    #[inline]
    pub fn effective_magnifier_radii_px(&self) -> (i32, i32) {
        let dpi = self.dpi_scale.clamp(1.0, 4.0);
        let rx = ((self
            .magnifier_radius
            .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS) as f32)
            * dpi)
            .round()
            .clamp(20.0, 500.0) as i32;
        let ry = if self.magnifier_radius_y > 0 {
            ((self
                .magnifier_radius_y
                .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS) as f32)
                * dpi)
                .round()
                .clamp(20.0, 500.0) as i32
        } else {
            rx
        };
        (rx, ry)
    }

    /// 计算放大镜镜面中心坐标（引出模式下取 `end_pt`，同心模式取 `start_pt`）。
    #[inline]
    pub const fn magnifier_lens_center(&self) -> PointI {
        if self.magnifier_callout_mode
            && (self.end_pt.x != self.start_pt.x || self.end_pt.y != self.start_pt.y)
        {
            self.end_pt
        } else {
            self.start_pt
        }
    }

    /// 计算放大镜镜面外接矩形（物理像素坐标，已应用 `dpi_scale`）。
    #[inline]
    pub fn magnifier_lens_rect(&self) -> RectI {
        let lc = self.magnifier_lens_center();
        let (rx, ry) = self.effective_magnifier_radii_px();
        RectI::new(lc.x - rx, lc.y - ry, lc.x + rx, lc.y + ry)
    }

    /// 计算图元在画布坐标系下的紧凑包围盒。
    ///
    /// 关键契约（D-03）：`Magnifier` 严格仅返回镜面区域 `magnifier_lens_rect()`，
    /// 绝不把 `start_pt` 与引出线焊成联合大矩形框；渲染脏区扩展请调用 `dirty_bounds()`。
    pub fn bounding_box(&self) -> RectI {
        if self.tool == MarkupTool::Magnifier {
            return self.magnifier_lens_rect();
        }
        if !self.pen_points.is_empty() {
            let mut min_x = i32::MAX;
            let mut min_y = i32::MAX;
            let mut max_x = i32::MIN;
            let mut max_y = i32::MIN;
            for pt in &self.pen_points {
                min_x = min_x.min(pt.x);
                min_y = min_y.min(pt.y);
                max_x = max_x.max(pt.x);
                max_y = max_y.max(pt.y);
            }
            let pad = (self.thickness.max(self.effect_brush_width as f32) * 0.5).ceil() as i32;
            return RectI::new(
                min_x.saturating_sub(pad),
                min_y.saturating_sub(pad),
                max_x.saturating_add(pad + 1),
                max_y.saturating_add(pad + 1),
            );
        }
        if !self.text_spans.is_empty() {
            let mut min_x = i32::MAX;
            let mut min_y = i32::MAX;
            let mut max_x = i32::MIN;
            let mut max_y = i32::MIN;
            for r in &self.text_spans {
                min_x = min_x.min(r.left);
                min_y = min_y.min(r.top);
                max_x = max_x.max(r.right);
                max_y = max_y.max(r.bottom);
            }
            return RectI::new(min_x, min_y, max_x, max_y);
        }
        if self.tool == MarkupTool::Number {
            let r = self.effective_number_radius_px();
            return RectI::new(
                self.start_pt.x - r,
                self.start_pt.y - r,
                self.start_pt.x + r,
                self.start_pt.y + r,
            );
        }
        let l = self.start_pt.x.min(self.end_pt.x);
        let t = self.start_pt.y.min(self.end_pt.y);
        let r = self.start_pt.x.max(self.end_pt.x);
        let b = self.start_pt.y.max(self.end_pt.y);
        RectI::new(l, t, r.max(l + 1), b.max(t + 1))
    }

    /// 计算包含引出线、源取景框、箭尖、旋转外接 AABB 与棒棒糖旋转柄在内的完整渲染脏区包围盒（D-03）。
    #[cfg(feature = "windows-pal")]
    pub fn dirty_bounds(&self) -> RectI {
        let dpi = self.dpi_scale.clamp(1.0, 4.0);
        let handle_pad = (16.0 * dpi).ceil() as i32;

        if self.tool == MarkupTool::Magnifier {
            let lens = self.magnifier_lens_rect();
            let (rx, ry) = self.effective_magnifier_radii_px();
            let mag_scale = self
                .magnifier_scale
                .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
            let src_rx = ((rx as f32 / mag_scale).ceil() as i32).max(handle_pad);
            let src_ry = ((ry as f32 / mag_scale).ceil() as i32).max(handle_pad);
            let rim_pad = (self.thickness * dpi).ceil() as i32 + handle_pad;
            let mut l = lens.left.saturating_sub(rim_pad);
            let mut t = lens.top.saturating_sub(rim_pad);
            let mut r = lens.right.saturating_add(rim_pad);
            let mut b = lens.bottom.saturating_add(rim_pad);
            // 无论是否分离，都覆盖源点靶心柄与采样孔径（含引出连线包络）
            l = l.min(self.start_pt.x.saturating_sub(src_rx + handle_pad));
            t = t.min(self.start_pt.y.saturating_sub(src_ry + handle_pad));
            r = r.max(self.start_pt.x.saturating_add(src_rx + handle_pad));
            b = b.max(self.start_pt.y.saturating_add(src_ry + handle_pad));
            return RectI::new(l, t, r.max(l + 1), b.max(t + 1));
        }

        let base = self.bounding_box();
        let stroke_pad =
            (self.thickness.max(self.shape_border_width).max(self.arrow_outline_width) * dpi)
                .ceil() as i32
                + handle_pad;

        let mut out = if self.supports_rotation() {
            let rot_pad = stroke_pad + (40.0 * dpi.sqrt()).ceil() as i32;
            crate::geometry::compute_world_aabb(base, self.rotation_deg, rot_pad)
        } else {
            RectI::new(
                base.left.saturating_sub(stroke_pad),
                base.top.saturating_sub(stroke_pad),
                base.right.saturating_add(stroke_pad),
                base.bottom.saturating_add(stroke_pad),
            )
        };

        // 覆盖起终点与所有控制点（例如带引出箭头的序号、带曲柄的曲线箭头、曲面文字贝塞尔控制柄）
        for pt in std::iter::once(self.start_pt)
            .chain(std::iter::once(self.end_pt))
            .chain(self.pen_points.iter().copied())
        {
            out.left = out.left.min(pt.x.saturating_sub(stroke_pad));
            out.top = out.top.min(pt.y.saturating_sub(stroke_pad));
            out.right = out.right.max(pt.x.saturating_add(stroke_pad));
            out.bottom = out.bottom.max(pt.y.saturating_add(stroke_pad));
        }

        RectI::new(
            out.left,
            out.top,
            out.right.max(out.left + 1),
            out.bottom.max(out.top + 1),
        )
    }

    /// 计算序号徽章物理像素半径（1:1 对齐 `main:NumberBadgeMetrics.h`：`15.0` 基准、支持 `0.20x..3.00x` 无 `6px` 锁死）。
    #[inline]
    pub fn effective_number_radius_px(&self) -> i32 {
        let eff_scale = self.effective_number_scale();
        (15.0 * eff_scale).round().max(1.0) as i32
    }

    /// 计算不含 DPI 的纯序号尺寸倍率（`0.20..=3.00`，与 `number_size_scale` 同单位）。
    #[inline]
    pub fn effective_number_size_scale(&self) -> f32 {
        #[cfg(feature = "windows-pal")]
        {
            crate::number_badge::resolve_number_size_scale(self.thickness, self.number_size_scale)
        }
        #[cfg(not(feature = "windows-pal"))]
        {
            if self.number_size_scale > 0.0 {
                return self.number_size_scale.clamp(0.20, 3.00);
            }
            let thick = if self.thickness > 0.0 { self.thickness } else { 2.0 };
            (0.76 + thick * 0.08).clamp(0.80, 3.00)
        }
    }

    /// 计算序号徽章有效综合缩放系数（`size_scale * dpi_scale`，已含单次 DPI）。
    #[inline]
    pub fn effective_number_scale(&self) -> f32 {
        let dpi = self.dpi_scale.clamp(1.0, 4.0);
        self.effective_number_size_scale() * dpi
    }

    /// 整体平移图元全部坐标点（用于外扩画布原点重映射）。
    pub fn translate(&mut self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        self.start_pt = self.start_pt.offset(dx, dy);
        self.end_pt = self.end_pt.offset(dx, dy);
        for pt in &mut self.pen_points {
            *pt = pt.offset(dx, dy);
        }
        for span in &mut self.text_spans {
            span.left = span.left.saturating_add(dx);
            span.right = span.right.saturating_add(dx);
            span.top = span.top.saturating_add(dy);
            span.bottom = span.bottom.saturating_add(dy);
        }
        for cb in &mut self.replace_char_boxes {
            cb.left = cb.left.saturating_add(dx);
            cb.right = cb.right.saturating_add(dx);
            cb.top = cb.top.saturating_add(dy);
            cb.bottom = cb.bottom.saturating_add(dy);
        }
    }
}

/// 权威策略纯函数（D-01）：判断图元松手落笔提交后是否应自动进入选中态。
///
/// - 连续流式绘制工具（`Pen`、`Highlight` 全子模式、自由涂抹态 `Mosaic`/`Blur`、全模式 `Inpaint`、
///   以及非交互 `Eraser`/`Watermark`）返回 `false`，保证连续写字、勾画、打码零阻断；
/// - 其余几何构造工具（矩形、椭圆、直线、箭头、序号、聚光灯、放大镜、矩形态马赛克/模糊、文字等）
///   返回 `true`，便于松手后立即微调几何与控制柄。
#[inline]
pub fn should_auto_select_after_commit(elem: &MarkupElement) -> bool {
    match elem.tool {
        MarkupTool::Pen | MarkupTool::Highlight | MarkupTool::Inpaint => false,
        MarkupTool::Mosaic | MarkupTool::Blur => !elem.effect_freehand_mode,
        MarkupTool::Eraser | MarkupTool::Watermark => false,
        _ => true,
    }
}

/// 权威策略纯函数（D-02）：统一判断图元是否属于自由路径/自由涂抹类图元。
///
/// 自由路径类图元在选中态下仅沿真实笔迹渲染轻柔轮廓与起止锚点，
/// 命中检测严禁生成 8 方向矩形外接框缩放热区（仅支持路径/宽带 `Body` 命中）。
#[inline]
pub fn is_freehand_path_element(elem: &MarkupElement) -> bool {
    match elem.tool {
        MarkupTool::Pen => true,
        MarkupTool::Highlight => {
            elem.text_spans.is_empty()
                && elem.text_markup_mode != TextMarkupMode::RectRegion
                && (elem.effect_freehand_mode || !elem.pen_points.is_empty())
        }
        MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => elem.effect_freehand_mode,
        _ => false,
    }
}

/// 原子可逆标注编辑命令（命令模式 Undo/Redo 底座）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MarkupCommand {
    Add {
        index: usize,
        element: Box<MarkupElement>,
    },
    Remove {
        index: usize,
        element: Box<MarkupElement>,
    },
    Update {
        index: usize,
        before: Box<MarkupElement>,
        after: Box<MarkupElement>,
    },
    ReplaceAll {
        before: Vec<MarkupElement>,
        after: Vec<MarkupElement>,
    },
    TranslateAll {
        dx: i32,
        dy: i32,
    },
}

/// 截图标注图层文档与完整有界 Undo/Redo 命令栈（支持 5 制式独立序号计数、静默平移、硬清空与橡皮擦劈断）。
#[derive(Debug, Clone)]
pub struct MarkupDocument {
    elements: Vec<MarkupElement>,
    undo_stack: Vec<MarkupCommand>,
    redo_stack: Vec<MarkupCommand>,
    next_element_id: u64,
    /// 5 种序号制式各自独立维护的下一待标序列号 (`[Arabic, UpperAlpha, LowerAlpha, Roman, Chinese]`)。
    next_numbers: [i32; 5],
    max_history: usize,
    last_coalesced_id: Option<u64>,
    last_coalesced_epoch_ms: u64,
}

impl Default for MarkupDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl MarkupDocument {
    #[inline]
    const fn format_slot(format: NumberFormat) -> usize {
        match format {
            NumberFormat::Arabic => 0,
            NumberFormat::UpperAlpha => 1,
            NumberFormat::LowerAlpha => 2,
            NumberFormat::Roman => 3,
            NumberFormat::Chinese => 4,
        }
    }

    pub fn new() -> Self {
        Self::with_max_history(MAX_UNDO_HISTORY_DEPTH)
    }

    pub fn with_max_history(max_history: usize) -> Self {
        Self {
            elements: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_element_id: 1,
            next_numbers: [1; 5],
            max_history: max_history.max(1),
            last_coalesced_id: None,
            last_coalesced_epoch_ms: 0,
        }
    }

    #[inline]
    pub fn elements(&self) -> &[MarkupElement] {
        &self.elements
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.elements.len()
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// 分配新的单调递增图元 ID。
    pub fn allocate_id(&mut self) -> u64 {
        let id = self.next_element_id;
        self.next_element_id = self.next_element_id.saturating_add(1);
        id
    }

    /// 查看默认（阿拉伯数字）制式的下一个自动序号值（向后兼容）。
    #[inline]
    pub fn peek_next_number(&self) -> i32 {
        self.next_numbers[Self::format_slot(NumberFormat::Arabic)]
    }

    /// 查看指定制式的下一个自动序号值（5 制式各自独立计数，1:1 对齐 `main`）。
    #[inline]
    pub fn peek_next_number_for(&self, format: NumberFormat) -> i32 {
        self.next_numbers[Self::format_slot(format)]
    }

    /// 重置全部 5 种制式的自动序号计数器至 1。
    pub fn reset_number_counter(&mut self) {
        self.next_numbers = [1; 5];
    }

    /// 重置指定制式的自动序号起始值（最小为 1）。
    pub fn reset_number_counter_for(&mut self, format: NumberFormat, start: i32) {
        self.next_numbers[Self::format_slot(format)] = start.max(1);
    }

    /// 设置指定序号制式的下一个自动序号起始值（最小为 1；5 制式各自独立，修复 D-15）。
    pub fn set_next_number_for(&mut self, format: NumberFormat, next: i32) {
        self.next_numbers[Self::format_slot(format)] = next.max(1);
    }

    /// 设置默认（阿拉伯数字）制式下一个自动序号起始值（最小为 1，向后兼容）。
    pub fn set_next_number(&mut self, next: i32) {
        self.set_next_number_for(NumberFormat::Arabic, next);
    }

    /// 添加新标注图元并压入 Undo 栈（若 `id == 0` 自动分配 ID；若为 `Number` 按其 `number_format` 独立推进序号）。
    pub fn push_element(&mut self, mut element: MarkupElement) -> u64 {
        if element.id == 0 {
            element.id = self.allocate_id();
        } else if element.id >= self.next_element_id {
            self.next_element_id = element.id.saturating_add(1);
        }
        if element.tool == MarkupTool::Number {
            let slot = Self::format_slot(element.number_format);
            if element.number_value <= 0 {
                element.number_value = self.next_numbers[slot];
            }
            self.next_numbers[slot] = self.next_numbers[slot].max(element.number_value + 1);
        }
        let id = element.id;
        let index = self.elements.len();
        self.elements.push(element.clone());
        self.record_command(MarkupCommand::Add {
            index,
            element: Box::new(element),
        });
        id
    }

    /// 按图元 ID 原位更新图元并记录可撤销快照。
    pub fn update_element(&mut self, id: u64, updated: MarkupElement) -> bool {
        let Some(index) = self.elements.iter().position(|e| e.id == id) else {
            return false;
        };
        let before = self.elements[index].clone();
        if before == updated {
            return false;
        }
        self.elements[index] = updated.clone();
        self.record_command(MarkupCommand::Update {
            index,
            before: Box::new(before),
            after: Box::new(updated),
        });
        self.recompute_next_number();
        true
    }

    /// 合并时间窗口内的连续微调更新（例如滚轮调粗细/字号或方向键微调，450ms 内合并为单条 Undo 快照）。
    pub fn update_element_coalesced(
        &mut self,
        id: u64,
        updated: MarkupElement,
        now_epoch_ms: u64,
        window_ms: u64,
    ) -> bool {
        let Some(index) = self.elements.iter().position(|e| e.id == id) else {
            return false;
        };
        let before = self.elements[index].clone();
        if before == updated {
            return false;
        }
        self.elements[index] = updated.clone();
        let can_merge = self.last_coalesced_id == Some(id)
            && now_epoch_ms.saturating_sub(self.last_coalesced_epoch_ms) <= window_ms
            && matches!(
                self.undo_stack.last(),
                Some(MarkupCommand::Update { index: last_idx, .. }) if *last_idx == index
            );
        if can_merge {
            if let Some(MarkupCommand::Update { after, .. }) = self.undo_stack.last_mut() {
                **after = updated;
            }
            self.redo_stack.clear();
        } else {
            self.record_command(MarkupCommand::Update {
                index,
                before: Box::new(before),
                after: Box::new(updated),
            });
        }
        self.last_coalesced_id = Some(id);
        self.last_coalesced_epoch_ms = now_epoch_ms;
        self.recompute_next_number();
        true
    }

    /// 拖拽预览期间静默原位更新图元（不压入 Undo 栈，松手时由 `commit_element_update` 合并为单条撤销快照）。
    pub fn update_element_silent(&mut self, id: u64, updated: MarkupElement) -> bool {
        let Some(index) = self.elements.iter().position(|e| e.id == id) else {
            return false;
        };
        if self.elements[index] == updated {
            return false;
        }
        self.elements[index] = updated;
        true
    }

    /// 将拖拽起止快照合并为单条 `MarkupCommand::Update` 压入 Undo 栈。
    pub fn commit_element_update(
        &mut self,
        id: u64,
        before: MarkupElement,
        after: MarkupElement,
    ) -> bool {
        let Some(index) = self.elements.iter().position(|e| e.id == id) else {
            return false;
        };
        if before == after {
            return false;
        }
        self.elements[index] = after.clone();
        self.record_command(MarkupCommand::Update {
            index,
            before: Box::new(before),
            after: Box::new(after),
        });
        self.recompute_next_number();
        true
    }

    /// 捕获当前全部图元的不可变快照（供一笔多擦橡皮擦等批量交互合并为单条 Undo）。
    pub fn capture_snapshot(&self) -> Vec<MarkupElement> {
        self.elements.clone()
    }

    /// 提交一次批量替换快照（若 `before == self.elements` 则忽略不压栈）。
    pub fn commit_replace_all(&mut self, before: Vec<MarkupElement>) -> bool {
        if before == self.elements {
            return false;
        }
        let after = self.elements.clone();
        self.record_command(MarkupCommand::ReplaceAll { before, after });
        self.recompute_next_number();
        true
    }

    /// 静默移除指定图元（不压入 Undo 栈，用于自动丢弃新建空文本框）。
    pub fn remove_element_silent(&mut self, id: u64) -> Option<MarkupElement> {
        let index = self.elements.iter().position(|e| e.id == id)?;
        let removed = self.elements.remove(index);
        self.recompute_next_number();
        Some(removed)
    }

    /// 按图元 ID 移除图元并支持 Undo 恢复。
    pub fn remove_element(&mut self, id: u64) -> Option<MarkupElement> {
        let index = self.elements.iter().position(|e| e.id == id)?;
        let removed = self.elements.remove(index);
        self.record_command(MarkupCommand::Remove {
            index,
            element: Box::new(removed.clone()),
        });
        self.recompute_next_number();
        Some(removed)
    }

    /// 全标注智能橡皮擦：自由路径局部非破坏性劈断，几何图元命中即整元移除。
    /// `record_undo = false` 时静默更新，供拖拽结束后由 `commit_replace_all` 单次入栈。
    #[cfg(feature = "windows-pal")]
    pub fn erase_at_point(&mut self, pt: (f32, f32), radius: f32, record_undo: bool) -> bool {
        let mut next_id = self.next_element_id;
        let Some(rebuilt) =
            crate::eraser::erase_elements_at_point(&self.elements, &mut next_id, pt, radius)
        else {
            return false;
        };
        let before = if record_undo {
            Some(std::mem::replace(&mut self.elements, rebuilt))
        } else {
            self.elements = rebuilt;
            None
        };
        self.next_element_id = next_id;
        if let Some(prev) = before {
            let after = self.elements.clone();
            self.record_command(MarkupCommand::ReplaceAll {
                before: prev,
                after,
            });
        }
        self.recompute_next_number();
        true
    }

    /// 整体平移所有图元（支持 Undo 逆平移）。
    pub fn translate_all(&mut self, dx: i32, dy: i32) {
        if (dx == 0 && dy == 0) || self.elements.is_empty() {
            return;
        }
        for e in &mut self.elements {
            e.translate(dx, dy);
        }
        self.record_command(MarkupCommand::TranslateAll { dx, dy });
    }

    /// 静默整体平移所有当前图元及 Undo/Redo 栈内所有历史快照，**绝不压入 Undo 栈**
    /// （用于非模态选区/画布平移重映射，1:1 对齐 `main:MarkupEngine.cpp:585-607`）。
    pub fn translate_all_silent(&mut self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        for e in &mut self.elements {
            e.translate(dx, dy);
        }
        let shift_cmd = |cmd: &mut MarkupCommand| match cmd {
            MarkupCommand::Add { element, .. } | MarkupCommand::Remove { element, .. } => {
                element.translate(dx, dy);
            }
            MarkupCommand::Update { before, after, .. } => {
                before.translate(dx, dy);
                after.translate(dx, dy);
            }
            MarkupCommand::ReplaceAll { before, after } => {
                for e in before {
                    e.translate(dx, dy);
                }
                for e in after {
                    e.translate(dx, dy);
                }
            }
            MarkupCommand::TranslateAll { .. } => {}
        };
        for cmd in &mut self.undo_stack {
            shift_cmd(cmd);
        }
        for cmd in &mut self.redo_stack {
            shift_cmd(cmd);
        }
    }

    /// 硬清空：彻底清空全部图元、Undo/Redo 历史栈并重置 5 制式序号计数（用于右键重置选区，确保 `Ctrl+Z` 绝不复活旧标注）。
    pub fn reset_hard(&mut self) {
        self.elements.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.next_element_id = 1;
        self.next_numbers = [1; 5];
        self.last_coalesced_id = None;
        self.last_coalesced_epoch_ms = 0;
    }

    /// 清空全部图元（支持单步 Undo 整体恢复）。
    pub fn clear(&mut self) -> bool {
        if self.elements.is_empty() {
            return false;
        }
        let before = std::mem::take(&mut self.elements);
        self.record_command(MarkupCommand::ReplaceAll {
            before,
            after: Vec::new(),
        });
        self.recompute_next_number();
        true
    }

    /// 导入外部图元列表（例如从 Sidecar 加载）并清空历史栈。
    pub fn import_elements(&mut self, mut imported: Vec<MarkupElement>) {
        let mut max_id = 0u64;
        for elem in &mut imported {
            if elem.id == 0 {
                max_id += 1;
                elem.id = max_id;
            } else {
                max_id = max_id.max(elem.id);
            }
        }
        self.next_element_id = max_id.saturating_add(1);
        self.elements = imported;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_coalesced_id = None;
        self.recompute_next_number();
    }

    /// 撤销最近一步操作。
    pub fn undo(&mut self) -> bool {
        let Some(cmd) = self.undo_stack.pop() else {
            return false;
        };
        match &cmd {
            MarkupCommand::Add { index, .. } => {
                if *index < self.elements.len() {
                    self.elements.remove(*index);
                }
            }
            MarkupCommand::Remove { index, element } => {
                let pos = (*index).min(self.elements.len());
                self.elements.insert(pos, (**element).clone());
            }
            MarkupCommand::Update { index, before, .. } => {
                if *index < self.elements.len() {
                    self.elements[*index] = (**before).clone();
                }
            }
            MarkupCommand::ReplaceAll { before, .. } => {
                self.elements = before.clone();
            }
            MarkupCommand::TranslateAll { dx, dy } => {
                for e in &mut self.elements {
                    e.translate(-*dx, -*dy);
                }
            }
        }
        self.redo_stack.push(cmd);
        self.last_coalesced_id = None;
        self.recompute_next_number();
        true
    }

    /// 重做最近一步撤销的操作。
    pub fn redo(&mut self) -> bool {
        let Some(cmd) = self.redo_stack.pop() else {
            return false;
        };
        match &cmd {
            MarkupCommand::Add { index, element } => {
                let pos = (*index).min(self.elements.len());
                self.elements.insert(pos, (**element).clone());
            }
            MarkupCommand::Remove { index, .. } => {
                if *index < self.elements.len() {
                    self.elements.remove(*index);
                }
            }
            MarkupCommand::Update { index, after, .. } => {
                if *index < self.elements.len() {
                    self.elements[*index] = (**after).clone();
                }
            }
            MarkupCommand::ReplaceAll { after, .. } => {
                self.elements = after.clone();
            }
            MarkupCommand::TranslateAll { dx, dy } => {
                for e in &mut self.elements {
                    e.translate(*dx, *dy);
                }
            }
        }
        self.undo_stack.push(cmd);
        self.last_coalesced_id = None;
        self.recompute_next_number();
        true
    }

    fn record_command(&mut self, cmd: MarkupCommand) {
        self.redo_stack.clear();
        self.last_coalesced_id = None;
        if self.undo_stack.len() >= self.max_history {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(cmd);
    }

    fn recompute_next_number(&mut self) {
        let mut max_per_fmt = [0i32; 5];
        for e in &self.elements {
            if e.tool == MarkupTool::Number {
                let slot = Self::format_slot(e.number_format);
                max_per_fmt[slot] = max_per_fmt[slot].max(e.number_value);
            }
        }
        for (slot, max_v) in max_per_fmt.into_iter().enumerate() {
            self.next_numbers[slot] = max_v.max(0) + 1;
        }
    }
}

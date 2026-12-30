//! 16 工具全独立持久化样式 Profile (`schemaVersion: 2`)。
//!
//! 彻底解决旧版 5 族隔离模型将 11 种高频工具揉入 `ShapeLine`、3 种隐私工具互串力度、
//! `Pen` 平滑曲线污染 `Arrow` 曲直开关、`Rectangle` 与 `Spotlight` 互串圆角等根因问题
//! （D-04, D-06, D-07, D-08, D-22）。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::constants::{
    DEFAULT_TEXT_LOGICAL_FONT_SIZE, MAGNIFIER_MAX_RADIUS, MAGNIFIER_MAX_SCALE,
    MAGNIFIER_MIN_RADIUS, MAGNIFIER_MIN_SCALE,
};
use crate::types::{
    ArrowStyle, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupTool,
    NumberBadgeShape, NumberFormat, TextAlign, TextMarkupMode, TextReplaceBgMode,
    TextReplaceFontClass,
};

/// 16 种独立持久化标注工具 Profile 键（覆盖全部 20 个 `MarkupTool` 枚举变体）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolProfileKey {
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Pen,
    Highlight,
    Text,
    TextReplace,
    Number,
    Magnifier,
    Mosaic,
    Blur,
    Spotlight,
    Inpaint,
    Eraser,
    Watermark,
}

impl ToolProfileKey {
    /// 全部 16 工具键确定性顺序常量表。
    pub const ALL: [Self; 16] = [
        Self::Rectangle,
        Self::Ellipse,
        Self::Line,
        Self::Arrow,
        Self::Pen,
        Self::Highlight,
        Self::Text,
        Self::TextReplace,
        Self::Number,
        Self::Magnifier,
        Self::Mosaic,
        Self::Blur,
        Self::Spotlight,
        Self::Inpaint,
        Self::Eraser,
        Self::Watermark,
    ];

    /// 将任意 `MarkupTool`（含子变体如 `RoundedRectangle`、`DashedLine`、`CurvedArrow`、`CurvedText`）
    /// 映射至唯一归属的独立持久化 Profile 键。
    #[inline]
    pub const fn from_tool(tool: MarkupTool) -> Self {
        match tool {
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle => Self::Rectangle,
            MarkupTool::Ellipse => Self::Ellipse,
            MarkupTool::Line | MarkupTool::DashedLine => Self::Line,
            MarkupTool::Arrow | MarkupTool::CurvedArrow => Self::Arrow,
            MarkupTool::Pen => Self::Pen,
            MarkupTool::Highlight => Self::Highlight,
            MarkupTool::Text | MarkupTool::CurvedText => Self::Text,
            MarkupTool::TextReplace => Self::TextReplace,
            MarkupTool::Number => Self::Number,
            MarkupTool::Magnifier => Self::Magnifier,
            MarkupTool::Mosaic => Self::Mosaic,
            MarkupTool::Blur => Self::Blur,
            MarkupTool::Spotlight => Self::Spotlight,
            MarkupTool::Inpaint => Self::Inpaint,
            MarkupTool::Eraser => Self::Eraser,
            MarkupTool::Watermark => Self::Watermark,
        }
    }

    /// 规范 JSON 节点名（位于 `/capture/markup/toolProfiles/<key>`）。
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rectangle => "rectangle",
            Self::Ellipse => "ellipse",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Pen => "pen",
            Self::Highlight => "highlight",
            Self::Text => "text",
            Self::TextReplace => "text_replace",
            Self::Number => "number",
            Self::Magnifier => "magnifier",
            Self::Mosaic => "mosaic",
            Self::Blur => "blur",
            Self::Spotlight => "spotlight",
            Self::Inpaint => "inpaint",
            Self::Eraser => "eraser",
            Self::Watermark => "watermark",
        }
    }

    /// 从配置键名解析 `ToolProfileKey`。
    pub fn parse_key(raw: &str) -> Option<Self> {
        match raw.trim() {
            "rectangle" => Some(Self::Rectangle),
            "ellipse" => Some(Self::Ellipse),
            "line" => Some(Self::Line),
            "arrow" => Some(Self::Arrow),
            "pen" => Some(Self::Pen),
            "highlight" => Some(Self::Highlight),
            "text" => Some(Self::Text),
            "text_replace" => Some(Self::TextReplace),
            "number" => Some(Self::Number),
            "magnifier" => Some(Self::Magnifier),
            "mosaic" => Some(Self::Mosaic),
            "blur" => Some(Self::Blur),
            "spotlight" => Some(Self::Spotlight),
            "inpaint" => Some(Self::Inpaint),
            "eraser" => Some(Self::Eraser),
            "watermark" => Some(Self::Watermark),
            _ => None,
        }
    }

    /// 获取该 Profile 键的代表性 `MarkupTool`。
    #[inline]
    pub const fn representative_tool(self) -> MarkupTool {
        match self {
            Self::Rectangle => MarkupTool::Rectangle,
            Self::Ellipse => MarkupTool::Ellipse,
            Self::Line => MarkupTool::Line,
            Self::Arrow => MarkupTool::Arrow,
            Self::Pen => MarkupTool::Pen,
            Self::Highlight => MarkupTool::Highlight,
            Self::Text => MarkupTool::Text,
            Self::TextReplace => MarkupTool::TextReplace,
            Self::Number => MarkupTool::Number,
            Self::Magnifier => MarkupTool::Magnifier,
            Self::Mosaic => MarkupTool::Mosaic,
            Self::Blur => MarkupTool::Blur,
            Self::Spotlight => MarkupTool::Spotlight,
            Self::Inpaint => MarkupTool::Inpaint,
            Self::Eraser => MarkupTool::Eraser,
            Self::Watermark => MarkupTool::Watermark,
        }
    }
}

/// 单个工具的独立样式持久化槽位（每工具物理隔离，JSON 序列化按工具裁剪仅输出所属字段）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolStyleProfile {
    /// 主色（图形边框色/线条色/笔色/荧光色/字色/序号色/聚光灯边框色/放大镜边框色/水印色）。
    pub color: MarkupColor,
    /// 线宽 / 字号 / 打码力度 / 模糊半径 / 消除强度 / 放大镜边框宽。
    pub stroke_width: i32,
    /// 线型（实线/虚线/点线/点划线/波浪线）。
    pub line_style: LineStyle,
    /// 填充开关（矩形/椭圆默认 `false`，序号默认 `true`）。
    pub fill_mode: bool,
    /// 边框开关（矩形/椭圆默认 `true`，聚光灯默认 `false`）。
    pub border_enabled: bool,
    /// 图形填充色（矩形/椭圆）。
    pub fill_color: MarkupColor,
    /// 图形独立边框色（`Auto` 表示跟随 `color`）。
    pub border_color: MarkupColor,
    /// 图形边框粗细（与矩形/椭圆 `stroke_width` 严格同步，根治 D-06）。
    pub border_width: i32,
    /// 圆角半径（矩形与聚光灯各自独立，绝不串台）。
    pub corner_radius: f32,
    /// 曲线/平滑开关（`Pen` 平滑曲线、`Arrow` 曲直模式、`Line` 折线/曲线各自物理隔离，根治 D-07）。
    pub smooth_curve: bool,

    /// 直线/箭头端点与外观属性。
    pub arrow_style: ArrowStyle,
    pub has_custom_caps: bool,
    pub start_cap: LineCapStyle,
    pub end_cap: LineCapStyle,
    pub arrow_shadow: bool,
    pub arrow_outline_width: i32,
    pub arrow_outline_color: MarkupColor,

    /// 荧光笔 4 子模式。
    pub text_markup_mode: TextMarkupMode,

    /// 文字四通道高定样式与曲线文字参数。
    pub font_family: String,
    pub font_bold: bool,
    pub font_italic: bool,
    pub font_underline: bool,
    pub text_align: TextAlign,
    pub text_outline: bool,
    pub outline_width: i32,
    pub text_outline_color: MarkupColor,
    pub text_box_border: bool,
    pub text_box_border_color: MarkupColor,
    pub text_box_border_width: f32,
    pub text_box_border_style: LineStyle,
    pub text_box_corner_radius: f32,
    pub text_box_fill: bool,
    pub text_box_fill_color: MarkupColor,
    pub text_shadow: bool,
    pub curved_text_mode: bool,
    pub curved_text_show_path: bool,
    pub curved_text_show_end_dots: bool,
    pub curved_text_path_style: LineStyle,

    /// 原位改字参数。
    pub replace_font_class: TextReplaceFontClass,
    pub replace_bg_mode: TextReplaceBgMode,
    pub replace_custom_bg_color: MarkupColor,

    /// 序号参数。
    pub badge_shape: NumberBadgeShape,
    pub number_format: NumberFormat,
    pub number_size_scale: f32,
    pub number_hide_label: bool,

    /// 局部放大镜参数。
    pub magnifier_callout_mode: bool,
    pub magnifier_callout_style: MagnifierCalloutStyle,
    pub magnifier_scale: f32,
    pub magnifier_radius: i32,
    pub magnifier_show_badge: bool,

    /// 隐私打码（马赛克/模糊/智能消除）与橡皮擦独立参数。
    pub mosaic_type: i32,
    pub effect_freehand_mode: bool,
    pub effect_brush_width: i32,
    pub eraser_radius: i32,

    /// 聚光灯参数。
    pub spotlight_dim_alpha: f32,
    pub spotlight_ellipse: bool,

    /// 水印独立参数。
    pub watermark_opacity: f32,
    pub watermark_angle: f32,
    pub watermark_spacing: i32,
    pub watermark_text: String,
}

impl Default for ToolStyleProfile {
    fn default() -> Self {
        Self::default_for(ToolProfileKey::Rectangle)
    }
}

impl ToolStyleProfile {
    /// 构造指定工具的出厂安全默认 Profile。
    pub fn default_for(key: ToolProfileKey) -> Self {
        let mut p = Self {
            color: MarkupColor::RED,
            stroke_width: 4,
            line_style: LineStyle::Solid,
            fill_mode: false,
            border_enabled: true,
            fill_color: MarkupColor::DEFAULT_SHAPE_FILL,
            border_color: MarkupColor::AUTO,
            border_width: 4,
            corner_radius: 0.0,
            smooth_curve: false,

            arrow_style: ArrowStyle::Tech,
            has_custom_caps: false,
            start_cap: LineCapStyle::None,
            end_cap: LineCapStyle::StealthArrow,
            arrow_shadow: false,
            arrow_outline_width: 0,
            arrow_outline_color: MarkupColor::WHITE,

            text_markup_mode: TextMarkupMode::Highlight,

            font_family: String::new(),
            font_bold: true,
            font_italic: false,
            font_underline: false,
            text_align: TextAlign::Left,
            text_outline: true,
            outline_width: 2,
            text_outline_color: MarkupColor::rgba(15, 23, 42, 255),
            text_box_border: false,
            text_box_border_color: MarkupColor::RED,
            text_box_border_width: 2.0,
            text_box_border_style: LineStyle::Solid,
            text_box_corner_radius: 6.0,
            text_box_fill: false,
            text_box_fill_color: MarkupColor::WHITE,
            text_shadow: true,
            curved_text_mode: false,
            curved_text_show_path: true,
            curved_text_show_end_dots: true,
            curved_text_path_style: LineStyle::DashDot,

            replace_font_class: TextReplaceFontClass::UiSans,
            replace_bg_mode: TextReplaceBgMode::Auto,
            replace_custom_bg_color: MarkupColor::WHITE,

            badge_shape: NumberBadgeShape::Circle,
            number_format: NumberFormat::Arabic,
            number_size_scale: 0.0,
            number_hide_label: false,

            magnifier_callout_mode: true,
            magnifier_callout_style: MagnifierCalloutStyle::DashedDirect,
            magnifier_scale: 2.0,
            magnifier_radius: 64,
            magnifier_show_badge: true,

            mosaic_type: 0,
            effect_freehand_mode: false,
            effect_brush_width: 24,
            eraser_radius: 18,

            spotlight_dim_alpha: 0.55,
            spotlight_ellipse: false,

            watermark_opacity: 0.35,
            watermark_angle: -30.0,
            watermark_spacing: 120,
            watermark_text: String::new(),
        };

        match key {
            ToolProfileKey::Rectangle | ToolProfileKey::Ellipse => {
                p.fill_mode = false;
                p.border_enabled = true;
            }
            ToolProfileKey::Line => {
                p.has_custom_caps = false;
                p.start_cap = LineCapStyle::None;
                p.end_cap = LineCapStyle::StealthArrow;
            }
            ToolProfileKey::Arrow => {
                p.arrow_style = ArrowStyle::Tech;
                p.start_cap = LineCapStyle::None;
                p.end_cap = LineCapStyle::StealthArrow;
            }
            ToolProfileKey::Pen => {
                p.stroke_width = 4;
            }
            ToolProfileKey::Highlight => {
                p.color = MarkupColor::DEFAULT_HIGHLIGHT;
                p.stroke_width = 3;
                p.text_markup_mode = TextMarkupMode::Highlight;
            }
            ToolProfileKey::Text => {
                p.color = MarkupColor::WHITE;
                p.stroke_width = DEFAULT_TEXT_LOGICAL_FONT_SIZE as i32;
            }
            ToolProfileKey::TextReplace => {
                p.color = MarkupColor::BLACK;
                p.replace_font_class = TextReplaceFontClass::UiSans;
                p.replace_bg_mode = TextReplaceBgMode::Auto;
                p.replace_custom_bg_color = MarkupColor::WHITE;
            }
            ToolProfileKey::Number => {
                p.fill_mode = true;
                p.border_enabled = true;
                p.badge_shape = NumberBadgeShape::Circle;
                p.number_format = NumberFormat::Arabic;
            }
            ToolProfileKey::Magnifier => {
                p.color = MarkupColor::WHITE;
                p.stroke_width = 3;
                p.border_width = 3;
                p.badge_shape = NumberBadgeShape::Circle;
                p.magnifier_callout_mode = true;
                p.magnifier_callout_style = MagnifierCalloutStyle::DashedDirect;
                p.magnifier_scale = 2.0;
                p.magnifier_radius = 64;
                p.magnifier_show_badge = true;
            }
            ToolProfileKey::Mosaic | ToolProfileKey::Blur => {
                p.stroke_width = 16;
                p.effect_freehand_mode = false;
                p.effect_brush_width = 24;
            }
            ToolProfileKey::Inpaint => {
                p.stroke_width = 16;
                p.effect_freehand_mode = false;
                p.effect_brush_width = 24;
            }
            ToolProfileKey::Spotlight => {
                p.border_enabled = false;
                p.corner_radius = 0.0;
                p.spotlight_dim_alpha = 0.55;
                p.spotlight_ellipse = false;
            }
            ToolProfileKey::Eraser => {
                p.eraser_radius = 18;
            }
            ToolProfileKey::Watermark => {
                p.color = MarkupColor::rgba(255, 255, 255, 180);
                p.stroke_width = 24;
            }
        }
        p
    }

    /// 净化并夹紧该工具的全部数值不变量。
    pub fn sanitize(&mut self, key: ToolProfileKey) {
        match key {
            ToolProfileKey::Rectangle | ToolProfileKey::Ellipse => {
                if !self.border_enabled && !self.fill_mode {
                    self.border_enabled = true;
                }
                self.stroke_width = self.stroke_width.clamp(1, 32);
                self.border_width = self.border_width.clamp(0, 12);
                self.corner_radius = self.corner_radius.clamp(0.0, 60.0);
            }
            ToolProfileKey::Line | ToolProfileKey::Pen | ToolProfileKey::Highlight => {
                self.stroke_width = self.stroke_width.clamp(1, 32);
            }
            ToolProfileKey::Arrow => {
                self.stroke_width = self.stroke_width.clamp(1, 32);
                self.arrow_outline_width = self.arrow_outline_width.clamp(0, 12);
            }
            ToolProfileKey::Text => {
                self.stroke_width = self.stroke_width.clamp(10, 144);
                self.outline_width = self.outline_width.clamp(0, 12);
                self.text_box_border_width = self.text_box_border_width.clamp(1.0, 8.0);
                self.text_box_corner_radius = self.text_box_corner_radius.clamp(0.0, 24.0);
            }
            ToolProfileKey::TextReplace => {}
            ToolProfileKey::Number => {
                self.stroke_width = self.stroke_width.clamp(1, 32);
                self.number_size_scale = if self.number_size_scale > 0.0 {
                    self.number_size_scale.clamp(0.20, 3.00)
                } else {
                    0.0
                };
            }
            ToolProfileKey::Magnifier => {
                self.stroke_width = self.stroke_width.clamp(1, 12);
                self.border_width = self.stroke_width;
                self.magnifier_scale = self
                    .magnifier_scale
                    .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
                self.magnifier_radius = self
                    .magnifier_radius
                    .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
            }
            ToolProfileKey::Mosaic => {
                self.stroke_width = self.stroke_width.clamp(2, 40);
                self.mosaic_type = self.mosaic_type.clamp(0, 1);
                self.effect_brush_width = self.effect_brush_width.clamp(8, 64);
            }
            ToolProfileKey::Blur => {
                self.stroke_width = self.stroke_width.clamp(2, 40);
                self.effect_brush_width = self.effect_brush_width.clamp(8, 64);
            }
            ToolProfileKey::Inpaint => {
                self.stroke_width = self.stroke_width.clamp(2, 32);
                self.effect_brush_width = self.effect_brush_width.clamp(8, 64);
            }
            ToolProfileKey::Spotlight => {
                self.stroke_width = self.stroke_width.clamp(1, 32);
                self.border_width = self.stroke_width.clamp(1, 12);
                self.corner_radius = self.corner_radius.clamp(0.0, 60.0);
                self.spotlight_dim_alpha = self.spotlight_dim_alpha.clamp(0.15, 0.85);
            }
            ToolProfileKey::Eraser => {
                self.eraser_radius = self.eraser_radius.clamp(6, 64);
            }
            ToolProfileKey::Watermark => {
                self.stroke_width = self.stroke_width.clamp(10, 144);
                self.watermark_opacity = self.watermark_opacity.clamp(0.05, 1.0);
                self.watermark_angle = self.watermark_angle.clamp(-180.0, 180.0);
                self.watermark_spacing = self.watermark_spacing.clamp(32, 600);
            }
        }
    }

    /// 序列化为 `/capture/markup/toolProfiles/<tool>` 规范 JSON 对象（仅输出该工具专属属性）。
    pub fn to_json(&self, key: ToolProfileKey) -> Value {
        let mut s = self.clone();
        s.sanitize(key);
        match key {
            ToolProfileKey::Rectangle => json!({
                "borderEnabled": s.border_enabled,
                "color": s.color.to_rgba_hex(),
                "borderColor": s.border_color.to_rgba_hex(),
                "borderWidth": s.border_width,
                "strokeWidth": s.stroke_width,
                "lineStyle": s.line_style as u8,
                "fillMode": s.fill_mode,
                "fillColor": s.fill_color.to_rgba_hex(),
                "cornerRadius": s.corner_radius,
            }),
            ToolProfileKey::Ellipse => json!({
                "borderEnabled": s.border_enabled,
                "color": s.color.to_rgba_hex(),
                "borderColor": s.border_color.to_rgba_hex(),
                "borderWidth": s.border_width,
                "strokeWidth": s.stroke_width,
                "lineStyle": s.line_style as u8,
                "fillMode": s.fill_mode,
                "fillColor": s.fill_color.to_rgba_hex(),
            }),
            ToolProfileKey::Line => json!({
                "color": s.color.to_rgba_hex(),
                "strokeWidth": s.stroke_width,
                "lineStyle": s.line_style as u8,
                "smoothCurve": s.smooth_curve,
                "hasCustomCaps": s.has_custom_caps,
                "startCap": s.start_cap as u8,
                "endCap": s.end_cap as u8,
            }),
            ToolProfileKey::Arrow => json!({
                "color": s.color.to_rgba_hex(),
                "strokeWidth": s.stroke_width,
                "arrowStyle": s.arrow_style as u8,
                "curveMode": s.smooth_curve,
                "lineStyle": s.line_style as u8,
                "startCap": s.start_cap as u8,
                "endCap": s.end_cap as u8,
                "shadow": s.arrow_shadow,
                "outlineWidth": s.arrow_outline_width,
                "outlineColor": s.arrow_outline_color.to_rgba_hex(),
            }),
            ToolProfileKey::Pen => json!({
                "color": s.color.to_rgba_hex(),
                "strokeWidth": s.stroke_width,
                "lineStyle": s.line_style as u8,
                "smoothCurve": s.smooth_curve,
            }),
            ToolProfileKey::Highlight => json!({
                "color": s.color.to_rgba_hex(),
                "strokeWidth": s.stroke_width,
                "textMarkupMode": s.text_markup_mode as u8,
            }),
            ToolProfileKey::Text => json!({
                "color": s.color.to_rgba_hex(),
                "fontSize": s.stroke_width,
                "fontFamily": s.font_family,
                "bold": s.font_bold,
                "italic": s.font_italic,
                "underline": s.font_underline,
                "align": s.text_align as u8,
                "outline": s.text_outline,
                "outlineWidth": s.outline_width,
                "outlineColor": s.text_outline_color.to_rgba_hex(),
                "boxBorder": s.text_box_border,
                "boxBorderColor": s.text_box_border_color.to_rgba_hex(),
                "boxBorderWidth": s.text_box_border_width,
                "boxBorderStyle": s.text_box_border_style as u8,
                "boxCornerRadius": s.text_box_corner_radius,
                "boxFill": s.text_box_fill,
                "boxFillColor": s.text_box_fill_color.to_rgba_hex(),
                "shadow": s.text_shadow,
                "curvedTextMode": s.curved_text_mode,
                "curvedPathStyle": s.curved_text_path_style as u8,
                "curvedShowPath": s.curved_text_show_path,
                "curvedShowEndDots": s.curved_text_show_end_dots,
            }),
            ToolProfileKey::TextReplace => json!({
                "fontClass": s.replace_font_class as u8,
                "bgMode": s.replace_bg_mode as u8,
                "customBgColor": s.replace_custom_bg_color.to_rgba_hex(),
            }),
            ToolProfileKey::Number => json!({
                "color": s.color.to_rgba_hex(),
                "strokeWidth": s.stroke_width,
                "fillMode": s.fill_mode,
                "badgeShape": s.badge_shape as u8,
                "numberFormat": s.number_format as u8,
                "sizeScale": s.number_size_scale,
                "hideLabel": s.number_hide_label,
            }),
            ToolProfileKey::Magnifier => json!({
                "borderColor": s.color.to_rgba_hex(),
                "borderWidth": s.stroke_width,
                "shape": s.badge_shape as u8,
                "calloutMode": s.magnifier_callout_mode,
                "calloutStyle": s.magnifier_callout_style as u8,
                "scale": s.magnifier_scale,
                "radius": s.magnifier_radius,
                "showBadge": s.magnifier_show_badge,
            }),
            ToolProfileKey::Mosaic => json!({
                "blockSize": s.stroke_width,
                "mosaicType": s.mosaic_type,
                "freehandMode": s.effect_freehand_mode,
                "brushWidth": s.effect_brush_width,
            }),
            ToolProfileKey::Blur => json!({
                "blurRadius": s.stroke_width,
                "freehandMode": s.effect_freehand_mode,
                "brushWidth": s.effect_brush_width,
            }),
            ToolProfileKey::Spotlight => json!({
                "dimAlpha": s.spotlight_dim_alpha,
                "ellipse": s.spotlight_ellipse,
                "cornerRadius": s.corner_radius,
                "borderEnabled": s.border_enabled,
                "borderColor": s.color.to_rgba_hex(),
                "borderWidth": s.stroke_width,
            }),
            ToolProfileKey::Inpaint => json!({
                "strength": s.stroke_width,
                "freehandMode": s.effect_freehand_mode,
                "brushWidth": s.effect_brush_width,
            }),
            ToolProfileKey::Eraser => json!({
                "eraserRadius": s.eraser_radius,
            }),
            ToolProfileKey::Watermark => json!({
                "color": s.color.to_rgba_hex(),
                "opacity": s.watermark_opacity,
                "fontSize": s.stroke_width,
                "angle": s.watermark_angle,
                "spacing": s.watermark_spacing,
                "text": s.watermark_text,
            }),
        }
    }

    /// 从 JSON 对象增量覆盖本槽位（缺省字段保留迁移基线值，绝不重置有效偏好）。
    pub fn apply_json(&mut self, key: ToolProfileKey, val: &Value) {
        let Some(obj) = val.as_object() else {
            return;
        };
        let get_bool = |k: &str| obj.get(k).and_then(Value::as_bool);
        let get_i32 = |k: &str| obj.get(k).and_then(Value::as_i64).map(|v| v as i32);
        let get_u8 = |k: &str| obj.get(k).and_then(Value::as_u64).map(|v| v as u8);
        let get_f32 = |k: &str| obj.get(k).and_then(Value::as_f64).map(|v| v as f32);
        let get_str = |k: &str| obj.get(k).and_then(Value::as_str);

        match key {
            ToolProfileKey::Rectangle | ToolProfileKey::Ellipse => {
                if let Some(v) = get_bool("borderEnabled") {
                    self.border_enabled = v;
                }
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(s) = get_str("borderColor") {
                    self.border_color = MarkupColor::parse_rgba_hex(s, self.border_color, true);
                }
                let bw = get_i32("borderWidth");
                let sw = get_i32("strokeWidth");
                if let Some(v) = bw {
                    self.border_width = v;
                    self.stroke_width = sw.unwrap_or(v);
                } else if let Some(v) = sw {
                    self.stroke_width = v;
                    self.border_width = v;
                }
                if let Some(v) = get_u8("lineStyle") {
                    self.line_style = LineStyle::from_u8(v);
                }
                if let Some(v) = get_bool("fillMode") {
                    self.fill_mode = v;
                }
                if let Some(s) = get_str("fillColor") {
                    self.fill_color = MarkupColor::parse_rgba_hex(s, self.fill_color, false);
                }
                if key == ToolProfileKey::Rectangle
                    && let Some(v) = get_f32("cornerRadius")
                {
                    self.corner_radius = v;
                }
            }
            ToolProfileKey::Line => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("strokeWidth") {
                    self.stroke_width = v;
                }
                if let Some(v) = get_u8("lineStyle") {
                    self.line_style = LineStyle::from_u8(v);
                }
                if let Some(v) = get_bool("smoothCurve") {
                    self.smooth_curve = v;
                }
                if let Some(v) = get_bool("hasCustomCaps") {
                    self.has_custom_caps = v;
                }
                if let Some(v) = get_u8("startCap") {
                    self.start_cap = LineCapStyle::from_u8(v);
                }
                if let Some(v) = get_u8("endCap") {
                    self.end_cap = LineCapStyle::from_u8(v);
                }
            }
            ToolProfileKey::Arrow => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("strokeWidth") {
                    self.stroke_width = v;
                }
                if let Some(v) = get_u8("arrowStyle") {
                    self.arrow_style = ArrowStyle::from_u8(v);
                }
                if let Some(v) = get_bool("curveMode").or_else(|| get_bool("smoothCurve")) {
                    self.smooth_curve = v;
                }
                if let Some(v) = get_u8("lineStyle") {
                    self.line_style = LineStyle::from_u8(v);
                }
                if let Some(v) = get_u8("startCap") {
                    self.start_cap = LineCapStyle::from_u8(v);
                }
                if let Some(v) = get_u8("endCap") {
                    self.end_cap = LineCapStyle::from_u8(v);
                }
                if let Some(v) = get_bool("shadow") {
                    self.arrow_shadow = v;
                }
                if let Some(v) = get_i32("outlineWidth") {
                    self.arrow_outline_width = v;
                }
                if let Some(s) = get_str("outlineColor") {
                    self.arrow_outline_color =
                        MarkupColor::parse_rgba_hex(s, self.arrow_outline_color, true);
                }
            }
            ToolProfileKey::Pen => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("strokeWidth") {
                    self.stroke_width = v;
                }
                if let Some(v) = get_u8("lineStyle") {
                    self.line_style = LineStyle::from_u8(v);
                }
                if let Some(v) = get_bool("smoothCurve") {
                    self.smooth_curve = v;
                }
            }
            ToolProfileKey::Highlight => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("strokeWidth") {
                    self.stroke_width = v;
                }
                if let Some(v) = get_u8("textMarkupMode") {
                    self.text_markup_mode = TextMarkupMode::from_u8(v);
                }
            }
            ToolProfileKey::Text => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("fontSize") {
                    self.stroke_width = v;
                }
                if let Some(s) = get_str("fontFamily") {
                    self.font_family = s.to_string();
                }
                if let Some(v) = get_bool("bold") {
                    self.font_bold = v;
                }
                if let Some(v) = get_bool("italic") {
                    self.font_italic = v;
                }
                if let Some(v) = get_bool("underline") {
                    self.font_underline = v;
                }
                if let Some(v) = get_u8("align") {
                    self.text_align = TextAlign::from_u8(v);
                }
                if let Some(v) = get_bool("outline") {
                    self.text_outline = v;
                }
                if let Some(v) = get_i32("outlineWidth") {
                    self.outline_width = v;
                }
                if let Some(s) = get_str("outlineColor") {
                    self.text_outline_color =
                        MarkupColor::parse_rgba_hex(s, self.text_outline_color, true);
                }
                if let Some(v) = get_bool("boxBorder") {
                    self.text_box_border = v;
                }
                if let Some(s) = get_str("boxBorderColor") {
                    self.text_box_border_color =
                        MarkupColor::parse_rgba_hex(s, self.text_box_border_color, false);
                }
                if let Some(v) = get_f32("boxBorderWidth") {
                    self.text_box_border_width = v;
                }
                if let Some(v) = get_u8("boxBorderStyle") {
                    self.text_box_border_style = LineStyle::from_u8(v);
                }
                if let Some(v) = get_f32("boxCornerRadius") {
                    self.text_box_corner_radius = v;
                }
                if let Some(v) = get_bool("boxFill") {
                    self.text_box_fill = v;
                }
                if let Some(s) = get_str("boxFillColor") {
                    self.text_box_fill_color =
                        MarkupColor::parse_rgba_hex(s, self.text_box_fill_color, false);
                }
                if let Some(v) = get_bool("shadow") {
                    self.text_shadow = v;
                }
                if let Some(v) = get_bool("curvedTextMode").or_else(|| get_bool("curvedMode")) {
                    self.curved_text_mode = v;
                }
                if let Some(v) = get_u8("curvedPathStyle") {
                    self.curved_text_path_style = LineStyle::from_u8(v);
                }
                if let Some(v) = get_bool("curvedShowPath") {
                    self.curved_text_show_path = v;
                }
                if let Some(v) = get_bool("curvedShowEndDots") {
                    self.curved_text_show_end_dots = v;
                }
            }
            ToolProfileKey::TextReplace => {
                if let Some(v) = get_u8("fontClass") {
                    self.replace_font_class = match v {
                        1 => TextReplaceFontClass::Monospace,
                        2 => TextReplaceFontClass::Serif,
                        _ => TextReplaceFontClass::UiSans,
                    };
                }
                if let Some(v) = get_u8("bgMode") {
                    self.replace_bg_mode = match v {
                        1 => TextReplaceBgMode::CleanPlane,
                        2 => TextReplaceBgMode::AiInpaint,
                        _ => TextReplaceBgMode::Auto,
                    };
                }
                if let Some(s) = get_str("customBgColor") {
                    self.replace_custom_bg_color =
                        MarkupColor::parse_rgba_hex(s, self.replace_custom_bg_color, false);
                }
            }
            ToolProfileKey::Number => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("strokeWidth") {
                    self.stroke_width = v;
                }
                if let Some(v) = get_bool("fillMode") {
                    self.fill_mode = v;
                }
                if let Some(v) = get_u8("badgeShape") {
                    self.badge_shape = NumberBadgeShape::from_u8(v);
                }
                if let Some(v) = get_u8("numberFormat") {
                    self.number_format = NumberFormat::from_u8(v);
                }
                if let Some(v) = get_f32("sizeScale") {
                    self.number_size_scale = v;
                }
                if let Some(v) = get_bool("hideLabel") {
                    self.number_hide_label = v;
                }
            }
            ToolProfileKey::Magnifier => {
                if let Some(s) = get_str("borderColor").or_else(|| get_str("color")) {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("borderWidth").or_else(|| get_i32("strokeWidth")) {
                    self.stroke_width = v;
                    self.border_width = v;
                }
                if let Some(v) = get_u8("shape") {
                    self.badge_shape = NumberBadgeShape::from_u8(v);
                }
                if let Some(v) = get_bool("calloutMode") {
                    self.magnifier_callout_mode = v;
                }
                if let Some(v) = get_u8("calloutStyle") {
                    self.magnifier_callout_style = MagnifierCalloutStyle::from_u8(v);
                }
                if let Some(v) = get_f32("scale") {
                    self.magnifier_scale = v;
                }
                if let Some(v) = get_i32("radius") {
                    self.magnifier_radius = v;
                }
                if let Some(v) = get_bool("showBadge") {
                    self.magnifier_show_badge = v;
                }
            }
            ToolProfileKey::Mosaic => {
                if let Some(v) = get_i32("blockSize").or_else(|| get_i32("strokeWidth")) {
                    self.stroke_width = v;
                }
                if let Some(v) = get_i32("mosaicType") {
                    self.mosaic_type = v;
                }
                if let Some(v) = get_bool("freehandMode") {
                    self.effect_freehand_mode = v;
                }
                if let Some(v) = get_i32("brushWidth") {
                    self.effect_brush_width = v;
                }
            }
            ToolProfileKey::Blur => {
                if let Some(v) = get_i32("blurRadius").or_else(|| get_i32("strokeWidth")) {
                    self.stroke_width = v;
                }
                if let Some(v) = get_bool("freehandMode") {
                    self.effect_freehand_mode = v;
                }
                if let Some(v) = get_i32("brushWidth") {
                    self.effect_brush_width = v;
                }
            }
            ToolProfileKey::Spotlight => {
                if let Some(v) = get_f32("dimAlpha") {
                    self.spotlight_dim_alpha = if v > 1.0 { v / 100.0 } else { v };
                }
                if let Some(v) = get_bool("ellipse") {
                    self.spotlight_ellipse = v;
                }
                if let Some(v) = get_f32("cornerRadius") {
                    self.corner_radius = v;
                }
                if let Some(v) = get_bool("borderEnabled") {
                    self.border_enabled = v;
                }
                if let Some(s) = get_str("borderColor").or_else(|| get_str("color")) {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_i32("borderWidth").or_else(|| get_i32("strokeWidth")) {
                    self.stroke_width = v;
                    self.border_width = v;
                }
            }
            ToolProfileKey::Inpaint => {
                if let Some(v) = get_i32("strength").or_else(|| get_i32("strokeWidth")) {
                    self.stroke_width = v;
                }
                if let Some(v) = get_bool("freehandMode") {
                    self.effect_freehand_mode = v;
                }
                if let Some(v) = get_i32("brushWidth") {
                    self.effect_brush_width = v;
                }
            }
            ToolProfileKey::Eraser => {
                if let Some(v) = get_i32("eraserRadius") {
                    self.eraser_radius = v;
                }
            }
            ToolProfileKey::Watermark => {
                if let Some(s) = get_str("color") {
                    self.color = MarkupColor::parse_rgba_hex(s, self.color, false);
                }
                if let Some(v) = get_f32("opacity") {
                    self.watermark_opacity = v;
                }
                if let Some(v) = get_i32("fontSize") {
                    self.stroke_width = v;
                }
                if let Some(v) = get_f32("angle") {
                    self.watermark_angle = v;
                }
                if let Some(v) = get_i32("spacing") {
                    self.watermark_spacing = v;
                }
                if let Some(s) = get_str("text") {
                    self.watermark_text = s.to_string();
                }
            }
        }
        self.sanitize(key);
    }
}

/// 全部 16 种标注工具的物理隔离 Profile 容器（O(1) 定长索引，零哈希分配）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolProfileTable {
    pub rectangle: ToolStyleProfile,
    pub ellipse: ToolStyleProfile,
    pub line: ToolStyleProfile,
    pub arrow: ToolStyleProfile,
    pub pen: ToolStyleProfile,
    pub highlight: ToolStyleProfile,
    pub text: ToolStyleProfile,
    pub text_replace: ToolStyleProfile,
    pub number: ToolStyleProfile,
    pub magnifier: ToolStyleProfile,
    pub mosaic: ToolStyleProfile,
    pub blur: ToolStyleProfile,
    pub spotlight: ToolStyleProfile,
    pub inpaint: ToolStyleProfile,
    pub eraser: ToolStyleProfile,
    pub watermark: ToolStyleProfile,
}

impl Default for ToolProfileTable {
    fn default() -> Self {
        Self {
            rectangle: ToolStyleProfile::default_for(ToolProfileKey::Rectangle),
            ellipse: ToolStyleProfile::default_for(ToolProfileKey::Ellipse),
            line: ToolStyleProfile::default_for(ToolProfileKey::Line),
            arrow: ToolStyleProfile::default_for(ToolProfileKey::Arrow),
            pen: ToolStyleProfile::default_for(ToolProfileKey::Pen),
            highlight: ToolStyleProfile::default_for(ToolProfileKey::Highlight),
            text: ToolStyleProfile::default_for(ToolProfileKey::Text),
            text_replace: ToolStyleProfile::default_for(ToolProfileKey::TextReplace),
            number: ToolStyleProfile::default_for(ToolProfileKey::Number),
            magnifier: ToolStyleProfile::default_for(ToolProfileKey::Magnifier),
            mosaic: ToolStyleProfile::default_for(ToolProfileKey::Mosaic),
            blur: ToolStyleProfile::default_for(ToolProfileKey::Blur),
            spotlight: ToolStyleProfile::default_for(ToolProfileKey::Spotlight),
            inpaint: ToolStyleProfile::default_for(ToolProfileKey::Inpaint),
            eraser: ToolStyleProfile::default_for(ToolProfileKey::Eraser),
            watermark: ToolStyleProfile::default_for(ToolProfileKey::Watermark),
        }
    }
}

impl ToolProfileTable {
    /// 按 `ToolProfileKey` 获取不可变引用。
    #[inline]
    pub const fn get(&self, key: ToolProfileKey) -> &ToolStyleProfile {
        match key {
            ToolProfileKey::Rectangle => &self.rectangle,
            ToolProfileKey::Ellipse => &self.ellipse,
            ToolProfileKey::Line => &self.line,
            ToolProfileKey::Arrow => &self.arrow,
            ToolProfileKey::Pen => &self.pen,
            ToolProfileKey::Highlight => &self.highlight,
            ToolProfileKey::Text => &self.text,
            ToolProfileKey::TextReplace => &self.text_replace,
            ToolProfileKey::Number => &self.number,
            ToolProfileKey::Magnifier => &self.magnifier,
            ToolProfileKey::Mosaic => &self.mosaic,
            ToolProfileKey::Blur => &self.blur,
            ToolProfileKey::Spotlight => &self.spotlight,
            ToolProfileKey::Inpaint => &self.inpaint,
            ToolProfileKey::Eraser => &self.eraser,
            ToolProfileKey::Watermark => &self.watermark,
        }
    }

    /// 按 `ToolProfileKey` 获取可变引用。
    #[inline]
    pub fn get_mut(&mut self, key: ToolProfileKey) -> &mut ToolStyleProfile {
        match key {
            ToolProfileKey::Rectangle => &mut self.rectangle,
            ToolProfileKey::Ellipse => &mut self.ellipse,
            ToolProfileKey::Line => &mut self.line,
            ToolProfileKey::Arrow => &mut self.arrow,
            ToolProfileKey::Pen => &mut self.pen,
            ToolProfileKey::Highlight => &mut self.highlight,
            ToolProfileKey::Text => &mut self.text,
            ToolProfileKey::TextReplace => &mut self.text_replace,
            ToolProfileKey::Number => &mut self.number,
            ToolProfileKey::Magnifier => &mut self.magnifier,
            ToolProfileKey::Mosaic => &mut self.mosaic,
            ToolProfileKey::Blur => &mut self.blur,
            ToolProfileKey::Spotlight => &mut self.spotlight,
            ToolProfileKey::Inpaint => &mut self.inpaint,
            ToolProfileKey::Eraser => &mut self.eraser,
            ToolProfileKey::Watermark => &mut self.watermark,
        }
    }

    /// 按 `MarkupTool` 获取所属 Profile 不可变引用。
    #[inline]
    pub const fn for_tool(&self, tool: MarkupTool) -> &ToolStyleProfile {
        self.get(ToolProfileKey::from_tool(tool))
    }

    /// 按 `MarkupTool` 获取所属 Profile 可变引用。
    #[inline]
    pub fn for_tool_mut(&mut self, tool: MarkupTool) -> &mut ToolStyleProfile {
        self.get_mut(ToolProfileKey::from_tool(tool))
    }

    /// 序列化 16 工具全部槽位为 JSON 对象（挂载在 `/capture/markup/toolProfiles`）。
    pub fn to_json_object(&self) -> Value {
        let mut map = Map::with_capacity(ToolProfileKey::ALL.len());
        for key in ToolProfileKey::ALL {
            map.insert(key.as_str().to_string(), self.get(key).to_json(key));
        }
        Value::Object(map)
    }

    /// 从 `/capture/markup/toolProfiles` JSON 对象覆盖加载全部存在的工具槽位。
    pub fn apply_json_object(&mut self, val: &Value) {
        let Some(obj) = val.as_object() else {
            return;
        };
        for key in ToolProfileKey::ALL {
            if let Some(sub) = obj.get(key.as_str()) {
                self.get_mut(key).apply_json(key, sub);
            }
        }
    }
}

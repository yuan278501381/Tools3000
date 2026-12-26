//! 截图标注跨次持久化偏好中心与 `#551` 独立工具填充风格槽位 (SSOT)。
//!
//! 关键防回退契约：
//! 1. `#551` 独立工具填充槽位：`Rectangle`（含 `RoundedRectangle`）、`Ellipse`、`Number`
//!    虽同属 `MarkupToolFamily::ShapeLine` 工具族，但拥有完全独立的 `ToolFillStyleProfile`：
//!    - `Number` 默认实心 (`fill_mode = true`)；
//!    - `Rectangle` / `Ellipse` 默认空心 (`fill_mode = false`, `shape_border_enabled = true`)；
//!    - 同族内切换工具（如 `Rectangle -> Number -> Ellipse -> Rectangle`）绝不互串污染；
//! 2. 持久化至 `/capture/markup/toolStyles/{rectangle,ellipse,number}`，单次 RFC 7396 `merge_patch`
//!    原子提交，并 100% 向下兼容旧版 `/capture/markup/{fillMode,shapeBorderEnabled,shapeFillColor}`。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;

use crate::constants::{CONFIG_MARKUP_ROOT, DEFAULT_TEXT_LOGICAL_FONT_SIZE};
use crate::types::{
    ArrowStyle, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupTool,
    MarkupToolFamily, NumberBadgeShape, NumberFormat, TextAlign, TextColorTarget, TextMarkupMode,
};

/// 单工具族的颜色与线宽/字号隔离槽。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolFamilyProfile {
    pub color: MarkupColor,
    pub stroke_width: i32,
}

/// `#551` 图形工具独立填充风格槽位（矩形 / 椭圆 / 序号各自独立，绝不跨工具串台）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolFillStyleProfile {
    pub fill_mode: bool,
    pub shape_border_enabled: bool,
    pub shape_fill_color: MarkupColor,
}

impl ToolFillStyleProfile {
    /// 矩形默认槽：空心边框、禁用填充。
    pub const fn default_rectangle() -> Self {
        Self {
            fill_mode: false,
            shape_border_enabled: true,
            shape_fill_color: MarkupColor::DEFAULT_SHAPE_FILL,
        }
    }

    /// 椭圆默认槽：空心边框、禁用填充。
    pub const fn default_ellipse() -> Self {
        Self {
            fill_mode: false,
            shape_border_enabled: true,
            shape_fill_color: MarkupColor::DEFAULT_SHAPE_FILL,
        }
    }

    /// 序号默认槽：实心填充 (`true`)。
    pub const fn default_number() -> Self {
        Self {
            fill_mode: true,
            shape_border_enabled: true,
            shape_fill_color: MarkupColor::DEFAULT_SHAPE_FILL,
        }
    }

    /// 净化槽位不变量：矩形/椭圆禁止同时关闭边框和填充（避免画出全透明不可见图形）。
    pub fn sanitize(&mut self, tool: MarkupTool) {
        if matches!(
            tool,
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse
        ) && !self.shape_border_enabled
            && !self.fill_mode
        {
            self.shape_border_enabled = true;
        }
    }
}

/// 截图标注完整用户偏好快照（运行时状态 + 持久化 SSOT）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkupPreferences {
    pub current_tool: MarkupTool,
    pub current_color: MarkupColor,
    pub current_stroke_width: i32,
    pub current_line_style: LineStyle,
    pub current_fill_mode: bool,
    pub current_element_corner_radius: f32,
    pub current_smooth_curve: bool,
    pub current_outline_width: i32,
    pub current_shape_border_enabled: bool,
    pub current_shape_fill_color: MarkupColor,
    pub current_shape_border_width: i32,
    pub current_shape_border_color: MarkupColor,
    pub current_arrow_shadow: bool,
    pub current_arrow_outline_width: i32,
    pub current_arrow_outline_color: MarkupColor,
    pub current_arrow_style: ArrowStyle,
    pub current_start_cap: LineCapStyle,
    pub current_end_cap: LineCapStyle,
    pub current_line_arrow_enabled: bool,
    pub last_pen_slot_tool: MarkupTool,

    /// 5 大工具族隔离槽。
    pub family_shape_line: ToolFamilyProfile,
    pub family_highlight: ToolFamilyProfile,
    pub family_privacy_brush: ToolFamilyProfile,
    pub family_text: ToolFamilyProfile,
    pub family_magnifier: ToolFamilyProfile,

    /// `#551` 3 个独立工具填充风格槽位（同属 `ShapeLine` 族但彼此完全物理隔离）。
    pub rectangle_fill_style: ToolFillStyleProfile,
    pub ellipse_fill_style: ToolFillStyleProfile,
    pub number_fill_style: ToolFillStyleProfile,

    /// 隐私打码与橡皮擦偏好。
    pub current_mosaic_type: i32,
    pub effect_freehand_mode: bool,
    pub effect_brush_width: i32,
    pub eraser_radius: i32,
    pub current_text_markup_mode: TextMarkupMode,

    /// 序号与聚光灯偏好。
    pub current_number_shape: NumberBadgeShape,
    pub current_number_format: NumberFormat,
    pub current_number_hide_label: bool,
    pub current_number_size_scale: f32,
    pub current_spotlight_dim_alpha: f32,
    pub current_spotlight_ellipse: bool,
    pub current_spotlight_border: bool,

    /// 局部放大镜偏好。
    pub magnifier_callout_mode: bool,
    pub current_magnifier_callout_style: MagnifierCalloutStyle,
    pub current_magnifier_shape: NumberBadgeShape,
    pub magnifier_show_badge: bool,
    pub dynamic_magnifier_scale: f32,
    pub dynamic_magnifier_radius: i32,
    pub current_magnifier_color: MarkupColor,

    /// 文字四通道样式与曲线文字偏好。
    pub current_text_font_family: String,
    pub current_text_bold: bool,
    pub current_text_italic: bool,
    pub current_text_underline: bool,
    pub current_text_align: TextAlign,
    pub current_text_outline: bool,
    pub current_text_outline_color: MarkupColor,
    pub current_text_box_border: bool,
    pub current_text_box_border_color: MarkupColor,
    pub current_text_box_border_width: f32,
    pub current_text_box_border_style: LineStyle,
    pub current_text_box_corner_radius: f32,
    pub current_text_box_fill: bool,
    pub current_text_box_fill_color: MarkupColor,
    pub current_text_shadow: bool,
    pub current_curved_text_mode: bool,
    pub current_curved_text_show_path: bool,
    pub current_curved_text_show_end_dots: bool,
    pub current_curved_text_path_style: LineStyle,
    pub current_text_color_target: TextColorTarget,

    /// 自定义取色槽。
    pub has_custom_color: bool,
    pub custom_color: MarkupColor,
}

impl Default for MarkupPreferences {
    fn default() -> Self {
        Self {
            current_tool: MarkupTool::Rectangle,
            current_color: MarkupColor::RED,
            current_stroke_width: 4,
            current_line_style: LineStyle::Solid,
            current_fill_mode: false,
            current_element_corner_radius: 0.0,
            current_smooth_curve: false,
            current_outline_width: 2,
            current_shape_border_enabled: true,
            current_shape_fill_color: MarkupColor::DEFAULT_SHAPE_FILL,
            current_shape_border_width: 4,
            current_shape_border_color: MarkupColor::AUTO,
            current_arrow_shadow: false,
            current_arrow_outline_width: 0,
            current_arrow_outline_color: MarkupColor::WHITE,
            current_arrow_style: ArrowStyle::Tech,
            current_start_cap: LineCapStyle::None,
            current_end_cap: LineCapStyle::StealthArrow,
            current_line_arrow_enabled: false,
            last_pen_slot_tool: MarkupTool::Pen,

            family_shape_line: ToolFamilyProfile {
                color: MarkupColor::RED,
                stroke_width: 4,
            },
            family_highlight: ToolFamilyProfile {
                color: MarkupColor::DEFAULT_HIGHLIGHT,
                stroke_width: 3,
            },
            family_privacy_brush: ToolFamilyProfile {
                color: MarkupColor::RED,
                stroke_width: 16,
            },
            family_text: ToolFamilyProfile {
                color: MarkupColor::WHITE,
                stroke_width: DEFAULT_TEXT_LOGICAL_FONT_SIZE as i32,
            },
            family_magnifier: ToolFamilyProfile {
                color: MarkupColor::WHITE,
                stroke_width: 3,
            },

            rectangle_fill_style: ToolFillStyleProfile::default_rectangle(),
            ellipse_fill_style: ToolFillStyleProfile::default_ellipse(),
            number_fill_style: ToolFillStyleProfile::default_number(),

            current_mosaic_type: 0,
            effect_freehand_mode: false,
            effect_brush_width: 24,
            eraser_radius: 18,
            current_text_markup_mode: TextMarkupMode::Highlight,

            current_number_shape: NumberBadgeShape::Circle,
            current_number_format: NumberFormat::Arabic,
            current_number_hide_label: false,
            current_number_size_scale: 0.0,
            current_spotlight_dim_alpha: 0.55,
            current_spotlight_ellipse: false,
            current_spotlight_border: false,

            magnifier_callout_mode: true,
            current_magnifier_callout_style: MagnifierCalloutStyle::DashedDirect,
            current_magnifier_shape: NumberBadgeShape::Circle,
            magnifier_show_badge: true,
            dynamic_magnifier_scale: 2.0,
            dynamic_magnifier_radius: 64,
            current_magnifier_color: MarkupColor::WHITE,

            current_text_font_family: String::new(),
            current_text_bold: true,
            current_text_italic: false,
            current_text_underline: false,
            current_text_align: TextAlign::Left,
            current_text_outline: true,
            current_text_outline_color: MarkupColor::rgba(15, 23, 42, 255),
            current_text_box_border: false,
            current_text_box_border_color: MarkupColor::RED,
            current_text_box_border_width: 2.0,
            current_text_box_border_style: LineStyle::Solid,
            current_text_box_corner_radius: 6.0,
            current_text_box_fill: false,
            current_text_box_fill_color: MarkupColor::WHITE,
            current_text_shadow: true,
            current_curved_text_mode: false,
            current_curved_text_show_path: true,
            current_curved_text_show_end_dots: true,
            current_curved_text_path_style: LineStyle::DashDot,
            current_text_color_target: TextColorTarget::Text,

            has_custom_color: false,
            custom_color: MarkupColor::RED,
        }
    }
}

impl MarkupPreferences {
    /// 获取某工具对应的 `#551` 独立填充风格槽位（只读）。
    pub fn fill_style_slot(&self, tool: MarkupTool) -> Option<&ToolFillStyleProfile> {
        match tool {
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle => Some(&self.rectangle_fill_style),
            MarkupTool::Ellipse => Some(&self.ellipse_fill_style),
            MarkupTool::Number => Some(&self.number_fill_style),
            _ => None,
        }
    }

    /// 获取某工具对应的 `#551` 独立填充风格槽位（可变）。
    pub fn fill_style_slot_mut(&mut self, tool: MarkupTool) -> Option<&mut ToolFillStyleProfile> {
        match tool {
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle => {
                Some(&mut self.rectangle_fill_style)
            }
            MarkupTool::Ellipse => Some(&mut self.ellipse_fill_style),
            MarkupTool::Number => Some(&mut self.number_fill_style),
            _ => None,
        }
    }

    /// 将当前工作区的活动参数写回当前工具所属的族槽位和 `#551` 独立填充槽位。
    pub fn commit_active_to_slots(&mut self) {
        match self.current_tool.family() {
            MarkupToolFamily::Highlight => {
                self.family_highlight.color = self.current_color;
                self.family_highlight.stroke_width = self.current_stroke_width.clamp(1, 32);
            }
            MarkupToolFamily::PrivacyBrush => {
                if self.current_tool != MarkupTool::Eraser && !self.effect_freehand_mode {
                    self.family_privacy_brush.stroke_width =
                        self.current_stroke_width.clamp(2, 40);
                }
            }
            MarkupToolFamily::Text => {
                self.family_text.color = self.current_color;
                if (10..=144).contains(&self.current_stroke_width) {
                    self.family_text.stroke_width = self.current_stroke_width;
                }
            }
            MarkupToolFamily::Magnifier => {
                self.family_magnifier.color = self.current_magnifier_color;
                self.family_magnifier.stroke_width = self.current_stroke_width.clamp(1, 12);
            }
            MarkupToolFamily::ShapeLine => {
                self.family_shape_line.color = self.current_color;
                self.family_shape_line.stroke_width = self.current_stroke_width.clamp(1, 32);
            }
        }

        match self.current_tool {
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle => {
                self.rectangle_fill_style.fill_mode = self.current_fill_mode;
                self.rectangle_fill_style.shape_border_enabled = self.current_shape_border_enabled;
                self.rectangle_fill_style.shape_fill_color = self.current_shape_fill_color;
                self.rectangle_fill_style.sanitize(MarkupTool::Rectangle);
            }
            MarkupTool::Ellipse => {
                self.ellipse_fill_style.fill_mode = self.current_fill_mode;
                self.ellipse_fill_style.shape_border_enabled = self.current_shape_border_enabled;
                self.ellipse_fill_style.shape_fill_color = self.current_shape_fill_color;
                self.ellipse_fill_style.sanitize(MarkupTool::Ellipse);
            }
            MarkupTool::Number => {
                self.number_fill_style.fill_mode = self.current_fill_mode;
            }
            _ => {}
        }
    }

    /// 切换活动标注工具：先无损保存旧工具槽位，再独立加载新工具的族槽位与 `#551` 独立填充槽位。
    pub fn select_tool(&mut self, next_tool: MarkupTool) {
        self.commit_active_to_slots();
        self.current_tool = next_tool;
        if matches!(next_tool, MarkupTool::Pen | MarkupTool::Highlight) {
            self.last_pen_slot_tool = next_tool;
        }
        self.load_from_tool_slots(next_tool);
    }

    /// 仅设置当前工具的填充开关（同步更新当前工具独立槽位，绝不波及同族其它图形工具）。
    pub fn set_current_fill_mode(&mut self, fill_mode: bool) {
        self.current_fill_mode = fill_mode;
        if matches!(
            self.current_tool,
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse
        ) && !fill_mode
            && !self.current_shape_border_enabled
        {
            self.current_shape_border_enabled = true;
        }
        self.commit_active_to_slots();
    }

    /// 设置当前几何图形工具的边框开关与填充色（仅影响当前工具独立槽位）。
    pub fn set_current_shape_fill_style(
        &mut self,
        fill_mode: bool,
        border_enabled: bool,
        fill_color: MarkupColor,
    ) {
        self.current_fill_mode = fill_mode;
        self.current_shape_border_enabled = border_enabled;
        self.current_shape_fill_color = fill_color;
        if matches!(
            self.current_tool,
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse
        ) && !self.current_fill_mode
            && !self.current_shape_border_enabled
        {
            self.current_shape_border_enabled = true;
        }
        self.commit_active_to_slots();
    }

    /// 从对应工具的族槽位与 `#551` 独立填充槽位加载活动参数。
    pub fn load_from_tool_slots(&mut self, tool: MarkupTool) {
        match tool.family() {
            MarkupToolFamily::Highlight => {
                self.current_color = self.family_highlight.color;
                self.current_stroke_width = self.family_highlight.stroke_width.clamp(1, 32);
            }
            MarkupToolFamily::PrivacyBrush => {
                self.current_stroke_width = self.family_privacy_brush.stroke_width.clamp(2, 40);
            }
            MarkupToolFamily::Text => {
                self.current_color = self.family_text.color;
                self.current_stroke_width = self.family_text.stroke_width.clamp(10, 144);
            }
            MarkupToolFamily::Magnifier => {
                self.current_color = self.family_magnifier.color;
                self.current_magnifier_color = self.family_magnifier.color;
                self.current_stroke_width = self.family_magnifier.stroke_width.clamp(1, 12);
            }
            MarkupToolFamily::ShapeLine => {
                self.current_color = self.family_shape_line.color;
                self.current_stroke_width = self.family_shape_line.stroke_width.clamp(1, 32);
            }
        }

        if let Some(slot) = self.fill_style_slot(tool).copied() {
            self.current_fill_mode = slot.fill_mode;
            if matches!(
                tool,
                MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse
            ) {
                self.current_shape_border_enabled = slot.shape_border_enabled;
                self.current_shape_fill_color = slot.shape_fill_color;
            }
        }
    }

    /// 原子持久化全部标注用户偏好至 `t3k_config::ConfigStore`（单次 RFC 7396 `merge_patch`）。
    pub fn save_to_config(&self, config: &ConfigStore) -> Result<bool, String> {
        let mut snap = self.clone();
        snap.commit_active_to_slots();
        snap.rectangle_fill_style.sanitize(MarkupTool::Rectangle);
        snap.ellipse_fill_style.sanitize(MarkupTool::Ellipse);

        let pen_slot_str = if snap.last_pen_slot_tool == MarkupTool::Highlight {
            "highlight"
        } else {
            "pen"
        };

        let families_obj = json!({
            "shapeLine": {
                "color": snap.family_shape_line.color.to_rgba_hex(),
                "strokeWidth": snap.family_shape_line.stroke_width.clamp(1, 32),
            },
            "highlight": {
                "color": snap.family_highlight.color.to_rgba_hex(),
                "strokeWidth": snap.family_highlight.stroke_width.clamp(1, 32),
            },
            "privacyBrush": {
                "strokeWidth": snap.family_privacy_brush.stroke_width.clamp(2, 40),
            },
            "text": {
                "color": snap.family_text.color.to_rgba_hex(),
                "fontSize": snap.family_text.stroke_width.clamp(10, 144),
            },
            "magnifier": {
                "color": snap.family_magnifier.color.to_rgba_hex(),
                "strokeWidth": snap.family_magnifier.stroke_width.clamp(1, 12),
            }
        });

        let tool_styles_obj = json!({
            "rectangle": {
                "fillMode": snap.rectangle_fill_style.fill_mode,
                "shapeBorderEnabled": snap.rectangle_fill_style.shape_border_enabled,
                "shapeFillColor": snap.rectangle_fill_style.shape_fill_color.to_rgba_hex(),
            },
            "ellipse": {
                "fillMode": snap.ellipse_fill_style.fill_mode,
                "shapeBorderEnabled": snap.ellipse_fill_style.shape_border_enabled,
                "shapeFillColor": snap.ellipse_fill_style.shape_fill_color.to_rgba_hex(),
            },
            "number": {
                "fillMode": snap.number_fill_style.fill_mode,
            }
        });

        let magnifier_obj = json!({
            "calloutMode": snap.magnifier_callout_mode,
            "calloutStyle": snap.current_magnifier_callout_style as u8,
            "shape": snap.current_magnifier_shape as u8,
            "showBadge": snap.magnifier_show_badge,
            "scale": snap.dynamic_magnifier_scale.clamp(1.5, 6.0),
            "radius": snap.dynamic_magnifier_radius.clamp(28, 240),
            "color": snap.current_magnifier_color.to_rgba_hex(),
        });

        let text_obj = json!({
            "fontFamily": snap.current_text_font_family,
            "bold": snap.current_text_bold,
            "italic": snap.current_text_italic,
            "underline": snap.current_text_underline,
            "align": snap.current_text_align as u8,
            "outline": snap.current_text_outline,
            "outlineColor": snap.current_text_outline_color.to_rgba_hex(),
            "boxBorder": snap.current_text_box_border,
            "boxBorderColor": snap.current_text_box_border_color.to_rgba_hex(),
            "boxBorderWidth": snap.current_text_box_border_width.clamp(1.0, 8.0),
            "boxBorderStyle": snap.current_text_box_border_style as u8,
            "boxCornerRadius": snap.current_text_box_corner_radius.clamp(0.0, 24.0),
            "boxFill": snap.current_text_box_fill,
            "boxFillColor": snap.current_text_box_fill_color.to_rgba_hex(),
            "shadow": snap.current_text_shadow,
            "curvedMode": snap.current_curved_text_mode,
            "curvedShowPath": snap.current_curved_text_show_path,
            "curvedShowEndDots": snap.current_curved_text_show_end_dots,
            "curvedPathStyle": snap.current_curved_text_path_style as u8,
        });

        let mut markup_map = serde_json::Map::new();
        markup_map.insert("color".to_string(), json!(snap.current_color.to_rgba_hex()));
        markup_map.insert("strokeWidth".to_string(), json!(snap.current_stroke_width.clamp(1, 32)));
        markup_map.insert("lineStyle".to_string(), json!(snap.current_line_style as u8));
        markup_map.insert("fillMode".to_string(), json!(snap.current_fill_mode));
        markup_map.insert(
            "cornerRadius".to_string(),
            json!(snap.current_element_corner_radius.clamp(0.0, 60.0)),
        );
        markup_map.insert("smoothCurve".to_string(), json!(snap.current_smooth_curve));
        markup_map.insert("outlineWidth".to_string(), json!(snap.current_outline_width.clamp(0, 12)));
        markup_map.insert(
            "shapeBorderEnabled".to_string(),
            json!(snap.current_shape_border_enabled),
        );
        markup_map.insert(
            "shapeFillColor".to_string(),
            json!(snap.current_shape_fill_color.to_rgba_hex()),
        );
        markup_map.insert(
            "shapeBorderWidth".to_string(),
            json!(snap.current_shape_border_width.clamp(0, 12)),
        );
        markup_map.insert(
            "shapeBorderColor".to_string(),
            json!(snap.current_shape_border_color.to_rgba_hex()),
        );
        markup_map.insert("arrowShadow".to_string(), json!(snap.current_arrow_shadow));
        markup_map.insert(
            "arrowOutlineWidth".to_string(),
            json!(snap.current_arrow_outline_width.clamp(0, 12)),
        );
        markup_map.insert(
            "arrowOutlineColor".to_string(),
            json!(snap.current_arrow_outline_color.to_rgba_hex()),
        );
        markup_map.insert("families".to_string(), families_obj);
        markup_map.insert("toolStyles".to_string(), tool_styles_obj);
        markup_map.insert("arrowStyle".to_string(), json!(snap.current_arrow_style as u8));
        markup_map.insert("startCap".to_string(), json!(snap.current_start_cap as u8));
        markup_map.insert("endCap".to_string(), json!(snap.current_end_cap as u8));
        markup_map.insert(
            "lineArrowEnabled".to_string(),
            json!(snap.current_line_arrow_enabled),
        );
        markup_map.insert("lastPenSlotTool".to_string(), json!(pen_slot_str));
        markup_map.insert("mosaicType".to_string(), json!(snap.current_mosaic_type.clamp(0, 1)));
        markup_map.insert("effectFreehandMode".to_string(), json!(snap.effect_freehand_mode));
        markup_map.insert(
            "effectBrushWidth".to_string(),
            json!(snap.effect_brush_width.clamp(8, 64)),
        );
        markup_map.insert("eraserRadius".to_string(), json!(snap.eraser_radius.clamp(8, 60)));
        markup_map.insert(
            "textMarkupMode".to_string(),
            json!(snap.current_text_markup_mode as u8),
        );
        markup_map.insert("numberShape".to_string(), json!(snap.current_number_shape as u8));
        markup_map.insert("numberFormat".to_string(), json!(snap.current_number_format as u8));
        markup_map.insert(
            "numberHideLabel".to_string(),
            json!(snap.current_number_hide_label),
        );
        markup_map.insert(
            "numberSizeScale".to_string(),
            json!(if snap.current_number_size_scale > 0.0 {
                snap.current_number_size_scale.clamp(0.20, 3.00)
            } else {
                0.0
            }),
        );
        markup_map.insert(
            "spotlightDim".to_string(),
            json!((snap.current_spotlight_dim_alpha * 100.0).round().clamp(15.0, 85.0) as i32),
        );
        markup_map.insert("spotlightEllipse".to_string(), json!(snap.current_spotlight_ellipse));
        markup_map.insert("spotlightBorder".to_string(), json!(snap.current_spotlight_border));
        markup_map.insert("magnifier".to_string(), magnifier_obj);
        markup_map.insert("text".to_string(), text_obj);

        let mut capture_obj = serde_json::Map::new();
        capture_obj.insert("markup".to_string(), Value::Object(markup_map));
        if snap.has_custom_color {
            capture_obj.insert(
                "customColor".to_string(),
                Value::String(snap.custom_color.to_rgba_hex()),
            );
        }

        let patch = json!({ "capture": Value::Object(capture_obj) });
        config.merge_patch(&patch, CONFIG_MARKUP_ROOT)
    }

    /// 从 `t3k_config::ConfigStore` 无损恢复全部截图标注用户偏好（完整兼容旧键与 `#551` 独立槽位）。
    pub fn load_from_config(config: &ConfigStore) -> Self {
        let mut s = Self::default();

        let raw_color: String = config.get_or("/capture/markup/color", String::new());
        s.current_color = MarkupColor::parse_rgba_hex(&raw_color, MarkupColor::RED, false);
        s.current_stroke_width = config.get_or("/capture/markup/strokeWidth", 4i32).clamp(1, 32);
        s.current_line_style =
            LineStyle::from_u8(config.get_or("/capture/markup/lineStyle", 0u8));

        // 向下兼容旧版单一填充配置键
        let legacy_fill = config.get_or("/capture/markup/fillMode", false);
        let legacy_border = config.get_or("/capture/markup/shapeBorderEnabled", true);
        let legacy_fill_color_raw: String =
            config.get_or("/capture/markup/shapeFillColor", String::new());
        let legacy_fill_color = MarkupColor::parse_rgba_hex(
            &legacy_fill_color_raw,
            MarkupColor::DEFAULT_SHAPE_FILL,
            false,
        );

        // #551 独立填充风格槽：rectangle/ellipse 在新键缺省时回退旧键，number 独立默认 true（绝不被旧 fillMode=false 污染）
        s.rectangle_fill_style.fill_mode =
            config.get_or("/capture/markup/toolStyles/rectangle/fillMode", legacy_fill);
        s.rectangle_fill_style.shape_border_enabled = config.get_or(
            "/capture/markup/toolStyles/rectangle/shapeBorderEnabled",
            legacy_border,
        );
        let rect_fill_raw: String = config.get_or(
            "/capture/markup/toolStyles/rectangle/shapeFillColor",
            String::new(),
        );
        s.rectangle_fill_style.shape_fill_color =
            MarkupColor::parse_rgba_hex(&rect_fill_raw, legacy_fill_color, false);
        s.rectangle_fill_style.sanitize(MarkupTool::Rectangle);

        s.ellipse_fill_style.fill_mode =
            config.get_or("/capture/markup/toolStyles/ellipse/fillMode", legacy_fill);
        s.ellipse_fill_style.shape_border_enabled = config.get_or(
            "/capture/markup/toolStyles/ellipse/shapeBorderEnabled",
            legacy_border,
        );
        let ell_fill_raw: String = config.get_or(
            "/capture/markup/toolStyles/ellipse/shapeFillColor",
            String::new(),
        );
        s.ellipse_fill_style.shape_fill_color =
            MarkupColor::parse_rgba_hex(&ell_fill_raw, legacy_fill_color, false);
        s.ellipse_fill_style.sanitize(MarkupTool::Ellipse);

        s.number_fill_style.fill_mode =
            config.get_or("/capture/markup/toolStyles/number/fillMode", true);
        s.number_fill_style.shape_border_enabled = true;
        s.number_fill_style.shape_fill_color = legacy_fill_color;

        s.current_fill_mode = legacy_fill;
        s.current_shape_border_enabled = legacy_border;
        s.current_shape_fill_color = legacy_fill_color;
        if !s.current_shape_border_enabled && !s.current_fill_mode {
            s.current_shape_border_enabled = true;
        }
        s.current_element_corner_radius =
            config.get_or("/capture/markup/cornerRadius", 0.0f32).clamp(0.0, 60.0);
        s.current_smooth_curve = config.get_or("/capture/markup/smoothCurve", false);
        s.current_outline_width = config.get_or("/capture/markup/outlineWidth", 2i32).clamp(0, 12);
        s.current_shape_border_width = config
            .get_or("/capture/markup/shapeBorderWidth", s.current_stroke_width)
            .clamp(0, 12);
        let shape_border_color_raw: String =
            config.get_or("/capture/markup/shapeBorderColor", "auto".to_string());
        s.current_shape_border_color =
            MarkupColor::parse_rgba_hex(&shape_border_color_raw, MarkupColor::AUTO, true);

        s.current_arrow_shadow = config.get_or("/capture/markup/arrowShadow", false);
        s.current_arrow_outline_width =
            config.get_or("/capture/markup/arrowOutlineWidth", 0i32).clamp(0, 12);
        let arrow_outline_raw: String =
            config.get_or("/capture/markup/arrowOutlineColor", String::new());
        s.current_arrow_outline_color =
            MarkupColor::parse_rgba_hex(&arrow_outline_raw, MarkupColor::WHITE, false);

        // 5 大工具族隔离槽
        let fam_shape_color: String =
            config.get_or("/capture/markup/families/shapeLine/color", String::new());
        s.family_shape_line.color =
            MarkupColor::parse_rgba_hex(&fam_shape_color, s.current_color, false);
        s.family_shape_line.stroke_width = config
            .get_or(
                "/capture/markup/families/shapeLine/strokeWidth",
                s.current_stroke_width,
            )
            .clamp(1, 32);

        let fam_hl_color: String =
            config.get_or("/capture/markup/families/highlight/color", String::new());
        s.family_highlight.color =
            MarkupColor::parse_rgba_hex(&fam_hl_color, MarkupColor::DEFAULT_HIGHLIGHT, false);
        s.family_highlight.stroke_width = config
            .get_or("/capture/markup/families/highlight/strokeWidth", 3i32)
            .clamp(1, 32);

        s.family_privacy_brush.stroke_width = config
            .get_or("/capture/markup/families/privacyBrush/strokeWidth", 16i32)
            .clamp(2, 40);

        let legacy_font_size = config
            .get_or(
                "/capture/markup/text/fontSize",
                DEFAULT_TEXT_LOGICAL_FONT_SIZE,
            )
            .round()
            .clamp(10.0, 144.0) as i32;
        let fam_text_color: String =
            config.get_or("/capture/markup/families/text/color", String::new());
        s.family_text.color =
            MarkupColor::parse_rgba_hex(&fam_text_color, MarkupColor::WHITE, false);
        s.family_text.stroke_width = config
            .get_or("/capture/markup/families/text/fontSize", legacy_font_size)
            .clamp(10, 144);

        s.family_magnifier.stroke_width = config
            .get_or("/capture/markup/families/magnifier/strokeWidth", 3i32)
            .clamp(1, 12);

        // 箭头、端点与复合槽
        s.current_arrow_style =
            ArrowStyle::from_u8(config.get_or("/capture/markup/arrowStyle", 2u8));
        s.current_start_cap =
            LineCapStyle::from_u8(config.get_or("/capture/markup/startCap", 0u8));
        s.current_end_cap = LineCapStyle::from_u8(config.get_or("/capture/markup/endCap", 4u8));
        s.current_line_arrow_enabled = config.get_or("/capture/markup/lineArrowEnabled", false);
        let pen_slot: String =
            config.get_or("/capture/markup/lastPenSlotTool", "pen".to_string());
        s.last_pen_slot_tool = if pen_slot == "highlight" {
            MarkupTool::Highlight
        } else {
            MarkupTool::Pen
        };

        // 马赛克、文字批注、序号、聚光灯、放大镜
        s.current_mosaic_type = config.get_or("/capture/markup/mosaicType", 0i32).clamp(0, 1);
        s.effect_freehand_mode = config.get_or("/capture/markup/effectFreehandMode", false);
        s.effect_brush_width = config.get_or("/capture/markup/effectBrushWidth", 24i32).clamp(8, 64);
        s.eraser_radius = config.get_or("/capture/markup/eraserRadius", 18i32).clamp(8, 60);
        s.current_text_markup_mode =
            TextMarkupMode::from_u8(config.get_or("/capture/markup/textMarkupMode", 0u8));
        s.current_number_shape =
            NumberBadgeShape::from_u8(config.get_or("/capture/markup/numberShape", 0u8));
        s.current_number_format =
            NumberFormat::from_u8(config.get_or("/capture/markup/numberFormat", 0u8));
        s.current_number_hide_label = config.get_or("/capture/markup/numberHideLabel", false);
        let saved_scale: f32 = config.get_or("/capture/markup/numberSizeScale", 0.0f32);
        s.current_number_size_scale = if saved_scale > 0.0 {
            saved_scale.clamp(0.20, 3.00)
        } else {
            0.0
        };
        let spot_dim = config.get_or("/capture/markup/spotlightDim", 55i32).clamp(15, 85);
        s.current_spotlight_dim_alpha = spot_dim as f32 / 100.0;
        s.current_spotlight_ellipse = config.get_or("/capture/markup/spotlightEllipse", false);
        s.current_spotlight_border = config.get_or("/capture/markup/spotlightBorder", false);

        s.magnifier_callout_mode = config.get_or("/capture/markup/magnifier/calloutMode", true);
        s.current_magnifier_callout_style = MagnifierCalloutStyle::from_u8(
            config.get_or("/capture/markup/magnifier/calloutStyle", 2u8),
        );
        s.current_magnifier_shape =
            NumberBadgeShape::from_u8(config.get_or("/capture/markup/magnifier/shape", 0u8));
        s.magnifier_show_badge = config.get_or("/capture/markup/magnifier/showBadge", true);
        s.dynamic_magnifier_scale =
            config.get_or("/capture/markup/magnifier/scale", 2.0f32).clamp(1.5, 6.0);
        s.dynamic_magnifier_radius = config
            .get_or("/capture/markup/magnifier/radius", 64i32)
            .clamp(28, 240);
        let mag_color_raw: String =
            config.get_or("/capture/markup/magnifier/color", String::new());
        s.current_magnifier_color =
            MarkupColor::parse_rgba_hex(&mag_color_raw, MarkupColor::WHITE, false);
        s.family_magnifier.color = s.current_magnifier_color;

        // 文字四通道偏好
        s.current_text_font_family = config.get_or("/capture/markup/text/fontFamily", String::new());
        s.current_text_bold = config.get_or("/capture/markup/text/bold", true);
        s.current_text_italic = config.get_or("/capture/markup/text/italic", false);
        s.current_text_underline = config.get_or("/capture/markup/text/underline", false);
        s.current_text_align =
            TextAlign::from_u8(config.get_or("/capture/markup/text/align", 0u8));
        s.current_text_outline = config.get_or("/capture/markup/text/outline", true);
        let text_outline_raw: String =
            config.get_or("/capture/markup/text/outlineColor", String::new());
        s.current_text_outline_color = MarkupColor::parse_rgba_hex(
            &text_outline_raw,
            MarkupColor::rgba(15, 23, 42, 255),
            true,
        );
        s.current_text_box_border = config.get_or("/capture/markup/text/boxBorder", false);
        let box_border_raw: String =
            config.get_or("/capture/markup/text/boxBorderColor", String::new());
        s.current_text_box_border_color =
            MarkupColor::parse_rgba_hex(&box_border_raw, MarkupColor::RED, false);
        s.current_text_box_border_width = config
            .get_or("/capture/markup/text/boxBorderWidth", 2.0f32)
            .clamp(1.0, 8.0);
        s.current_text_box_border_style =
            LineStyle::from_u8(config.get_or("/capture/markup/text/boxBorderStyle", 0u8));
        s.current_text_box_corner_radius = config
            .get_or("/capture/markup/text/boxCornerRadius", 6.0f32)
            .clamp(0.0, 24.0);
        s.current_text_box_fill = config.get_or("/capture/markup/text/boxFill", false);
        let box_fill_raw: String =
            config.get_or("/capture/markup/text/boxFillColor", String::new());
        s.current_text_box_fill_color =
            MarkupColor::parse_rgba_hex(&box_fill_raw, MarkupColor::WHITE, false);
        s.current_text_shadow = config.get_or("/capture/markup/text/shadow", true);
        s.current_curved_text_mode = config.get_or("/capture/markup/text/curvedMode", false);
        s.current_curved_text_show_path = config.get_or("/capture/markup/text/curvedShowPath", true);
        s.current_curved_text_show_end_dots =
            config.get_or("/capture/markup/text/curvedShowEndDots", true);
        s.current_curved_text_path_style =
            LineStyle::from_u8(config.get_or("/capture/markup/text/curvedPathStyle", 3u8));

        let custom_raw: String = config.get_or("/capture/customColor", String::new());
        if !custom_raw.is_empty() {
            let parsed = MarkupColor::parse_rgba_hex(&custom_raw, MarkupColor::AUTO, false);
            if !parsed.is_auto() {
                s.custom_color = parsed;
                s.has_custom_color = true;
            }
        }

        s.load_from_tool_slots(s.current_tool);
        s
    }
}

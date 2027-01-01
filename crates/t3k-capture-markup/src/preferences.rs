//! 截图标注跨次持久化偏好中心与 `schemaVersion: 2` 16 工具全独立持久化 Profile (SSOT)。
//!
//! 关键防回退契约：
//! 1. 16 工具物理隔离 (`toolProfiles.<tool>`)：矩形/椭圆/直线/箭头/画笔/荧光笔/文字/原位改字/
//!    序号/放大镜/马赛克/模糊/聚光灯/智能消除/橡皮擦/水印 100% 各自独立记忆颜色、粗细、线型、
//!    圆角、曲直/平滑开关与自由涂抹宽，绝不跨工具串台（D-04, D-06, D-07, D-22）；
//! 2. 临时检视快照隔离 (`snapshot_for_element_inspection` / `effective_for_ui`)：点击选中历史图元
//!    仅返回临时回显快照供 UI 高亮，绝不污染工具默认 Profile（D-08）；
//! 3. 100% 向下兼容老配置：读取时若无 `toolProfiles`，按旧 `families.*`、`#551` `toolStyles.*`
//!    与顶层扁平键无损回填各工具槽；写入时输出 `schemaVersion: 2` 与 `toolProfiles` 并双写核心兼容键，
//!    保证升级与回退零数据丢失。

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;

use crate::constants::{
    CONFIG_LEGACY_WATERMARK_ENABLED, CONFIG_MARKUP_ROOT, CONFIG_WATERMARK_ENABLED,
    DEFAULT_TEXT_LOGICAL_FONT_SIZE, MAGNIFIER_MAX_RADIUS, MAGNIFIER_MAX_SCALE,
    MAGNIFIER_MIN_RADIUS, MAGNIFIER_MIN_SCALE, MARKUP_PREFS_SCHEMA_VERSION,
};
use crate::tool_profiles::{ToolProfileKey, ToolProfileTable, ToolStyleProfile};
use crate::types::{
    ArrowStyle, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupElement,
    MarkupTool, MarkupToolFamily, NumberBadgeShape, NumberFormat, TextAlign, TextColorTarget,
    TextMarkupMode, TextReplaceBgMode, TextReplaceFontClass,
};

/// 单工具族的颜色与线宽/字号隔离槽（v1 兼容镜像结构）。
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

fn default_schema_version() -> u32 {
    MARKUP_PREFS_SCHEMA_VERSION
}

fn default_white_color() -> MarkupColor {
    MarkupColor::WHITE
}

/// 截图标注完整用户偏好快照（运行时活动工作区字段 + 16 工具独立持久化 SSOT）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkupPreferences {
    /// 持久化数据结构版本号（v2 为 16 工具独立 Profile）。
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,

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

    /// 5 大工具族隔离槽（向下兼容只读/镜像槽位，真相源已升级为 `tool_profiles`）。
    pub family_shape_line: ToolFamilyProfile,
    pub family_highlight: ToolFamilyProfile,
    pub family_privacy_brush: ToolFamilyProfile,
    pub family_text: ToolFamilyProfile,
    pub family_magnifier: ToolFamilyProfile,

    /// `#551` 3 个独立工具填充风格槽位（与 `tool_profiles.{rectangle,ellipse,number}` 实时同步）。
    pub rectangle_fill_style: ToolFillStyleProfile,
    pub ellipse_fill_style: ToolFillStyleProfile,
    pub number_fill_style: ToolFillStyleProfile,

    /// `schemaVersion: 2` 16 工具全独立持久化 Profile 表（唯一权威事实源）。
    #[serde(default)]
    pub tool_profiles: ToolProfileTable,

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

    /// 原位改字工具独立活动字段。
    #[serde(default)]
    pub current_text_replace_font_class: TextReplaceFontClass,
    #[serde(default)]
    pub current_text_replace_bg_mode: TextReplaceBgMode,
    #[serde(default = "default_white_color")]
    pub current_text_replace_custom_bg_color: MarkupColor,

    /// 全局共享自定义取色槽（不自动覆写其他工具当前色）。
    pub has_custom_color: bool,
    pub custom_color: MarkupColor,
}

impl Default for MarkupPreferences {
    fn default() -> Self {
        Self {
            schema_version: MARKUP_PREFS_SCHEMA_VERSION,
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

            tool_profiles: ToolProfileTable::default(),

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

            current_text_replace_font_class: TextReplaceFontClass::UiSans,
            current_text_replace_bg_mode: TextReplaceBgMode::Auto,
            current_text_replace_custom_bg_color: MarkupColor::WHITE,

            has_custom_color: false,
            custom_color: MarkupColor::RED,
        }
    }
}

impl MarkupPreferences {
    /// 获取任意标注工具所属的独立持久化 Profile（只读）。
    #[inline]
    pub const fn profile_for(&self, tool: MarkupTool) -> &ToolStyleProfile {
        self.tool_profiles.for_tool(tool)
    }

    /// 获取任意标注工具所属的独立持久化 Profile（可变）。
    #[inline]
    pub fn profile_for_mut(&mut self, tool: MarkupTool) -> &mut ToolStyleProfile {
        self.tool_profiles.for_tool_mut(tool)
    }

    /// 获取某工具对应的 `#551` 独立填充风格槽位（只读兼容入口）。
    pub fn fill_style_slot(&self, tool: MarkupTool) -> Option<&ToolFillStyleProfile> {
        match tool {
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle => Some(&self.rectangle_fill_style),
            MarkupTool::Ellipse => Some(&self.ellipse_fill_style),
            MarkupTool::Number => Some(&self.number_fill_style),
            _ => None,
        }
    }

    /// 获取某工具对应的 `#551` 独立填充风格槽位（可变兼容入口）。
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

    /// 同步旧版 5 族镜像槽与 `#551` 3 填充镜像槽，确保历史访问路径永不陈旧。
    fn sync_legacy_mirrors_from_profiles(&mut self, active_tool: MarkupTool) {
        self.rectangle_fill_style = ToolFillStyleProfile {
            fill_mode: self.tool_profiles.rectangle.fill_mode,
            shape_border_enabled: self.tool_profiles.rectangle.border_enabled,
            shape_fill_color: self.tool_profiles.rectangle.fill_color,
        };
        self.rectangle_fill_style.sanitize(MarkupTool::Rectangle);

        self.ellipse_fill_style = ToolFillStyleProfile {
            fill_mode: self.tool_profiles.ellipse.fill_mode,
            shape_border_enabled: self.tool_profiles.ellipse.border_enabled,
            shape_fill_color: self.tool_profiles.ellipse.fill_color,
        };
        self.ellipse_fill_style.sanitize(MarkupTool::Ellipse);

        self.number_fill_style = ToolFillStyleProfile {
            fill_mode: self.tool_profiles.number.fill_mode,
            shape_border_enabled: true,
            shape_fill_color: self.tool_profiles.rectangle.fill_color,
        };

        // 5 族兼容镜像以对应代表工具（或当前活动同族工具）同步
        let active_key = ToolProfileKey::from_tool(active_tool);
        if active_tool.family() == MarkupToolFamily::ShapeLine {
            let p = self.tool_profiles.get(active_key);
            self.family_shape_line = ToolFamilyProfile {
                color: p.color,
                stroke_width: p.stroke_width.clamp(1, 32),
            };
        }
        self.family_highlight = ToolFamilyProfile {
            color: self.tool_profiles.highlight.color,
            stroke_width: self.tool_profiles.highlight.stroke_width.clamp(1, 32),
        };
        let priv_profile = match active_key {
            ToolProfileKey::Blur => &self.tool_profiles.blur,
            ToolProfileKey::Inpaint => &self.tool_profiles.inpaint,
            _ => &self.tool_profiles.mosaic,
        };
        self.family_privacy_brush.stroke_width = priv_profile.stroke_width.clamp(2, 40);
        self.family_text = ToolFamilyProfile {
            color: self.tool_profiles.text.color,
            stroke_width: self.tool_profiles.text.stroke_width.clamp(10, 144),
        };
        self.family_magnifier = ToolFamilyProfile {
            color: self.tool_profiles.magnifier.color,
            stroke_width: self.tool_profiles.magnifier.stroke_width.clamp(1, 12),
        };
    }

    /// 将指定工具的独立持久化 Profile 加载到运行时活动字段（仅加载该工具自身属性，零跨工具污染）。
    pub fn apply_tool_profile(&mut self, tool: MarkupTool) {
        let key = ToolProfileKey::from_tool(tool);
        let p = self.tool_profiles.get(key).clone();
        match key {
            ToolProfileKey::Rectangle => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_shape_border_width = p.border_width.clamp(0, 12);
                self.current_shape_border_color = p.border_color;
                self.current_line_style = p.line_style;
                self.current_fill_mode = p.fill_mode;
                self.current_shape_border_enabled = p.border_enabled;
                self.current_shape_fill_color = p.fill_color;
                self.current_element_corner_radius = p.corner_radius.clamp(0.0, 60.0);
            }
            ToolProfileKey::Ellipse => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_shape_border_width = p.border_width.clamp(0, 12);
                self.current_shape_border_color = p.border_color;
                self.current_line_style = p.line_style;
                self.current_fill_mode = p.fill_mode;
                self.current_shape_border_enabled = p.border_enabled;
                self.current_shape_fill_color = p.fill_color;
            }
            ToolProfileKey::Line => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_line_style = p.line_style;
                self.current_smooth_curve = p.smooth_curve;
                self.current_line_arrow_enabled = p.has_custom_caps;
                self.current_start_cap = p.start_cap;
                self.current_end_cap = p.end_cap;
            }
            ToolProfileKey::Arrow => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_arrow_style = p.arrow_style;
                self.current_smooth_curve = p.smooth_curve;
                self.current_line_style = p.line_style;
                self.current_start_cap = p.start_cap;
                self.current_end_cap = p.end_cap;
                self.current_arrow_shadow = p.arrow_shadow;
                self.current_arrow_outline_width = p.arrow_outline_width.clamp(0, 12);
                self.current_arrow_outline_color = p.arrow_outline_color;
            }
            ToolProfileKey::Pen => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_line_style = p.line_style;
                self.current_smooth_curve = p.smooth_curve;
            }
            ToolProfileKey::Highlight => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_text_markup_mode = p.text_markup_mode;
            }
            ToolProfileKey::Text => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(10, 144);
                self.current_text_font_family = p.font_family;
                self.current_text_bold = p.font_bold;
                self.current_text_italic = p.font_italic;
                self.current_text_underline = p.font_underline;
                self.current_text_align = p.text_align;
                self.current_text_outline = p.text_outline;
                self.current_outline_width = p.outline_width.clamp(0, 12);
                self.current_text_outline_color = p.text_outline_color;
                self.current_text_box_border = p.text_box_border;
                self.current_text_box_border_color = p.text_box_border_color;
                self.current_text_box_border_width = p.text_box_border_width.clamp(1.0, 8.0);
                self.current_text_box_border_style = p.text_box_border_style;
                self.current_text_box_corner_radius = p.text_box_corner_radius.clamp(0.0, 24.0);
                self.current_text_box_fill = p.text_box_fill;
                self.current_text_box_fill_color = p.text_box_fill_color;
                self.current_text_shadow = p.text_shadow;
                self.current_curved_text_mode = p.curved_text_mode;
                self.current_curved_text_show_path = p.curved_text_show_path;
                self.current_curved_text_show_end_dots = p.curved_text_show_end_dots;
                self.current_curved_text_path_style = p.curved_text_path_style;
            }
            ToolProfileKey::TextReplace => {
                self.current_text_replace_font_class = p.replace_font_class;
                self.current_text_replace_bg_mode = p.replace_bg_mode;
                self.current_text_replace_custom_bg_color = p.replace_custom_bg_color;
            }
            ToolProfileKey::Number => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_fill_mode = p.fill_mode;
                self.current_number_shape = p.badge_shape;
                self.current_number_format = p.number_format;
                self.current_number_size_scale = p.number_size_scale;
                self.current_number_hide_label = p.number_hide_label;
            }
            ToolProfileKey::Magnifier => {
                self.current_color = p.color;
                self.current_magnifier_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 12);
                self.current_magnifier_shape = p.badge_shape;
                self.magnifier_callout_mode = p.magnifier_callout_mode;
                self.current_magnifier_callout_style = p.magnifier_callout_style;
                self.dynamic_magnifier_scale = p
                    .magnifier_scale
                    .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
                self.dynamic_magnifier_radius = p
                    .magnifier_radius
                    .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                self.magnifier_show_badge = p.magnifier_show_badge;
            }
            ToolProfileKey::Mosaic => {
                // D-22：独立恢复马赛克粒度、子类型、自由涂抹模式与涂抹笔宽，绝不被模糊/消除覆盖
                self.current_stroke_width = p.stroke_width.clamp(2, 40);
                self.current_mosaic_type = p.mosaic_type.clamp(0, 1);
                self.effect_freehand_mode = p.effect_freehand_mode;
                self.effect_brush_width = p.effect_brush_width.clamp(8, 64);
            }
            ToolProfileKey::Blur => {
                self.current_stroke_width = p.stroke_width.clamp(2, 40);
                self.effect_freehand_mode = p.effect_freehand_mode;
                self.effect_brush_width = p.effect_brush_width.clamp(8, 64);
            }
            ToolProfileKey::Inpaint => {
                self.current_stroke_width = p.stroke_width.clamp(2, 32);
                self.effect_freehand_mode = p.effect_freehand_mode;
                self.effect_brush_width = p.effect_brush_width.clamp(8, 64);
            }
            ToolProfileKey::Spotlight => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(1, 32);
                self.current_element_corner_radius = p.corner_radius.clamp(0.0, 60.0);
                self.current_spotlight_dim_alpha = p.spotlight_dim_alpha.clamp(0.15, 0.85);
                self.current_spotlight_ellipse = p.spotlight_ellipse;
                self.current_spotlight_border = p.border_enabled;
            }
            ToolProfileKey::Eraser => {
                self.eraser_radius = p.eraser_radius.clamp(6, 64);
            }
            ToolProfileKey::Watermark => {
                self.current_color = p.color;
                self.current_stroke_width = p.stroke_width.clamp(10, 144);
            }
        }
        self.sync_legacy_mirrors_from_profiles(tool);
    }

    /// 将用户主动编辑后的活动字段精确提交回指定工具的独立 Profile 槽位（仅影响该工具自身）。
    ///
    /// - 矩形/椭圆自动双向同步 `current_stroke_width` 与 `current_shape_border_width`（彻底根治 D-06）；
    /// - 马赛克/模糊/智能消除即使处于自由涂抹态也完整持久化各自力度与笔宽（彻底根治 D-22）；
    /// - 画笔平滑开关与箭头曲直开关彻底隔离（彻底根治 D-07）。
    pub fn commit_user_edit_to_profile(&mut self, tool: MarkupTool) {
        let key = ToolProfileKey::from_tool(tool);
        match key {
            ToolProfileKey::Rectangle | ToolProfileKey::Ellipse => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                if self.current_stroke_width != p.stroke_width {
                    let w = self.current_stroke_width.clamp(1, 32);
                    p.stroke_width = w;
                    p.border_width = w.clamp(0, 12);
                    self.current_stroke_width = p.stroke_width;
                    self.current_shape_border_width = p.border_width;
                } else if self.current_shape_border_width != p.border_width {
                    let bw = self.current_shape_border_width.clamp(0, 12);
                    p.border_width = bw;
                    if bw > 0 {
                        p.stroke_width = bw;
                        self.current_stroke_width = bw;
                    }
                    self.current_shape_border_width = p.border_width;
                }
                p.border_color = self.current_shape_border_color;
                p.line_style = self.current_line_style;
                p.fill_mode = self.current_fill_mode;
                p.border_enabled = self.current_shape_border_enabled;
                p.fill_color = self.current_shape_fill_color;
                if key == ToolProfileKey::Rectangle {
                    p.corner_radius = self.current_element_corner_radius.clamp(0.0, 60.0);
                }
                p.sanitize(key);
                self.current_shape_border_enabled = p.border_enabled;
            }
            ToolProfileKey::Line => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(1, 32);
                p.line_style = self.current_line_style;
                p.smooth_curve = self.current_smooth_curve;
                p.has_custom_caps = self.current_line_arrow_enabled;
                p.start_cap = self.current_start_cap;
                p.end_cap = self.current_end_cap;
                p.sanitize(key);
            }
            ToolProfileKey::Arrow => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(1, 32);
                p.arrow_style = self.current_arrow_style;
                p.smooth_curve = self.current_smooth_curve;
                p.line_style = self.current_line_style;
                p.start_cap = self.current_start_cap;
                p.end_cap = self.current_end_cap;
                p.arrow_shadow = self.current_arrow_shadow;
                p.arrow_outline_width = self.current_arrow_outline_width.clamp(0, 12);
                p.arrow_outline_color = self.current_arrow_outline_color;
                p.sanitize(key);
            }
            ToolProfileKey::Pen => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(1, 32);
                p.line_style = self.current_line_style;
                p.smooth_curve = self.current_smooth_curve;
                p.sanitize(key);
            }
            ToolProfileKey::Highlight => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(1, 32);
                p.text_markup_mode = self.current_text_markup_mode;
                p.sanitize(key);
            }
            ToolProfileKey::Text => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                if (10..=144).contains(&self.current_stroke_width) {
                    p.stroke_width = self.current_stroke_width;
                }
                p.font_family = self.current_text_font_family.clone();
                p.font_bold = self.current_text_bold;
                p.font_italic = self.current_text_italic;
                p.font_underline = self.current_text_underline;
                p.text_align = self.current_text_align;
                p.text_outline = self.current_text_outline;
                p.outline_width = self.current_outline_width.clamp(0, 12);
                p.text_outline_color = self.current_text_outline_color;
                p.text_box_border = self.current_text_box_border;
                p.text_box_border_color = self.current_text_box_border_color;
                p.text_box_border_width = self.current_text_box_border_width.clamp(1.0, 8.0);
                p.text_box_border_style = self.current_text_box_border_style;
                p.text_box_corner_radius = self.current_text_box_corner_radius.clamp(0.0, 24.0);
                p.text_box_fill = self.current_text_box_fill;
                p.text_box_fill_color = self.current_text_box_fill_color;
                p.text_shadow = self.current_text_shadow;
                p.curved_text_mode = self.current_curved_text_mode;
                p.curved_text_show_path = self.current_curved_text_show_path;
                p.curved_text_show_end_dots = self.current_curved_text_show_end_dots;
                p.curved_text_path_style = self.current_curved_text_path_style;
                p.sanitize(key);
            }
            ToolProfileKey::TextReplace => {
                let p = self.tool_profiles.get_mut(key);
                p.replace_font_class = self.current_text_replace_font_class;
                p.replace_bg_mode = self.current_text_replace_bg_mode;
                p.replace_custom_bg_color = self.current_text_replace_custom_bg_color;
                p.sanitize(key);
            }
            ToolProfileKey::Number => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(1, 32);
                p.fill_mode = self.current_fill_mode;
                p.badge_shape = self.current_number_shape;
                p.number_format = self.current_number_format;
                p.number_size_scale = self.current_number_size_scale;
                p.number_hide_label = self.current_number_hide_label;
                p.sanitize(key);
            }
            ToolProfileKey::Magnifier => {
                let p = self.tool_profiles.get_mut(key);
                if self.current_magnifier_color != p.color {
                    p.color = self.current_magnifier_color;
                    self.current_color = p.color;
                } else if self.current_color != p.color {
                    p.color = self.current_color;
                    self.current_magnifier_color = p.color;
                }
                p.stroke_width = self.current_stroke_width.clamp(1, 12);
                p.border_width = p.stroke_width;
                p.badge_shape = self.current_magnifier_shape;
                p.magnifier_callout_mode = self.magnifier_callout_mode;
                p.magnifier_callout_style = self.current_magnifier_callout_style;
                p.magnifier_scale = self
                    .dynamic_magnifier_scale
                    .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
                p.magnifier_radius = self
                    .dynamic_magnifier_radius
                    .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                p.magnifier_show_badge = self.magnifier_show_badge;
                p.sanitize(key);
            }
            ToolProfileKey::Mosaic => {
                let p = self.tool_profiles.get_mut(key);
                p.stroke_width = self.current_stroke_width.clamp(2, 40);
                p.mosaic_type = self.current_mosaic_type.clamp(0, 1);
                p.effect_freehand_mode = self.effect_freehand_mode;
                p.effect_brush_width = self.effect_brush_width.clamp(8, 64);
                p.sanitize(key);
            }
            ToolProfileKey::Blur => {
                let p = self.tool_profiles.get_mut(key);
                p.stroke_width = self.current_stroke_width.clamp(2, 40);
                p.effect_freehand_mode = self.effect_freehand_mode;
                p.effect_brush_width = self.effect_brush_width.clamp(8, 64);
                p.sanitize(key);
            }
            ToolProfileKey::Inpaint => {
                let p = self.tool_profiles.get_mut(key);
                p.stroke_width = self.current_stroke_width.clamp(2, 32);
                p.effect_freehand_mode = self.effect_freehand_mode;
                p.effect_brush_width = self.effect_brush_width.clamp(8, 64);
                p.sanitize(key);
            }
            ToolProfileKey::Spotlight => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(1, 32);
                p.border_width = p.stroke_width.clamp(1, 12);
                p.corner_radius = self.current_element_corner_radius.clamp(0.0, 60.0);
                p.spotlight_dim_alpha = self.current_spotlight_dim_alpha.clamp(0.15, 0.85);
                p.spotlight_ellipse = self.current_spotlight_ellipse;
                p.border_enabled = self.current_spotlight_border;
                p.sanitize(key);
            }
            ToolProfileKey::Eraser => {
                let p = self.tool_profiles.get_mut(key);
                p.eraser_radius = self.eraser_radius.clamp(6, 64);
                p.sanitize(key);
            }
            ToolProfileKey::Watermark => {
                let p = self.tool_profiles.get_mut(key);
                p.color = self.current_color;
                p.stroke_width = self.current_stroke_width.clamp(10, 144);
                p.sanitize(key);
            }
        }
        self.sync_legacy_mirrors_from_profiles(tool);
    }

    /// 构造不污染工具默认槽的临时图元检视回显快照（彻底根治 D-08 选中旧图元静默篡改默认值）。
    ///
    /// 返回的快照副本仅用于二级属性栏与弹窗展示当前选中图元的实际属性，
    /// 宿主 `self` 的任何 `tool_profiles` 与默认槽位 100% 保持洁净不变。
    pub fn snapshot_for_element_inspection(&self, elem: &MarkupElement) -> MarkupPreferences {
        let mut view = self.clone();
        if !matches!(elem.tool, MarkupTool::Eraser | MarkupTool::Watermark) {
            view.current_tool = elem.tool;
            view.apply_tool_profile(elem.tool);
        }
        view.current_color = elem.color;
        match elem.tool {
            MarkupTool::Text | MarkupTool::CurvedText => {
                view.current_stroke_width = elem.font_size.round().clamp(10.0, 144.0) as i32;
                view.current_text_font_family = elem.font_family.clone();
                view.current_text_bold = elem.font_bold;
                view.current_text_italic = elem.font_italic;
                view.current_text_underline = elem.font_underline;
                view.current_text_align = elem.text_align;
                view.current_text_outline = elem.text_outline;
                view.current_text_outline_color = elem.text_outline_color;
                view.current_outline_width =
                    elem.outline_thickness.round().clamp(0.0, 12.0) as i32;
                view.current_text_box_border = elem.text_box_border;
                view.current_text_box_border_color = elem.text_box_border_color;
                view.current_text_box_border_width = elem.text_box_border_width;
                view.current_text_box_border_style = elem.text_box_border_style;
                view.current_text_box_corner_radius = elem.text_box_corner_radius;
                view.current_text_box_fill = elem.text_box_fill;
                view.current_text_box_fill_color = elem.text_box_fill_color;
                view.current_text_shadow = elem.text_shadow;
                view.current_curved_text_mode = elem.is_curved_text;
                view.current_curved_text_show_path = elem.curved_text_show_path;
                view.current_curved_text_show_end_dots = elem.curved_text_show_end_dots;
                view.current_curved_text_path_style = elem.curved_text_path_style;
            }
            MarkupTool::TextReplace => {
                view.current_text_replace_font_class = elem.replace_font_class;
                view.current_text_replace_bg_mode = elem.replace_bg_mode;
            }
            MarkupTool::Blur => {
                view.current_stroke_width = elem.blur_radius.round().clamp(2.0, 40.0) as i32;
                view.effect_freehand_mode = elem.effect_freehand_mode;
                view.effect_brush_width = elem.effect_brush_width.clamp(8, 64);
            }
            MarkupTool::Mosaic => {
                view.current_stroke_width = (elem.mosaic_block_size / 2).clamp(2, 40);
                view.effect_freehand_mode = elem.effect_freehand_mode;
                view.effect_brush_width = elem.effect_brush_width.clamp(8, 64);
            }
            MarkupTool::Inpaint => {
                view.current_stroke_width = elem.inpaint_strength.clamp(2, 32);
                view.effect_freehand_mode = elem.effect_freehand_mode;
                view.effect_brush_width = elem.effect_brush_width.clamp(8, 64);
            }
            MarkupTool::Spotlight => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
                view.current_spotlight_dim_alpha = elem.spotlight_dim_alpha.clamp(0.15, 0.85);
                view.current_spotlight_ellipse = elem.spotlight_ellipse;
                view.current_spotlight_border = elem.spotlight_border;
                view.current_element_corner_radius = elem.corner_radius.clamp(0.0, 60.0);
            }
            MarkupTool::Magnifier => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 12.0) as i32;
                view.dynamic_magnifier_scale = elem
                    .magnifier_scale
                    .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
                view.dynamic_magnifier_radius = elem
                    .magnifier_radius
                    .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                view.magnifier_callout_mode = elem.magnifier_callout_mode;
                view.current_magnifier_callout_style = elem.magnifier_callout_style;
                view.magnifier_show_badge = elem.magnifier_show_badge;
                view.current_magnifier_shape = elem.number_shape;
                view.current_magnifier_color = elem.color;
            }
            MarkupTool::Number => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
                view.current_number_size_scale = elem.number_size_scale;
                view.current_number_shape = elem.number_shape;
                view.current_number_format = elem.number_format;
                view.current_number_hide_label = elem.hide_number_label;
                view.current_fill_mode = elem.fill;
            }
            MarkupTool::Arrow | MarkupTool::CurvedArrow => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
                view.current_arrow_style = elem.arrow_style;
                view.current_arrow_shadow = elem.arrow_shadow;
                view.current_arrow_outline_width =
                    elem.arrow_outline_width.round().clamp(0.0, 12.0) as i32;
                view.current_arrow_outline_color = elem.arrow_outline_color;
                view.current_start_cap = elem.start_cap;
                view.current_end_cap = elem.end_cap;
                view.current_line_style = elem.line_style;
                view.current_smooth_curve = elem.smooth_curve;
            }
            MarkupTool::Line | MarkupTool::DashedLine => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
                view.current_line_style = elem.line_style;
                view.current_smooth_curve = elem.smooth_curve;
                view.current_line_arrow_enabled = elem.has_custom_caps;
                view.current_start_cap = elem.start_cap;
                view.current_end_cap = elem.end_cap;
            }
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse => {
                let bw = if elem.shape_border_width > 0.0 {
                    elem.shape_border_width.round().clamp(1.0, 12.0) as i32
                } else {
                    elem.thickness.round().clamp(1.0, 12.0) as i32
                };
                view.current_stroke_width = bw;
                view.current_shape_border_width = bw;
                view.current_shape_border_color = elem.shape_border_color;
                view.current_line_style = elem.line_style;
                view.current_fill_mode = elem.fill;
                view.current_shape_border_enabled = elem.shape_border_enabled;
                view.current_shape_fill_color = elem.shape_fill_color;
                if matches!(elem.tool, MarkupTool::Rectangle | MarkupTool::RoundedRectangle) {
                    view.current_element_corner_radius = elem.corner_radius.clamp(0.0, 60.0);
                }
            }
            MarkupTool::Pen => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
                view.current_line_style = elem.line_style;
                view.current_smooth_curve = elem.smooth_curve;
            }
            MarkupTool::Highlight => {
                view.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
                view.current_text_markup_mode = elem.text_markup_mode;
            }
            MarkupTool::Eraser | MarkupTool::Watermark => {}
        }
        view
    }

    /// 获取供 UI 二级栏渲染使用的零污染偏好视图：
    /// 有选中图元时返回只读检视快照（不篡改默认槽），无选中图元时零拷贝借用 `self`。
    #[inline]
    pub fn effective_for_ui<'a>(
        &'a self,
        selected: Option<&MarkupElement>,
    ) -> Cow<'a, MarkupPreferences> {
        match selected {
            Some(elem) => Cow::Owned(self.snapshot_for_element_inspection(elem)),
            None => Cow::Borrowed(self),
        }
    }

    /// 统一设置当前活动工具的粗细/字号/力度并立即提交至所属独立槽位（自动同步矩形/椭圆 `shape_border_width`，根治 D-06）。
    pub fn set_current_stroke_width(&mut self, width: i32) {
        let key = ToolProfileKey::from_tool(self.current_tool);
        match key {
            ToolProfileKey::Rectangle | ToolProfileKey::Ellipse => {
                let clamped = width.clamp(1, 12);
                self.current_stroke_width = clamped;
                self.current_shape_border_width = clamped;
            }
            ToolProfileKey::Text | ToolProfileKey::Watermark => {
                self.current_stroke_width = width.clamp(10, 144);
            }
            ToolProfileKey::Magnifier => {
                self.current_stroke_width = width.clamp(1, 12);
            }
            ToolProfileKey::Mosaic | ToolProfileKey::Blur => {
                self.current_stroke_width = width.clamp(2, 40);
            }
            ToolProfileKey::Inpaint => {
                self.current_stroke_width = width.clamp(2, 32);
            }
            ToolProfileKey::Eraser => {
                self.eraser_radius = width.clamp(6, 64);
            }
            _ => {
                self.current_stroke_width = width.clamp(1, 32);
            }
        }
        self.commit_user_edit_to_profile(self.current_tool);
    }

    /// 将当前工作区的活动参数写回当前工具所属的独立 Profile 与兼容镜像槽位（向后兼容入口）。
    pub fn commit_active_to_slots(&mut self) {
        self.commit_user_edit_to_profile(self.current_tool);
    }

    /// 切换活动标注工具：先无损保存旧工具独立 Profile，再加载新工具独立 Profile。
    pub fn select_tool(&mut self, next_tool: MarkupTool) {
        self.commit_user_edit_to_profile(self.current_tool);
        self.current_tool = next_tool;
        if matches!(next_tool, MarkupTool::Pen | MarkupTool::Highlight) {
            self.last_pen_slot_tool = next_tool;
        }
        self.apply_tool_profile(next_tool);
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
        self.commit_user_edit_to_profile(self.current_tool);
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
        self.commit_user_edit_to_profile(self.current_tool);
    }

    /// 从对应工具的独立 Profile 加载活动参数（向后兼容入口）。
    pub fn load_from_tool_slots(&mut self, tool: MarkupTool) {
        self.apply_tool_profile(tool);
    }

    /// 原子持久化全部标注用户偏好至 `t3k_config::ConfigStore`（`schemaVersion: 2` + `toolProfiles` + 向下兼容双写）。
    pub fn save_to_config(&self, config: &ConfigStore) -> Result<bool, String> {
        let mut snap = self.clone();
        snap.schema_version = MARKUP_PREFS_SCHEMA_VERSION;
        snap.commit_user_edit_to_profile(snap.current_tool);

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
                "color": snap.tool_profiles.highlight.color.to_rgba_hex(),
                "strokeWidth": snap.tool_profiles.highlight.stroke_width.clamp(1, 32),
            },
            "privacyBrush": {
                "strokeWidth": snap.family_privacy_brush.stroke_width.clamp(2, 40),
            },
            "text": {
                "color": snap.tool_profiles.text.color.to_rgba_hex(),
                "fontSize": snap.tool_profiles.text.stroke_width.clamp(10, 144),
            },
            "magnifier": {
                "color": snap.tool_profiles.magnifier.color.to_rgba_hex(),
                "strokeWidth": snap.tool_profiles.magnifier.stroke_width.clamp(1, 12),
            }
        });

        let tool_styles_obj = json!({
            "rectangle": {
                "fillMode": snap.tool_profiles.rectangle.fill_mode,
                "shapeBorderEnabled": snap.tool_profiles.rectangle.border_enabled,
                "shapeFillColor": snap.tool_profiles.rectangle.fill_color.to_rgba_hex(),
            },
            "ellipse": {
                "fillMode": snap.tool_profiles.ellipse.fill_mode,
                "shapeBorderEnabled": snap.tool_profiles.ellipse.border_enabled,
                "shapeFillColor": snap.tool_profiles.ellipse.fill_color.to_rgba_hex(),
            },
            "number": {
                "fillMode": snap.tool_profiles.number.fill_mode,
            }
        });

        let mag = &snap.tool_profiles.magnifier;
        let magnifier_obj = json!({
            "calloutMode": mag.magnifier_callout_mode,
            "calloutStyle": mag.magnifier_callout_style as u8,
            "shape": mag.badge_shape as u8,
            "showBadge": mag.magnifier_show_badge,
            "scale": mag.magnifier_scale.clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE),
            "radius": mag.magnifier_radius.clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS),
            "color": mag.color.to_rgba_hex(),
        });

        let txt = &snap.tool_profiles.text;
        let text_obj = json!({
            "fontFamily": txt.font_family,
            "bold": txt.font_bold,
            "italic": txt.font_italic,
            "underline": txt.font_underline,
            "align": txt.text_align as u8,
            "outline": txt.text_outline,
            "outlineColor": txt.text_outline_color.to_rgba_hex(),
            "boxBorder": txt.text_box_border,
            "boxBorderColor": txt.text_box_border_color.to_rgba_hex(),
            "boxBorderWidth": txt.text_box_border_width.clamp(1.0, 8.0),
            "boxBorderStyle": txt.text_box_border_style as u8,
            "boxCornerRadius": txt.text_box_corner_radius.clamp(0.0, 24.0),
            "boxFill": txt.text_box_fill,
            "boxFillColor": txt.text_box_fill_color.to_rgba_hex(),
            "shadow": txt.text_shadow,
            "curvedMode": txt.curved_text_mode,
            "curvedShowPath": txt.curved_text_show_path,
            "curvedShowEndDots": txt.curved_text_show_end_dots,
            "curvedPathStyle": txt.curved_text_path_style as u8,
        });

        let rect_p = &snap.tool_profiles.rectangle;
        let arrow_p = &snap.tool_profiles.arrow;
        let line_p = &snap.tool_profiles.line;
        let num_p = &snap.tool_profiles.number;
        let spot_p = &snap.tool_profiles.spotlight;
        let mos_p = &snap.tool_profiles.mosaic;

        let mut markup_map = serde_json::Map::new();
        markup_map.insert(
            "schemaVersion".to_string(),
            json!(MARKUP_PREFS_SCHEMA_VERSION),
        );
        markup_map.insert(
            "toolProfiles".to_string(),
            snap.tool_profiles.to_json_object(),
        );
        // 兼容双写旧版核心字段，确保回退旧版本不丢配置
        markup_map.insert("color".to_string(), json!(snap.current_color.to_rgba_hex()));
        markup_map.insert(
            "strokeWidth".to_string(),
            json!(snap.current_stroke_width.clamp(1, 32)),
        );
        markup_map.insert("lineStyle".to_string(), json!(snap.current_line_style as u8));
        markup_map.insert("fillMode".to_string(), json!(rect_p.fill_mode));
        markup_map.insert(
            "cornerRadius".to_string(),
            json!(rect_p.corner_radius.clamp(0.0, 60.0)),
        );
        markup_map.insert("smoothCurve".to_string(), json!(snap.tool_profiles.pen.smooth_curve));
        markup_map.insert(
            "outlineWidth".to_string(),
            json!(txt.outline_width.clamp(0, 12)),
        );
        markup_map.insert(
            "shapeBorderEnabled".to_string(),
            json!(rect_p.border_enabled),
        );
        markup_map.insert(
            "shapeFillColor".to_string(),
            json!(rect_p.fill_color.to_rgba_hex()),
        );
        markup_map.insert(
            "shapeBorderWidth".to_string(),
            json!(rect_p.border_width.clamp(0, 12)),
        );
        markup_map.insert(
            "shapeBorderColor".to_string(),
            json!(rect_p.border_color.to_rgba_hex()),
        );
        markup_map.insert("arrowShadow".to_string(), json!(arrow_p.arrow_shadow));
        markup_map.insert(
            "arrowOutlineWidth".to_string(),
            json!(arrow_p.arrow_outline_width.clamp(0, 12)),
        );
        markup_map.insert(
            "arrowOutlineColor".to_string(),
            json!(arrow_p.arrow_outline_color.to_rgba_hex()),
        );
        markup_map.insert("families".to_string(), families_obj);
        markup_map.insert("toolStyles".to_string(), tool_styles_obj);
        markup_map.insert("arrowStyle".to_string(), json!(arrow_p.arrow_style as u8));
        markup_map.insert("startCap".to_string(), json!(arrow_p.start_cap as u8));
        markup_map.insert("endCap".to_string(), json!(arrow_p.end_cap as u8));
        markup_map.insert(
            "lineArrowEnabled".to_string(),
            json!(line_p.has_custom_caps),
        );
        markup_map.insert("lastPenSlotTool".to_string(), json!(pen_slot_str));
        markup_map.insert("mosaicType".to_string(), json!(mos_p.mosaic_type.clamp(0, 1)));
        markup_map.insert(
            "effectFreehandMode".to_string(),
            json!(mos_p.effect_freehand_mode),
        );
        markup_map.insert(
            "effectBrushWidth".to_string(),
            json!(mos_p.effect_brush_width.clamp(8, 64)),
        );
        markup_map.insert(
            "eraserRadius".to_string(),
            json!(snap.tool_profiles.eraser.eraser_radius.clamp(6, 64)),
        );
        markup_map.insert(
            "textMarkupMode".to_string(),
            json!(snap.tool_profiles.highlight.text_markup_mode as u8),
        );
        markup_map.insert("numberShape".to_string(), json!(num_p.badge_shape as u8));
        markup_map.insert("numberFormat".to_string(), json!(num_p.number_format as u8));
        markup_map.insert(
            "numberHideLabel".to_string(),
            json!(num_p.number_hide_label),
        );
        markup_map.insert(
            "numberSizeScale".to_string(),
            json!(if num_p.number_size_scale > 0.0 {
                num_p.number_size_scale.clamp(0.20, 3.00)
            } else {
                0.0
            }),
        );
        markup_map.insert(
            "spotlightDim".to_string(),
            json!((spot_p.spotlight_dim_alpha * 100.0).round().clamp(15.0, 85.0) as i32),
        );
        markup_map.insert("spotlightEllipse".to_string(), json!(spot_p.spotlight_ellipse));
        markup_map.insert("spotlightBorder".to_string(), json!(spot_p.border_enabled));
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

    /// 从 `t3k_config::ConfigStore` 无损恢复全部截图标注用户偏好：
    /// - 优先从旧版 `families.*` + `#551` `toolStyles.*` + 扁平键构建无损迁移基线；
    /// - 若存在 `schemaVersion: 2` 的 `/capture/markup/toolProfiles`，按工具逐槽覆盖加载。
    pub fn load_from_config(config: &ConfigStore) -> Self {
        let mut s = Self::default();

        // ── 阶段 1：读取旧版扁平键、5 族槽位与 #551 填充槽位作为无损迁移基线 ──
        let raw_color: String = config.get_or("/capture/markup/color", String::new());
        let flat_color = MarkupColor::parse_rgba_hex(&raw_color, MarkupColor::RED, false);
        let flat_stroke = config.get_or("/capture/markup/strokeWidth", 4i32).clamp(1, 32);
        let flat_line_style = LineStyle::from_u8(config.get_or("/capture/markup/lineStyle", 0u8));

        let legacy_fill = config.get_or("/capture/markup/fillMode", false);
        let legacy_border = config.get_or("/capture/markup/shapeBorderEnabled", true);
        let legacy_fill_color_raw: String =
            config.get_or("/capture/markup/shapeFillColor", String::new());
        let legacy_fill_color = MarkupColor::parse_rgba_hex(
            &legacy_fill_color_raw,
            MarkupColor::DEFAULT_SHAPE_FILL,
            false,
        );

        let mut rect_fill = ToolFillStyleProfile {
            fill_mode: config.get_or("/capture/markup/toolStyles/rectangle/fillMode", legacy_fill),
            shape_border_enabled: config.get_or(
                "/capture/markup/toolStyles/rectangle/shapeBorderEnabled",
                legacy_border,
            ),
            shape_fill_color: MarkupColor::parse_rgba_hex(
                &config.get_or(
                    "/capture/markup/toolStyles/rectangle/shapeFillColor",
                    String::new(),
                ),
                legacy_fill_color,
                false,
            ),
        };
        rect_fill.sanitize(MarkupTool::Rectangle);

        let mut ell_fill = ToolFillStyleProfile {
            fill_mode: config.get_or("/capture/markup/toolStyles/ellipse/fillMode", legacy_fill),
            shape_border_enabled: config.get_or(
                "/capture/markup/toolStyles/ellipse/shapeBorderEnabled",
                legacy_border,
            ),
            shape_fill_color: MarkupColor::parse_rgba_hex(
                &config.get_or(
                    "/capture/markup/toolStyles/ellipse/shapeFillColor",
                    String::new(),
                ),
                legacy_fill_color,
                false,
            ),
        };
        ell_fill.sanitize(MarkupTool::Ellipse);

        // #551 守卫：Number 默认实心 (true)，绝不被旧版全局 fillMode=false 污染
        let num_fill_mode = config.get_or("/capture/markup/toolStyles/number/fillMode", true);

        let flat_corner = config
            .get_or("/capture/markup/cornerRadius", 0.0f32)
            .clamp(0.0, 60.0);
        let flat_smooth = config.get_or("/capture/markup/smoothCurve", false);
        let flat_outline_w = config.get_or("/capture/markup/outlineWidth", 2i32).clamp(0, 12);

        let fam_shape_color = MarkupColor::parse_rgba_hex(
            &config.get_or("/capture/markup/families/shapeLine/color", String::new()),
            flat_color,
            false,
        );
        let fam_shape_w = config
            .get_or("/capture/markup/families/shapeLine/strokeWidth", flat_stroke)
            .clamp(1, 32);

        let shape_border_w = config
            .get_or("/capture/markup/shapeBorderWidth", fam_shape_w)
            .clamp(0, 12);
        let shape_border_color = MarkupColor::parse_rgba_hex(
            &config.get_or("/capture/markup/shapeBorderColor", "auto".to_string()),
            MarkupColor::AUTO,
            true,
        );

        let arrow_shadow = config.get_or("/capture/markup/arrowShadow", false);
        let arrow_outline_w = config
            .get_or("/capture/markup/arrowOutlineWidth", 0i32)
            .clamp(0, 12);
        let arrow_outline_color = MarkupColor::parse_rgba_hex(
            &config.get_or("/capture/markup/arrowOutlineColor", String::new()),
            MarkupColor::WHITE,
            false,
        );
        let arrow_style = ArrowStyle::from_u8(config.get_or("/capture/markup/arrowStyle", 2u8));
        let start_cap = LineCapStyle::from_u8(config.get_or("/capture/markup/startCap", 0u8));
        let end_cap = LineCapStyle::from_u8(config.get_or("/capture/markup/endCap", 4u8));
        let line_arrow_enabled = config.get_or("/capture/markup/lineArrowEnabled", false);

        let fam_hl_color = MarkupColor::parse_rgba_hex(
            &config.get_or("/capture/markup/families/highlight/color", String::new()),
            MarkupColor::DEFAULT_HIGHLIGHT,
            false,
        );
        let fam_hl_w = config
            .get_or("/capture/markup/families/highlight/strokeWidth", 3i32)
            .clamp(1, 32);
        let text_markup_mode =
            TextMarkupMode::from_u8(config.get_or("/capture/markup/textMarkupMode", 0u8));

        let fam_priv_w = config
            .get_or("/capture/markup/families/privacyBrush/strokeWidth", 16i32)
            .clamp(2, 40);
        let mosaic_type = config.get_or("/capture/markup/mosaicType", 0i32).clamp(0, 1);
        let effect_freehand = config.get_or("/capture/markup/effectFreehandMode", false);
        let effect_brush_w = config
            .get_or("/capture/markup/effectBrushWidth", 24i32)
            .clamp(8, 64);
        let eraser_radius = config
            .get_or("/capture/markup/eraserRadius", 18i32)
            .clamp(6, 64);

        let legacy_font_size = config
            .get_or(
                "/capture/markup/text/fontSize",
                DEFAULT_TEXT_LOGICAL_FONT_SIZE,
            )
            .round()
            .clamp(10.0, 144.0) as i32;
        let fam_text_color = MarkupColor::parse_rgba_hex(
            &config.get_or("/capture/markup/families/text/color", String::new()),
            MarkupColor::WHITE,
            false,
        );
        let fam_text_size = config
            .get_or("/capture/markup/families/text/fontSize", legacy_font_size)
            .clamp(10, 144);

        let mag_w = config
            .get_or("/capture/markup/families/magnifier/strokeWidth", 3i32)
            .clamp(1, 12);
        let mag_color = MarkupColor::parse_rgba_hex(
            &config.get_or("/capture/markup/magnifier/color", String::new()),
            MarkupColor::parse_rgba_hex(
                &config.get_or("/capture/markup/families/magnifier/color", String::new()),
                MarkupColor::WHITE,
                false,
            ),
            false,
        );
        let mag_callout = config.get_or("/capture/markup/magnifier/calloutMode", true);
        let mag_callout_style = MagnifierCalloutStyle::from_u8(
            config.get_or("/capture/markup/magnifier/calloutStyle", 2u8),
        );
        let mag_shape =
            NumberBadgeShape::from_u8(config.get_or("/capture/markup/magnifier/shape", 0u8));
        let mag_show_badge = config.get_or("/capture/markup/magnifier/showBadge", true);
        let mag_scale = config
            .get_or("/capture/markup/magnifier/scale", 2.0f32)
            .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
        let mag_radius = config
            .get_or("/capture/markup/magnifier/radius", 64i32)
            .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);

        let num_shape = NumberBadgeShape::from_u8(config.get_or("/capture/markup/numberShape", 0u8));
        let num_format = NumberFormat::from_u8(config.get_or("/capture/markup/numberFormat", 0u8));
        let num_hide_label = config.get_or("/capture/markup/numberHideLabel", false);
        let saved_num_scale: f32 = config.get_or("/capture/markup/numberSizeScale", 0.0f32);
        let num_size_scale = if saved_num_scale > 0.0 {
            saved_num_scale.clamp(0.20, 3.00)
        } else {
            0.0
        };

        let spot_dim = config.get_or("/capture/markup/spotlightDim", 55i32).clamp(15, 85);
        let spot_ellipse = config.get_or("/capture/markup/spotlightEllipse", false);
        let spot_border = config.get_or("/capture/markup/spotlightBorder", false);

        // ── 阶段 2：将旧版基线无损回填至 16 工具独立 Profile 表 ──
        {
            let tp = &mut s.tool_profiles;

            tp.rectangle.color = fam_shape_color;
            tp.rectangle.stroke_width = shape_border_w.max(1);
            tp.rectangle.border_width = shape_border_w;
            tp.rectangle.border_color = shape_border_color;
            tp.rectangle.line_style = flat_line_style;
            tp.rectangle.fill_mode = rect_fill.fill_mode;
            tp.rectangle.border_enabled = rect_fill.shape_border_enabled;
            tp.rectangle.fill_color = rect_fill.shape_fill_color;
            tp.rectangle.corner_radius = flat_corner;
            tp.rectangle.sanitize(ToolProfileKey::Rectangle);

            tp.ellipse.color = fam_shape_color;
            tp.ellipse.stroke_width = shape_border_w.max(1);
            tp.ellipse.border_width = shape_border_w;
            tp.ellipse.border_color = shape_border_color;
            tp.ellipse.line_style = flat_line_style;
            tp.ellipse.fill_mode = ell_fill.fill_mode;
            tp.ellipse.border_enabled = ell_fill.shape_border_enabled;
            tp.ellipse.fill_color = ell_fill.shape_fill_color;
            tp.ellipse.sanitize(ToolProfileKey::Ellipse);

            tp.line.color = fam_shape_color;
            tp.line.stroke_width = fam_shape_w;
            tp.line.line_style = flat_line_style;
            tp.line.smooth_curve = flat_smooth;
            tp.line.has_custom_caps = line_arrow_enabled;
            tp.line.start_cap = start_cap;
            tp.line.end_cap = end_cap;
            tp.line.sanitize(ToolProfileKey::Line);

            tp.arrow.color = fam_shape_color;
            tp.arrow.stroke_width = fam_shape_w;
            tp.arrow.arrow_style = arrow_style;
            // 从旧版迁移时，不把画笔平滑强制串给箭头（旧版 v1 已知缺陷 D-07，默认直箭头）
            tp.arrow.smooth_curve = false;
            tp.arrow.line_style = flat_line_style;
            tp.arrow.start_cap = start_cap;
            tp.arrow.end_cap = end_cap;
            tp.arrow.arrow_shadow = arrow_shadow;
            tp.arrow.arrow_outline_width = arrow_outline_w;
            tp.arrow.arrow_outline_color = arrow_outline_color;
            tp.arrow.sanitize(ToolProfileKey::Arrow);

            tp.pen.color = fam_shape_color;
            tp.pen.stroke_width = fam_shape_w;
            tp.pen.line_style = flat_line_style;
            tp.pen.smooth_curve = flat_smooth;
            tp.pen.sanitize(ToolProfileKey::Pen);

            tp.highlight.color = fam_hl_color;
            tp.highlight.stroke_width = fam_hl_w;
            tp.highlight.text_markup_mode = text_markup_mode;
            tp.highlight.sanitize(ToolProfileKey::Highlight);

            tp.text.color = fam_text_color;
            tp.text.stroke_width = fam_text_size;
            tp.text.font_family = config.get_or("/capture/markup/text/fontFamily", String::new());
            tp.text.font_bold = config.get_or("/capture/markup/text/bold", true);
            tp.text.font_italic = config.get_or("/capture/markup/text/italic", false);
            tp.text.font_underline = config.get_or("/capture/markup/text/underline", false);
            tp.text.text_align = TextAlign::from_u8(config.get_or("/capture/markup/text/align", 0u8));
            tp.text.text_outline = config.get_or("/capture/markup/text/outline", true);
            tp.text.outline_width = flat_outline_w;
            tp.text.text_outline_color = MarkupColor::parse_rgba_hex(
                &config.get_or("/capture/markup/text/outlineColor", String::new()),
                MarkupColor::rgba(15, 23, 42, 255),
                true,
            );
            tp.text.text_box_border = config.get_or("/capture/markup/text/boxBorder", false);
            tp.text.text_box_border_color = MarkupColor::parse_rgba_hex(
                &config.get_or("/capture/markup/text/boxBorderColor", String::new()),
                MarkupColor::RED,
                false,
            );
            tp.text.text_box_border_width = config
                .get_or("/capture/markup/text/boxBorderWidth", 2.0f32)
                .clamp(1.0, 8.0);
            tp.text.text_box_border_style =
                LineStyle::from_u8(config.get_or("/capture/markup/text/boxBorderStyle", 0u8));
            tp.text.text_box_corner_radius = config
                .get_or("/capture/markup/text/boxCornerRadius", 6.0f32)
                .clamp(0.0, 24.0);
            tp.text.text_box_fill = config.get_or("/capture/markup/text/boxFill", false);
            tp.text.text_box_fill_color = MarkupColor::parse_rgba_hex(
                &config.get_or("/capture/markup/text/boxFillColor", String::new()),
                MarkupColor::WHITE,
                false,
            );
            tp.text.text_shadow = config.get_or("/capture/markup/text/shadow", true);
            tp.text.curved_text_mode = config.get_or("/capture/markup/text/curvedMode", false);
            tp.text.curved_text_show_path =
                config.get_or("/capture/markup/text/curvedShowPath", true);
            tp.text.curved_text_show_end_dots =
                config.get_or("/capture/markup/text/curvedShowEndDots", true);
            tp.text.curved_text_path_style =
                LineStyle::from_u8(config.get_or("/capture/markup/text/curvedPathStyle", 3u8));
            tp.text.sanitize(ToolProfileKey::Text);

            tp.number.color = fam_shape_color;
            tp.number.stroke_width = fam_shape_w;
            tp.number.fill_mode = num_fill_mode;
            tp.number.badge_shape = num_shape;
            tp.number.number_format = num_format;
            tp.number.number_size_scale = num_size_scale;
            tp.number.number_hide_label = num_hide_label;
            tp.number.sanitize(ToolProfileKey::Number);

            tp.magnifier.color = mag_color;
            tp.magnifier.stroke_width = mag_w;
            tp.magnifier.border_width = mag_w;
            tp.magnifier.badge_shape = mag_shape;
            tp.magnifier.magnifier_callout_mode = mag_callout;
            tp.magnifier.magnifier_callout_style = mag_callout_style;
            tp.magnifier.magnifier_scale = mag_scale;
            tp.magnifier.magnifier_radius = mag_radius;
            tp.magnifier.magnifier_show_badge = mag_show_badge;
            tp.magnifier.sanitize(ToolProfileKey::Magnifier);

            tp.mosaic.stroke_width = fam_priv_w;
            tp.mosaic.mosaic_type = mosaic_type;
            tp.mosaic.effect_freehand_mode = effect_freehand;
            tp.mosaic.effect_brush_width = effect_brush_w;
            tp.mosaic.sanitize(ToolProfileKey::Mosaic);

            tp.blur.stroke_width = fam_priv_w;
            tp.blur.effect_freehand_mode = effect_freehand;
            tp.blur.effect_brush_width = effect_brush_w;
            tp.blur.sanitize(ToolProfileKey::Blur);

            tp.inpaint.stroke_width = fam_priv_w.clamp(2, 32);
            tp.inpaint.effect_freehand_mode = effect_freehand;
            tp.inpaint.effect_brush_width = effect_brush_w;
            tp.inpaint.sanitize(ToolProfileKey::Inpaint);

            tp.spotlight.color = fam_shape_color;
            tp.spotlight.stroke_width = fam_shape_w;
            tp.spotlight.corner_radius = flat_corner;
            tp.spotlight.spotlight_dim_alpha = spot_dim as f32 / 100.0;
            tp.spotlight.spotlight_ellipse = spot_ellipse;
            tp.spotlight.border_enabled = spot_border;
            tp.spotlight.sanitize(ToolProfileKey::Spotlight);

            tp.eraser.eraser_radius = eraser_radius;
            tp.eraser.sanitize(ToolProfileKey::Eraser);
        }

        // ── 阶段 3：若存在 v2 `toolProfiles` 节点，按工具逐槽覆盖加载 ──
        let profiles_val: Value =
            config.get_or("/capture/markup/toolProfiles", Value::Null);
        if profiles_val.is_object() {
            s.tool_profiles.apply_json_object(&profiles_val);
        }
        s.schema_version = MARKUP_PREFS_SCHEMA_VERSION;

        // 其余全局共享偏好（复合笔槽记忆、自定义取色历史）
        let pen_slot: String = config.get_or("/capture/markup/lastPenSlotTool", "pen".to_string());
        s.last_pen_slot_tool = if pen_slot == "highlight" {
            MarkupTool::Highlight
        } else {
            MarkupTool::Pen
        };
        let custom_raw: String = config.get_or("/capture/customColor", String::new());
        if !custom_raw.is_empty() {
            let parsed = MarkupColor::parse_rgba_hex(&custom_raw, MarkupColor::AUTO, false);
            if !parsed.is_auto() {
                s.custom_color = parsed;
                s.has_custom_color = true;
            }
        }

        // 将所有非活动工具的展示字段也初始化为各自 Profile 的值，再按当前工具应用
        s.apply_tool_profile(MarkupTool::Text);
        s.apply_tool_profile(MarkupTool::Magnifier);
        s.apply_tool_profile(MarkupTool::Spotlight);
        s.apply_tool_profile(MarkupTool::Number);
        s.apply_tool_profile(MarkupTool::Eraser);
        s.apply_tool_profile(MarkupTool::TextReplace);
        s.apply_tool_profile(s.current_tool);
        s
    }
}

/// 读取全局静态截图水印启用开关（兼容旧键 `/capture/watermark/enabled` 并叠加 `policy_forced`）。
pub fn is_global_watermark_enabled(config: &ConfigStore, policy_forced: bool) -> bool {
    if policy_forced {
        return true;
    }
    if config.has(CONFIG_WATERMARK_ENABLED) {
        return config.get_or(CONFIG_WATERMARK_ENABLED, false);
    }
    if config.has(CONFIG_LEGACY_WATERMARK_ENABLED) {
        let legacy = config.get_or(CONFIG_LEGACY_WATERMARK_ENABLED, false);
        let _ = config.set_value(CONFIG_WATERMARK_ENABLED, Value::Bool(legacy));
        let _ = config.remove(CONFIG_LEGACY_WATERMARK_ENABLED);
        return legacy;
    }
    false
}

/// 写入全局静态截图水印启用开关（同步清理历史错键；若受企业组策略强制锁定时拒绝关闭并返回 `false`）。
pub fn set_global_watermark_enabled(
    config: &ConfigStore,
    enabled: bool,
    policy_forced: bool,
) -> bool {
    if policy_forced && !enabled {
        return false;
    }
    let _ = config.set_value(CONFIG_WATERMARK_ENABLED, Value::Bool(enabled));
    let _ = config.remove(CONFIG_LEGACY_WATERMARK_ENABLED);
    true
}

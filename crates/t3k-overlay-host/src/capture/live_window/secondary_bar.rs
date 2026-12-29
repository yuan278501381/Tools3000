//! 截图二级属性条 1:1 规格构造器与悬停展开目标映射 (`secondary_bar.rs`)。
//!
//! 1:1 对照 `main:src/capture/CaptureToolbarLayout.cpp` L540-960：
//! - 矩形 / 椭圆：Figma/Keynote 风格双独立属性色卡 (`[边框色卡 ▾] [填充色卡 ▾] | [粗细] [圆角]`)；
//! - 文字 / 曲线文字：`[普通|曲线] | [字体 ▾] [字号] | [字色A ▾] [描边A ▾] [外框/底线 ▾] [填充 ▾] | [样式与预设 ▾]`；
//! - 箭头 / 曲线箭头：`[8种箭头 ▾]` + 智能裁剪 `[曲线] [线型 ▾] [起点10种 ▾] [终点10种 ▾]` + `[粗细] [外观 ▾]` + 7 色+自定义；
//! - 直线：`[折线|曲线] | [线型 ▾] [粗细]` + 7 色+自定义；
//! - 画笔 / 荧光笔：`[画笔|荧光笔]` + 平滑/线型/粗细 或 4 模文字批注分段轨 + 7 色+自定义；
//! - 马赛克 / 模糊 / 消除 / 橡皮擦：形态分段槽 + 专属 `EffectBrushStyle` / `EraserStyle` 微面板入口；
//! - 序号：`[圆标|方标] [实心/空心] [序号格式 ▾] [尺寸] [重置1]` + 7 色+自定义；
//! - 聚光灯：`[矩形|椭圆] [圆角] [暗度%] [描边开关(绑定 ToggleSpotlightBorder)]` + 7 色+自定义；
//! - 放大镜：`[原位|引出] [连线样式 ▾] [圆镜|方镜] [倍率] [角标开关] [粗细]` + 7 色+自定义；
//! - 美化外壳（仅非标注态展开）：严格按 4 形态 (`Canvas` / `MacOsWindow` / `MinimalFrame` / `TornEdge`) 动态裁剪。

use t3k_capture_grab::OverlayModeKind;
use t3k_capture_markup::{
    ArrowStyle, BEAUTY_PADDING_AUTO, BEAUTY_TORN_ALL, BEAUTY_TORN_BOTTOM, BEAUTY_TORN_LEFT,
    BEAUTY_TORN_RIGHT, BEAUTY_TORN_TOP, BeautyBackgroundType, BeautyMacTheme, BeautyShellOptions,
    BeautyShellStyle, DropdownType, LineStyle, MagnifierCalloutStyle, MarkupColor,
    MarkupPreferences, MarkupTool, NumberBadgeShape, NumberFormat, SliderPopupType,
    StylePopoverType, SubmenuKind, TextMarkupMode, normalize_beauty_torn_edges_mask,
};
use t3k_graphics::{RectF, VectorIconId};

use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::capture::live_window::hover_menu::HoverMenuTarget;
use crate::capture::live_window::toolbar_layout::{
    RecordToolbarExtras, ToolbarButtonItem, ToolbarCommand, ToolbarLayoutInput,
};
use crate::overlay_i18n::OverlayI18n;

/// 7 枚经典高频快捷色板（供箭头/直线/画笔/荧光笔/序号/聚光灯/放大镜二级栏使用）。
pub const QUICK_PALETTE_COLORS: [MarkupColor; 7] = [
    MarkupColor::RED,
    MarkupColor::ORANGE,
    MarkupColor::YELLOW,
    MarkupColor::GREEN,
    MarkupColor::BLUE,
    MarkupColor::BLACK,
    MarkupColor::WHITE,
];

/// 判断按钮是否属于「悬停自动展开 + 安全走廊延迟收起」的次级弹出触发器。
/// 1:1 对照 `main:CaptureInputBeautyAndPopovers.cpp::resolveHoverMenuSpec`。
pub fn hover_target_for_command(cmd: ToolbarCommand) -> Option<HoverMenuTarget> {
    match cmd {
        ToolbarCommand::OpenStylePopover(kind) if kind != StylePopoverType::None => {
            Some(HoverMenuTarget::StylePopover(kind))
        }
        ToolbarCommand::OpenDropdown(kind) if kind != DropdownType::None => {
            Some(HoverMenuTarget::Dropdown(kind))
        }
        ToolbarCommand::OpenSubmenu(kind) if kind != SubmenuKind::None => {
            Some(HoverMenuTarget::Submenu(kind))
        }
        ToolbarCommand::OpenSlider(kind)
            if matches!(
                kind,
                SliderPopupType::StrokeWidth
                    | SliderPopupType::CornerRadius
                    | SliderPopupType::SelectionCornerRadius
                    | SliderPopupType::TextFontSize
                    | SliderPopupType::MosaicBlockSize
                    | SliderPopupType::SpotlightDim
                    | SliderPopupType::OutlineWidth
            ) =>
        {
            Some(HoverMenuTarget::Slider(kind))
        }
        ToolbarCommand::SideToggleCornerRadius => {
            Some(HoverMenuTarget::Slider(SliderPopupType::SelectionCornerRadius))
        }
        _ => None,
    }
}

#[inline]
fn sec_btn(
    custom_id: &'static str,
    command: ToolbarCommand,
    icon: Option<VectorIconId>,
    label: impl Into<String>,
    tooltip: impl Into<String>,
) -> ToolbarButtonItem {
    ToolbarButtonItem {
        custom_id,
        command,
        icon,
        label: label.into(),
        tooltip: tooltip.into(),
        swatch_color: None,
        is_palette_indicator: false,
        swatch_disabled: false,
        in_segmented_group: false,
        rect: RectF::default(),
        is_active: false,
        is_confirm: false,
        is_danger: false,
        is_disabled: false,
        is_secondary: true,
        separator_before: false,
    }
}

fn line_style_icon(ls: LineStyle) -> VectorIconId {
    match ls {
        LineStyle::Solid => VectorIconId::PropSolidLine,
        LineStyle::Dashed => VectorIconId::PropDashedLine,
        LineStyle::Dotted => VectorIconId::PropDottedLine,
        LineStyle::DashDot => VectorIconId::PropDashDotLine,
        LineStyle::Wavy => VectorIconId::PropWavyLine,
    }
}

fn arrow_style_icon(style: ArrowStyle) -> VectorIconId {
    match style {
        ArrowStyle::Standard => VectorIconId::ToolArrowStandard,
        ArrowStyle::Thin => VectorIconId::ToolArrowThin,
        ArrowStyle::Tech => VectorIconId::ToolArrowWing,
        ArrowStyle::DoubleEnded => VectorIconId::ToolArrowDouble,
        ArrowStyle::SweepFade => VectorIconId::ToolArrowSweepFade,
        ArrowStyle::CubicRibbon => VectorIconId::ToolArrowCubicRibbon,
        ArrowStyle::HollowTapered => VectorIconId::ToolArrowHollowTapered,
        ArrowStyle::SolidTapered => VectorIconId::ToolArrowSolidTapered,
    }
}

fn number_format_short_label(fmt: NumberFormat, hide_label: bool, is_zh: bool) -> String {
    if hide_label {
        return if is_zh { "仅圆点" } else { "Dot" }.to_string();
    }
    match fmt {
        NumberFormat::Arabic => "1,2,3".to_string(),
        NumberFormat::UpperAlpha => "A,B,C".to_string(),
        NumberFormat::LowerAlpha => "a,b,c".to_string(),
        NumberFormat::Roman => "I,II,III".to_string(),
        NumberFormat::Chinese => "一,二,三".to_string(),
    }
}

fn magnifier_callout_label(style: MagnifierCalloutStyle, is_zh: bool) -> &'static str {
    match style {
        MagnifierCalloutStyle::TangentFrustum => {
            if is_zh { "双切线" } else { "Tangent" }
        }
        MagnifierCalloutStyle::ElbowLeader => {
            if is_zh { "折线" } else { "Elbow" }
        }
        MagnifierCalloutStyle::DashedDirect => {
            if is_zh { "虚线" } else { "Dashed" }
        }
        MagnifierCalloutStyle::CenterPointer => {
            if is_zh { "单线" } else { "Single" }
        }
    }
}

fn font_short_display_label(family: &str, is_zh: bool) -> String {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        return if is_zh { "默认字体" } else { "Default" }.to_string();
    }
    let short: String = trimmed.chars().take(7).collect();
    if trimmed.chars().count() > 7 {
        format!("{short}..")
    } else {
        short
    }
}

fn push_quick_palette(out: &mut Vec<ToolbarButtonItem>, active_color: MarkupColor, has_custom: bool, sep_before: bool) {
    let i18n = OverlayI18n::global();
    const COLOR_TIPS: [(&str, &str); 7] = [
        ("珊瑚红", "Coral Red"),
        ("曜石橙", "Amber Orange"),
        ("明快黄", "Yellow"),
        ("薄荷绿", "Mint Green"),
        ("科技蓝", "Tech Blue"),
        ("曜石黑", "Black"),
        ("纯洁白", "White"),
    ];
    for (idx, col) in QUICK_PALETTE_COLORS.iter().enumerate() {
        let (zh, en) = COLOR_TIPS[idx];
        let mut b = sec_btn(
            "sec_color",
            ToolbarCommand::SelectColor(*col),
            None,
            "",
            i18n.tr(zh, en),
        );
        b.swatch_color = Some(*col);
        b.is_active = active_color.r == col.r && active_color.g == col.g && active_color.b == col.b;
        b.separator_before = sep_before && idx == 0;
        out.push(b);
    }
    let mut custom = sec_btn(
        "sec_custom_color",
        ToolbarCommand::ChooseCustomColor,
        None,
        "",
        i18n.tr("选择自定义颜色", "Choose Custom Color"),
    );
    custom.is_palette_indicator = true;
    custom.swatch_color = Some(active_color);
    custom.is_active = has_custom
        && !QUICK_PALETTE_COLORS
            .iter()
            .any(|c| c.r == active_color.r && c.g == active_color.g && c.b == active_color.b);
    out.push(custom);
}

/// 1:1 构造当前上下文的二级属性栏按钮列表。
pub fn build_secondary_specs(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    translate_mode: Option<InPlaceTranslateMode>,
    beauty_opts: &BeautyShellOptions,
) -> Vec<ToolbarButtonItem> {
    if input.mode == OverlayModeKind::RecordRegion {
        return Vec::new();
    }
    let i18n = OverlayI18n::global();
    let is_zh = matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    let p: &MarkupPreferences = input.prefs;

    let Some(tool) = input.active_tool else {
        let mut out = Vec::new();
        if let Some(tmode) = translate_mode {
            out.push(build_translate_mode_button(tmode));
        }
        if input.beauty_enabled {
            out.extend(build_beauty_secondary_specs(
                beauty_opts,
                !out.is_empty(),
                record_extras.beauty_shadow,
            ));
        }
        return out;
    };

    let mut specs = Vec::new();
    match tool {
        // 1. 矩形 / 椭圆：Figma/Keynote 独立双属性色卡（无平铺色块）
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse => {
            let is_rect = !matches!(tool, MarkupTool::Ellipse);
            let mut border_card = sec_btn(
                "sec_shape_border_card",
                ToolbarCommand::OpenStylePopover(StylePopoverType::ShapeBorder),
                Some(VectorIconId::PropBorderFrame),
                "",
                i18n.tr("边框颜色、线型与粗细", "Border Color, Line Style & Width"),
            );
            border_card.swatch_color = Some(p.current_color);
            border_card.swatch_disabled = !p.current_shape_border_enabled;
            border_card.is_active = p.current_shape_border_enabled;
            specs.push(border_card);

            let mut fill_card = sec_btn(
                "sec_shape_fill_card",
                ToolbarCommand::OpenStylePopover(StylePopoverType::ShapeFill),
                Some(VectorIconId::PropFillSolid),
                "",
                i18n.tr("填充颜色与不透明度", "Fill Color & Opacity"),
            );
            fill_card.swatch_color = Some(p.current_shape_fill_color);
            fill_card.swatch_disabled = !p.current_fill_mode;
            fill_card.is_active = p.current_fill_mode;
            specs.push(fill_card);

            let mut width_btn = sec_btn(
                "sec_stroke_w",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropStrokeWidth),
                format!("{}", p.current_stroke_width.clamp(1, 28)),
                i18n.tr("边框粗细 (滚轮可调)", "Stroke Width (Scroll to adjust)"),
            );
            width_btn.separator_before = true;
            specs.push(width_btn);

            if is_rect {
                let rad_btn = sec_btn(
                    "sec_corner_r",
                    ToolbarCommand::OpenSlider(SliderPopupType::CornerRadius),
                    Some(VectorIconId::PropCornerRadius),
                    format!("{}", p.current_element_corner_radius.round() as i32),
                    i18n.tr("圆角半径 (Shift+滚轮可调)", "Corner Radius (Shift+Scroll)"),
                );
                specs.push(rad_btn);
            }
        }

        // 2. 箭头 / 曲线箭头：8 种箭头 + 智能裁剪[曲线/线型/起终点10种] + 粗细 + 外观级联菜单 + 调色板
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            let is_tapered_or_ribbon = matches!(
                p.current_arrow_style,
                ArrowStyle::SweepFade
                    | ArrowStyle::CubicRibbon
                    | ArrowStyle::HollowTapered
                    | ArrowStyle::SolidTapered
            );
            let style_btn = sec_btn(
                "sec_arrow_style",
                ToolbarCommand::OpenSubmenu(SubmenuKind::ArrowStyle),
                Some(arrow_style_icon(p.current_arrow_style)),
                "",
                i18n.tr("箭头样式 (8种)", "Arrow Style (8 styles)"),
            );
            specs.push(style_btn);

            if !is_tapered_or_ribbon {
                let mut curve_btn = sec_btn(
                    "sec_arrow_curve",
                    ToolbarCommand::ToggleCurveMode,
                    Some(VectorIconId::PropSmoothCurve),
                    "",
                    i18n.tr("平滑曲线箭头", "Smooth Curved Arrow"),
                );
                curve_btn.is_active = p.current_smooth_curve || tool == MarkupTool::CurvedArrow;
                specs.push(curve_btn);

                let mut ls_btn = sec_btn(
                    "sec_arrow_line_style",
                    ToolbarCommand::OpenSubmenu(SubmenuKind::LineStyle),
                    Some(line_style_icon(p.current_line_style)),
                    "",
                    i18n.tr("线条样式", "Line Style"),
                );
                ls_btn.separator_before = true;
                specs.push(ls_btn);

                let start_cap = sec_btn(
                    "sec_arrow_start_cap",
                    ToolbarCommand::OpenSubmenu(SubmenuKind::StartCapStyle),
                    None,
                    "",
                    i18n.tr("起点端点样式 (10种)", "Start Cap Style (10 types)"),
                );
                specs.push(start_cap);

                let end_cap = sec_btn(
                    "sec_arrow_end_cap",
                    ToolbarCommand::OpenSubmenu(SubmenuKind::EndCapStyle),
                    None,
                    "",
                    i18n.tr("终点端点样式 (10种)", "End Cap Style (10 types)"),
                );
                specs.push(end_cap);
            }

            let mut w_btn = sec_btn(
                "sec_stroke_w",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropStrokeWidth),
                format!("{}", p.current_stroke_width.clamp(1, 28)),
                i18n.tr("箭头粗细 (滚轮可调)", "Arrow Width (Scroll to adjust)"),
            );
            w_btn.separator_before = true;
            specs.push(w_btn);

            let mut app_btn = sec_btn(
                "sec_arrow_appearance",
                ToolbarCommand::OpenDropdown(DropdownType::ArrowAppearancePanel),
                Some(VectorIconId::PropDropShadow),
                "",
                i18n.tr("箭头外观 (柔和投影 / 外描边)", "Arrow Appearance (Shadow / Outline)"),
            );
            app_btn.is_active = p.current_arrow_shadow || p.current_arrow_outline_width > 0;
            specs.push(app_btn);

            push_quick_palette(&mut specs, p.current_color, p.has_custom_color, true);
        }

        // 3. 直线 / 虚线：[折线 | 曲线] 分段槽 + 线型 + 粗细 + 调色板
        MarkupTool::Line | MarkupTool::DashedLine => {
            let mut poly_btn = sec_btn(
                "sec_line_poly",
                ToolbarCommand::SetLineCurveMode(false),
                Some(VectorIconId::PropPolyline),
                "",
                i18n.tr("直线 / 多点折线 (连续点击落点，双击或右键结束)", "Straight / Polyline (Click points, double-click or right-click to finish)"),
            );
            poly_btn.in_segmented_group = true;
            poly_btn.is_active = !p.current_smooth_curve;
            specs.push(poly_btn);

            let mut curve_btn = sec_btn(
                "sec_line_curve",
                ToolbarCommand::SetLineCurveMode(true),
                Some(VectorIconId::PropSmoothCurve),
                "",
                i18n.tr("平滑曲线 (连续点击落点，双击或右键结束)", "Smooth Curve (Click points, double-click or right-click to finish)"),
            );
            curve_btn.in_segmented_group = true;
            curve_btn.is_active = p.current_smooth_curve;
            specs.push(curve_btn);

            let mut ls_btn = sec_btn(
                "sec_line_style",
                ToolbarCommand::OpenSubmenu(SubmenuKind::LineStyle),
                Some(line_style_icon(p.current_line_style)),
                "",
                i18n.tr("线条样式 (实线/虚线/点线/点划线/波浪线)", "Line Style"),
            );
            ls_btn.separator_before = true;
            specs.push(ls_btn);

            let w_btn = sec_btn(
                "sec_stroke_w",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropStrokeWidth),
                format!("{}", p.current_stroke_width.clamp(1, 28)),
                i18n.tr("线条粗细 (滚轮可调)", "Stroke Width (Scroll to adjust)"),
            );
            specs.push(w_btn);

            push_quick_palette(&mut specs, p.current_color, p.has_custom_color, true);
        }

        // 4. 画笔 / 荧光笔：[画笔 | 荧光笔] 分段槽 + 各自属性 + 调色板
        MarkupTool::Pen | MarkupTool::Highlight => {
            let mut pen_btn = sec_btn(
                "sec_mode_pen",
                ToolbarCommand::SelectTool(MarkupTool::Pen),
                Some(VectorIconId::ToolPen),
                "",
                i18n.tr("画笔", "Pen"),
            );
            pen_btn.in_segmented_group = true;
            pen_btn.is_active = tool == MarkupTool::Pen;
            specs.push(pen_btn);

            let mut hl_btn = sec_btn(
                "sec_mode_hl",
                ToolbarCommand::SelectTool(MarkupTool::Highlight),
                Some(VectorIconId::ToolHighlight),
                "",
                i18n.tr("荧光笔 / 文字标注", "Highlighter / Text Markup"),
            );
            hl_btn.in_segmented_group = true;
            hl_btn.is_active = tool == MarkupTool::Highlight;
            specs.push(hl_btn);

            if tool == MarkupTool::Pen {
                let mut smooth_btn = sec_btn(
                    "sec_pen_smooth",
                    ToolbarCommand::ToggleCurveMode,
                    Some(VectorIconId::PropSmoothCurve),
                    "",
                    i18n.tr("笔迹平滑优化", "Smooth Stroke"),
                );
                smooth_btn.separator_before = true;
                smooth_btn.is_active = p.current_smooth_curve;
                specs.push(smooth_btn);

                let ls_btn = sec_btn(
                    "sec_pen_ls",
                    ToolbarCommand::OpenSubmenu(SubmenuKind::LineStyle),
                    Some(line_style_icon(p.current_line_style)),
                    "",
                    i18n.tr("线条样式", "Line Style"),
                );
                specs.push(ls_btn);
            } else {
                let modes: [(TextMarkupMode, VectorIconId, &str, &str); 4] = [
                    (TextMarkupMode::Highlight, VectorIconId::TextMarkupHighlight, "荧光标记", "Highlight"),
                    (TextMarkupMode::WavyUnderline, VectorIconId::TextMarkupWavy, "波浪下划线", "Wavy Underline"),
                    (TextMarkupMode::StraightUnderline, VectorIconId::TextMarkupUnderline, "直线下划线", "Underline"),
                    (TextMarkupMode::RectRegion, VectorIconId::ToolRectangle, "矩形高亮", "Rect Highlight"),
                ];
                for (idx, (mode, icon, zh_t, en_t)) in modes.into_iter().enumerate() {
                    let mut mb = sec_btn(
                        "sec_hl_mode",
                        ToolbarCommand::SelectTextMarkupMode(mode),
                        Some(icon),
                        "",
                        i18n.tr(zh_t, en_t),
                    );
                    mb.in_segmented_group = true;
                    mb.is_active = p.current_text_markup_mode == mode;
                    mb.separator_before = idx == 0;
                    specs.push(mb);
                }
            }

            let mut w_btn = sec_btn(
                "sec_stroke_w",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropStrokeWidth),
                format!("{}", p.current_stroke_width.clamp(1, 28)),
                i18n.tr("笔刷粗细 (滚轮可调)", "Stroke Width (Scroll to adjust)"),
            );
            w_btn.separator_before = true;
            specs.push(w_btn);

            push_quick_palette(&mut specs, p.current_color, p.has_custom_color, true);
        }

        // 5. 文字 / 曲线文字 / 原位改字：[普通|曲线] | [字体 ▾] [字号] | 四通道色卡 | [样式与预设 ▾]
        MarkupTool::Text | MarkupTool::CurvedText | MarkupTool::TextReplace => {
            let curved = p.current_curved_text_mode || tool == MarkupTool::CurvedText;

            let mut norm_btn = sec_btn(
                "sec_text_normal",
                ToolbarCommand::SetCurvedTextMode(false),
                Some(VectorIconId::ToolText),
                "",
                i18n.tr("普通文本框", "Normal Text"),
            );
            norm_btn.in_segmented_group = true;
            norm_btn.is_active = !curved && tool != MarkupTool::TextReplace;
            specs.push(norm_btn);

            let mut curv_btn = sec_btn(
                "sec_text_curved",
                ToolbarCommand::SetCurvedTextMode(true),
                Some(VectorIconId::PropCurvedText),
                "",
                i18n.tr("曲线路径文字", "Curved Path Text"),
            );
            curv_btn.in_segmented_group = true;
            curv_btn.is_active = curved;
            specs.push(curv_btn);

            let mut rep_btn = sec_btn(
                "sec_text_replace",
                ToolbarCommand::SelectTool(MarkupTool::TextReplace),
                Some(VectorIconId::TextReplaceEdit),
                "",
                i18n.tr("无痕改字 (OCR 原位替换)", "Seamless Text Replace"),
            );
            rep_btn.in_segmented_group = true;
            rep_btn.is_active = tool == MarkupTool::TextReplace;
            specs.push(rep_btn);

            let mut font_btn = sec_btn(
                "sec_text_font",
                ToolbarCommand::OpenDropdown(DropdownType::TextFontFamily),
                None,
                font_short_display_label(&p.current_text_font_family, is_zh),
                i18n.tr("选择文字字体", "Choose Font Family"),
            );
            font_btn.separator_before = true;
            specs.push(font_btn);

            let fsz_btn = sec_btn(
                "sec_text_size",
                ToolbarCommand::OpenSlider(SliderPopupType::TextFontSize),
                Some(VectorIconId::PropFontSize),
                format!("{}", p.family_text.stroke_width.clamp(10, 144)),
                i18n.tr("文字字号 (滚轮可调)", "Font Size (Scroll to adjust)"),
            );
            specs.push(fsz_btn);

            // 四通道独立属性色卡：字色 / 描边 / 外框(或曲线底线) / 背景填充
            let mut c_text = sec_btn(
                "sec_text_color_card",
                ToolbarCommand::OpenStylePopover(StylePopoverType::TextColor),
                Some(VectorIconId::PropTextColorA),
                "",
                i18n.tr("文字颜色与不透明度", "Text Color & Opacity"),
            );
            c_text.swatch_color = Some(p.current_color);
            c_text.separator_before = true;
            specs.push(c_text);

            let mut c_outline = sec_btn(
                "sec_text_outline_card",
                ToolbarCommand::OpenStylePopover(StylePopoverType::TextOutline),
                Some(VectorIconId::PropTextOutline),
                "",
                i18n.tr("文字描边颜色与粗细", "Text Outline Color & Width"),
            );
            c_outline.swatch_color = Some(if p.current_text_outline_color.is_auto() {
                MarkupColor::rgba(15, 23, 42, 255)
            } else {
                p.current_text_outline_color
            });
            c_outline.swatch_disabled = !p.current_text_outline;
            c_outline.is_active = p.current_text_outline;
            specs.push(c_outline);

            let mut c_box_border = sec_btn(
                "sec_text_border_card",
                ToolbarCommand::OpenStylePopover(StylePopoverType::TextBoxBorder),
                Some(if curved {
                    VectorIconId::PropCurvePathLine
                } else {
                    VectorIconId::PropTextBoxBorder
                }),
                "",
                if curved {
                    i18n.tr("曲线底线颜色、线型与端点", "Curve Path Line Style")
                } else {
                    i18n.tr("文字外框颜色、线型与圆角", "Text Box Border Style")
                },
            );
            c_box_border.swatch_color = Some(p.current_text_box_border_color);
            c_box_border.swatch_disabled = if curved {
                !p.current_curved_text_show_path
            } else {
                !p.current_text_box_border
            };
            c_box_border.is_active = !c_box_border.swatch_disabled;
            specs.push(c_box_border);

            if !curved {
                let mut c_box_fill = sec_btn(
                    "sec_text_fill_card",
                    ToolbarCommand::OpenStylePopover(StylePopoverType::TextBoxFill),
                    Some(VectorIconId::PropTextBackground),
                    "",
                    i18n.tr("文字背景填充颜色与不透明度", "Text Background Fill"),
                );
                c_box_fill.swatch_color = Some(p.current_text_box_fill_color);
                c_box_fill.swatch_disabled = !p.current_text_box_fill;
                c_box_fill.is_active = p.current_text_box_fill;
                specs.push(c_box_fill);
            }

            let mut style_panel_btn = sec_btn(
                "sec_text_style_panel",
                ToolbarCommand::OpenDropdown(DropdownType::TextStylePanel),
                Some(VectorIconId::PropTextStyleMenu),
                "",
                i18n.tr("样式与一键预设 (粗斜下划线/阴影/对齐)", "Styles & Presets (Bold/Italic/Align/Presets)"),
            );
            style_panel_btn.separator_before = true;
            specs.push(style_panel_btn);
        }

        // 6. 马赛克 / 模糊：算法切换 + 框选/涂抹分段槽 + 专属 EffectBrushStyle 微面板
        MarkupTool::Mosaic | MarkupTool::Blur => {
            let mut m_btn = sec_btn(
                "sec_mosaic_pixel",
                ToolbarCommand::SelectMosaicType(0),
                Some(VectorIconId::ToolMosaic),
                "",
                i18n.tr("像素马赛克", "Pixel Mosaic"),
            );
            m_btn.in_segmented_group = true;
            m_btn.is_active = tool == MarkupTool::Mosaic && p.current_mosaic_type == 0;
            specs.push(m_btn);

            let mut b_btn = sec_btn(
                "sec_mosaic_blur",
                ToolbarCommand::SelectMosaicType(1),
                Some(VectorIconId::ToolBlur),
                "",
                i18n.tr("高斯模糊", "Gaussian Blur"),
            );
            b_btn.in_segmented_group = true;
            b_btn.is_active = tool == MarkupTool::Blur || p.current_mosaic_type == 1;
            specs.push(b_btn);

            let mut box_btn = sec_btn(
                "sec_eff_rect",
                ToolbarCommand::ToggleEffectFreehand(false),
                Some(VectorIconId::ToolRectangle),
                "",
                i18n.tr("矩形框选打码", "Rectangle Box Mask"),
            );
            box_btn.in_segmented_group = true;
            box_btn.is_active = !p.effect_freehand_mode;
            box_btn.separator_before = true;
            specs.push(box_btn);

            let mut free_btn = sec_btn(
                "sec_eff_free",
                ToolbarCommand::ToggleEffectFreehand(true),
                Some(VectorIconId::PropEffectBrush),
                "",
                i18n.tr("自由画笔涂抹", "Freehand Brush Mask"),
            );
            free_btn.in_segmented_group = true;
            free_btn.is_active = p.effect_freehand_mode;
            specs.push(free_btn);

            let val = if p.effect_freehand_mode {
                p.effect_brush_width.clamp(8, 64)
            } else {
                p.current_stroke_width.clamp(2, 32)
            };
            let mut eff_pop = sec_btn(
                "sec_eff_style",
                ToolbarCommand::OpenStylePopover(StylePopoverType::EffectBrushStyle),
                Some(VectorIconId::PropStrokeWidth),
                format!("{val}px"),
                if p.effect_freehand_mode {
                    i18n.tr("涂抹笔刷宽度 (滚轮可调)", "Brush Width (Scroll to adjust)")
                } else {
                    i18n.tr("马赛克 / 模糊强度 (滚轮可调)", "Mosaic / Blur Strength (Scroll)")
                },
            );
            eff_pop.separator_before = true;
            specs.push(eff_pop);
        }

        // 7. 智能消除 (Inpaint)：框选/涂抹分段槽 + 专属 EffectBrushStyle 微面板
        MarkupTool::Inpaint => {
            let mut box_btn = sec_btn(
                "sec_inp_rect",
                ToolbarCommand::ToggleEffectFreehand(false),
                Some(VectorIconId::ToolRectangle),
                "",
                i18n.tr("矩形框选消除", "Rectangle Inpaint"),
            );
            box_btn.in_segmented_group = true;
            box_btn.is_active = !p.effect_freehand_mode;
            specs.push(box_btn);

            let mut free_btn = sec_btn(
                "sec_inp_free",
                ToolbarCommand::ToggleEffectFreehand(true),
                Some(VectorIconId::PropEffectBrush),
                "",
                i18n.tr("自由画笔涂抹消除", "Freehand Inpaint Brush"),
            );
            free_btn.in_segmented_group = true;
            free_btn.is_active = p.effect_freehand_mode;
            specs.push(free_btn);

            let val = if p.effect_freehand_mode {
                p.effect_brush_width.clamp(8, 64)
            } else {
                p.current_stroke_width.clamp(2, 32)
            };
            let mut eff_pop = sec_btn(
                "sec_inp_style",
                ToolbarCommand::OpenStylePopover(StylePopoverType::EffectBrushStyle),
                Some(VectorIconId::PropStrokeWidth),
                format!("{val}px"),
                i18n.tr("消除笔刷宽度 / 半径 (滚轮可调)", "Inpaint Brush Size / Radius"),
            );
            eff_pop.separator_before = true;
            specs.push(eff_pop);
        }

        // 8. 橡皮擦：专属 EraserStyle 微面板（正确绑定 eraser_radius!）
        MarkupTool::Eraser => {
            let er_btn = sec_btn(
                "sec_eraser_rad",
                ToolbarCommand::OpenStylePopover(StylePopoverType::EraserStyle),
                Some(VectorIconId::ToolEraser),
                format!("{}px", p.eraser_radius.clamp(8, 60)),
                i18n.tr("橡皮擦半径 (滚轮可调)", "Eraser Radius (Scroll to adjust)"),
            );
            specs.push(er_btn);
        }

        // 9. 序号：[圆标|方标] + [实心/空心] + [格式标签 ▾] + [尺寸] + [重置为1] + 调色板
        MarkupTool::Number => {
            let mut circ_btn = sec_btn(
                "sec_num_circle",
                ToolbarCommand::SetNumberShape(NumberBadgeShape::Circle),
                Some(VectorIconId::ToolNumber),
                "",
                i18n.tr("圆形序号徽章", "Circle Number Badge"),
            );
            circ_btn.in_segmented_group = true;
            circ_btn.is_active = p.current_number_shape == NumberBadgeShape::Circle;
            specs.push(circ_btn);

            let mut sq_btn = sec_btn(
                "sec_num_square",
                ToolbarCommand::SetNumberShape(NumberBadgeShape::RoundedSquare),
                Some(VectorIconId::PropNumberSquare),
                "",
                i18n.tr("圆角方形序号徽章", "Rounded Square Number Badge"),
            );
            sq_btn.in_segmented_group = true;
            sq_btn.is_active = p.current_number_shape == NumberBadgeShape::RoundedSquare;
            specs.push(sq_btn);

            let mut fill_btn = sec_btn(
                "sec_num_fill",
                ToolbarCommand::ToggleShapeFill,
                Some(if p.current_fill_mode {
                    VectorIconId::PropFillSolid
                } else {
                    VectorIconId::PropFillOutline
                }),
                "",
                if p.current_fill_mode {
                    i18n.tr("实心徽章 (点击切空心)", "Solid Badge (Click for Outline)")
                } else {
                    i18n.tr("空心徽章 (点击切实心)", "Outline Badge (Click for Solid)")
                },
            );
            fill_btn.is_active = p.current_fill_mode;
            fill_btn.separator_before = true;
            specs.push(fill_btn);

            let fmt_btn = sec_btn(
                "sec_num_fmt",
                ToolbarCommand::OpenDropdown(DropdownType::NumberFormat),
                None,
                number_format_short_label(p.current_number_format, p.current_number_hide_label, is_zh),
                i18n.tr("序号格式 (1,2,3 / A,B,C / 罗马 / 中文 / 仅圆点)", "Number Format / Dot Only"),
            );
            specs.push(fmt_btn);

            let sz_label = if p.current_number_size_scale > 0.05 {
                format!("{:.1}x", p.current_number_size_scale)
            } else {
                format!("{}", p.current_stroke_width.clamp(1, 28))
            };
            let sz_btn = sec_btn(
                "sec_num_size",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropStrokeWidth),
                sz_label,
                i18n.tr("序号大小 (滚轮可调)", "Badge Size (Scroll to adjust)"),
            );
            specs.push(sz_btn);

            let reset_btn = sec_btn(
                "sec_num_reset",
                ToolbarCommand::ResetNumberCounter,
                Some(VectorIconId::ActionResetNumber),
                "",
                i18n.tr("重置序号从 1 开始", "Reset Number Counter to 1"),
            );
            specs.push(reset_btn);

            push_quick_palette(&mut specs, p.current_color, p.has_custom_color, true);
        }

        // 10. 聚光灯：[矩形|椭圆] + [圆角(仅矩形)] + [暗度%] + [描边开关(正确绑定 ToggleSpotlightBorder!)] + 调色板
        MarkupTool::Spotlight => {
            let mut rect_btn = sec_btn(
                "sec_spot_rect",
                ToolbarCommand::SetSpotlightEllipse(false),
                Some(VectorIconId::ToolRectangle),
                "",
                i18n.tr("矩形聚光灯", "Rectangle Spotlight"),
            );
            rect_btn.in_segmented_group = true;
            rect_btn.is_active = !p.current_spotlight_ellipse;
            specs.push(rect_btn);

            let mut ell_btn = sec_btn(
                "sec_spot_ellipse",
                ToolbarCommand::SetSpotlightEllipse(true),
                Some(VectorIconId::ToolEllipse),
                "",
                i18n.tr("椭圆聚光灯", "Ellipse Spotlight"),
            );
            ell_btn.in_segmented_group = true;
            ell_btn.is_active = p.current_spotlight_ellipse;
            specs.push(ell_btn);

            if !p.current_spotlight_ellipse {
                let mut rad_btn = sec_btn(
                    "sec_spot_radius",
                    ToolbarCommand::OpenSlider(SliderPopupType::CornerRadius),
                    Some(VectorIconId::PropCornerRadius),
                    format!("{}", p.current_element_corner_radius.round() as i32),
                    i18n.tr("聚光灯圆角", "Spotlight Corner Radius"),
                );
                rad_btn.separator_before = true;
                specs.push(rad_btn);
            }

            let mut dim_btn = sec_btn(
                "sec_spot_dim",
                ToolbarCommand::OpenSlider(SliderPopupType::SpotlightDim),
                Some(VectorIconId::ToolSpotlight),
                format!("{}%", (p.current_spotlight_dim_alpha * 100.0).round() as i32),
                i18n.tr("聚光灯暗化程度 (滚轮可调)", "Spotlight Dim Opacity (Scroll)"),
            );
            dim_btn.separator_before = p.current_spotlight_ellipse;
            specs.push(dim_btn);

            let mut border_btn = sec_btn(
                "sec_spot_border",
                ToolbarCommand::ToggleSpotlightBorder,
                Some(VectorIconId::PropSpotlightBorder),
                "",
                i18n.tr("聚光灯高亮边框开关", "Toggle Spotlight Border"),
            );
            border_btn.is_active = p.current_spotlight_border;
            specs.push(border_btn);

            push_quick_palette(&mut specs, p.current_color, p.has_custom_color, true);
        }

        // 11. 放大镜：[原位|引出] + (引出态[连线样式 ▾]) + [圆镜|方镜] + [倍率] + [角标] + [粗细] + 调色板
        MarkupTool::Magnifier => {
            let mut inplace_btn = sec_btn(
                "sec_mag_inplace",
                ToolbarCommand::SetMagnifierCalloutMode(false),
                Some(VectorIconId::ToolMagnifier),
                "",
                i18n.tr("原位放大镜", "In-Place Magnifier"),
            );
            inplace_btn.in_segmented_group = true;
            inplace_btn.is_active = !p.magnifier_callout_mode;
            specs.push(inplace_btn);

            let mut callout_btn = sec_btn(
                "sec_mag_callout",
                ToolbarCommand::SetMagnifierCalloutMode(true),
                Some(VectorIconId::PropMagnifierCallout),
                "",
                i18n.tr("引出式局部放大镜", "Callout Magnifier"),
            );
            callout_btn.in_segmented_group = true;
            callout_btn.is_active = p.magnifier_callout_mode;
            specs.push(callout_btn);

            if p.magnifier_callout_mode {
                let mut cs_btn = sec_btn(
                    "sec_mag_callout_style",
                    ToolbarCommand::OpenDropdown(DropdownType::MagnifierCalloutStyle),
                    None,
                    magnifier_callout_label(p.current_magnifier_callout_style, is_zh),
                    i18n.tr("引出连线样式", "Callout Line Style"),
                );
                cs_btn.separator_before = true;
                specs.push(cs_btn);
            }

            let mut round_btn = sec_btn(
                "sec_mag_round",
                ToolbarCommand::SetMagnifierShape(NumberBadgeShape::Circle),
                Some(VectorIconId::ToolEllipse),
                "",
                i18n.tr("圆形镜框", "Circular Lens"),
            );
            round_btn.in_segmented_group = true;
            round_btn.is_active = p.current_magnifier_shape == NumberBadgeShape::Circle;
            round_btn.separator_before = true;
            specs.push(round_btn);

            let mut sq_btn = sec_btn(
                "sec_mag_square",
                ToolbarCommand::SetMagnifierShape(NumberBadgeShape::RoundedSquare),
                Some(VectorIconId::PropMagnifierSquare),
                "",
                i18n.tr("方形镜框", "Square Lens"),
            );
            sq_btn.in_segmented_group = true;
            sq_btn.is_active = p.current_magnifier_shape == NumberBadgeShape::RoundedSquare;
            specs.push(sq_btn);

            let mut scale_btn = sec_btn(
                "sec_mag_scale",
                ToolbarCommand::CycleMagnifierScale,
                None,
                format!("{:.1}x", p.dynamic_magnifier_scale.clamp(1.5, 6.0)),
                i18n.tr("点击切换倍率 (1.5x/2.0x/3.0x/4.0x · 滚轮微调)", "Cycle Zoom (Scroll to fine-tune)"),
            );
            scale_btn.separator_before = true;
            specs.push(scale_btn);

            let mut badge_btn = sec_btn(
                "sec_mag_badge",
                ToolbarCommand::ToggleMagnifierBadge,
                Some(VectorIconId::PropMagnifierBadge),
                "",
                i18n.tr("显示倍率角标", "Show Magnification Badge"),
            );
            badge_btn.is_active = p.magnifier_show_badge;
            specs.push(badge_btn);

            let rim_btn = sec_btn(
                "sec_mag_rim",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropStrokeWidth),
                format!("{}", p.current_stroke_width.clamp(1, 12)),
                i18n.tr("镜框粗细", "Rim Thickness"),
            );
            specs.push(rim_btn);

            push_quick_palette(&mut specs, p.current_magnifier_color, p.has_custom_color, true);
        }

        // 12. 水印工具（若有）
        MarkupTool::Watermark => {
            push_quick_palette(&mut specs, p.current_color, p.has_custom_color, false);
            let mut wm_sz = sec_btn(
                "sec_wm_sz",
                ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                Some(VectorIconId::PropFontSize),
                format!("{}px", p.current_stroke_width.clamp(8, 64)),
                i18n.tr("水印大小", "Watermark Size"),
            );
            wm_sz.separator_before = true;
            specs.push(wm_sz);
        }
    }

    if let Some(tmode) = translate_mode {
        let mut tb = build_translate_mode_button(tmode);
        tb.separator_before = !specs.is_empty();
        specs.push(tb);
    }

    specs
}

fn build_translate_mode_button(tmode: InPlaceTranslateMode) -> ToolbarButtonItem {
    let i18n = OverlayI18n::global();
    let mode_lbl = match tmode {
        InPlaceTranslateMode::Source => i18n.tr("原图", "Original"),
        InPlaceTranslateMode::Translated => i18n.tr("译图", "Translated"),
        InPlaceTranslateMode::Bilingual => i18n.tr("双语对照", "Bilingual"),
    };
    let mut b = sec_btn(
        "sec_translate_mode",
        ToolbarCommand::CycleTranslateMode,
        Some(VectorIconId::ActionTranslate),
        mode_lbl,
        i18n.tr("原位翻译显示模式切换", "Switch In-Place Translation Mode"),
    );
    b.is_active = tmode != InPlaceTranslateMode::Source;
    b
}

/// 美化外壳 4 形态动态裁剪二级属性条（1:1 对照 `main:CaptureToolbarLayout.cpp` L823-956）。
pub fn build_beauty_secondary_specs(
    opts: &BeautyShellOptions,
    sep_first: bool,
    _legacy_shadow: bool,
) -> Vec<ToolbarButtonItem> {
    let i18n = OverlayI18n::global();
    let is_zh = matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );

    let style_label = match opts.style {
        BeautyShellStyle::Canvas => i18n.tr("画布衬底", "Canvas"),
        BeautyShellStyle::MacOsWindow => i18n.tr("macOS 窗口", "macOS"),
        BeautyShellStyle::MinimalFrame => i18n.tr("极简边影", "Minimal"),
        BeautyShellStyle::TornEdge => i18n.tr("撕裂边缘", "Torn Edge"),
    };
    let mut out = Vec::with_capacity(4);
    let mut style_btn = sec_btn(
        "sec_beauty_style",
        ToolbarCommand::OpenDropdown(DropdownType::BeautyShellStyle),
        Some(VectorIconId::ToolBeautyShell),
        style_label,
        i18n.tr("美化外壳形态", "Beauty Shell Style"),
    );
    style_btn.is_active = true;
    style_btn.separator_before = sep_first;
    out.push(style_btn);

    match opts.style {
        BeautyShellStyle::Canvas => {
            let bg_label = beauty_bg_label(opts.bg_type, is_zh);
            out.push(sec_btn(
                "sec_beauty_bg",
                ToolbarCommand::OpenDropdown(DropdownType::BeautyShellBg),
                Some(VectorIconId::PropPalette),
                bg_label,
                i18n.tr("主题背景配色", "Canvas Theme Background"),
            ));
            let pad_label = if opts.padding == BEAUTY_PADDING_AUTO {
                i18n.tr("智能留白", "Auto Pad")
            } else {
                format!("{}px", opts.padding.clamp(0, 128))
            };
            out.push(sec_btn(
                "sec_beauty_pad",
                ToolbarCommand::OpenDropdown(DropdownType::BeautyShellPadding),
                Some(VectorIconId::PropPadding),
                pad_label,
                i18n.tr("外壳留白 (预设 + 0~96px 滑块)", "Shell Padding (Presets + Slider)"),
            ));
        }
        BeautyShellStyle::MacOsWindow => {
            let mac_lbl = match opts.mac_theme {
                BeautyMacTheme::Auto => i18n.tr("自动顶栏", "Auto Bar"),
                BeautyMacTheme::Light => i18n.tr("浅色顶栏", "Light Bar"),
                BeautyMacTheme::Dark => i18n.tr("深色顶栏", "Dark Bar"),
            };
            out.push(sec_btn(
                "sec_beauty_mac_theme",
                ToolbarCommand::OpenDropdown(DropdownType::BeautyShellMacTheme),
                Some(VectorIconId::PropPalette),
                mac_lbl,
                i18n.tr("macOS 窗口顶栏亮暗主题", "macOS Title Bar Theme"),
            ));
        }
        BeautyShellStyle::MinimalFrame => {
            let min_lbl = match (opts.minimal_frame_border, opts.minimal_frame_show_shadow) {
                (true, true) => i18n.tr("边框+柔影", "Border+Shadow"),
                (true, false) => i18n.tr("仅边框", "Border Only"),
                (false, true) => i18n.tr("仅柔影", "Shadow Only"),
                (false, false) => i18n.tr("无边影", "Plain"),
            };
            out.push(sec_btn(
                "sec_beauty_minimal_style",
                ToolbarCommand::OpenDropdown(DropdownType::BeautyShellMinimalStyle),
                Some(VectorIconId::PropDropShadow),
                min_lbl,
                i18n.tr("极简边影组合", "Minimal Frame Mode"),
            ));
        }
        BeautyShellStyle::TornEdge => {
            let mask = normalize_beauty_torn_edges_mask(opts.torn_edges_mask);
            let torn_lbl = if mask == BEAUTY_TORN_ALL {
                i18n.tr("四边撕裂", "All 4 Edges")
            } else if mask == BEAUTY_TORN_BOTTOM {
                i18n.tr("底边撕裂", "Bottom Edge")
            } else if mask == (BEAUTY_TORN_TOP | BEAUTY_TORN_BOTTOM) {
                i18n.tr("上下撕裂", "Top & Bottom")
            } else if mask == (BEAUTY_TORN_LEFT | BEAUTY_TORN_RIGHT) {
                i18n.tr("左右撕裂", "Left & Right")
            } else {
                i18n.tr("自定义边", "Custom Edges")
            };
            out.push(sec_btn(
                "sec_beauty_torn_edges",
                ToolbarCommand::OpenDropdown(DropdownType::BeautyShellTornEdges),
                Some(VectorIconId::PropBorderFrame),
                torn_lbl,
                i18n.tr("撕裂边缘方向 (支持四边自由多选)", "Torn Edge Sides"),
            ));
        }
    }

    let rad_lbl = format!("R{}px", opts.corner_radius.round().clamp(0.0, 32.0) as i32);
    out.push(sec_btn(
        "sec_beauty_radius",
        ToolbarCommand::OpenDropdown(DropdownType::BeautyShellRadius),
        Some(VectorIconId::PropCornerRadius),
        rad_lbl,
        i18n.tr("外壳圆角半径 (滚轮可调)", "Shell Corner Radius (Scroll)"),
    ));
    out
}

pub fn beauty_bg_label(bg: BeautyBackgroundType, is_zh: bool) -> &'static str {
    match bg {
        BeautyBackgroundType::StudioSlate => if is_zh { "极光紫" } else { "Aurora" },
        BeautyBackgroundType::PaperChalk => if is_zh { "日落珊瑚" } else { "Sunrise" },
        BeautyBackgroundType::SilkMist => if is_zh { "翡翠海" } else { "Emerald" },
        BeautyBackgroundType::MidnightGraphite => if is_zh { "曜石黑" } else { "Obsidian" },
        BeautyBackgroundType::PureMinimal => if is_zh { "极简浅灰" } else { "Minimal" },
        BeautyBackgroundType::AiryGlacier => if is_zh { "晴空薄荷" } else { "Glacier" },
        BeautyBackgroundType::DuskMountains => if is_zh { "暮色苍山" } else { "Dusk" },
        BeautyBackgroundType::MistyLakeDawn => if is_zh { "拂晓湖山" } else { "Misty" },
    }
}

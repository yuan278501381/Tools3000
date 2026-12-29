//! 截图 8 类专属样式微面板布局、渲染、点击提交与滑块连续拖动 (`popover_style.rs`)。
//!
//! 1:1 对照 `main:src/capture/CaptureStylePopover.cpp` & `CaptureRendererPopovers.cpp`：
//! 1. `ShapeBorder`：标题 + ON/OFF Switch（防双关隐形保护）+ 2x5(9色+彩虹自定义色) + 5 线型分段轨 + 5 粗细圆点分段轨；
//! 2. `ShapeFill`：标题 + ON/OFF Switch（防双关保护）+ 2x5 色盘 + 5 档不透明度分段轨 (`20/40/60/80/100%`)；
//! 3. `TextColor`：标题 + HEX 胶囊 + 2x5 色盘 + 5 档不透明度；
//! 4. `TextOutline`：标题 + ON/OFF Switch + `Auto` 反色环 + 8 色 + 自定义色 + 描边粗细 4 档 (`1,2,3,4`)；
//! 5. `TextBoxBorder`：标题 + ON/OFF Switch + 2x5 色盘 + 4 线型 + 4 粗细 + 4 圆角(普通)或端点圆点开关(曲线)；
//! 6. `TextBoxFill`：标题 + ON/OFF Switch + 2x5 色盘 + 5 档不透明度；
//! 7. `EffectBrushStyle`：标题 + `[框选|涂抹]` 切换胶囊 + 连续可拖滑块 + 5 档快选圆点（精确区分 `effect_brush_width` 与强度）；
//! 8. `EraserStyle`：标题 + 连续可拖滑块 (`8..60px`) + 5 档快选 (`10,18,28,44,60`，精确绑定 `eraser_radius`)。

use t3k_capture_markup::{
    LineStyle, MarkupColor, MarkupTool, PopupRect, StylePopoverType,
};
use t3k_graphics::vector_icons::{draw_custom_color_indicator, draw_preset_color_swatch};
use t3k_graphics::{
    ColorF, MonitorWorkArea, PointF, RectF, ThemePalette, d2d_ellipse,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::sync_selected_element_from_preferences;
use crate::capture::live_window::popover_types::{
    POPOVER_COLOR_PALETTE, PopoverHitAction, PopoverHitItem, PopupClickOutcome, SliderDragTarget,
    resolve_anchored_popup_rect,
};
use crate::capture::live_window::popover_widgets::{
    draw_capsule_switch_d2d, draw_checkmark_d2d, draw_line_style_preview_d2d,
    draw_polished_slider_d2d, draw_popover_divider_themed_d2d,
    draw_segmented_active_card_themed_d2d, draw_segmented_track_themed_d2d, draw_value_badge_d2d,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms, rect_f_to_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

const SHAPE_WIDTH_PRESETS: [i32; 5] = [1, 2, 4, 6, 10];
const TEXT_OUTLINE_WIDTHS: [i32; 4] = [1, 2, 3, 4];
const TEXT_BORDER_WIDTHS: [i32; 4] = [1, 2, 3, 5];
const TEXT_RADIUS_PRESETS: [i32; 4] = [0, 4, 8, 12];
const OPACITY_PRESETS: [u8; 5] = [20, 40, 60, 80, 100];
const EFFECT_BOX_PRESETS: [i32; 5] = [4, 8, 12, 18, 26];
const EFFECT_BRUSH_PRESETS: [i32; 5] = [12, 20, 28, 40, 56];
const ERASER_PRESETS: [i32; 5] = [10, 18, 28, 44, 60];

/// 文字描边专属 8 预设色板（[3.16] 修复因 `idx=0` 被 `Auto` 占用导致曜石黑 `#18181B` 丢失问题）：
/// 确保「雪瓷白 `#FFFFFF`」与「曜石黑 `#18181B`」双核心反差描边色与 6 主色同时在线！
pub const TEXT_OUTLINE_COLOR_PALETTE: [MarkupColor; 8] = [
    MarkupColor::rgba(239, 68, 68, 255),   // 珊瑚绯红 #EF4444
    MarkupColor::rgba(249, 115, 22, 255),  // 暖日橙   #F97316
    MarkupColor::rgba(245, 158, 11, 255),  // 琥珀金   #F59E0B
    MarkupColor::rgba(16, 185, 129, 255),  // 翡翠绿   #10B981
    MarkupColor::rgba(59, 130, 246, 255),  // 皇家蓝   #3B82F6
    MarkupColor::rgba(139, 92, 246, 255),  // 丁香紫   #8B5CF6
    MarkupColor::rgba(255, 255, 255, 255), // 雪瓷白   #FFFFFF
    MarkupColor::rgba(24, 24, 27, 255),    // 曜石黑   #18181B
];

/// 将向后兼容的旧 `StylePopoverType` 变体映射为规范的 8 类之一。
#[inline]
pub fn canonical_style_popover(kind: StylePopoverType) -> StylePopoverType {
    match kind {
        StylePopoverType::TextStyle => StylePopoverType::TextColor,
        StylePopoverType::ArrowAppearance => StylePopoverType::ShapeBorder,
        StylePopoverType::BeautyShell => StylePopoverType::ShapeBorder,
        StylePopoverType::NumberFormat => StylePopoverType::ShapeFill,
        other => other,
    }
}

pub fn style_popover_is_enabled(ov: &CaptureOverlayMultiMonitor, kind: StylePopoverType) -> bool {
    let p = &ov.preferences;
    let curved = p.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);
    match canonical_style_popover(kind) {
        StylePopoverType::ShapeBorder => p.current_shape_border_enabled,
        StylePopoverType::ShapeFill => p.current_fill_mode,
        StylePopoverType::TextColor => true,
        StylePopoverType::TextOutline => p.current_text_outline,
        StylePopoverType::TextBoxBorder => {
            if curved {
                p.current_curved_text_show_path
            } else {
                p.current_text_box_border
            }
        }
        StylePopoverType::TextBoxFill => p.current_text_box_fill,
        StylePopoverType::EffectBrushStyle | StylePopoverType::EraserStyle => true,
        _ => true,
    }
}

pub fn style_popover_active_color(
    ov: &CaptureOverlayMultiMonitor,
    kind: StylePopoverType,
) -> MarkupColor {
    let p = &ov.preferences;
    match canonical_style_popover(kind) {
        StylePopoverType::ShapeBorder | StylePopoverType::TextColor => p.current_color,
        StylePopoverType::ShapeFill => p.current_shape_fill_color,
        StylePopoverType::TextOutline => p.current_text_outline_color,
        StylePopoverType::TextBoxBorder => p.current_text_box_border_color,
        StylePopoverType::TextBoxFill => p.current_text_box_fill_color,
        _ => p.current_color,
    }
}

pub fn style_popover_title(ov: &CaptureOverlayMultiMonitor, kind: StylePopoverType) -> String {
    let i18n = OverlayI18n::global();
    let p = &ov.preferences;
    let curved = p.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);
    match canonical_style_popover(kind) {
        StylePopoverType::ShapeBorder => i18n.tr("图形边框", "Shape Border"),
        StylePopoverType::ShapeFill => i18n.tr("图形填充", "Shape Fill"),
        StylePopoverType::TextColor => i18n.tr("文字颜色", "Text Color"),
        StylePopoverType::TextOutline => i18n.tr("文字描边", "Text Outline"),
        StylePopoverType::TextBoxBorder => {
            if curved {
                i18n.tr("曲线底线", "Curve Path Line")
            } else {
                i18n.tr("文字外框", "Text Box Border")
            }
        }
        StylePopoverType::TextBoxFill => i18n.tr("背景填充", "Text Background"),
        StylePopoverType::EffectBrushStyle => {
            if p.effect_freehand_mode {
                i18n.tr("自由涂抹笔刷", "Freehand Brush")
            } else if ov.active_tool == Some(MarkupTool::Blur) || p.current_mosaic_type == 1 {
                i18n.tr("高斯模糊强度", "Gaussian Blur Strength")
            } else if ov.active_tool == Some(MarkupTool::Inpaint) {
                i18n.tr("智能消除半径", "Inpaint Radius")
            } else {
                i18n.tr("马赛克粒度", "Mosaic Strength")
            }
        }
        StylePopoverType::EraserStyle => i18n.tr("橡皮擦半径", "Eraser Radius"),
        _ => i18n.tr("样式设置", "Style"),
    }
}

/// 计算样式微面板矩形与全部交互热区（纯几何 SSOT，供渲染、命中、单测共享）。
pub fn layout_style_popover(
    ov: &CaptureOverlayMultiMonitor,
    raw_kind: StylePopoverType,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let kind = canonical_style_popover(raw_kind);
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let p = &ov.preferences;
    let i18n = OverlayI18n::global();
    let curved = p.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);

    let (w, h) = match kind {
        StylePopoverType::ShapeBorder => (224.0 * scale, 194.0 * scale),
        StylePopoverType::ShapeFill
        | StylePopoverType::TextColor
        | StylePopoverType::TextBoxFill
        | StylePopoverType::TextOutline => (224.0 * scale, 158.0 * scale),
        StylePopoverType::TextBoxBorder => {
            if curved {
                (224.0 * scale, 194.0 * scale)
            } else {
                (224.0 * scale, 230.0 * scale)
            }
        }
        StylePopoverType::EffectBrushStyle => (232.0 * scale, 152.0 * scale),
        StylePopoverType::EraserStyle => (228.0 * scale, 118.0 * scale),
        _ => (224.0 * scale, 158.0 * scale),
    };

    let pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );
    let mut hits = Vec::new();
    let pad = 12.0 * scale;
    let inner_w = w - pad * 2.0;

    // 1. 顶部开关 Switch（TextColor / EffectBrushStyle / EraserStyle 无开关）
    if matches!(
        kind,
        StylePopoverType::ShapeBorder
            | StylePopoverType::ShapeFill
            | StylePopoverType::TextOutline
            | StylePopoverType::TextBoxBorder
            | StylePopoverType::TextBoxFill
    ) {
        let sw_rc = RectF::from_xywh(
            pr.right - pad - 34.0 * scale,
            pr.top + 11.0 * scale,
            34.0 * scale,
            19.0 * scale,
        );
        hits.push(PopoverHitItem::simple(
            sw_rc,
            PopoverHitAction::StyleToggleEnable(kind),
            "switch",
            style_popover_is_enabled(ov, kind),
        ));
    }

    // 2. EffectBrushStyle / EraserStyle 专属微面板（模式切换 + 连续滑块 + 5 档快选）
    if matches!(
        kind,
        StylePopoverType::EffectBrushStyle | StylePopoverType::EraserStyle
    ) {
        let mut cur_y = pr.top + 40.0 * scale;
        if kind == StylePopoverType::EffectBrushStyle {
            let mode_h = 26.0 * scale;
            let half = inner_w * 0.5;
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(pr.left + pad, cur_y, half, mode_h),
                PopoverHitAction::StylePickEffectMode(false),
                i18n.tr("矩形框选", "Box"),
                !p.effect_freehand_mode,
            ));
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(pr.left + pad + half, cur_y, half, mode_h),
                PopoverHitAction::StylePickEffectMode(true),
                i18n.tr("自由涂抹", "Brush"),
                p.effect_freehand_mode,
            ));
            cur_y += mode_h + 12.0 * scale;
        }

        let (min_v, max_v, cur_v, presets) = if kind == StylePopoverType::EraserStyle {
            (8, 60, p.eraser_radius.clamp(8, 60), ERASER_PRESETS)
        } else if p.effect_freehand_mode {
            (8, 64, p.effect_brush_width.clamp(8, 64), EFFECT_BRUSH_PRESETS)
        } else {
            (2, 32, p.current_stroke_width.clamp(2, 32), EFFECT_BOX_PRESETS)
        };

        let slider_rc = RectF::from_xywh(pr.left + pad, cur_y, inner_w, 24.0 * scale);
        hits.push(PopoverHitItem::simple(
            slider_rc,
            PopoverHitAction::StyleSliderTrack {
                kind,
                min: min_v,
                max: max_v,
            },
            format!("{cur_v}px"),
            false,
        ));
        cur_y += 32.0 * scale;

        let seg_h = 26.0 * scale;
        let seg_w = inner_w / (presets.len() as f32);
        for (i, &val) in presets.iter().enumerate() {
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(pr.left + pad + (i as f32) * seg_w, cur_y, seg_w, seg_h),
                PopoverHitAction::StylePickWidth(kind, val),
                format!("{val}"),
                cur_v == val,
            ));
        }
        return (pr, hits);
    }

    // 3. 2x5 色盘网格（TextOutline 首格为 Auto 反色环 + 8 预设色 + 第 10 格彩虹自定义色轮；其余 9 预设色 + 第 10 格自定义色轮）
    let active_col = style_popover_active_color(ov, kind);
    let sw_sz = 26.0 * scale;
    let gap_x = (inner_w - 5.0 * sw_sz) / 4.0;
    let gap_y = 8.0 * scale;
    let grid_top = pr.top + 44.0 * scale;

    for idx in 0..10usize {
        let row = idx / 5;
        let col = idx % 5;
        let sx = pr.left + pad + (col as f32) * (sw_sz + gap_x);
        let sy = grid_top + (row as f32) * (sw_sz + gap_y);
        let rc = RectF::from_xywh(sx, sy, sw_sz, sw_sz);

        if kind == StylePopoverType::TextOutline && idx == 0 {
            hits.push(PopoverHitItem::simple(
                rc,
                PopoverHitAction::StylePickAutoColor(kind),
                "A",
                active_col.is_auto(),
            ));
        } else if idx < 9 {
            let c = if kind == StylePopoverType::TextOutline {
                TEXT_OUTLINE_COLOR_PALETTE[idx - 1]
            } else {
                POPOVER_COLOR_PALETTE[idx]
            };
            let selected = !active_col.is_auto()
                && active_col.r == c.r
                && active_col.g == c.g
                && active_col.b == c.b;
            let mut item = PopoverHitItem::simple(
                rc,
                PopoverHitAction::StylePickColor(kind, c),
                "",
                selected,
            );
            item.swatch_color = Some(c);
            hits.push(item);
        } else {
            // 第 10 格：彩虹自定义取色器（务必加入 hits，点击唤起原生系统调色框！）
            let palette_slice: &[MarkupColor] = if kind == StylePopoverType::TextOutline {
                &TEXT_OUTLINE_COLOR_PALETTE
            } else {
                &POPOVER_COLOR_PALETTE
            };
            let is_custom_active = !active_col.is_auto()
                && !palette_slice.iter().any(|c| {
                    c.r == active_col.r && c.g == active_col.g && c.b == active_col.b
                });
            let mut item = PopoverHitItem::simple(
                rc,
                PopoverHitAction::StylePickCustomColor(kind),
                "custom",
                is_custom_active,
            );
            item.swatch_color = Some(active_col);
            hits.push(item);
        }
    }

    let mut cur_y = grid_top + 2.0 * sw_sz + gap_y + 14.0 * scale;
    let seg_h = 26.0 * scale;

    // 4. 底部属性分段条（按微面板类型 1:1 严格对齐 main）
    match kind {
        StylePopoverType::ShapeBorder => {
            // 5 档线型分段条
            let styles = [
                LineStyle::Solid,
                LineStyle::Dashed,
                LineStyle::Dotted,
                LineStyle::DashDot,
                LineStyle::Wavy,
            ];
            let cell_w = inner_w / (styles.len() as f32);
            for (i, ls) in styles.iter().enumerate() {
                hits.push(PopoverHitItem::simple(
                    RectF::from_xywh(pr.left + pad + (i as f32) * cell_w, cur_y, cell_w, seg_h),
                    PopoverHitAction::StylePickLineStyle(kind, *ls),
                    "",
                    p.current_line_style == *ls,
                ));
            }
            cur_y += seg_h + 10.0 * scale;
            // 5 档粗细圆点分段条
            let w_cell = inner_w / (SHAPE_WIDTH_PRESETS.len() as f32);
            for (i, &wv) in SHAPE_WIDTH_PRESETS.iter().enumerate() {
                hits.push(PopoverHitItem::simple(
                    RectF::from_xywh(pr.left + pad + (i as f32) * w_cell, cur_y, w_cell, seg_h),
                    PopoverHitAction::StylePickWidth(kind, wv),
                    format!("{wv}"),
                    p.current_stroke_width == wv,
                ));
            }
        }
        StylePopoverType::ShapeFill | StylePopoverType::TextColor | StylePopoverType::TextBoxFill => {
            let cur_pct = (((active_col.a as f32) * 100.0 / 255.0).round() as i32).clamp(10, 100);
            let cell_w = inner_w / (OPACITY_PRESETS.len() as f32);
            for (i, &pct) in OPACITY_PRESETS.iter().enumerate() {
                hits.push(PopoverHitItem::simple(
                    RectF::from_xywh(pr.left + pad + (i as f32) * cell_w, cur_y, cell_w, seg_h),
                    PopoverHitAction::StylePickOpacity(kind, pct),
                    format!("{pct}%"),
                    (cur_pct - pct as i32).abs() <= 6,
                ));
            }
        }
        StylePopoverType::TextOutline => {
            let cell_w = inner_w / (TEXT_OUTLINE_WIDTHS.len() as f32);
            for (i, &ow) in TEXT_OUTLINE_WIDTHS.iter().enumerate() {
                hits.push(PopoverHitItem::simple(
                    RectF::from_xywh(pr.left + pad + (i as f32) * cell_w, cur_y, cell_w, seg_h),
                    PopoverHitAction::StylePickWidth(kind, ow),
                    format!("{ow}px"),
                    p.current_outline_width == ow,
                ));
            }
        }
        StylePopoverType::TextBoxBorder => {
            let styles = [
                LineStyle::Solid,
                LineStyle::Dashed,
                LineStyle::Dotted,
                LineStyle::DashDot,
            ];
            let cur_ls = if curved {
                p.current_curved_text_path_style
            } else {
                p.current_text_box_border_style
            };
            let cell_w = inner_w / (styles.len() as f32);
            for (i, ls) in styles.iter().enumerate() {
                hits.push(PopoverHitItem::simple(
                    RectF::from_xywh(pr.left + pad + (i as f32) * cell_w, cur_y, cell_w, seg_h),
                    PopoverHitAction::StylePickLineStyle(kind, *ls),
                    "",
                    cur_ls == *ls,
                ));
            }
            cur_y += seg_h + 10.0 * scale;
            if curved {
                hits.push(PopoverHitItem::simple(
                    RectF::from_xywh(pr.left + pad, cur_y, inner_w, seg_h),
                    PopoverHitAction::StyleToggleCurvedDots,
                    i18n.tr("显示曲线两端圆点", "Show Curve Endpoint Dots"),
                    p.current_curved_text_show_end_dots,
                ));
            } else {
                let w_cell = inner_w / (TEXT_BORDER_WIDTHS.len() as f32);
                for (i, &bw) in TEXT_BORDER_WIDTHS.iter().enumerate() {
                    hits.push(PopoverHitItem::simple(
                        RectF::from_xywh(pr.left + pad + (i as f32) * w_cell, cur_y, w_cell, seg_h),
                        PopoverHitAction::StylePickWidth(kind, bw),
                        format!("{bw}px"),
                        (p.current_text_box_border_width - bw as f32).abs() < 0.5,
                    ));
                }
                cur_y += seg_h + 10.0 * scale;
                let r_cell = inner_w / (TEXT_RADIUS_PRESETS.len() as f32);
                for (i, &rv) in TEXT_RADIUS_PRESETS.iter().enumerate() {
                    hits.push(PopoverHitItem::simple(
                        RectF::from_xywh(pr.left + pad + (i as f32) * r_cell, cur_y, r_cell, seg_h),
                        PopoverHitAction::StylePickRadius(kind, rv as f32),
                        format!("R{rv}"),
                        (p.current_text_box_corner_radius - rv as f32).abs() < 0.5,
                    ));
                }
            }
        }
        _ => {}
    }

    (pr, hits)
}

/// 绘制样式微面板内容（玻璃底板由 `popovers.rs` 统一绘制）。
#[allow(clippy::too_many_arguments)]
pub fn draw_style_popover_content_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    ov: &CaptureOverlayMultiMonitor,
    raw_kind: StylePopoverType,
    panel_local: RectF,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
) {
    let kind = canonical_style_popover(raw_kind);
    let pad = 12.0 * scale;
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };

    // 标题行
    let title = style_popover_title(ov, kind);
    let title_font_px = (12.5 * scale).max(11.8);
    let seg_font_px = (11.8 * scale).max(11.8);
    let body_font_px = (12.0 * scale).max(11.8);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &title,
        RectF::new(
            panel_local.left + pad,
            panel_local.top + 8.0 * scale,
            panel_local.right - 66.0 * scale,
            panel_local.top + 32.0 * scale,
        ),
        palette.primary_text,
        title_font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );

    // 右上角数值 / HEX 徽章（[3.16] 悬停色点实时展示悬停色值；所有样式面板均提供直观值徽章且与 Switch 零冲突）
    let has_top_switch = matches!(
        kind,
        StylePopoverType::ShapeBorder
            | StylePopoverType::ShapeFill
            | StylePopoverType::TextOutline
            | StylePopoverType::TextBoxBorder
            | StylePopoverType::TextBoxFill
    );
    let hovered_color_badge: Option<String> = hits.iter().find_map(|h| {
        if !h.rect.contains_point(cursor_pt) {
            return None;
        }
        match h.action {
            PopoverHitAction::StylePickAutoColor(_) => Some("AUTO".to_string()),
            PopoverHitAction::StylePickColor(_, c) => {
                Some(format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b))
            }
            _ => None,
        }
    });
    let header_badge_text: Option<String> = hovered_color_badge.or_else(|| {
        match kind {
            StylePopoverType::TextColor => {
                let c = ov.preferences.current_color;
                Some(format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b))
            }
            StylePopoverType::TextOutline => {
                let c = ov.preferences.current_text_outline_color;
                if c.is_auto() {
                    Some("AUTO".to_string())
                } else {
                    Some(format!("{}px", ov.preferences.current_outline_width.clamp(1, 8)))
                }
            }
            StylePopoverType::ShapeBorder => {
                Some(format!("{}px", ov.preferences.current_stroke_width.clamp(1, 30)))
            }
            StylePopoverType::ShapeFill => {
                let pct = (((ov.preferences.current_shape_fill_color.a as f32) * 100.0 / 255.0)
                    .round() as i32)
                    .clamp(10, 100);
                Some(format!("{pct}%"))
            }
            StylePopoverType::TextBoxFill => {
                let pct = (((ov.preferences.current_text_box_fill_color.a as f32) * 100.0 / 255.0)
                    .round() as i32)
                    .clamp(10, 100);
                Some(format!("{pct}%"))
            }
            StylePopoverType::TextBoxBorder => {
                let bw = ov.preferences.current_text_box_border_width.round() as i32;
                Some(format!("{bw}px"))
            }
            StylePopoverType::EffectBrushStyle | StylePopoverType::EraserStyle => {
                let val = if kind == StylePopoverType::EraserStyle {
                    ov.preferences.eraser_radius.clamp(8, 60)
                } else if ov.preferences.effect_freehand_mode {
                    ov.preferences.effect_brush_width.clamp(8, 64)
                } else {
                    ov.preferences.current_stroke_width.clamp(2, 32)
                };
                Some(format!("{val}px"))
            }
            _ => None,
        }
    });
    if let Some(badge) = header_badge_text {
        let badge_w = if badge.starts_with('#') {
            62.0 * scale
        } else {
            46.0 * scale
        };
        let badge_right = if has_top_switch {
            panel_local.right - pad - 40.0 * scale
        } else {
            panel_local.right - pad
        };
        draw_value_badge_d2d(
            gfx,
            rt,
            RectF::from_xywh(
                badge_right - badge_w,
                panel_local.top + 10.0 * scale,
                badge_w,
                20.0 * scale,
            ),
            &badge,
            scale,
            palette,
        );
    }

    draw_popover_divider_themed_d2d(
        rt,
        panel_local.left + pad,
        panel_local.right - pad,
        panel_local.top + 36.0 * scale,
        scale,
        palette,
    );

    // 分段轨道背景检测
    let draw_seg_track_for = |pred: &dyn Fn(&PopoverHitAction) -> bool| {
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        let mut count = 0usize;
        for h in hits {
            if pred(&h.action) {
                let l = to_local(h.rect);
                min_x = min_x.min(l.left);
                min_y = min_y.min(l.top);
                max_x = max_x.max(l.right);
                max_y = max_y.max(l.bottom);
                count += 1;
            }
        }
        if count >= 2 {
            draw_segmented_track_themed_d2d(
                rt,
                RectF::new(min_x, min_y, max_x, max_y),
                7.0 * scale,
                scale,
                palette,
            );
        }
    };
    draw_seg_track_for(&|a| matches!(a, PopoverHitAction::StylePickEffectMode(_)));
    draw_seg_track_for(&|a| matches!(a, PopoverHitAction::StylePickLineStyle(_, _)));
    draw_seg_track_for(&|a| matches!(a, PopoverHitAction::StylePickWidth(_, _)));
    draw_seg_track_for(&|a| matches!(a, PopoverHitAction::StylePickOpacity(_, _)));
    draw_seg_track_for(&|a| matches!(a, PopoverHitAction::StylePickRadius(_, _)));

    let width_total = hits
        .iter()
        .filter(|h| matches!(h.action, PopoverHitAction::StylePickWidth(_, _)))
        .count();
    let mut width_ordinal = 0usize;

    for h in hits {
        let local_rc = to_local(h.rect);
        let hovered = h.rect.contains_point(cursor_pt);
        match &h.action {
            PopoverHitAction::StyleToggleEnable(_) => {
                draw_capsule_switch_d2d(rt, local_rc, h.is_selected, hovered, scale, palette);
            }
            PopoverHitAction::StylePickAutoColor(_) => {
                // 黑白自适应反差双拼环（左曜石黑 + 右纯白 + 清晰外边 + 选中态主题蓝光环），兼容深浅/毛玻璃/高对比度
                let cx = (local_rc.left + local_rc.right) * 0.5;
                let cy = (local_rc.top + local_rc.bottom) * 0.5;
                let r = (if h.is_selected { 9.0 } else { 10.0 }) * scale;
                let left_clip = rect_f_to_d2d(RectF::new(cx - r - 1.0, cy - r - 1.0, cx, cy + r + 1.0));
                let right_clip = rect_f_to_d2d(RectF::new(cx, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0));
                let circle = d2d_ellipse(PointF::new(cx, cy), r, r);
                if let (Ok(dark_br), Ok(light_br)) = unsafe {
                    (
                        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0x0F172A, 1.0)), None),
                        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::WHITE), None),
                    )
                } {
                    unsafe {
                        rt.PushAxisAlignedClip(
                            &left_clip,
                            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        rt.FillEllipse(&circle, &dark_br);
                        rt.PopAxisAlignedClip();
                        rt.PushAxisAlignedClip(
                            &right_clip,
                            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        rt.FillEllipse(&circle, &light_br);
                        rt.PopAxisAlignedClip();
                    }
                }
                let rim_col = if palette.is_high_contrast {
                    palette.panel_border
                } else if palette.is_dark {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.42)
                } else {
                    ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.34)
                };
                if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
                    unsafe {
                        rt.DrawEllipse(&circle, &rb, (1.0 * scale).max(1.0), None);
                    }
                }
                if h.is_selected
                    && let Ok(ring) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    unsafe {
                        rt.DrawEllipse(
                            &d2d_ellipse(PointF::new(cx, cy), 11.8 * scale, 11.8 * scale),
                            &ring,
                            1.8 * scale,
                            None,
                        );
                    }
                }
            }
            PopoverHitAction::StylePickColor(_, col) => {
                draw_preset_color_swatch(
                    rt,
                    local_rc,
                    col.to_color_f(),
                    scale * 0.96,
                    h.is_selected || hovered,
                    None,
                );
            }
            PopoverHitAction::StylePickCustomColor(_) => {
                let col = h.swatch_color.unwrap_or(ov.preferences.current_color);
                draw_custom_color_indicator(
                    rt,
                    local_rc,
                    col.to_color_f(),
                    scale * 0.96,
                    palette.is_dark,
                    h.is_selected,
                );
            }
            PopoverHitAction::StylePickLineStyle(_, ls) => {
                let inner = local_rc.inset(2.0 * scale, 2.0 * scale);
                if h.is_selected {
                    draw_segmented_active_card_themed_d2d(rt, inner, 5.5 * scale, scale, palette);
                } else if hovered
                    && let Ok(hb) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(inner), 5.5 * scale),
                            &hb,
                        );
                    }
                }
                let fg = if h.is_selected {
                    palette.accent_text
                } else {
                    palette.secondary_text
                };
                draw_line_style_preview_d2d(gfx, rt, inner.inset(3.0 * scale, 2.0 * scale), *ls, scale, fg);
            }
            PopoverHitAction::StylePickWidth(_, _) => {
                let inner = local_rc.inset(2.0 * scale, 2.0 * scale);
                if h.is_selected {
                    draw_segmented_active_card_themed_d2d(rt, inner, 5.5 * scale, scale, palette);
                } else if hovered
                    && let Ok(hb) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(inner), 5.5 * scale),
                            &hb,
                        );
                    }
                }
                let fg = if h.is_selected {
                    palette.accent_text
                } else {
                    palette.secondary_text
                };
                let frac = if width_total > 1 {
                    (width_ordinal as f32) / ((width_total - 1) as f32)
                } else {
                    0.5
                };
                width_ordinal += 1;
                let dot_r = (2.1 + frac * 3.8) * scale;
                let cx = (inner.left + inner.right) * 0.5;
                let cy = (inner.top + inner.bottom) * 0.5;
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fg), None) } {
                    unsafe {
                        rt.FillEllipse(&d2d_ellipse(PointF::new(cx, cy), dot_r, dot_r), &br);
                    }
                }
            }
            PopoverHitAction::StylePickOpacity(_, _)
            | PopoverHitAction::StylePickRadius(_, _)
            | PopoverHitAction::StylePickEffectMode(_) => {
                let inner = local_rc.inset(2.0 * scale, 2.0 * scale);
                if h.is_selected {
                    draw_segmented_active_card_themed_d2d(rt, inner, 5.5 * scale, scale, palette);
                } else if hovered
                    && let Ok(hb) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(inner), 5.5 * scale),
                            &hb,
                        );
                    }
                }
                let fg = if h.is_selected {
                    palette.accent_text
                } else {
                    palette.secondary_text
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    inner,
                    fg,
                    seg_font_px,
                    if h.is_selected {
                        TextWeight::SemiBold
                    } else {
                        TextWeight::Medium
                    },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        ..Default::default()
                    },
                );
            }
            PopoverHitAction::StyleToggleCurvedDots => {
                let bg = if h.is_selected {
                    palette.accent_soft_bg
                } else if hovered {
                    palette.hover_bg
                } else {
                    ColorF::rgba(0.0, 0.0, 0.0, 0.0)
                };
                if bg.a > 0.01
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(local_rc), 6.0 * scale),
                            &br,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(
                        local_rc.left + 8.0 * scale,
                        local_rc.top,
                        local_rc.right - 22.0 * scale,
                        local_rc.bottom,
                    ),
                    if h.is_selected {
                        palette.accent_text
                    } else {
                        palette.primary_text
                    },
                    body_font_px,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        ..Default::default()
                    },
                );
                if h.is_selected {
                    draw_checkmark_d2d(
                        gfx,
                        rt,
                        local_rc.right - 12.0 * scale,
                        (local_rc.top + local_rc.bottom) * 0.5,
                        scale,
                        palette.accent_text,
                    );
                }
            }
            PopoverHitAction::StyleSliderTrack { kind: sk, min, max } => {
                let val = if *sk == StylePopoverType::EraserStyle {
                    ov.preferences.eraser_radius.clamp(*min, *max)
                } else if ov.preferences.effect_freehand_mode {
                    ov.preferences.effect_brush_width.clamp(*min, *max)
                } else {
                    ov.preferences.current_stroke_width.clamp(*min, *max)
                };
                let ratio = if *max > *min {
                    ((val - *min) as f32 / (*max - *min) as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                draw_polished_slider_d2d(rt, local_rc, ratio, hovered, scale, palette);
            }
            _ => {}
        }
    }
}

/// 提交样式微面板内的某项点击（保持微面板打开以便连续试色，支持防双关保护）。
pub fn apply_style_popover_action(
    ov: &mut CaptureOverlayMultiMonitor,
    action: &PopoverHitAction,
    hit_rect: RectF,
    click_x: f32,
) -> PopupClickOutcome {
    let i18n = OverlayI18n::global();
    let curved =
        ov.preferences.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);

    match *action {
        PopoverHitAction::StyleToggleEnable(raw_kind) => {
            let kind = canonical_style_popover(raw_kind);
            let next_on = !style_popover_is_enabled(ov, kind);
            match kind {
                StylePopoverType::ShapeBorder => {
                    ov.preferences.current_shape_border_enabled = next_on;
                    if !next_on && !ov.preferences.current_fill_mode {
                        // 1:1 防双关隐形保护
                        ov.preferences.current_fill_mode = true;
                        ov.loupe_toast_text = i18n.tr(
                            "已关闭边框，自动开启填充以防图形隐形",
                            "Border OFF - Fill auto-enabled",
                        );
                        ov.loupe_toast_until_ms = now_epoch_ms() + 1800;
                    }
                    ov.preferences.commit_active_to_slots();
                }
                StylePopoverType::ShapeFill => {
                    ov.preferences.current_fill_mode = next_on;
                    if !next_on && !ov.preferences.current_shape_border_enabled {
                        ov.preferences.current_shape_border_enabled = true;
                        ov.loupe_toast_text = i18n.tr(
                            "已关闭填充，自动开启边框以防图形隐形",
                            "Fill OFF - Border auto-enabled",
                        );
                        ov.loupe_toast_until_ms = now_epoch_ms() + 1800;
                    }
                    ov.preferences.commit_active_to_slots();
                }
                StylePopoverType::TextOutline => {
                    ov.preferences.current_text_outline = next_on;
                }
                StylePopoverType::TextBoxBorder => {
                    if curved {
                        ov.preferences.current_curved_text_show_path = next_on;
                    } else {
                        ov.preferences.current_text_box_border = next_on;
                    }
                }
                StylePopoverType::TextBoxFill => {
                    ov.preferences.current_text_box_fill = next_on;
                }
                _ => {}
            }
            sync_selected_element_from_preferences(ov);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickAutoColor(raw_kind) => {
            if canonical_style_popover(raw_kind) == StylePopoverType::TextOutline {
                ov.preferences.current_text_outline = true;
                ov.preferences.current_text_outline_color = MarkupColor::AUTO;
                sync_selected_element_from_preferences(ov);
            }
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickColor(raw_kind, col) => {
            let kind = canonical_style_popover(raw_kind);
            apply_color_to_style_channel(ov, kind, col, true);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickCustomColor(raw_kind) => {
            PopupClickOutcome::RequestCustomColor(canonical_style_popover(raw_kind))
        }
        PopoverHitAction::StylePickLineStyle(raw_kind, ls) => {
            let kind = canonical_style_popover(raw_kind);
            if kind == StylePopoverType::ShapeBorder {
                ov.preferences.current_line_style = ls;
                ov.preferences.current_shape_border_enabled = true;
                ov.preferences.commit_active_to_slots();
            } else if kind == StylePopoverType::TextBoxBorder {
                if curved {
                    ov.preferences.current_curved_text_show_path = true;
                    ov.preferences.current_curved_text_path_style = ls;
                } else {
                    ov.preferences.current_text_box_border = true;
                    ov.preferences.current_text_box_border_style = ls;
                }
            }
            sync_selected_element_from_preferences(ov);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickWidth(raw_kind, wv) => {
            let kind = canonical_style_popover(raw_kind);
            match kind {
                StylePopoverType::ShapeBorder => {
                    ov.preferences.current_stroke_width = wv.clamp(1, 30);
                    ov.preferences.current_shape_border_width = wv.clamp(1, 30);
                    ov.preferences.current_shape_border_enabled = true;
                    ov.preferences.commit_active_to_slots();
                }
                StylePopoverType::TextOutline => {
                    ov.preferences.current_outline_width = wv.clamp(1, 8);
                    ov.preferences.current_text_outline = true;
                }
                StylePopoverType::TextBoxBorder => {
                    ov.preferences.current_text_box_border_width = wv.clamp(1, 8) as f32;
                    ov.preferences.current_text_box_border = true;
                }
                StylePopoverType::EffectBrushStyle => {
                    if ov.preferences.effect_freehand_mode {
                        ov.preferences.effect_brush_width = wv.clamp(8, 64);
                    } else {
                        ov.preferences.current_stroke_width = wv.clamp(2, 32);
                        ov.preferences.commit_active_to_slots();
                    }
                }
                StylePopoverType::EraserStyle => {
                    ov.preferences.eraser_radius = wv.clamp(8, 60);
                }
                _ => {}
            }
            sync_selected_element_from_preferences(ov);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickOpacity(raw_kind, pct) => {
            let kind = canonical_style_popover(raw_kind);
            let alpha = ((pct as f32 * 255.0 / 100.0).round() as i32).clamp(26, 255) as u8;
            match kind {
                StylePopoverType::ShapeFill => {
                    ov.preferences.current_shape_fill_color.a = alpha;
                    ov.preferences.current_fill_mode = true;
                    ov.preferences.commit_active_to_slots();
                }
                StylePopoverType::TextColor => {
                    ov.preferences.current_color.a = alpha;
                    ov.preferences.commit_active_to_slots();
                }
                StylePopoverType::TextBoxFill => {
                    ov.preferences.current_text_box_fill_color.a = alpha;
                    ov.preferences.current_text_box_fill = true;
                }
                _ => {}
            }
            sync_selected_element_from_preferences(ov);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickRadius(raw_kind, rad) => {
            if canonical_style_popover(raw_kind) == StylePopoverType::TextBoxBorder {
                ov.preferences.current_text_box_corner_radius = rad.clamp(0.0, 24.0);
                ov.preferences.current_text_box_border = true;
                sync_selected_element_from_preferences(ov);
            }
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StyleToggleCurvedDots => {
            ov.preferences.current_curved_text_show_end_dots =
                !ov.preferences.current_curved_text_show_end_dots;
            ov.preferences.current_curved_text_show_path = true;
            sync_selected_element_from_preferences(ov);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickEffectMode(freehand) => {
            ov.preferences.effect_freehand_mode = freehand;
            sync_selected_element_from_preferences(ov);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StyleSliderTrack { kind, min, max } => {
            apply_style_slider_at_x(ov, kind, hit_rect, min, max, click_x);
            PopupClickOutcome::StartedSliderDrag(SliderDragTarget::StylePopover {
                kind,
                track_rect: hit_rect,
                min,
                max,
            })
        }
        _ => PopupClickOutcome::Consumed,
    }
}

/// 将选定颜色写回对应属性微面板通道（供色点点击与原生系统取色框回调共享）。
pub fn apply_color_to_style_channel(
    ov: &mut CaptureOverlayMultiMonitor,
    raw_kind: StylePopoverType,
    col: MarkupColor,
    preserve_alpha: bool,
) {
    let kind = canonical_style_popover(raw_kind);
    let cur = style_popover_active_color(ov, kind);
    let keep_a = if preserve_alpha && !cur.is_auto() && cur.a > 0 {
        cur.a
    } else if col.a > 0 {
        col.a
    } else {
        255
    };
    let next_col = MarkupColor::rgba(col.r, col.g, col.b, keep_a);
    let curved =
        ov.preferences.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);

    match kind {
        StylePopoverType::ShapeBorder => {
            ov.preferences.current_color = next_col;
            ov.preferences.current_shape_border_enabled = true;
            ov.preferences.commit_active_to_slots();
        }
        StylePopoverType::ShapeFill => {
            ov.preferences.current_shape_fill_color = next_col;
            ov.preferences.current_fill_mode = true;
            ov.preferences.commit_active_to_slots();
        }
        StylePopoverType::TextColor => {
            ov.preferences.current_color = next_col;
            ov.preferences.commit_active_to_slots();
        }
        StylePopoverType::TextOutline => {
            ov.preferences.current_text_outline = true;
            ov.preferences.current_text_outline_color = MarkupColor::rgba(col.r, col.g, col.b, 255);
            if ov.preferences.current_outline_width <= 0 {
                ov.preferences.current_outline_width = 2;
            }
        }
        StylePopoverType::TextBoxBorder => {
            ov.preferences.current_text_box_border_color =
                MarkupColor::rgba(col.r, col.g, col.b, 255);
            if curved {
                ov.preferences.current_curved_text_show_path = true;
            } else {
                ov.preferences.current_text_box_border = true;
            }
        }
        StylePopoverType::TextBoxFill => {
            ov.preferences.current_text_box_fill = true;
            ov.preferences.current_text_box_fill_color = next_col;
        }
        _ => {
            ov.preferences.current_color = next_col;
            ov.preferences.commit_active_to_slots();
        }
    }
    sync_selected_element_from_preferences(ov);
}

/// 连续拖拽更新 `EffectBrushStyle` / `EraserStyle` 内嵌滑块（1:1 绑定 `eraser_radius` / `effect_brush_width` / 强度）。
pub fn apply_style_slider_at_x(
    ov: &mut CaptureOverlayMultiMonitor,
    kind: StylePopoverType,
    track_rect: RectF,
    min: i32,
    max: i32,
    x: f32,
) {
    let w = (track_rect.width()).max(1.0);
    let ratio = ((x - track_rect.left) / w).clamp(0.0, 1.0);
    let val = (min as f32 + ratio * ((max - min) as f32))
        .round()
        .clamp(min as f32, max as f32) as i32;
    match canonical_style_popover(kind) {
        StylePopoverType::EraserStyle => {
            ov.preferences.eraser_radius = val.clamp(8, 60);
        }
        StylePopoverType::EffectBrushStyle => {
            if ov.preferences.effect_freehand_mode {
                ov.preferences.effect_brush_width = val.clamp(8, 64);
            } else {
                ov.preferences.current_stroke_width = val.clamp(2, 32);
                ov.preferences.commit_active_to_slots();
            }
            sync_selected_element_from_preferences(ov);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::RectF;

    #[test]
    fn text_outline_palette_contains_obsidian_black_white_and_auto() {
        let ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(300.0, 500.0, 336.0, 532.0);
        let (_, hits) = layout_style_popover(&ov, StylePopoverType::TextOutline, anchor, mon);

        let has_auto = hits
            .iter()
            .any(|h| matches!(h.action, PopoverHitAction::StylePickAutoColor(StylePopoverType::TextOutline)));
        let has_obsidian_black = hits.iter().any(|h| {
            matches!(
                h.action,
                PopoverHitAction::StylePickColor(StylePopoverType::TextOutline, c)
                    if c.r == 24 && c.g == 24 && c.b == 27
            )
        });
        let has_white = hits.iter().any(|h| {
            matches!(
                h.action,
                PopoverHitAction::StylePickColor(StylePopoverType::TextOutline, c)
                    if c.r == 255 && c.g == 255 && c.b == 255
            )
        });
        let has_custom = hits.iter().any(|h| {
            matches!(h.action, PopoverHitAction::StylePickCustomColor(StylePopoverType::TextOutline))
        });

        assert!(has_auto, "TextOutline must expose Auto contrast ring at slot 0");
        assert!(has_obsidian_black, "TextOutline must include Obsidian Black #18181B");
        assert!(has_white, "TextOutline must include White #FFFFFF");
        assert!(has_custom, "TextOutline must keep 10th custom rainbow color wheel");
    }
}

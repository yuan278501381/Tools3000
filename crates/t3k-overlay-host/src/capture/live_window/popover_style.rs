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
use t3k_graphics::vector_icons::draw_custom_color_indicator;
use t3k_graphics::{
    ColorF, MonitorWorkArea, PointF, RectF, ThemePalette, d2d_ellipse,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows_numerics::Vector2;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::apply_user_pref_edit;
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
    let p = ov.effective_preferences_for_ui();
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
    let p = ov.effective_preferences_for_ui();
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
    let p = ov.effective_preferences_for_ui();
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
    let p = ov.effective_preferences_for_ui();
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
    let ui_p = ov.effective_preferences_for_ui();
    let header_badge_text: Option<String> = hovered_color_badge.or_else(|| {
        match kind {
            StylePopoverType::TextColor => {
                let c = ui_p.current_color;
                Some(format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b))
            }
            StylePopoverType::TextOutline => {
                let c = ui_p.current_text_outline_color;
                if c.is_auto() {
                    Some("AUTO".to_string())
                } else {
                    Some(format!("{}px", ui_p.current_outline_width.clamp(1, 8)))
                }
            }
            StylePopoverType::ShapeBorder => {
                Some(format!("{}px", ui_p.current_stroke_width.clamp(1, 30)))
            }
            StylePopoverType::ShapeFill => {
                let pct = (((ui_p.current_shape_fill_color.a as f32) * 100.0 / 255.0)
                    .round() as i32)
                    .clamp(10, 100);
                Some(format!("{pct}%"))
            }
            StylePopoverType::TextBoxFill => {
                let pct = (((ui_p.current_text_box_fill_color.a as f32) * 100.0 / 255.0)
                    .round() as i32)
                    .clamp(10, 100);
                Some(format!("{pct}%"))
            }
            StylePopoverType::TextBoxBorder => {
                let bw = ui_p.current_text_box_border_width.round() as i32;
                Some(format!("{bw}px"))
            }
            StylePopoverType::EffectBrushStyle | StylePopoverType::EraserStyle => {
                let val = if kind == StylePopoverType::EraserStyle {
                    ui_p.eraser_radius.clamp(8, 60)
                } else if ui_p.effect_freehand_mode {
                    ui_p.effect_brush_width.clamp(8, 64)
                } else {
                    ui_p.current_stroke_width.clamp(2, 32)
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
                    ColorF::rgba(1.0, 1.0, 1.0, 0.48)
                } else {
                    ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.42)
                };
                if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
                    unsafe {
                        rt.DrawEllipse(&circle, &rb, (1.1 * scale).max(1.0), None);
                    }
                }
                if h.is_selected {
                    let gap_c = swatch_separator_ring_color(palette);
                    let outer_c = swatch_focus_outer_ring_color(palette);
                    if let Ok(gb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(gap_c), None) } {
                        unsafe {
                            rt.DrawEllipse(
                                &d2d_ellipse(PointF::new(cx, cy), r + 0.9 * scale, r + 0.9 * scale),
                                &gb,
                                (1.5 * scale).max(1.3),
                                None,
                            );
                        }
                    }
                    if let Ok(ring) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(outer_c), None) } {
                        unsafe {
                            rt.DrawEllipse(
                                &d2d_ellipse(PointF::new(cx, cy), r + 2.55 * scale, r + 2.55 * scale),
                                &ring,
                                (2.0 * scale).max(1.8),
                                None,
                            );
                        }
                    }
                } else if hovered {
                    let hc = swatch_hover_ring_color(palette);
                    if let Ok(hb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(hc), None) } {
                        unsafe {
                            rt.DrawEllipse(
                                &d2d_ellipse(PointF::new(cx, cy), r + 1.8 * scale, r + 1.8 * scale),
                                &hb,
                                (1.3 * scale).max(1.1),
                                None,
                            );
                        }
                    }
                }
            }
            PopoverHitAction::StylePickColor(_, col) => {
                draw_high_contrast_swatch_d2d(
                    gfx,
                    rt,
                    local_rc,
                    col.to_color_f(),
                    scale,
                    h.is_selected,
                    hovered,
                    true,
                    palette,
                );
            }
            PopoverHitAction::StylePickCustomColor(_) => {
                let col = h.swatch_color.unwrap_or(ov.preferences.current_color);
                draw_high_contrast_custom_palette_d2d(
                    gfx,
                    rt,
                    local_rc,
                    col.to_color_f(),
                    scale,
                    h.is_selected,
                    hovered,
                    true,
                    palette,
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
                if h.is_selected
                    && let Ok(halo) = unsafe {
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(palette.accent.with_alpha(if palette.is_dark { 0.34 } else { 0.22 })),
                            None,
                        )
                    }
                {
                    unsafe {
                        rt.FillEllipse(
                            &d2d_ellipse(PointF::new(cx, cy), dot_r + 2.2 * scale, dot_r + 2.2 * scale),
                            &halo,
                        );
                    }
                }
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
                if h.is_selected {
                    draw_selected_row_chrome_d2d(rt, local_rc, 6.0 * scale, scale, palette);
                } else if hovered
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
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
                    ui_p.eraser_radius.clamp(*min, *max)
                } else if ui_p.effect_freehand_mode {
                    ui_p.effect_brush_width.clamp(*min, *max)
                } else {
                    ui_p.current_stroke_width.clamp(*min, *max)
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
    let ui_p = ov.effective_preferences_for_ui().into_owned();
    let curved =
        ui_p.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);

    match *action {
        PopoverHitAction::StyleToggleEnable(raw_kind) => {
            let kind = canonical_style_popover(raw_kind);
            let next_on = !style_popover_is_enabled(ov, kind);
            let mut toast_msg: Option<String> = None;
            apply_user_pref_edit(ov, false, |p| match kind {
                StylePopoverType::ShapeBorder => {
                    p.current_shape_border_enabled = next_on;
                    if !next_on && !p.current_fill_mode {
                        p.current_fill_mode = true;
                        toast_msg = Some(i18n.tr(
                            "已关闭边框，自动开启填充以防图形隐形",
                            "Border OFF - Fill auto-enabled",
                        ));
                    }
                }
                StylePopoverType::ShapeFill => {
                    p.current_fill_mode = next_on;
                    if !next_on && !p.current_shape_border_enabled {
                        p.current_shape_border_enabled = true;
                        toast_msg = Some(i18n.tr(
                            "已关闭填充，自动开启边框以防图形隐形",
                            "Fill OFF - Border auto-enabled",
                        ));
                    }
                }
                StylePopoverType::TextOutline => p.current_text_outline = next_on,
                StylePopoverType::TextBoxBorder => {
                    if curved {
                        p.current_curved_text_show_path = next_on;
                    } else {
                        p.current_text_box_border = next_on;
                    }
                }
                StylePopoverType::TextBoxFill => p.current_text_box_fill = next_on,
                _ => {}
            });
            if let Some(msg) = toast_msg {
                ov.loupe_toast_text = msg;
                ov.loupe_toast_until_ms = now_epoch_ms() + 1800;
            }
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickAutoColor(raw_kind) => {
            if canonical_style_popover(raw_kind) == StylePopoverType::TextOutline {
                apply_user_pref_edit(ov, false, |p| {
                    p.current_text_outline = true;
                    p.current_text_outline_color = MarkupColor::AUTO;
                });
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
            apply_user_pref_edit(ov, false, |p| {
                if kind == StylePopoverType::ShapeBorder {
                    p.current_line_style = ls;
                    p.current_shape_border_enabled = true;
                } else if kind == StylePopoverType::TextBoxBorder {
                    if curved {
                        p.current_curved_text_show_path = true;
                        p.current_curved_text_path_style = ls;
                    } else {
                        p.current_text_box_border = true;
                        p.current_text_box_border_style = ls;
                    }
                }
            });
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickWidth(raw_kind, wv) => {
            let kind = canonical_style_popover(raw_kind);
            if kind == StylePopoverType::EraserStyle {
                let rad = wv.clamp(8, 60);
                ov.preferences.eraser_radius = rad;
                ov.preferences.profile_for_mut(MarkupTool::Eraser).stroke_width = rad;
                if ov.preferences.current_tool == MarkupTool::Eraser {
                    ov.preferences.current_stroke_width = rad;
                }
                ov.sync_toolbar_ui_preferences();
                ov.mark_prefs_dirty(now_epoch_ms());
                return PopupClickOutcome::Consumed;
            }
            apply_user_pref_edit(ov, false, |p| match kind {
                StylePopoverType::ShapeBorder => {
                    p.set_current_stroke_width(wv.clamp(1, 12));
                    p.current_shape_border_enabled = true;
                }
                StylePopoverType::TextOutline => {
                    p.current_outline_width = wv.clamp(1, 8);
                    p.current_text_outline = true;
                }
                StylePopoverType::TextBoxBorder => {
                    p.current_text_box_border_width = wv.clamp(1, 8) as f32;
                    p.current_text_box_border = true;
                }
                StylePopoverType::EffectBrushStyle => {
                    if ui_p.effect_freehand_mode {
                        p.effect_brush_width = wv.clamp(8, 64);
                    } else {
                        p.set_current_stroke_width(wv.clamp(2, 32));
                    }
                }
                _ => {}
            });
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickOpacity(raw_kind, pct) => {
            let kind = canonical_style_popover(raw_kind);
            let alpha = ((pct as f32 * 255.0 / 100.0).round() as i32).clamp(26, 255) as u8;
            apply_user_pref_edit(ov, false, |p| match kind {
                StylePopoverType::ShapeFill => {
                    p.current_shape_fill_color.a = alpha;
                    p.current_fill_mode = true;
                }
                StylePopoverType::TextColor => p.current_color.a = alpha,
                StylePopoverType::TextBoxFill => {
                    p.current_text_box_fill_color.a = alpha;
                    p.current_text_box_fill = true;
                }
                _ => {}
            });
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickRadius(raw_kind, rad) => {
            if canonical_style_popover(raw_kind) == StylePopoverType::TextBoxBorder {
                apply_user_pref_edit(ov, false, |p| {
                    p.current_text_box_corner_radius = rad.clamp(0.0, 24.0);
                    p.current_text_box_border = true;
                });
            }
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StyleToggleCurvedDots => {
            let next = !ui_p.current_curved_text_show_end_dots;
            apply_user_pref_edit(ov, false, |p| {
                p.current_curved_text_show_end_dots = next;
                p.current_curved_text_show_path = true;
            });
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::StylePickEffectMode(freehand) => {
            apply_user_pref_edit(ov, false, |p| p.effect_freehand_mode = freehand);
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
    let curved = ov.effective_preferences_for_ui().current_curved_text_mode
        || ov.active_tool == Some(MarkupTool::CurvedText);

    apply_user_pref_edit(ov, false, |p| match kind {
        StylePopoverType::ShapeBorder => {
            p.current_color = next_col;
            p.current_shape_border_enabled = true;
        }
        StylePopoverType::ShapeFill => {
            p.current_shape_fill_color = next_col;
            p.current_fill_mode = true;
        }
        StylePopoverType::TextColor => p.current_color = next_col,
        StylePopoverType::TextOutline => {
            p.current_text_outline = true;
            p.current_text_outline_color = MarkupColor::rgba(col.r, col.g, col.b, 255);
            if p.current_outline_width <= 0 {
                p.current_outline_width = 2;
            }
        }
        StylePopoverType::TextBoxBorder => {
            p.current_text_box_border_color = MarkupColor::rgba(col.r, col.g, col.b, 255);
            if curved {
                p.current_curved_text_show_path = true;
            } else {
                p.current_text_box_border = true;
            }
        }
        StylePopoverType::TextBoxFill => {
            p.current_text_box_fill = true;
            p.current_text_box_fill_color = next_col;
        }
        _ => p.current_color = next_col,
    });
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
    let is_freehand = ov.effective_preferences_for_ui().effect_freehand_mode;
    match canonical_style_popover(kind) {
        StylePopoverType::EraserStyle => {
            let rad = val.clamp(8, 60);
            ov.preferences.eraser_radius = rad;
            ov.preferences.profile_for_mut(MarkupTool::Eraser).stroke_width = rad;
            if ov.preferences.current_tool == MarkupTool::Eraser {
                ov.preferences.current_stroke_width = rad;
            }
            ov.sync_toolbar_ui_preferences();
            ov.mark_prefs_dirty(now_epoch_ms());
        }
        StylePopoverType::EffectBrushStyle => {
            apply_user_pref_edit(ov, true, |p| {
                if is_freehand {
                    p.effect_brush_width = val.clamp(8, 64);
                } else {
                    p.set_current_stroke_width(val.clamp(2, 32));
                }
            });
        }
        _ => {}
    }
}

// ============================================================================
// 全界面高辨识度色块、自定义调色盘与选中态统一原语（浅/深/毛玻璃/WCAG AAA 高对比度）
// ============================================================================

/// 根据色块感知亮度自动选择高反差前景墨色（白/黄等浅色配深曜石黑，红/橙/绿/蓝/黑等配纯净雪白）。
#[inline]
pub(crate) fn swatch_contrast_ink(swatch: ColorF) -> ColorF {
    let luma = 0.2126 * swatch.r + 0.7152 * swatch.g + 0.0722 * swatch.b;
    if luma > 0.62 {
        ColorF::from_hex(0x0F172A, 0.98)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.99)
    }
}

/// 选中色块内侧隔断环颜色（与外框环形成强烈双层反差，避免蓝色块与蓝外框粘连）。
#[inline]
pub(crate) fn swatch_separator_ring_color(palette: &ThemePalette) -> ColorF {
    if palette.is_high_contrast {
        palette.panel_bg
    } else if palette.is_dark {
        ColorF::rgb_u8(20, 24, 34, 0.98)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.98)
    }
}

/// 选中色块外侧高对比聚焦环颜色（浅/深/高对比度均 0.1 秒一眼锁定）。
#[inline]
pub(crate) fn swatch_focus_outer_ring_color(palette: &ThemePalette) -> ColorF {
    if palette.is_high_contrast {
        palette.accent_border
    } else if palette.is_dark {
        ColorF::rgb_u8(248, 250, 252, 0.98)
    } else {
        // 浅色面板上采用高饱和深海蓝/主题强色，确保对比度远超白底
        ColorF::rgba(
            (palette.accent.r * 0.85).clamp(0.0, 1.0),
            (palette.accent.g * 0.85).clamp(0.0, 1.0),
            (palette.accent.b * 0.96).clamp(0.0, 1.0),
            0.98,
        )
    }
}

/// 未选中色块悬停外环颜色。
#[inline]
pub(crate) fn swatch_hover_ring_color(palette: &ThemePalette) -> ColorF {
    if palette.is_high_contrast {
        palette.accent_border
    } else if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.56)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.40)
    }
}

/// 绘制高辨识度预设颜色块（二级栏 7 色 + 样式微面板 2x5 色板共享 SSOT）：
/// - 选中态：`2.0px` 高对比外框环 + `1.5px` 隔断内环 + 中心按亮度自动反差的矢量微型勾选标记；
/// - 未选中纯白/浅色块加稳固细灰描边防融白底；深色面板黑块加冷银细边防融黑底。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_high_contrast_swatch_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    swatch: ColorF,
    scale: f32,
    is_selected: bool,
    is_hovered: bool,
    is_circular: bool,
    palette: &ThemePalette,
) {
    if !rect.is_valid() {
        return;
    }
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let slot = rect.width().min(rect.height()).max(12.0);
    let fill_col = ColorF::rgba(
        swatch.r.clamp(0.0, 1.0),
        swatch.g.clamp(0.0, 1.0),
        swatch.b.clamp(0.0, 1.0),
        1.0,
    );
    let luma = 0.2126 * fill_col.r + 0.7152 * fill_col.g + 0.0722 * fill_col.b;

    let half = if is_selected {
        (if is_circular { 7.4 } else { 6.9 } * scale).min(slot * 0.30)
    } else if is_hovered {
        (if is_circular { 9.2 } else { 8.3 } * scale).min(slot * 0.37)
    } else {
        (if is_circular { 8.6 } else { 7.7 } * scale).min(slot * 0.34)
    };
    let corner_r = if is_circular {
        half
    } else {
        (4.6 * scale).min(half * 0.65)
    };
    let box_rc = RectF::new(cx - half, cy - half, cx + half, cy + half);

    // 1. 填充色块本体
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fill_col), None) } {
        unsafe {
            if is_circular {
                rt.FillEllipse(&d2d_ellipse(PointF::new(cx, cy), half, half), &br);
            } else {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(box_rc), corner_r), &br);
            }
        }
    }

    // 2. 本体边界描边（重点保护纯白防融浅底、纯黑防融深底、高对比度强边）
    let rim_col = if palette.is_high_contrast {
        palette.panel_border
    } else if luma > 0.80 {
        if palette.is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.42)
        } else {
            ColorF::rgba(71.0 / 255.0, 85.0 / 255.0, 105.0 / 255.0, 0.64)
        }
    } else if luma < 0.20 {
        if palette.is_dark {
            ColorF::rgba(226.0 / 255.0, 232.0 / 255.0, 240.0 / 255.0, 0.46)
        } else {
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.26)
        }
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, if palette.is_dark { 0.26 } else { 0.14 })
    };
    let rim_w = if palette.is_high_contrast {
        (1.35 * scale).max(1.25)
    } else if luma > 0.80 || (luma < 0.20 && palette.is_dark) {
        (1.15 * scale).max(1.1)
    } else {
        (0.85 * scale).max(0.8)
    };
    if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
        unsafe {
            if is_circular {
                rt.DrawEllipse(&d2d_ellipse(PointF::new(cx, cy), half, half), &rb, rim_w, None);
            } else {
                rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(box_rc), corner_r), &rb, rim_w, None);
            }
        }
    }

    // 3. 选中态双层反差环（1.5px 隔断内环 + 2.0px 高对比外框环）+ 中心反差微型勾选标记
    if is_selected {
        let gap_w = (1.5 * scale).max(1.35);
        let out_w = if palette.is_high_contrast {
            (2.2 * scale).max(2.0)
        } else {
            (2.0 * scale).max(1.85)
        };
        let gap_half = (half + gap_w * 0.55).min(slot * 0.39);
        let out_half = (gap_half + gap_w * 0.5 + out_w * 0.52).min(slot * 0.465);
        let gap_r = if is_circular { gap_half } else { corner_r + 1.0 * scale };
        let out_r = if is_circular { out_half } else { corner_r + 2.4 * scale };

        let gap_col = swatch_separator_ring_color(palette);
        if let Ok(gb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(gap_col), None) } {
            unsafe {
                if is_circular {
                    rt.DrawEllipse(&d2d_ellipse(PointF::new(cx, cy), gap_half, gap_half), &gb, gap_w, None);
                } else {
                    let gr = RectF::new(cx - gap_half, cy - gap_half, cx + gap_half, cy + gap_half);
                    rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(gr), gap_r), &gb, gap_w, None);
                }
            }
        }

        let outer_col = swatch_focus_outer_ring_color(palette);
        if let Ok(ob) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(outer_col), None) } {
            unsafe {
                if is_circular {
                    rt.DrawEllipse(&d2d_ellipse(PointF::new(cx, cy), out_half, out_half), &ob, out_w, None);
                } else {
                    let or = RectF::new(cx - out_half, cy - out_half, cx + out_half, cy + out_half);
                    rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(or), out_r), &ob, out_w, None);
                }
            }
        }

        // 中心高反差微型勾选标记（圆头抗锯齿，白/黄块配深黑，其余配纯白）
        let ink = swatch_contrast_ink(fill_col);
        let u = (half / 7.0).clamp(0.65, 3.2);
        let stroke = gfx.get_or_create_round_stroke_style();
        if let Ok(ck) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ink), None) } {
            let p1 = Vector2 { x: cx - 3.2 * u, y: cy + 0.1 * u };
            let p2 = Vector2 { x: cx - 0.8 * u, y: cy + 2.6 * u };
            let p3 = Vector2 { x: cx + 3.5 * u, y: cy - 2.3 * u };
            let sw = (1.95 * u).max(1.55);
            unsafe {
                rt.DrawLine(p1, p2, &ck, sw, stroke.as_ref());
                rt.DrawLine(p2, p3, &ck, sw, stroke.as_ref());
            }
        }
    } else if is_hovered {
        let hover_half = (half + 1.8 * scale).min(slot * 0.46);
        let hover_r = if is_circular { hover_half } else { corner_r + 1.5 * scale };
        let hc = swatch_hover_ring_color(palette);
        if let Ok(hb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(hc), None) } {
            unsafe {
                if is_circular {
                    rt.DrawEllipse(&d2d_ellipse(PointF::new(cx, cy), hover_half, hover_half), &hb, (1.35 * scale).max(1.1), None);
                } else {
                    let hr = RectF::new(cx - hover_half, cy - hover_half, cx + hover_half, cy + hover_half);
                    rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(hr), hover_r), &hb, (1.35 * scale).max(1.1), None);
                }
            }
        }
    }
}

/// 绘制高辨识度自定义调色盘入口（二级栏最右调色盘 + 样式微面板第 10 格共享）：
/// - 选中态（当前激活色为自定义色）：在样式面板呈现当前自定义色双层反差环 + 中心微勾；
///   在二级工具栏亮出双层聚焦外框 + 调色盘图标 + 右下角当前自定义色高反差色珠。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_high_contrast_custom_palette_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    active_color: ColorF,
    scale: f32,
    is_selected: bool,
    is_hovered: bool,
    is_circular: bool,
    palette: &ThemePalette,
) {
    if !rect.is_valid() {
        return;
    }
    if is_circular && is_selected {
        draw_high_contrast_swatch_d2d(
            gfx,
            rt,
            rect,
            active_color,
            scale,
            true,
            is_hovered,
            true,
            palette,
        );
        return;
    }

    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let slot = rect.width().min(rect.height()).max(12.0);
    if is_selected {
        let out_half = (9.6 * scale).min(slot * 0.465);
        let gap_half = (out_half - 1.55 * scale).max(4.0);
        let fill_rc = RectF::new(cx - gap_half, cy - gap_half, cx + gap_half, cy + gap_half);
        let fill_bg = if palette.is_high_contrast {
            palette.accent_soft_bg
        } else {
            palette.accent.with_alpha(if palette.is_dark { 0.24 } else { 0.14 })
        };
        if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fill_bg), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(fill_rc), 5.8 * scale), &bg);
            }
        }
        let gap_col = swatch_separator_ring_color(palette);
        if let Ok(gb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(gap_col), None) } {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(fill_rc), 5.8 * scale),
                    &gb,
                    (1.5 * scale).max(1.3),
                    None,
                );
            }
        }
        let outer_col = swatch_focus_outer_ring_color(palette);
        let out_rc = RectF::new(cx - out_half, cy - out_half, cx + out_half, cy + out_half);
        if let Ok(ob) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(outer_col), None) } {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(out_rc), 7.0 * scale),
                    &ob,
                    (2.0 * scale).max(1.8),
                    None,
                );
            }
        }
    } else if is_hovered
        && let Ok(hb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
    {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(rect.inset(1.0 * scale, 1.0 * scale)), 6.0 * scale), &hb);
        }
    }

    draw_custom_color_indicator(
        rt,
        rect,
        active_color,
        scale * if is_selected { 0.84 } else { 0.92 },
        palette.is_dark,
        is_selected,
    );

    // 激活自定义色时在右下角补一颗带双层反差轮廓的当前自定义色实心色珠，一眼确认当前颜色
    if is_selected {
        let dot_r = (3.6 * scale).max(3.2);
        let dx = (cx + 6.4 * scale).min(rect.right - dot_r - 1.2 * scale);
        let dy = (cy + 6.4 * scale).min(rect.bottom - dot_r - 1.2 * scale);
        let sep_c = swatch_separator_ring_color(palette);
        let act_c = ColorF::rgba(
            active_color.r.clamp(0.0, 1.0),
            active_color.g.clamp(0.0, 1.0),
            active_color.b.clamp(0.0, 1.0),
            1.0,
        );
        let rim_c = swatch_contrast_ink(act_c);
        if let Ok(sb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(sep_c), None) } {
            unsafe {
                rt.FillEllipse(&d2d_ellipse(PointF::new(dx, dy), dot_r + 1.3 * scale, dot_r + 1.3 * scale), &sb);
            }
        }
        if let Ok(cb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(act_c), None) } {
            unsafe {
                rt.FillEllipse(&d2d_ellipse(PointF::new(dx, dy), dot_r, dot_r), &cb);
            }
        }
        if let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_c.with_alpha(0.65)), None) } {
            unsafe {
                rt.DrawEllipse(&d2d_ellipse(PointF::new(dx, dy), dot_r, dot_r), &rb, (0.95 * scale).max(0.9), None);
            }
        }
    }
}

/// 绘制主工具栏激活工具钮与二级栏独立切换钮的高辨识选中外壳（浅/深/毛玻璃/高对比度全兼容）。
pub(crate) fn draw_active_button_chrome_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    is_hovered: bool,
    has_bottom_swatch_bar: bool,
    palette: &ThemePalette,
) {
    if !rect.is_valid() {
        return;
    }
    let rr = rounded_rect(rect_f_to_d2d(rect), radius);
    let (bg_col, border_col, border_w) = if palette.is_high_contrast {
        (palette.accent_soft_bg, palette.accent_border, (2.0 * scale).max(2.0))
    } else if palette.is_dark {
        (
            palette.accent.with_alpha(if is_hovered { 0.34 } else { 0.26 }),
            palette.accent.with_alpha(0.80),
            (1.35 * scale).max(1.25),
        )
    } else {
        (
            palette.accent.with_alpha(if is_hovered { 0.22 } else { 0.16 }),
            palette.accent.with_alpha(0.66),
            (1.35 * scale).max(1.25),
        )
    };
    if !palette.is_high_contrast && !palette.is_dark
        && let Ok(wb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.72)), None) }
    {
        unsafe {
            rt.FillRoundedRectangle(&rr, &wb);
        }
    }
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
        }
    }
    if let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) } {
        unsafe {
            rt.DrawRoundedRectangle(&rr, &bd, border_w, None);
        }
    }
    // 非底部色条属性卡时叠加底部居中微晶激活指示线，0.1 秒区分激活态与悬停态
    if !has_bottom_swatch_bar && rect.width() >= 18.0 * scale {
        let ind_w = (rect.width() * 0.44).clamp(10.0 * scale, 16.0 * scale);
        let ind_h = (2.2 * scale).max(2.0);
        let cx = (rect.left + rect.right) * 0.5;
        let ind_rc = RectF::from_xywh(
            cx - ind_w * 0.5,
            rect.bottom - ind_h - 1.2 * scale,
            ind_w,
            ind_h,
        );
        let ind_col = if palette.is_high_contrast {
            palette.accent_text
        } else {
            palette.accent
        };
        if let Ok(ib) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ind_col), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(ind_rc), ind_h * 0.5), &ib);
            }
        }
    }
}

/// 绘制下拉菜单 / 子菜单选中行高辨识外壳（浅/深/毛玻璃/高对比度 + 左侧强调竖条防背景透射吞噬）。
pub(crate) fn draw_selected_row_chrome_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    palette: &ThemePalette,
) {
    if !rect.is_valid() {
        return;
    }
    let rr = rounded_rect(rect_f_to_d2d(rect), radius);
    let (bg_col, border_col, border_w) = if palette.is_high_contrast {
        (palette.accent_soft_bg, palette.accent_border, (1.6 * scale).max(1.5))
    } else if palette.is_dark {
        (
            palette.accent.with_alpha(0.24),
            palette.accent.with_alpha(0.62),
            (1.15 * scale).max(1.05),
        )
    } else {
        (
            palette.accent.with_alpha(0.15),
            palette.accent.with_alpha(0.52),
            (1.15 * scale).max(1.05),
        )
    };
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
        }
    }
    if let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) } {
        unsafe {
            rt.DrawRoundedRectangle(&rr, &bd, border_w, None);
        }
    }
    // 左侧强调色圆角竖条，保证花哨毛玻璃背景或长菜单列表中一眼锁定
    let bar_w = (2.6 * scale).max(2.2);
    let bar_pad_y = (4.5 * scale).min(rect.height() * 0.25);
    let bar_rc = RectF::new(
        rect.left + 1.5 * scale,
        rect.top + bar_pad_y,
        rect.left + 1.5 * scale + bar_w,
        rect.bottom - bar_pad_y,
    );
    if bar_rc.is_valid() {
        let bar_col = if palette.is_high_contrast {
            palette.accent_text
        } else {
            palette.accent
        };
        if let Ok(bb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bar_col), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(bar_rc), bar_w * 0.5), &bb);
            }
        }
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

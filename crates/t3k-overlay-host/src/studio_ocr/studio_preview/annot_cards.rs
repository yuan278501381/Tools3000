//! 演播室 18 款标注可视化微缩图形卡片画廊 (`studio_preview/annot_cards.rs`)。
//!
//! 1:1 承袭 `v1.7.25` 标注检视器视觉体验：
//! - 完整覆盖 18 款 `StudioAnnotationKind`（5 类文字卡片 + 步骤序号 + 荧光线/虚线 + 箭头/粗箭头
//!   + 方框/圆角框/圆环/手绘圈 + 手指指示 + 聚光灯 + 马赛克打码 + 放大镜）；
//! - 每张卡片直接绘制可一眼分辨的真实微缩矢量样例图形，选中态带精密柔光描边与右上角点；
//! - 悬停卡片时在抽屉标题栏/气泡中显示完整中文/英文名称，拒绝干瘪的纯文字两列列表。

use t3k_capture_record::StudioAnnotationKind;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1RenderTarget, ID2D1SolidColorBrush,
};

use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

use super::luxury_primitives::{draw_top_specular_line, with_alpha};
use super::render::{StudioUiPalette, draw_studio_text, fill_pill, fill_stroke_pill, pt, rect_xywh};

/// 演播室标注画廊完整 18 款顺序目录（按「文本/序号 → 线条/箭头 → 框选/焦点」分三组自然排布）。
pub(crate) const STUDIO_ANNOT_GALLERY: [StudioAnnotationKind; 18] = [
    StudioAnnotationKind::TextPlain,
    StudioAnnotationKind::Text,
    StudioAnnotationKind::TextBubble,
    StudioAnnotationKind::TextDashed,
    StudioAnnotationKind::TextNeon,
    StudioAnnotationKind::StepBadge,
    StudioAnnotationKind::GlowLine,
    StudioAnnotationKind::DashedLine,
    StudioAnnotationKind::Arrow,
    StudioAnnotationKind::BoldArrow,
    StudioAnnotationKind::Rectangle,
    StudioAnnotationKind::RoundedBox,
    StudioAnnotationKind::CircleRing,
    StudioAnnotationKind::SketchCircle,
    StudioAnnotationKind::HandPointer,
    StudioAnnotationKind::Spotlight,
    StudioAnnotationKind::BlurMask,
    StudioAnnotationKind::Magnifier,
];

/// 返回标注工具完整雅名（用于卡片悬停标题栏展示）。
pub(crate) fn annot_kind_display_name(kind: StudioAnnotationKind) -> String {
    let i18n = OverlayI18n::global();
    match kind {
        StudioAnnotationKind::TextPlain => i18n.tr("极简文字", "Plain Text"),
        StudioAnnotationKind::Text => i18n.tr("胶囊字幕", "Pill Text"),
        StudioAnnotationKind::TextBubble => i18n.tr("气泡标注", "Speech Bubble"),
        StudioAnnotationKind::TextDashed => i18n.tr("虚线标签", "Dashed Label"),
        StudioAnnotationKind::TextNeon => i18n.tr("霓虹高亮字", "Neon Text"),
        StudioAnnotationKind::StepBadge => i18n.tr("步骤序号章", "Step Badge"),
        StudioAnnotationKind::GlowLine => i18n.tr("荧光下划线", "Glow Line"),
        StudioAnnotationKind::DashedLine => i18n.tr("虚线引导线", "Dashed Line"),
        StudioAnnotationKind::Arrow => i18n.tr("精密箭头", "Arrow"),
        StudioAnnotationKind::BoldArrow => i18n.tr("粗体指示箭", "Bold Arrow"),
        StudioAnnotationKind::Rectangle => i18n.tr("锐角方框", "Rectangle"),
        StudioAnnotationKind::RoundedBox => i18n.tr("圆角重点框", "Rounded Box"),
        StudioAnnotationKind::CircleRing => i18n.tr("环形高亮圈", "Circle Ring"),
        StudioAnnotationKind::SketchCircle => i18n.tr("手绘强调圈", "Sketch Circle"),
        StudioAnnotationKind::HandPointer => i18n.tr("焦点指针", "Pointer"),
        StudioAnnotationKind::Spotlight => i18n.tr("舞台聚光灯", "Spotlight"),
        StudioAnnotationKind::BlurMask => i18n.tr("隐私马赛克", "Privacy Blur"),
        StudioAnnotationKind::Magnifier => i18n.tr("局部放大镜", "Magnifier"),
    }
}

/// 绘制单张可视化微缩标注预览卡片（3 列 × 6 行精密视觉网格）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_annot_preview_card(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    kind: StudioAnnotationKind,
    stroke_col: D2D1_COLOR_F,
    selected: bool,
    hovered: bool,
) {
    let rad = 7.5;
    let fill = if selected {
        if pal.is_dark {
            D2D1_COLOR_F { r: 0.175, g: 0.212, b: 0.285, a: 1.0 }
        } else {
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }
        }
    } else if hovered {
        pal.hover_bg
    } else {
        pal.trough_bg
    };
    let bd = if selected {
        if pal.is_dark {
            D2D1_COLOR_F { r: 0.90, g: 0.94, b: 1.0, a: 0.62 }
        } else {
            pal.primary_btn_bg
        }
    } else if hovered {
        pal.border
    } else {
        pal.hairline
    };
    fill_stroke_pill(rt, brush, r, rad, fill, bd, if selected { 1.35 } else { 0.85 });
    if selected {
        draw_top_specular_line(rt, brush, r, rad, if pal.is_dark { 0.16 } else { 0.70 });
    }

    let w = (r.right - r.left).max(16.0);
    let h = (r.bottom - r.top).max(16.0);
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5 - 1.0;

    // 统一选用高辨识度微缩图形主色（跟随用户选中画笔色，若纯白/纯黑在同底上自动微调保对比）
    let ink = {
        let lum = 0.2126 * stroke_col.r + 0.7152 * stroke_col.g + 0.0722 * stroke_col.b;
        if pal.is_dark && lum < 0.18 {
            D2D1_COLOR_F { r: 0.85, g: 0.89, b: 0.96, a: 1.0 }
        } else if !pal.is_dark && lum > 0.88 {
            D2D1_COLOR_F { r: 0.16, g: 0.20, b: 0.28, a: 1.0 }
        } else {
            stroke_col
        }
    };

    let dash_style = unsafe {
        gfx.d2d_factory
            .CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 2.0,
                    dashStyle: D2D1_DASH_STYLE_DASH,
                    dashOffset: 0.0,
                },
                None,
            )
            .ok()
    };

    match kind {
        StudioAnnotationKind::TextPlain => {
            draw_studio_text(gfx, rt, "Aa", r, 15.0, ink, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, false);
        }
        StudioAnnotationKind::Text => {
            let pill = rect_xywh(cx - 22.0, cy - 9.0, 44.0, 18.0);
            fill_pill(rt, brush, pill, 9.0, ink);
            draw_studio_text(gfx, rt, "ABC", pill, 11.8, D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.98 }, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, false);
        }
        StudioAnnotationKind::TextBubble => {
            let bub = rect_xywh(cx - 20.0, cy - 10.0, 40.0, 17.0);
            fill_stroke_pill(rt, brush, bub, 6.0, with_alpha(ink, 0.18), ink, 1.4);
            unsafe {
                brush.SetColor(&ink);
                rt.DrawLine(pt(cx - 6.0, bub.bottom), pt(cx - 10.0, bub.bottom + 4.5), brush, 1.4, None);
                rt.DrawLine(pt(cx - 10.0, bub.bottom + 4.5), pt(cx - 1.5, bub.bottom), brush, 1.4, None);
            }
            draw_studio_text(gfx, rt, "Hi", bub, 11.8, ink, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, false);
        }
        StudioAnnotationKind::TextDashed => {
            let bx = rect_xywh(cx - 21.0, cy - 9.0, 42.0, 18.0);
            unsafe {
                brush.SetColor(&ink);
                rt.DrawRoundedRectangle(&rounded_rect(bx, 4.0), brush, 1.35, dash_style.as_ref());
            }
            draw_studio_text(gfx, rt, "TXT", bx, 11.8, ink, TextAlign::Center, TextParaAlign::Center, TextWeight::SemiBold, true);
        }
        StudioAnnotationKind::TextNeon => {
            let glow = rect_xywh(cx - 21.0, cy - 8.5, 42.0, 17.0);
            fill_pill(rt, brush, glow, 5.0, with_alpha(ink, 0.24));
            draw_studio_text(gfx, rt, "NEON", glow, 11.8, ink, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, true);
        }
        StudioAnnotationKind::StepBadge => {
            let sr = rect_xywh(cx - 10.5, cy - 10.5, 21.0, 21.0);
            fill_stroke_pill(rt, brush, sr, 10.5, ink, D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.72 }, 1.2);
            draw_studio_text(gfx, rt, "1", sr, 12.2, D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, true);
        }
        StudioAnnotationKind::GlowLine => unsafe {
            brush.SetColor(&with_alpha(ink, 0.30));
            rt.DrawLine(pt(cx - 18.0, cy + 2.0), pt(cx + 18.0, cy + 2.0), brush, 6.5, None);
            brush.SetColor(&ink);
            rt.DrawLine(pt(cx - 18.0, cy + 2.0), pt(cx + 18.0, cy + 2.0), brush, 2.2, None);
        },
        StudioAnnotationKind::DashedLine => unsafe {
            brush.SetColor(&ink);
            rt.DrawLine(pt(cx - 18.0, cy + 5.0), pt(cx + 18.0, cy - 5.0), brush, 2.0, dash_style.as_ref());
        },
        StudioAnnotationKind::Arrow | StudioAnnotationKind::BoldArrow => unsafe {
            let bold = kind == StudioAnnotationKind::BoldArrow;
            let p0 = pt(cx - 16.0, cy + 7.0);
            let p1 = pt(cx + 14.0, cy - 6.0);
            brush.SetColor(&ink);
            rt.DrawLine(p0, p1, brush, if bold { 3.4 } else { 1.9 }, None);
            if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = pg.Open()
            {
                let hs = if bold { 9.5 } else { 7.0 };
                let dx = p1.x - p0.x;
                let dy = p1.y - p0.y;
                let len = dx.hypot(dy).max(1.0);
                let ux = dx / len;
                let uy = dy / len;
                let bx = p1.x - ux * hs;
                let by = p1.y - uy * hs;
                sink.BeginFigure(pt(p1.x + ux * 1.5, p1.y + uy * 1.5), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[pt(bx - uy * hs * 0.52, by + ux * hs * 0.52), pt(bx + uy * hs * 0.52, by - ux * hs * 0.52)]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&pg, brush, None);
                }
            }
        },
        StudioAnnotationKind::Rectangle => unsafe {
            brush.SetColor(&ink);
            rt.DrawRectangle(&rect_xywh(cx - 16.0, cy - 9.0, 32.0, 18.0), brush, 1.9, None);
        },
        StudioAnnotationKind::RoundedBox => {
            fill_stroke_pill(rt, brush, rect_xywh(cx - 16.0, cy - 9.5, 32.0, 19.0), 6.0, with_alpha(ink, 0.14), ink, 1.8);
        }
        StudioAnnotationKind::CircleRing => unsafe {
            brush.SetColor(&ink);
            rt.DrawEllipse(&D2D1_ELLIPSE { point: pt(cx, cy), radiusX: 14.0, radiusY: 10.0 }, brush, 2.0, None);
        },
        StudioAnnotationKind::SketchCircle => unsafe {
            brush.SetColor(&ink);
            rt.DrawEllipse(&D2D1_ELLIPSE { point: pt(cx - 0.8, cy), radiusX: 14.0, radiusY: 9.5 }, brush, 1.5, None);
            brush.SetColor(&with_alpha(ink, 0.65));
            rt.DrawEllipse(&D2D1_ELLIPSE { point: pt(cx + 1.2, cy + 0.6), radiusX: 13.0, radiusY: 10.2 }, brush, 1.2, dash_style.as_ref());
        },
        StudioAnnotationKind::HandPointer => unsafe {
            brush.SetColor(&ink);
            if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = pg.Open()
            {
                sink.BeginFigure(pt(cx - 6.0, cy - 9.0), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[
                    pt(cx + 8.0, cy + 1.0),
                    pt(cx + 1.5, cy + 2.5),
                    pt(cx + 4.5, cy + 9.0),
                    pt(cx + 1.0, cy + 10.2),
                    pt(cx - 2.0, cy + 3.6),
                    pt(cx - 6.0, cy + 7.2),
                ]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&pg, brush, None);
                }
            }
        },
        StudioAnnotationKind::Spotlight => {
            let box_r = rect_xywh(cx - 17.0, cy - 10.0, 34.0, 20.0);
            fill_pill(rt, brush, box_r, 4.0, D2D1_COLOR_F { r: 0.04, g: 0.06, b: 0.10, a: 0.58 });
            fill_stroke_pill(rt, brush, rect_xywh(cx - 7.5, cy - 6.0, 15.0, 12.0), 6.0, D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.86 }, ink, 1.3);
        }
        StudioAnnotationKind::BlurMask => {
            let cell = 5.5;
            let x0 = cx - 16.5;
            let y0 = cy - 8.2;
            for row in 0..3 {
                for col in 0..6 {
                    let shade = if (row + col) % 2 == 0 { 0.42 } else { 0.68 };
                    fill_pill(
                        rt,
                        brush,
                        rect_xywh(x0 + (col as f32) * cell, y0 + (row as f32) * cell, cell - 0.4, cell - 0.4),
                        0.8,
                        with_alpha(ink, shade * 0.72),
                    );
                }
            }
        }
        StudioAnnotationKind::Magnifier => unsafe {
            let lc = pt(cx - 2.5, cy - 1.5);
            fill_stroke_pill(
                rt,
                brush,
                rect_xywh(lc.x - 8.0, lc.y - 8.0, 16.0, 16.0),
                8.0,
                with_alpha(ink, 0.16),
                ink,
                1.8,
            );
            brush.SetColor(&ink);
            rt.DrawLine(pt(lc.x + 5.8, lc.y + 5.8), pt(lc.x + 11.2, lc.y + 11.2), brush, 2.4, None);
            rt.DrawLine(pt(lc.x - 3.2, lc.y), pt(lc.x + 3.2, lc.y), brush, 1.2, None);
            rt.DrawLine(pt(lc.x, lc.y - 3.2), pt(lc.x, lc.y + 3.2), brush, 1.2, None);
        },
    }

    // 右上角极小选中状态微点
    if selected && w > 28.0 && h > 22.0 {
        fill_pill(rt, brush, rect_xywh(r.right - 7.5, r.top + 4.0, 3.5, 3.5), 1.75, ink);
    }
}

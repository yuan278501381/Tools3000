//! 演播室高定视觉原语与精密矢量图标库 (`studio_preview/luxury_primitives.rs`)。
//!
//! 1:1 承袭并超越 `v1.7.25` 正式版 Apple Keynote / Figma / Linear 视觉设计系统：
//! - 柔化强调色融合 (`refined_accent` 40/60 降饱和，根治荧光塑料蓝)；
//! - 一体式内凹 Segmented Control 槽底与悬浮微影白/曜石选中卡；
//! - 精密 4px 中性石墨/柔银滑块（带悬停光晕与贴地微影白圆钮）；
//! - 极简无硬框 Toggle 行、低噪点微晶 Chip、墨曜/钛白主按钮；
//! - 100% 矢量走带/剪辑/缩放图标（彻底清零 `*`, `|<`, `<`, `>`, `LP` ASCII 字符按钮）。

use t3k_capture_record::safe_clamp_f32;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows_numerics::Vector2;

use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

use super::render::{StudioUiPalette, draw_studio_text, fill_pill, fill_stroke_pill, pt, rect_xywh};

/// 线性插值融合两种 D2D 颜色（`t = 0.0` 为 `a`，`t = 1.0` 为 `b`）。
#[inline]
pub(crate) fn lerp_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    let k = safe_clamp_f32(t, 0.0, 1.0);
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * k,
        g: a.g + (b.g - a.g) * k,
        b: a.b + (b.b - a.b) * k,
        a: a.a + (b.a - a.a) * k,
    }
}

#[inline]
pub(crate) fn with_alpha(mut c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    c.a = safe_clamp_f32(a, 0.0, 1.0);
    c
}

/// 1:1 `v1.7.25` 高定柔化强调色：将系统强调色与深石板/冷灰按 40/60 融合，杜绝廉价高饱和荧光蓝。
#[inline]
pub(crate) fn refined_accent(pal: &StudioUiPalette) -> D2D1_COLOR_F {
    if pal.is_dark {
        lerp_color(
            pal.accent,
            D2D1_COLOR_F {
                r: 0.48,
                g: 0.57,
                b: 0.72,
                a: 1.0,
            },
            0.38,
        )
    } else {
        lerp_color(
            pal.accent,
            D2D1_COLOR_F {
                r: 0.16,
                g: 0.22,
                b: 0.34,
                a: 1.0,
            },
            0.42,
        )
    }
}

/// 1:1 `v1.7.25` 中性石墨 / 柔银滑块填充色（冷静高级，不抢画面视觉焦点）。
#[inline]
pub(crate) fn slider_neutral_fill(pal: &StudioUiPalette) -> D2D1_COLOR_F {
    if pal.is_dark {
        D2D1_COLOR_F {
            r: 0.66,
            g: 0.725,
            b: 0.82,
            a: 0.92,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.20,
            g: 0.255,
            b: 0.333,
            a: 0.92,
        }
    }
}

/// 顶部 0.85px 镜面微高光描边（赋予凸起按键与主按钮苹果硬件级光泽）。
pub(crate) fn draw_top_specular_line(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    inset: f32,
    alpha: f32,
) {
    let x0 = r.left + inset;
    let x1 = r.right - inset;
    if x1 <= x0 + 2.0 {
        return;
    }
    unsafe {
        brush.SetColor(&D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: safe_clamp_f32(alpha, 0.0, 1.0),
        });
        rt.DrawLine(pt(x0, r.top + 0.65), pt(x1, r.top + 0.65), brush, 0.85, None);
    }
}

/// 使用 Direct2D `ID2D1LinearGradientBrush` 进行垂直平滑渐变圆角填充。
pub(crate) fn fill_linear_vgrad_rounded(
    rt: &ID2D1RenderTarget,
    r: D2D_RECT_F,
    radius: f32,
    top_color: D2D1_COLOR_F,
    bottom_color: D2D1_COLOR_F,
) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: top_color,
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: bottom_color,
        },
    ];
    unsafe {
        let Ok(stop_col) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
        else {
            return;
        };
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: r.left, y: r.top },
            endPoint: Vector2 { x: r.left, y: r.bottom },
        };
        let Ok(gbrush) = rt.CreateLinearGradientBrush(&props, None, &stop_col) else {
            return;
        };
        if radius <= 0.1 {
            rt.FillRectangle(&r, &gbrush);
        } else {
            rt.FillRoundedRectangle(&rounded_rect(r, radius), &gbrush);
        }
    }
}

/// 绘制一体式内凹 Segmented Control 槽底（Apple Keynote / Figma 精密质感）。
pub(crate) fn draw_precision_segmented_trough(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    radius: f32,
) {
    let fill = if pal.is_dark {
        D2D1_COLOR_F {
            r: 0.035,
            g: 0.045,
            b: 0.070,
            a: 0.72,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.059,
            g: 0.090,
            b: 0.165,
            a: 0.058,
        }
    };
    let stroke = if pal.is_dark {
        D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.068,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.059,
            g: 0.090,
            b: 0.165,
            a: 0.085,
        }
    };
    fill_stroke_pill(rt, brush, r, radius, fill, stroke, 0.9);
}

/// 绘制一体式 Segmented Control 内部单元格（选中态悬浮微影纯白/曜石卡片，未选透明无硬框）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_precision_segmented_cell(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    label: &str,
    selected: bool,
    hovered: bool,
    font_px: f32,
) {
    let inset = 2.0;
    let cr = D2D_RECT_F {
        left: r.left + inset,
        top: r.top + inset,
        right: (r.right - inset).max(r.left + inset + 2.0),
        bottom: (r.bottom - inset).max(r.top + inset + 2.0),
    };
    let rad = 5.5;
    if selected {
        // 细腻贴地投影
        let sh = D2D_RECT_F {
            left: cr.left,
            top: cr.top + 0.9,
            right: cr.right,
            bottom: cr.bottom + 1.4,
        };
        fill_pill(
            rt,
            brush,
            sh,
            rad,
            D2D1_COLOR_F {
                r: 0.02,
                g: 0.04,
                b: 0.09,
                a: if pal.is_dark { 0.42 } else { 0.12 },
            },
        );
        let fill = if pal.is_dark {
            D2D1_COLOR_F {
                r: 0.165,
                g: 0.196,
                b: 0.258,
                a: 1.0,
            }
        } else {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            }
        };
        let bd = if pal.is_dark {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.13,
            }
        } else {
            D2D1_COLOR_F {
                r: 0.059,
                g: 0.090,
                b: 0.165,
                a: 0.11,
            }
        };
        fill_stroke_pill(rt, brush, cr, rad, fill, bd, 0.85);
        draw_top_specular_line(rt, brush, cr, rad, if pal.is_dark { 0.14 } else { 0.65 });
    } else if hovered {
        fill_pill(rt, brush, cr, rad, pal.hover_bg);
    }

    let fg = if selected || hovered {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    draw_studio_text(
        gfx,
        rt,
        label,
        cr,
        font_px,
        fg,
        TextAlign::Center,
        TextParaAlign::Center,
        if selected {
            TextWeight::SemiBold
        } else {
            TextWeight::Medium
        },
        false,
    );
}

/// 精密 4px 滑块（中性石墨/柔银轨道 + 悬停柔和光晕 + 带微影白圆钮，1:1 复刻 `v1.7.25`）。
pub(crate) fn draw_precision_slider(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    t01: f32,
    hovered: bool,
) {
    let t = safe_clamp_f32(t01, 0.0, 1.0);
    let cy = (r.top + r.bottom) * 0.5;
    let pad = 6.0;
    let x0 = r.left + pad;
    let x1 = (r.right - pad).max(x0 + 8.0);
    let w = x1 - x0;

    let track_bg = if pal.is_dark {
        D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.115,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.059,
            g: 0.090,
            b: 0.165,
            a: 0.125,
        }
    };
    fill_pill(rt, brush, rect_xywh(x0, cy - 2.0, w, 4.0), 2.0, track_bg);

    let fill_col = slider_neutral_fill(pal);
    let fill_w = (w * t).max(2.0);
    fill_pill(rt, brush, rect_xywh(x0, cy - 2.0, fill_w, 4.0), 2.0, fill_col);

    let kx = x0 + w * t;
    if hovered {
        fill_pill(
            rt,
            brush,
            rect_xywh(kx - 10.5, cy - 10.5, 21.0, 21.0),
            10.5,
            with_alpha(fill_col, if pal.is_dark { 0.18 } else { 0.13 }),
        );
    }

    let knob_r = if hovered { 6.2 } else { 5.4 };
    // 贴地微影
    fill_pill(
        rt,
        brush,
        rect_xywh(kx - knob_r, cy - knob_r + 1.1, knob_r * 2.0, knob_r * 2.0),
        knob_r,
        D2D1_COLOR_F {
            r: 0.02,
            g: 0.04,
            b: 0.09,
            a: if pal.is_dark { 0.45 } else { 0.22 },
        },
    );
    let knob_fill = D2D1_COLOR_F {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    let knob_bd = if hovered {
        fill_col
    } else if pal.is_dark {
        D2D1_COLOR_F {
            r: 0.08,
            g: 0.10,
            b: 0.15,
            a: 0.45,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.059,
            g: 0.090,
            b: 0.165,
            a: 0.24,
        }
    };
    fill_stroke_pill(
        rt,
        brush,
        rect_xywh(kx - knob_r, cy - knob_r, knob_r * 2.0, knob_r * 2.0),
        knob_r,
        knob_fill,
        knob_bd,
        if hovered { 1.35 } else { 1.0 },
    );
}

/// 极简无硬框开关行（悬停仅轻扫一层薄雾，拒绝给每行开关套厚方盒）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_precision_toggle_row(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    label: &str,
    on: bool,
    hovered: bool,
) {
    if hovered {
        fill_pill(rt, brush, r, 7.0, pal.hover_bg);
    }
    draw_studio_text(
        gfx,
        rt,
        label,
        rect_xywh(
            r.left + 4.0,
            r.top,
            (r.right - r.left - 48.0).max(20.0),
            r.bottom - r.top,
        ),
        12.2,
        if hovered {
            pal.text_primary
        } else {
            pal.text_secondary
        },
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );

    let sw_w = 34.0;
    let sw_h = 18.0;
    let sx = r.right - sw_w - 4.0;
    let sy = (r.top + r.bottom - sw_h) * 0.5;
    let track_col = if on {
        if pal.is_dark {
            D2D1_COLOR_F {
                r: 0.88,
                g: 0.91,
                b: 0.96,
                a: 0.95,
            }
        } else {
            pal.primary_btn_bg
        }
    } else if pal.is_dark {
        D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.14,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.059,
            g: 0.090,
            b: 0.165,
            a: 0.16,
        }
    };
    fill_pill(rt, brush, rect_xywh(sx, sy, sw_w, sw_h), 9.0, track_col);

    let kx = if on { sx + sw_w - 15.5 } else { sx + 2.5 };
    let knob_col = if on && pal.is_dark {
        D2D1_COLOR_F {
            r: 0.08,
            g: 0.10,
            b: 0.14,
            a: 1.0,
        }
    } else {
        D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }
    };
    fill_pill(
        rt,
        brush,
        rect_xywh(kx, sy + 2.5, 13.0, 13.0),
        6.5,
        knob_col,
    );
}

/// 低噪点精密 Chip（用于导出参数、点击动效卡片、水印变量胶囊等，彻底取代刺眼荧光蓝外框）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_precision_chip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    label: &str,
    active: bool,
    hovered: bool,
    font_px: f32,
) {
    let rad = 6.5;
    if active {
        let fill = if pal.is_dark {
            D2D1_COLOR_F {
                r: 0.195,
                g: 0.232,
                b: 0.305,
                a: 1.0,
            }
        } else {
            D2D1_COLOR_F {
                r: 0.10,
                g: 0.13,
                b: 0.19,
                a: 0.94,
            }
        };
        let bd = if pal.is_dark {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.20,
            }
        } else {
            fill
        };
        fill_stroke_pill(rt, brush, r, rad, fill, bd, 0.9);
        draw_top_specular_line(rt, brush, r, rad, if pal.is_dark { 0.14 } else { 0.12 });
    } else {
        let fill = if hovered {
            pal.hover_bg
        } else {
            pal.trough_bg
        };
        let bd = if hovered { pal.border } else { pal.hairline };
        fill_stroke_pill(rt, brush, r, rad, fill, bd, 0.85);
    }
    let fg = if active {
        if pal.is_dark {
            pal.text_primary
        } else {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.98,
            }
        }
    } else if hovered {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    draw_studio_text(
        gfx,
        rt,
        label,
        r,
        font_px,
        fg,
        TextAlign::Center,
        TextParaAlign::Center,
        if active {
            TextWeight::SemiBold
        } else {
            TextWeight::Medium
        },
        false,
    );
}

/// 高定墨曜 / 钛白主按钮（用于顶栏「导出」与导出弹窗「开始导出」主 CTA）。
pub(crate) fn draw_luxury_primary_button(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rc: D2D_RECT_F,
    radius: f32,
    hovered: bool,
    enabled: bool,
    pal: &StudioUiPalette,
) {
    if !enabled {
        fill_stroke_pill(rt, brush, rc, radius, pal.trough_bg, pal.hairline, 0.85);
        return;
    }
    let shadow_rc = D2D_RECT_F {
        left: rc.left,
        top: rc.top + 1.1,
        right: rc.right,
        bottom: rc.bottom + 1.8,
    };
    fill_pill(
        rt,
        brush,
        shadow_rc,
        radius,
        D2D1_COLOR_F {
            r: 0.02,
            g: 0.03,
            b: 0.07,
            a: if pal.is_dark { 0.38 } else { 0.18 },
        },
    );
    fill_pill(
        rt,
        brush,
        rc,
        radius,
        if hovered {
            pal.primary_btn_hover
        } else {
            pal.primary_btn_bg
        },
    );
    draw_top_specular_line(rt, brush, rc, radius, if pal.is_dark { 0.65 } else { 0.16 });
}

// ── 高精矢量工具栏图标（100% 替代 `|<` / `LP` / `+` / `-` 裸字符） ─────────────

/// 跳回起点 `|<` 矢量图标（左侧竖条 + 实心左指三角）。
pub(crate) fn draw_vector_jump_start(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    unsafe {
        brush.SetColor(&color);
        rt.FillRoundedRectangle(
            &rounded_rect(rect_xywh(cx - 5.2, cy - 4.8, 1.8, 9.6), 0.9),
            brush,
        );
        if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = pg.Open()
        {
            sink.BeginFigure(pt(cx - 2.2, cy), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&[pt(cx + 4.8, cy - 4.6), pt(cx + 4.8, cy + 4.6)]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                rt.FillGeometry(&pg, brush, None);
            }
        }
    }
}

/// 循环播放双弧回环矢量图标（替代廉价 `LP` ASCII 字符）。
pub(crate) fn draw_vector_loop(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let w = 5.4;
    let h = 3.6;
    unsafe {
        brush.SetColor(&color);
        if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = pg.Open()
        {
            // 上半折环（左 -> 右上箭头）
            sink.BeginFigure(pt(cx - w, cy - 0.5), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&[pt(cx - w, cy - h), pt(cx + w - 0.8, cy - h)]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            // 下半折环（右 -> 左下箭头）
            sink.BeginFigure(pt(cx + w, cy + 0.5), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&[pt(cx + w, cy + h), pt(cx - w + 0.8, cy + h)]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                rt.DrawGeometry(&pg, brush, 1.45, None);
            }
        }
        // 右上尖头
        rt.DrawLine(pt(cx + w - 2.7, cy - h - 2.1), pt(cx + w - 0.4, cy - h), brush, 1.4, None);
        rt.DrawLine(pt(cx + w - 2.7, cy - h + 2.1), pt(cx + w - 0.4, cy - h), brush, 1.4, None);
        // 左下尖头
        rt.DrawLine(pt(cx - w + 2.7, cy + h - 2.1), pt(cx - w + 0.4, cy + h), brush, 1.4, None);
        rt.DrawLine(pt(cx - w + 2.7, cy + h + 2.1), pt(cx - w + 0.4, cy + h), brush, 1.4, None);
    }
}

/// 精密缩放加号 / 减号矢量图标（1.5px 圆头正交线）。
pub(crate) fn draw_vector_plus_minus(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    is_plus: bool,
    color: D2D1_COLOR_F,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let arm = 4.2;
    unsafe {
        brush.SetColor(&color);
        rt.DrawLine(pt(cx - arm, cy), pt(cx + arm, cy), brush, 1.55, None);
        if is_plus {
            rt.DrawLine(pt(cx, cy - arm), pt(cx, cy + arm), brush, 1.55, None);
        }
    }
}

/// 垃圾桶矢量删除图标（供时间轴「删除」按钮配图标）。
pub(crate) fn draw_vector_trash(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    unsafe {
        brush.SetColor(&color);
        rt.DrawLine(pt(cx - 5.0, cy - 3.6), pt(cx + 5.0, cy - 3.6), brush, 1.35, None);
        rt.DrawLine(pt(cx - 2.0, cy - 5.4), pt(cx + 2.0, cy - 5.4), brush, 1.35, None);
        rt.DrawRoundedRectangle(
            &rounded_rect(rect_xywh(cx - 3.8, cy - 3.4, 7.6, 8.6), 1.4),
            brush,
            1.3,
            None,
        );
        rt.DrawLine(pt(cx - 1.4, cy - 1.2), pt(cx - 1.4, cy + 3.2), brush, 1.1, None);
        rt.DrawLine(pt(cx + 1.4, cy - 1.2), pt(cx + 1.4, cy + 3.2), brush, 1.1, None);
    }
}

/// 放大镜加号矢量图标（供时间轴「+运镜」按钮）。
pub(crate) fn draw_vector_zoom_in_lens(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    let cx = (r.left + r.right) * 0.5 - 1.2;
    let cy = (r.top + r.bottom) * 0.5 - 1.2;
    unsafe {
        brush.SetColor(&color);
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: 4.4,
                radiusY: 4.4,
            },
            brush,
            1.4,
            None,
        );
        rt.DrawLine(pt(cx + 3.2, cy + 3.2), pt(cx + 6.2, cy + 6.2), brush, 1.6, None);
        rt.DrawLine(pt(cx - 2.1, cy), pt(cx + 2.1, cy), brush, 1.25, None);
        rt.DrawLine(pt(cx, cy - 2.1), pt(cx, cy + 2.1), brush, 1.25, None);
    }
}

/// 精密剪刀 / 切口矢量图标（供时间轴「拆分」按钮）。
pub(crate) fn draw_vector_scissors(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    unsafe {
        brush.SetColor(&color);
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(cx - 3.6, cy - 3.0),
                radiusX: 2.0,
                radiusY: 2.0,
            },
            brush,
            1.3,
            None,
        );
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(cx - 3.6, cy + 3.0),
                radiusX: 2.0,
                radiusY: 2.0,
            },
            brush,
            1.3,
            None,
        );
        rt.DrawLine(pt(cx - 1.8, cy - 2.0), pt(cx + 5.2, cy + 3.2), brush, 1.35, None);
        rt.DrawLine(pt(cx - 1.8, cy + 2.0), pt(cx + 5.2, cy - 3.2), brush, 1.35, None);
    }
}

/// 双环旋转光学快门弧线（供演播室准备态加载卡片使用，60FPS 动态旋转）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_optical_shutter_spinner(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    radius: f32,
    phase_rad: f32,
    outer_col: D2D1_COLOR_F,
    inner_col: D2D1_COLOR_F,
) {
    let draw_arc = |rad: f32, start_ang: f32, sweep_ang: f32, col: D2D1_COLOR_F, stroke_w: f32| {
        let p0 = pt(cx + rad * start_ang.cos(), cy + rad * start_ang.sin());
        let end_ang = start_ang + sweep_ang;
        let p1 = pt(cx + rad * end_ang.cos(), cy + rad * end_ang.sin());
        unsafe {
            if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = pg.Open()
            {
                sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: p1,
                    size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F {
                        width: rad,
                        height: rad,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    brush.SetColor(&col);
                    rt.DrawGeometry(&pg, brush, stroke_w, None);
                }
            }
        }
    };

    // 淡底环
    unsafe {
        brush.SetColor(&with_alpha(outer_col, 0.16));
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: radius,
                radiusY: radius,
            },
            brush,
            2.0,
            None,
        );
    }
    // 外环 2 段对称弧
    draw_arc(radius, phase_rad, 1.85, outer_col, 2.2);
    draw_arc(radius, phase_rad + std::f32::consts::PI, 1.15, with_alpha(outer_col, 0.55), 1.8);
    // 内环反向旋转短弧
    draw_arc(radius * 0.58, -phase_rad * 1.45, 2.05, inner_col, 1.75);
}

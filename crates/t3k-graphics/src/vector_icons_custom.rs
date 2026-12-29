//! 高精度多层 / 彩色 / 双色矢量图标定制绘制 (`vector_icons_custom.rs`)。
//!
//! 1:1 对照 `main:src/capture/CaptureVectorIcons.cpp`，将所有依赖多透明度层次、光谱色环、
//! 粗细梯度与双色强调笔触的图标按 24×24 逻辑坐标精确绘制，杜绝退化为单色空心简笔画。

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Brush, ID2D1Factory, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use super::VectorIconId;

fn make_scaled_brush(
    rt: &ID2D1RenderTarget,
    base: &ID2D1Brush,
    alpha_factor: f32,
) -> Option<ID2D1SolidColorBrush> {
    let solid: ID2D1SolidColorBrush = base.cast().ok()?;
    let mut c = unsafe { solid.GetColor() };
    c.a = (c.a * alpha_factor).clamp(0.0, 1.0);
    unsafe { rt.CreateSolidColorBrush(&c, None).ok() }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_polyline_24(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    pts: &[(f32, f32)],
    closed: bool,
    fill: bool,
    brush: &ID2D1Brush,
    sw: f32,
    round_stroke: Option<&ID2D1StrokeStyle>,
) {
    if pts.len() < 2 {
        return;
    }
    let Ok(geo) = (unsafe { factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { geo.Open() }) else {
        return;
    };
    unsafe {
        sink.BeginFigure(
            Vector2 {
                x: pts[0].0,
                y: pts[0].1,
            },
            if fill {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            },
        );
        for &(x, y) in &pts[1..] {
            sink.AddLine(Vector2 { x, y });
        }
        sink.EndFigure(if closed {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        });
        if sink.Close().is_ok() {
            if fill {
                rt.FillGeometry(&geo, brush, None);
            }
            if sw > 0.0 {
                rt.DrawGeometry(&geo, brush, sw, round_stroke);
            }
        }
    }
}

/// 尝试以 `main:CaptureVectorIcons.cpp` 多层/双色高保真方式渲染特殊图标；
/// 返回 `true` 表示已完成全部绘制，调用方无需再走单路径回退。
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn try_render_custom_icon(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    icon: VectorIconId,
    primary_brush: &ID2D1Brush,
    accent_brush: &ID2D1Brush,
    sw: f32,
    round_stroke: Option<&ID2D1StrokeStyle>,
) -> bool {
    match icon {
        // ── 自定义工具栏 / 更多 (水平三实心圆点 `•••`) ────────────────────────
        VectorIconId::ActionCustomizeToolbar => {
            for x in [5.0f32, 12.0, 19.0] {
                unsafe {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x, y: 12.0 },
                            radiusX: 1.65,
                            radiusY: 1.65,
                        },
                        primary_brush,
                    );
                }
            }
            true
        }

        // ── 另存为 (向下落盘托盘箭头，与 ActionQuickSave 软盘严格区分) ───────
        VectorIconId::ActionSave => {
            unsafe {
                rt.DrawLine(
                    Vector2 { x: 12.0, y: 4.0 },
                    Vector2 { x: 12.0, y: 14.8 },
                    primary_brush,
                    sw,
                    round_stroke,
                );
                draw_polyline_24(
                    rt,
                    factory,
                    &[(7.5, 10.2), (12.0, 14.8), (16.5, 10.2)],
                    false,
                    false,
                    primary_brush,
                    sw,
                    round_stroke,
                );
                draw_polyline_24(
                    rt,
                    factory,
                    &[(4.5, 15.8), (4.5, 19.8), (19.5, 19.8), (19.5, 15.8)],
                    false,
                    false,
                    primary_brush,
                    sw,
                    round_stroke,
                );
            }
            true
        }

        // ── 长截图 (四角取景框 + 居中向下长滚箭头) ───────────────────────────
        VectorIconId::ActionScrollCapture => {
            unsafe {
                let cw = sw * 0.90;
                draw_polyline_24(rt, factory, &[(4.4, 9.5), (4.4, 4.2), (8.2, 4.2)], false, false, primary_brush, cw, round_stroke);
                draw_polyline_24(rt, factory, &[(19.6, 9.5), (19.6, 4.2), (15.8, 4.2)], false, false, primary_brush, cw, round_stroke);
                draw_polyline_24(rt, factory, &[(4.4, 14.5), (4.4, 19.8), (8.2, 19.8)], false, false, primary_brush, cw, round_stroke);
                draw_polyline_24(rt, factory, &[(19.6, 14.5), (19.6, 19.8), (15.8, 19.8)], false, false, primary_brush, cw, round_stroke);
                rt.DrawLine(
                    Vector2 { x: 12.0, y: 6.2 },
                    Vector2 { x: 12.0, y: 17.2 },
                    primary_brush,
                    sw,
                    round_stroke,
                );
                draw_polyline_24(
                    rt,
                    factory,
                    &[(8.2, 13.6), (12.0, 17.4), (15.8, 13.6)],
                    false,
                    false,
                    primary_brush,
                    sw,
                    round_stroke,
                );
            }
            true
        }

        // ── 8 色彩虹色轮 + 中心加号 ──────────────────────────────────────────
        VectorIconId::PropRainbowWheel => {
            const SPECTRUM: [[f32; 4]; 8] = [
                [0.96, 0.25, 0.37, 1.0],
                [0.96, 0.62, 0.04, 1.0],
                [0.92, 0.70, 0.03, 1.0],
                [0.06, 0.73, 0.51, 1.0],
                [0.02, 0.71, 0.83, 1.0],
                [0.23, 0.51, 0.96, 1.0],
                [0.66, 0.33, 0.97, 1.0],
                [0.93, 0.28, 0.60, 1.0],
            ];
            let ring_r = 6.8f32;
            let dot_r = 2.0f32;
            for (i, [r, g, b, a]) in SPECTRUM.into_iter().enumerate() {
                let angle = (i as f32) * std::f32::consts::FRAC_PI_4 - std::f32::consts::FRAC_PI_2;
                let dx = 12.0 + ring_r * angle.cos();
                let dy = 12.0 + ring_r * angle.sin();
                let col = D2D1_COLOR_F { r, g, b, a };
                if let Ok(dot_br) = unsafe { rt.CreateSolidColorBrush(&col, None) } {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: dx, y: dy },
                                radiusX: dot_r,
                                radiusY: dot_r,
                            },
                            &dot_br,
                        );
                    }
                }
            }
            let csw = (sw * 0.75).max(1.1);
            unsafe {
                rt.DrawLine(Vector2 { x: 9.8, y: 12.0 }, Vector2 { x: 14.2, y: 12.0 }, primary_brush, csw, round_stroke);
                rt.DrawLine(Vector2 { x: 12.0, y: 9.8 }, Vector2 { x: 12.0, y: 14.2 }, primary_brush, csw, round_stroke);
            }
            true
        }

        // ── 线宽步进器 (3 级递进真实粗细横线 0.62x / 1.00x / 1.42x) ──────────
        VectorIconId::PropStrokeWidth => {
            unsafe {
                rt.DrawLine(Vector2 { x: 4.0, y: 6.0 }, Vector2 { x: 20.0, y: 6.0 }, primary_brush, (sw * 0.62).max(0.95), round_stroke);
                rt.DrawLine(Vector2 { x: 4.0, y: 12.0 }, Vector2 { x: 20.0, y: 12.0 }, primary_brush, sw, round_stroke);
                rt.DrawLine(Vector2 { x: 4.0, y: 18.0 }, Vector2 { x: 20.0, y: 18.0 }, primary_brush, sw * 1.42, round_stroke);
            }
            true
        }

        // ── 无填充/关闭颜色通道 (10% 底框 + 62% 边框 + 醒目红色斜杠) ──────────
        VectorIconId::PropNoColor => {
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 3.6, top: 3.6, right: 20.4, bottom: 20.4 },
                radiusX: 3.4,
                radiusY: 3.4,
            };
            unsafe {
                if let Some(bg_br) = make_scaled_brush(rt, primary_brush, 0.10) {
                    rt.FillRoundedRectangle(&rr, &bg_br);
                }
                if let Some(rim_br) = make_scaled_brush(rt, primary_brush, 0.62) {
                    rt.DrawRoundedRectangle(&rr, &rim_br, sw * 0.88, round_stroke);
                } else {
                    rt.DrawRoundedRectangle(&rr, primary_brush, sw * 0.88, round_stroke);
                }
                let red = D2D1_COLOR_F { r: 0.94, g: 0.27, b: 0.27, a: 0.96 };
                if let Ok(slash_br) = rt.CreateSolidColorBrush(&red, None) {
                    rt.DrawLine(Vector2 { x: 5.6, y: 18.4 }, Vector2 { x: 18.4, y: 5.6 }, &slash_br, sw * 1.15, round_stroke);
                } else {
                    rt.DrawLine(Vector2 { x: 5.6, y: 18.4 }, Vector2 { x: 18.4, y: 5.6 }, primary_brush, sw * 1.15, round_stroke);
                }
            }
            true
        }

        // ── 点划线 (短划线 + 实心中心圆点 + 短划线) ──────────────────────────
        VectorIconId::PropDashDotLine => {
            let lw = sw * 0.92;
            let dot_r = (sw * 0.56).max(1.05);
            unsafe {
                rt.DrawLine(Vector2 { x: 3.0, y: 12.0 }, Vector2 { x: 8.6, y: 12.0 }, primary_brush, lw, round_stroke);
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: 12.0, y: 12.0 },
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    primary_brush,
                );
                rt.DrawLine(Vector2 { x: 15.4, y: 12.0 }, Vector2 { x: 21.0, y: 12.0 }, primary_brush, lw, round_stroke);
            }
            true
        }

        // ── 柔和投影 (右下 36% 半透投影块 + 左上 12% 填底实线卡片) ────────────
        VectorIconId::PropDropShadow => {
            let sh = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 8.4, top: 8.4, right: 20.6, bottom: 20.6 },
                radiusX: 2.8,
                radiusY: 2.8,
            };
            let fg = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 3.6, top: 3.6, right: 15.8, bottom: 15.8 },
                radiusX: 2.8,
                radiusY: 2.8,
            };
            unsafe {
                if let Some(sh_br) = make_scaled_brush(rt, primary_brush, 0.36) {
                    rt.FillRoundedRectangle(&sh, &sh_br);
                }
                if let Some(fg_fill) = make_scaled_brush(rt, primary_brush, 0.12) {
                    rt.FillRoundedRectangle(&fg, &fg_fill);
                }
                rt.DrawRoundedRectangle(&fg, primary_brush, sw * 1.04, round_stroke);
            }
            true
        }

        // ── 圆角步进器 (38% 淡色直角基准 L 边 + 主高亮饱满 R=8.6 大圆角弧) ───
        VectorIconId::PropCornerRadius => {
            unsafe {
                if let Some(base_br) = make_scaled_brush(rt, primary_brush, 0.38) {
                    draw_polyline_24(
                        rt,
                        factory,
                        &[(4.2, 5.0), (4.2, 19.8), (19.0, 19.8)],
                        false,
                        false,
                        &base_br,
                        sw * 0.86,
                        round_stroke,
                    );
                }
                if let Ok(geo) = factory.CreatePathGeometry()
                    && let Ok(sink) = geo.Open()
                {
                    sink.BeginFigure(Vector2 { x: 4.2, y: 4.2 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(Vector2 { x: 11.2, y: 4.2 });
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: Vector2 { x: 19.8, y: 12.8 },
                        size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F {
                            width: 8.6,
                            height: 8.6,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    });
                    sink.AddLine(Vector2 { x: 19.8, y: 19.8 });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        rt.DrawGeometry(&geo, primary_brush, sw * 1.06, round_stroke);
                    }
                }
            }
            true
        }

        // ── 灰度化 (右半 36% 半透灰度填充 + 圆角外框 + 中分线) ───────────────
        VectorIconId::ActionGrayscale => {
            let outer = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 3.8, top: 3.8, right: 20.2, bottom: 20.2 },
                radiusX: 2.4,
                radiusY: 2.4,
            };
            let right_half = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 12.0, top: 4.2, right: 19.8, bottom: 19.8 },
                radiusX: 1.8,
                radiusY: 1.8,
            };
            unsafe {
                if let Some(half_br) = make_scaled_brush(rt, primary_brush, 0.36) {
                    rt.FillRoundedRectangle(&right_half, &half_br);
                }
                rt.DrawRoundedRectangle(&outer, primary_brush, sw, round_stroke);
                rt.DrawLine(Vector2 { x: 12.0, y: 3.8 }, Vector2 { x: 12.0, y: 20.2 }, primary_brush, sw * 0.92, round_stroke);
            }
            true
        }

        // ── 反选/全屏切换 (四角框 + 实心中心圆角块) ──────────────────────────
        VectorIconId::ActionInvertSelection => {
            unsafe {
                draw_polyline_24(rt, factory, &[(3.8, 8.0), (3.8, 3.8), (8.0, 3.8)], false, false, primary_brush, sw, round_stroke);
                draw_polyline_24(rt, factory, &[(16.0, 3.8), (20.2, 3.8), (20.2, 8.0)], false, false, primary_brush, sw, round_stroke);
                draw_polyline_24(rt, factory, &[(3.8, 16.0), (3.8, 20.2), (8.0, 20.2)], false, false, primary_brush, sw, round_stroke);
                draw_polyline_24(rt, factory, &[(16.0, 20.2), (20.2, 20.2), (20.2, 16.0)], false, false, primary_brush, sw, round_stroke);
                let inner = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: 8.2, top: 8.2, right: 15.8, bottom: 15.8 },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                rt.FillRoundedRectangle(&inner, primary_brush);
            }
            true
        }

        // ── 水平/垂直翻转 (实心基准三角 + 虚淡镜像三角 + 中轴) ───────────────
        VectorIconId::ActionFlipHorizontal => {
            unsafe {
                rt.DrawLine(Vector2 { x: 12.0, y: 3.2 }, Vector2 { x: 12.0, y: 20.8 }, primary_brush, sw * 0.92, round_stroke);
                draw_polyline_24(rt, factory, &[(8.8, 6.4), (3.2, 12.0), (8.8, 17.6)], true, true, primary_brush, 0.0, round_stroke);
                if let Some(ghost) = make_scaled_brush(rt, primary_brush, 0.42) {
                    draw_polyline_24(rt, factory, &[(15.2, 6.4), (20.8, 12.0), (15.2, 17.6)], true, true, &ghost, 0.0, round_stroke);
                }
                draw_polyline_24(rt, factory, &[(15.2, 6.4), (20.8, 12.0), (15.2, 17.6)], true, false, primary_brush, sw * 0.88, round_stroke);
            }
            true
        }
        VectorIconId::ActionFlipVertical => {
            unsafe {
                rt.DrawLine(Vector2 { x: 3.2, y: 12.0 }, Vector2 { x: 20.8, y: 12.0 }, primary_brush, sw * 0.92, round_stroke);
                draw_polyline_24(rt, factory, &[(6.4, 8.8), (12.0, 3.2), (17.6, 8.8)], true, true, primary_brush, 0.0, round_stroke);
                if let Some(ghost) = make_scaled_brush(rt, primary_brush, 0.42) {
                    draw_polyline_24(rt, factory, &[(6.4, 15.2), (12.0, 20.8), (17.6, 15.2)], true, true, &ghost, 0.0, round_stroke);
                }
                draw_polyline_24(rt, factory, &[(6.4, 15.2), (12.0, 20.8), (17.6, 15.2)], true, false, primary_brush, sw * 0.88, round_stroke);
            }
            true
        }

        // ── 双色文字荧光笔 (斜切荧光色带 + 笔身) ─────────────────────────────
        VectorIconId::TextMarkupHighlight => {
            unsafe {
                let soft_br = make_scaled_brush(rt, accent_brush, 0.36);
                let core_br = make_scaled_brush(rt, accent_brush, 0.94);
                let fill_ref: &ID2D1Brush = soft_br.as_ref().map(|b| b as &ID2D1Brush).unwrap_or(accent_brush);
                let line_ref: &ID2D1Brush = core_br.as_ref().map(|b| b as &ID2D1Brush).unwrap_or(accent_brush);
                draw_polyline_24(
                    rt,
                    factory,
                    &[(3.2, 15.2), (21.4, 15.2), (20.0, 20.6), (2.0, 20.6)],
                    true,
                    true,
                    fill_ref,
                    0.0,
                    round_stroke,
                );
                rt.DrawLine(Vector2 { x: 2.6, y: 20.0 }, Vector2 { x: 20.2, y: 20.0 }, line_ref, sw * 1.24, round_stroke);
                draw_polyline_24(
                    rt,
                    factory,
                    &[(7.6, 12.2), (15.6, 4.2), (19.8, 8.4), (11.8, 16.4)],
                    true,
                    false,
                    primary_brush,
                    sw * 1.02,
                    round_stroke,
                );
            }
            true
        }

        // ── 双色文字波浪下划线 (柔雾下影 + 强调色波浪) ───────────────────────
        VectorIconId::TextMarkupWavy => {
            let mut pts = Vec::with_capacity(29);
            let mut sh_pts = Vec::with_capacity(29);
            for i in 0..=28 {
                let t = (i as f32) / 28.0;
                let x = 2.4 + t * 19.2;
                let arch = -(t * std::f32::consts::PI).sin() * 0.50;
                let y = 12.2 + arch + (t * 1.55 * std::f32::consts::TAU).sin() * 3.55;
                pts.push((x, y));
                sh_pts.push((x, y + 1.5));
            }
            unsafe {
                if let Some(sh_br) = make_scaled_brush(rt, accent_brush, 0.24) {
                    draw_polyline_24(rt, factory, &sh_pts, false, false, &sh_br, sw * 1.25, round_stroke);
                }
                draw_polyline_24(rt, factory, &pts, false, false, accent_brush, sw * 1.15, round_stroke);
            }
            true
        }

        // ── 双色文字直线下划线 (柔雾下影 + 强调色流畅弧线) ───────────────────
        VectorIconId::TextMarkupUnderline => {
            let mut pts = Vec::with_capacity(17);
            let mut sh_pts = Vec::with_capacity(17);
            for i in 0..=16 {
                let t = (i as f32) / 16.0;
                let x = 2.4 + t * 19.2;
                let y = 12.6 - (t * std::f32::consts::PI).sin() * 1.35 - t * 0.45;
                pts.push((x, y));
                sh_pts.push((x, y + 1.5));
            }
            unsafe {
                if let Some(sh_br) = make_scaled_brush(rt, accent_brush, 0.24) {
                    draw_polyline_24(rt, factory, &sh_pts, false, false, &sh_br, sw * 1.28, round_stroke);
                }
                draw_polyline_24(rt, factory, &pts, false, false, accent_brush, sw * 1.18, round_stroke);
            }
            true
        }

        // ── 双色无痕改字 (主笔体 + 强调色笔领与编辑底线) ──────────────────────
        VectorIconId::TextReplaceEdit => {
            unsafe {
                draw_polyline_24(
                    rt,
                    factory,
                    &[(4.8, 16.8), (6.0, 12.6), (14.6, 4.0), (18.8, 8.2), (10.2, 16.8)],
                    true,
                    false,
                    primary_brush,
                    sw * 1.06,
                    round_stroke,
                );
                rt.DrawLine(Vector2 { x: 12.6, y: 6.0 }, Vector2 { x: 16.8, y: 10.2 }, accent_brush, sw * 1.06, round_stroke);
                rt.DrawLine(Vector2 { x: 4.0, y: 20.2 }, Vector2 { x: 20.0, y: 20.2 }, accent_brush, sw * 1.24, round_stroke);
            }
            true
        }

        _ => false,
    }
}

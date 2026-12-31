//! D2D 实时序号徽章渲染模块（1:1 对齐 C++ `NumberBadgeMetrics.h` / `MarkupEngineEffects.cpp`）。
//!
//! 与 `t3k-capture-markup::number_badge::resolve_number_badge_visual_spec` 共享唯一事实源，
//! 覆盖截屏实时画布、贴图二次标注与幽灵光标悬停预览三路 D2D 入口：
//! - 实心 + 显示序号：柔和投影 + 主色实心填充 + 高对比内嵌间隙环（圆/方同源，外缘留主色边，内侧呈清晰间隙环）；
//! - 实心 + 隐藏序号：纯色圆点/圆角方点，关闭投影与内嵌边框；
//! - 空心模式：100% 透明中空，内缩半线宽绘主色矢量外环；
//! - 引出箭头：统一从徽章真实外缘起笔，避免空心与半透明幽灵预览穿心。

use t3k_capture_markup::{
    MarkupColor, MarkupElement, TextAlign, compute_loupe_boundary_distance,
    resolve_number_badge_typography, resolve_number_badge_visual_spec,
};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, ID2D1Brush, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows::core::Interface;

use crate::capture::markup_d2d::{
    D2dTextFormatSpec, build_polygon_geometry_pub, draw_styled_polyline_d2d_pub,
    make_text_format_pub, mul_mat_pub,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, rect_f, rgba, rounded_rect};

#[inline]
fn mc_to_d2d(c: MarkupColor) -> D2D1_COLOR_F {
    rgba(
        c.r as f32 / 255.0,
        c.g as f32 / 255.0,
        c.b as f32 / 255.0,
        c.a as f32 / 255.0,
    )
}

#[inline]
fn pt2f(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

/// D2D 实时绘制序号徽章（支持圆形/圆角方形、实心/空心、隐藏序号纯色点、引出箭头与幽灵半透明预览）。
pub(crate) fn draw_number_badge_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    elem: &MarkupElement,
) {
    let (cx, cy) = (elem.start_pt.x as f32, elem.start_pt.y as f32);
    let (raw_label, font_family, font_size) = resolve_number_badge_typography(elem);
    let i18n = OverlayI18n::global();

    // 1. 预先使用 DirectWrite 测量真实文本宽高，确保 D2D 胶囊延展与 CPU 导出像素级一致
    let (text_fmt, text_metrics) = if !raw_label.is_empty() {
        let fmt_spec = D2dTextFormatSpec {
            family: font_family,
            locale: i18n.dwrite_locale(),
            font_sz: font_size,
            bold: true,
            italic: false,
            align: TextAlign::Center,
            center_para: true,
            wrap: false,
            rtl: false,
        };
        if let Some(fmt) = make_text_format_pub(gfx, &fmt_spec) {
            let wide: Vec<u16> = raw_label.encode_utf16().collect();
            let metrics = unsafe {
                gfx.dwrite_factory
                    .CreateTextLayout(&wide, &fmt, 2048.0, 2048.0)
                    .ok()
                    .and_then(|layout| {
                        let mut m = DWRITE_TEXT_METRICS::default();
                        layout.GetMetrics(&mut m).ok().map(|_| m)
                    })
            };
            (Some(fmt), metrics)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let measured_w = text_metrics.map(|m| m.width.max(m.widthIncludingTrailingWhitespace));
    let spec = resolve_number_badge_visual_spec(elem, measured_w);
    let is_pure_circle = !spec.is_rounded_square && (spec.half_w - spec.half_h).abs() < 0.5;

    // 2. 引出箭头：统一从徽章真实外缘起笔，避免空心及半透明幽灵预览出现箭身穿心
    if elem.has_leader_arrow && elem.end_pt != elem.start_pt {
        let (dx, dy) = (elem.end_pt.x as f32 - cx, elem.end_pt.y as f32 - cy);
        let dist = dx.hypot(dy);
        if dist > 2.0 {
            let (ux, uy) = (dx / dist, dy / dist);
            let edge_d = compute_loupe_boundary_distance(
                ux,
                uy,
                spec.half_w,
                spec.half_h,
                spec.corner_r,
                true,
            );
            if dist > edge_d + 2.0 {
                let arrow_w = spec.leader_stroke_width;
                let head_len = (dist * 0.45).min((11.0 * spec.eff_scale).max(4.2 * arrow_w));
                let head_half_w = head_len * 0.45;
                let end_x = elem.end_pt.x as f32;
                let end_y = elem.end_pt.y as f32;
                let base_x = end_x - head_len * ux;
                let base_y = end_y - head_len * uy;
                let nx = -uy;
                let ny = ux;
                let start_x = cx + ux * edge_d;
                let start_y = cy + uy * edge_d;

                unsafe { brush.SetColor(&mc_to_d2d(elem.color)) };
                if (base_x - start_x).hypot(base_y - start_y) > 0.5
                    && let Ok(b) = brush.cast::<ID2D1Brush>()
                {
                    draw_styled_polyline_d2d_pub(
                        gfx,
                        rt,
                        &[(start_x, start_y), (base_x, base_y)],
                        elem.line_style,
                        &b,
                        arrow_w,
                        0.0,
                        0.0,
                        false,
                        false,
                    );
                }
                let head_pts = [
                    (end_x, end_y),
                    (base_x + head_half_w * nx, base_y + head_half_w * ny),
                    (base_x - head_half_w * nx, base_y - head_half_w * ny),
                ];
                if let Some(head_geo) = build_polygon_geometry_pub(gfx, &head_pts, true) {
                    unsafe {
                        brush.SetColor(&mc_to_d2d(elem.color));
                        rt.FillGeometry(&head_geo, brush, None);
                    }
                }
            }
        }
    }

    // 3. 徽章本体（柔和投影 -> 主色实心填充 -> 内嵌高对比间隙环；隐藏序号时 0 投影 0 边框；空心 100% 透明中空）
    let rs = gfx.get_or_create_round_stroke_style();
    let badge_rc = rect_f(
        cx - spec.half_w,
        cy - spec.half_h,
        cx + spec.half_w,
        cy + spec.half_h,
    );

    unsafe {
        if spec.style.fill_interior {
            // 3a. 柔和投影（仅实心且显示序号时开启）
            if spec.style.draw_solid_shadow && spec.shadow_color.a > 0 {
                let (sx, sy) = spec.shadow_offset;
                brush.SetColor(&mc_to_d2d(spec.shadow_color));
                if is_pure_circle {
                    let sh_ell = D2D1_ELLIPSE {
                        point: pt2f(cx + sx, cy + sy),
                        radiusX: spec.half_w,
                        radiusY: spec.half_h,
                    };
                    rt.FillEllipse(&sh_ell, brush);
                } else {
                    let sh_rc = rect_f(
                        badge_rc.left + sx,
                        badge_rc.top + sy,
                        badge_rc.right + sx,
                        badge_rc.bottom + sy,
                    );
                    rt.FillRoundedRectangle(&rounded_rect(sh_rc, spec.corner_r), brush);
                }
            }

            // 3b. 主色实心填充
            brush.SetColor(&mc_to_d2d(elem.color));
            if is_pure_circle {
                let ell = D2D1_ELLIPSE {
                    point: pt2f(cx, cy),
                    radiusX: spec.half_w,
                    radiusY: spec.half_h,
                };
                rt.FillEllipse(&ell, brush);
            } else {
                rt.FillRoundedRectangle(&rounded_rect(badge_rc, spec.corner_r), brush);
            }

            // 3c. 精致内嵌高对比间隙环（仅实心且显示序号时绘制；隐藏序号严禁绘制）
            if spec.style.draw_solid_inner_ring && spec.inner_ring_color.a > 0 {
                let inset = spec.inner_ring_inset;
                let ring_w = spec.inner_ring_stroke_width;
                brush.SetColor(&mc_to_d2d(spec.inner_ring_color));
                if is_pure_circle {
                    let inner_ell = D2D1_ELLIPSE {
                        point: pt2f(cx, cy),
                        radiusX: (spec.half_w - inset).max(0.5),
                        radiusY: (spec.half_h - inset).max(0.5),
                    };
                    rt.DrawEllipse(&inner_ell, brush, ring_w, rs.as_ref());
                } else {
                    let inner_rc = rect_f(
                        badge_rc.left + inset,
                        badge_rc.top + inset,
                        badge_rc.right - inset,
                        badge_rc.bottom - inset,
                    );
                    if inner_rc.right > inner_rc.left + 0.5 && inner_rc.bottom > inner_rc.top + 0.5
                    {
                        let inner_cr = (spec.corner_r - inset).max(0.5);
                        rt.DrawRoundedRectangle(
                            &rounded_rect(inner_rc, inner_cr),
                            brush,
                            ring_w,
                            rs.as_ref(),
                        );
                    }
                }
            }
        } else if spec.style.draw_hollow_outline {
            // 3d. 空心模式：100% 透明中空，仅绘内缩半线宽的主色矢量外环
            let inset = spec.hollow_inset;
            let sw = spec.hollow_stroke_width;
            brush.SetColor(&mc_to_d2d(elem.color));
            if is_pure_circle {
                let draw_ell = D2D1_ELLIPSE {
                    point: pt2f(cx, cy),
                    radiusX: (spec.half_w - inset).max(0.5),
                    radiusY: (spec.half_h - inset).max(0.5),
                };
                rt.DrawEllipse(&draw_ell, brush, sw, rs.as_ref());
            } else {
                let draw_rc = rect_f(
                    badge_rc.left + inset,
                    badge_rc.top + inset,
                    badge_rc.right - inset,
                    badge_rc.bottom - inset,
                );
                if draw_rc.right > draw_rc.left + 0.5 && draw_rc.bottom > draw_rc.top + 0.5 {
                    let draw_cr = (spec.corner_r - inset).max(1.0);
                    rt.DrawRoundedRectangle(
                        &rounded_rect(draw_rc, draw_cr),
                        brush,
                        sw,
                        rs.as_ref(),
                    );
                }
            }
        }

        // 4. DirectWrite 居中序号文字（含光学重心校准与圆形超宽安全缩放防溢出）
        if !spec.label.is_empty()
            && let Some(fmt) = text_fmt
        {
            let fit_scale = if is_pure_circle
                && let Some(m) = text_metrics
                && m.width > 0.0
                && m.height > 0.0
            {
                let safe_inner_r = (spec.radius - (if elem.fill { 3.2 } else { 4.3 }) * spec.eff_scale).max(4.0);
                let half_diag = 0.5 * m.width.hypot(m.height);
                if half_diag > safe_inner_r {
                    (safe_inner_r / half_diag).clamp(0.50, 1.0)
                } else {
                    1.0
                }
            } else {
                1.0
            };

            let mut saved_tf = Matrix3x2::default();
            let need_scale = (fit_scale - 1.0).abs() > 0.01;
            if need_scale {
                rt.GetTransform(&mut saved_tf);
                let scale_at_center = Matrix3x2 {
                    m11: fit_scale,
                    m12: 0.0,
                    m21: 0.0,
                    m22: fit_scale,
                    m31: cx - cx * fit_scale,
                    m32: cy - cy * fit_scale,
                };
                rt.SetTransform(&mul_mat_pub(scale_at_center, saved_tf));
            }

            let text_rc = rect_f(
                badge_rc.left + spec.optical_offset_x,
                badge_rc.top + spec.optical_offset_y,
                badge_rc.right + spec.optical_offset_x,
                badge_rc.bottom + spec.optical_offset_y,
            );
            let wide: Vec<u16> = spec.label.encode_utf16().collect();
            brush.SetColor(&mc_to_d2d(spec.label_color));
            rt.DrawText(
                &wide,
                &fmt,
                &text_rc,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                Default::default(),
            );

            if need_scale {
                rt.SetTransform(&saved_tf);
            }
        }
    }
}

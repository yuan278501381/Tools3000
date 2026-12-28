//! 手势轨迹纯 Direct2D 渲染管线 (`overlays/gesture_hotzone/trail_render.rs`)。
//!
//! 1:1 复刻原 C++ `GestureTrailOverlay.cpp` 视觉管线：
//! - C1 连续二次 Bézier 中点平滑曲线 (`ID2D1PathGeometry`) + 圆头圆拐角 `ID2D1StrokeStyle`；
//! - 柔和多层外发光晕 (Outer Glow Halo) + 锐利白边包络 + 尾迹渐细渐变笔锋 (Tapered Brush)；
//! - 起点能量核与终点能量晶体；
//! - 居中/随行微晶玻璃 HUD 胶囊：矢量方向箭头 (`VectorIconId::ActionArrowUp/Down/Left/Right`) +
//!   本地化手势动作名 / 已取消态 (`OverlayI18n::tr`) + 5 档材质 + WCAG AAA + RTL 镜像。

use t3k_gesture::TrackPoint;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_QUADRATIC_BEZIER_SEGMENT, ID2D1Brush, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1StrokeStyle,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::native_win::{color_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    create_solid_brush, draw_dwrite_text, draw_glass_capsule_d2d, fill_ellipse,
    measure_text_width_dip, overlay_text_format, resolve_wcag_accessible_fg, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 默认手势轨迹核心线宽 (DIP) 与外轮廓线宽 (DIP)。
pub const DEFAULT_TRAIL_LINE_WIDTH_DIP: f32 = 5.0;
pub const DEFAULT_TRAIL_OUTLINE_WIDTH_DIP: f32 = 1.4;
/// HUD 胶囊与轨迹点集的安全间距 (DIP)。
pub const HUD_BOTTOM_RESERVE_DIP: f32 = 52.0;

/// 手势轨迹场景渲染参数（供实机 HWND 与 `--snapshot-phase4` 共享同一管线）。
#[derive(Debug, Clone, Copy)]
pub struct GestureTrailRenderParams<'a> {
    pub points: &'a [TrackPoint],
    pub origin: (i32, i32),
    pub viewport_size: (f32, f32),
    pub dpi_scale: f32,
    pub hud_label: &'a str,
    pub gesture_code: &'a str,
    pub is_recognized: bool,
    pub cancelled: bool,
    pub fade_alpha: f32,
    pub line_width_dip: f32,
    pub outline_width_dip: f32,
}

impl<'a> GestureTrailRenderParams<'a> {
    pub fn new(points: &'a [TrackPoint], origin: (i32, i32), viewport_size: (f32, f32)) -> Self {
        Self {
            points,
            origin,
            viewport_size,
            dpi_scale: 1.0,
            hud_label: "",
            gesture_code: "",
            is_recognized: true,
            cancelled: false,
            fade_alpha: 1.0,
            line_width_dip: DEFAULT_TRAIL_LINE_WIDTH_DIP,
            outline_width_dip: DEFAULT_TRAIL_OUTLINE_WIDTH_DIP,
        }
    }
}

/// 从手势码（如 `"R-D"`、`"U-L"`、`"UP"`）或 HUD 前缀中解析方向矢量图标序列。
pub fn parse_gesture_direction_icons(gesture_code: &str, hud_label: &str) -> Vec<VectorIconId> {
    let mut icons = Vec::with_capacity(6);
    let source = if !gesture_code.trim().is_empty() {
        gesture_code.trim()
    } else {
        hud_label.trim()
    };
    if source.is_empty() {
        return icons;
    }

    // 支持 "R-D" / "U-D-L-R" / "RIGHT-DOWN" 分隔符格式
    for part in source.split(['-', '>', ' ', '/']) {
        let token = part.trim().to_ascii_uppercase();
        if token.is_empty() {
            continue;
        }
        let icon = match token.as_str() {
            "U" | "UP" => Some(VectorIconId::ActionArrowUp),
            "D" | "DOWN" => Some(VectorIconId::ActionArrowDown),
            "L" | "LEFT" => Some(VectorIconId::ActionArrowLeft),
            "R" | "RIGHT" => Some(VectorIconId::ActionArrowRight),
            _ => None,
        };
        if let Some(id) = icon {
            icons.push(id);
            if icons.len() >= 6 {
                break;
            }
        }
    }
    icons
}

/// 构建平滑 C1 连续二次 Bézier 样条几何 (`ID2D1PathGeometry`)。
fn build_smooth_quadratic_path(
    gfx: &SharedGraphics,
    local_pts: &[PointF],
) -> Option<ID2D1PathGeometry> {
    if local_pts.len() < 2 {
        return None;
    }
    unsafe {
        let path = gfx.d2d_factory.CreatePathGeometry().ok()?;
        let sink = path.Open().ok()?;
        sink.BeginFigure(local_pts[0].to_vector2(), D2D1_FIGURE_BEGIN_HOLLOW);
        if local_pts.len() == 2 {
            sink.AddLine(local_pts[1].to_vector2());
        } else {
            let mid0 = PointF::new(
                (local_pts[0].x + local_pts[1].x) * 0.5,
                (local_pts[0].y + local_pts[1].y) * 0.5,
            );
            sink.AddLine(mid0.to_vector2());
            for i in 1..(local_pts.len() - 1) {
                let pi = local_pts[i];
                let pi1 = local_pts[i + 1];
                let mid = PointF::new((pi.x + pi1.x) * 0.5, (pi.y + pi1.y) * 0.5);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: pi.to_vector2(),
                    point2: mid.to_vector2(),
                });
            }
            sink.AddLine(local_pts[local_pts.len() - 1].to_vector2());
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close().ok()?;
        Some(path)
    }
}

/// 将平滑控制点序列细分采样为等分段用于渐变线宽与尾迹透明度笔锋绘制。
fn build_smoothed_polyline_samples(local_pts: &[PointF]) -> Vec<PointF> {
    if local_pts.len() <= 2 {
        return local_pts.to_vec();
    }
    let mut out = Vec::with_capacity(local_pts.len() * 4);
    out.push(local_pts[0]);
    let mut prev_mid = PointF::new(
        (local_pts[0].x + local_pts[1].x) * 0.5,
        (local_pts[0].y + local_pts[1].y) * 0.5,
    );
    out.push(prev_mid);

    for i in 1..(local_pts.len() - 1) {
        let ctrl = local_pts[i];
        let next = local_pts[i + 1];
        let next_mid = PointF::new((ctrl.x + next.x) * 0.5, (ctrl.y + next.y) * 0.5);
        const SUB_STEPS: usize = 4;
        for step in 1..=SUB_STEPS {
            let t = (step as f32) / (SUB_STEPS as f32);
            let omt = 1.0 - t;
            let x = omt * omt * prev_mid.x + 2.0 * omt * t * ctrl.x + t * t * next_mid.x;
            let y = omt * omt * prev_mid.y + 2.0 * omt * t * ctrl.y + t * t * next_mid.y;
            out.push(PointF::new(x, y));
        }
        prev_mid = next_mid;
    }
    out.push(local_pts[local_pts.len() - 1]);
    out
}

/// 计算手势轨迹 HUD 胶囊的局部视口矩形（居中底部停靠，无轨迹点时水平垂直居中）。
pub fn compute_hud_capsule_rect(
    viewport_size: (f32, f32),
    dpi_scale: f32,
    text_w: f32,
    icon_count: usize,
    has_trail_points: bool,
) -> RectF {
    let scale = dpi_scale.clamp(1.0, 4.0);
    let vw = viewport_size.0.max(48.0);
    let vh = viewport_size.1.max(36.0);
    let pad_x = 14.0 * scale;
    let icon_sz = 14.0 * scale;
    let icon_gap = 4.0 * scale;
    let icons_w = if icon_count > 0 {
        (icon_count as f32) * icon_sz + ((icon_count.saturating_sub(1)) as f32) * icon_gap + 8.0 * scale
    } else {
        0.0
    };
    let dot_w = if icon_count == 0 { 14.0 * scale } else { 0.0 };
    let cap_h = (34.0 * scale).min((vh - 8.0).max(28.0));
    let desired_w = (pad_x * 2.0 + icons_w + dot_w + text_w).max(112.0 * scale);
    let cap_w = desired_w.min((vw - 12.0 * scale).max(64.0));
    let left = ((vw - cap_w) * 0.5).max(4.0);
    let top = if has_trail_points {
        (vh - cap_h - 8.0 * scale).max(4.0)
    } else {
        ((vh - cap_h) * 0.5).max(4.0)
    };
    RectF::from_xywh(left, top, cap_w, cap_h)
}

/// 解析 HUD 显示文案与状态色调。
fn resolve_hud_display_text(
    hud_label: &str,
    cancelled: bool,
    i18n: &OverlayI18n,
) -> String {
    let trimmed = hud_label.trim();
    if cancelled {
        let cancel_txt = i18n.tr("已取消", "Cancelled");
        if trimmed.is_empty() {
            cancel_txt
        } else {
            i18n.tr_fmt("{0} · {1}", "{0} · {1}", &[trimmed, &cancel_txt])
        }
    } else if trimmed.is_empty() {
        i18n.tr("手势轨迹", "Gesture Trail")
    } else {
        trimmed.to_string()
    }
}

/// 统一 D2D 手势轨迹与 HUD 胶囊渲染入口（实机 HWND 与 `--snapshot-phase4` 共用）。
pub fn render_gesture_trail_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &GestureTrailRenderParams<'_>,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let scale = params.dpi_scale.clamp(1.0, 4.0);
    let fade = params.fade_alpha.clamp(0.0, 1.0);
    if fade <= 0.005 {
        return;
    }

    let local_pts: Vec<PointF> = params
        .points
        .iter()
        .map(|p| PointF::new((p.x - params.origin.0) as f32, (p.y - params.origin.1) as f32))
        .collect();

    let core_w = (params.line_width_dip.max(2.5) * scale).max(3.5);
    let outline_w = (params.outline_width_dip.clamp(0.0, 3.0) * scale).max(0.8);

    let (line_color, glow_color) = if params.cancelled {
        (
            ColorF::from_hex(0xEF4444, 0.90 * fade),
            ColorF::from_hex(0xEF4444, 0.24 * fade),
        )
    } else if params.is_recognized || local_pts.len() < 4 {
        (
            palette.accent.with_alpha(0.96 * fade),
            palette.accent.with_alpha(0.28 * fade),
        )
    } else if palette.is_dark {
        (
            ColorF::rgba(0.60, 0.65, 0.75, 0.85 * fade),
            ColorF::rgba(0.40, 0.45, 0.55, 0.25 * fade),
        )
    } else {
        (
            ColorF::rgba(0.28, 0.31, 0.38, 0.92 * fade),
            ColorF::rgba(0.40, 0.44, 0.52, 0.24 * fade),
        )
    };
    let rim_color = if palette.is_high_contrast {
        palette.panel_outer_border.with_alpha(fade)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.92 * fade)
    };
    let head_core_color = ColorF::rgba(1.0, 1.0, 1.0, fade);

    // 1. 绘制平滑 Bézier 轨迹、柔和外发光与尾迹渐变笔锋
    if local_pts.len() >= 2 {
        let round_style: Option<ID2D1StrokeStyle> = gfx.get_or_create_round_stroke_style();
        if let Some(path) = build_smooth_quadratic_path(gfx, &local_pts) {
            unsafe {
                if !palette.is_high_contrast {
                    // 多层外发光晕 (Soft Outer Glow Halo)
                    if let Some(glow_br) = create_solid_brush(rt, glow_color.scale_alpha(0.55)) {
                        let b: ID2D1Brush = glow_br.cast().unwrap();
                        rt.DrawGeometry(&path, &b, core_w * 2.5, round_style.as_ref());
                    }
                    if let Some(glow_br) = create_solid_brush(rt, glow_color) {
                        let b: ID2D1Brush = glow_br.cast().unwrap();
                        rt.DrawGeometry(&path, &b, core_w * 1.55, round_style.as_ref());
                    }
                }
                //  crisp 外轮廓护边
                if let Some(rim_br) = create_solid_brush(rt, rim_color) {
                    let b: ID2D1Brush = rim_br.cast().unwrap();
                    rt.DrawGeometry(&path, &b, core_w + outline_w * 2.0, round_style.as_ref());
                }
            }
        }

        // 尾迹渐细渐变笔锋 (Tapered Brush + Tail Fade-Out Gradient)
        let samples = build_smoothed_polyline_samples(&local_pts);
        if samples.len() >= 2
            && let Some(seg_br) = create_solid_brush(rt, line_color)
        {
            let seg_count = (samples.len() - 1) as f32;
            unsafe {
                for (idx, pair) in samples.windows(2).enumerate() {
                    let t = ((idx as f32) + 0.5) / seg_count.max(1.0);
                    let taper_ratio = 0.38 + 0.62 * t.powf(0.75);
                    let seg_w = (core_w * taper_ratio).max(1.5);
                    let seg_alpha = line_color.a * (0.28 + 0.72 * t.powf(0.65));
                    seg_br.SetColor(&color_to_d2d(line_color.with_alpha(seg_alpha)));
                    rt.DrawLine(
                        pair[0].to_vector2(),
                        pair[1].to_vector2(),
                        &seg_br,
                        seg_w,
                        round_style.as_ref(),
                    );
                }
            }
        }

        // 起点能量核 & 终点头部高亮晶体
        let start_pt = local_pts[0];
        let start_r = (core_w * 0.42).max(2.2);
        if !palette.is_high_contrast {
            fill_ellipse(rt, start_pt, start_r * 1.9, start_r * 1.9, glow_color.scale_alpha(0.6));
        }
        fill_ellipse(rt, start_pt, start_r + outline_w * 0.5, start_r + outline_w * 0.5, rim_color);
        fill_ellipse(rt, start_pt, start_r, start_r, line_color.scale_alpha(0.65));

        let head_pt = local_pts[local_pts.len() - 1];
        let head_r = (core_w * 0.60).max(3.4);
        if !palette.is_high_contrast {
            fill_ellipse(rt, head_pt, head_r * 2.2, head_r * 2.2, glow_color);
        }
        fill_ellipse(rt, head_pt, head_r + outline_w, head_r + outline_w, line_color);
        fill_ellipse(rt, head_pt, head_r * 0.65, head_r * 0.65, head_core_color);
    } else if local_pts.len() == 1 {
        let pt = local_pts[0];
        let r = (core_w * 0.60).max(3.5);
        if !palette.is_high_contrast {
            fill_ellipse(rt, pt, r * 2.2, r * 2.2, glow_color);
        }
        fill_ellipse(rt, pt, r + outline_w, r + outline_w, rim_color);
        fill_ellipse(rt, pt, r, r, line_color);
        let ell = D2D1_ELLIPSE {
            point: Vector2 { x: pt.x, y: pt.y },
            radiusX: r * 0.42,
            radiusY: r * 0.42,
        };
        if let Some(br) = create_solid_brush(rt, head_core_color) {
            unsafe {
                rt.FillEllipse(&ell, &br);
            }
        }
    }

    // 2. 绘制居中/随行微晶玻璃 HUD 胶囊
    let show_hud = !params.hud_label.trim().is_empty()
        || !params.gesture_code.trim().is_empty()
        || params.cancelled;
    if !show_hud {
        return;
    }

    let hud_text = resolve_hud_display_text(params.hud_label, params.cancelled, i18n);
    let icons = if params.cancelled {
        vec![VectorIconId::ActionClose]
    } else {
        parse_gesture_direction_icons(params.gesture_code, params.hud_label)
    };

    let font_px = (13.0 * scale).max(11.8);
    let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return;
    };
    let text_w = measure_text_width_dip(&gfx.dwrite_factory, &hud_text, &fmt);
    let cap_rect = compute_hud_capsule_rect(
        params.viewport_size,
        scale,
        text_w,
        icons.len(),
        !local_pts.is_empty(),
    );

    draw_glass_capsule_d2d(
        rt,
        cap_rect,
        cap_rect.height() * 0.5,
        palette,
        floating_style,
        backdrop,
        true,
    );

    let is_rtl = i18n.is_rtl();
    let pad_x = 12.0 * scale;
    let icon_sz = 14.0 * scale;
    let icon_gap = 3.5 * scale;
    let fg_text = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette)
        .scale_alpha(fade);
    let accent_fg = if params.cancelled {
        resolve_wcag_accessible_fg(palette.danger_text, palette.panel_bg, palette).scale_alpha(fade)
    } else {
        resolve_wcag_accessible_fg(palette.accent_text, palette.panel_bg, palette).scale_alpha(fade)
    };

    let mut cursor_ltr = cap_rect.left + pad_x;
    if !icons.is_empty() {
        let cy = cap_rect.top + (cap_rect.height() - icon_sz) * 0.5;
        for icon in &icons {
            let draw_x = rtl_x(cap_rect.left, cap_rect.width(), cursor_ltr, icon_sz, is_rtl);
            render_vector_icon_d2d(
                gfx,
                rt,
                *icon,
                RectF::from_xywh(draw_x, cy, icon_sz, icon_sz),
                accent_fg,
                Some(2.0),
            );
            cursor_ltr += icon_sz + icon_gap;
        }
        cursor_ltr += 4.5 * scale;
    } else {
        let dot_r = 4.0 * scale;
        let dot_x_ltr = cursor_ltr + dot_r;
        let dot_x = rtl_x(
            cap_rect.left,
            cap_rect.width(),
            dot_x_ltr - dot_r,
            dot_r * 2.0,
            is_rtl,
        ) + dot_r;
        let dot_y = cap_rect.top + cap_rect.height() * 0.5;
        fill_ellipse(rt, PointF::new(dot_x, dot_y), dot_r, dot_r, accent_fg);
        cursor_ltr += dot_r * 2.0 + 7.0 * scale;
    }

    let avail_text_w = (cap_rect.right - pad_x - cursor_ltr).max(20.0);
    let text_x = rtl_x(cap_rect.left, cap_rect.width(), cursor_ltr, avail_text_w, is_rtl);
    draw_dwrite_text(
        rt,
        &hud_text,
        &fmt,
        RectF::from_xywh(text_x, cap_rect.top, avail_text_w, cap_rect.height()),
        fg_text,
    );
}

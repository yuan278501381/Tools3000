//! 8 触发角柔和发光弧线 / 微晶贴边指示条纯 Direct2D 渲染 (`overlays/gesture_hotzone/hotzone_render.rs`)。
//!
//! 严格对齐原 C++ `HotZoneIndicatorOverlay.cpp` 与 `test_hotcorner_edges_e2e.ps1` 契约：
//! - 支持全部 8 热区 (`TopLeft`, `TopEdge`, `TopRight`, `RightEdge`, `BottomRight`, `BottomEdge`, `BottomLeft`, `LeftEdge`)；
//! - 严守非激活指示条厚度 `<= 24px`（含 4 角落尺寸 `<= 24x24` 与 4 贴边厚 `<= 24px`），零抢焦、零穿透、绝不触发 Focus Assist；
//! - 渲染柔和发光角弧 / 磨砂发光边条 + 悬停驻留进度 (`dwell_progress`) 动画 + 可选微晶动作标签胶囊；
//! - 全文接入 `OverlayI18n::tr` (`SPEC.md` §4.2 Group B/C)、5 档材质、WCAG AAA 高对比度与 RTL 镜像。

use t3k_gesture::{
    HotZone, HotZoneGeometryParams, MonitorRectInfo, ScreenRect as GestureScreenRect,
    compute_zone_indicator_rect,
};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Brush,
    ID2D1PathGeometry, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F;
use windows::core::Interface;

use crate::native_win::render_vector_icon_d2d;
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    create_solid_brush, draw_dwrite_text, draw_glass_capsule_d2d, draw_rounded_rect,
    fill_rounded_rect, measure_text_width_dip, overlay_text_format, resolve_wcag_accessible_fg,
    rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// `test_hotcorner_edges_e2e.ps1` 硬性门禁：微光指示条/角标厚度上限 (`<= 24px`)。
pub const MAX_HOTZONE_INDICATOR_THICKNESS_PX: i32 = 24;

/// 热区渲染参数（供实机 `Tools3000_HotZoneIndicator` HWND 与 `--snapshot-phase4` 共用）。
#[derive(Debug, Clone, Copy)]
pub struct HotZoneRenderParams<'a> {
    pub zone: HotZone,
    pub origin: (f32, f32),
    pub rect_size: (f32, f32),
    pub dpi_scale: f32,
    pub dwell_progress: f32,
    pub pulsed: bool,
    pub action_label: &'a str,
    pub show_label_capsule: bool,
}

impl<'a> HotZoneRenderParams<'a> {
    pub fn new(zone: HotZone, rect_size: (f32, f32), dpi_scale: f32) -> Self {
        Self {
            zone,
            origin: (0.0, 0.0),
            rect_size,
            dpi_scale,
            dwell_progress: 0.0,
            pulsed: false,
            action_label: "",
            show_label_capsule: false,
        }
    }
}

/// 计算并严格钳位热区微光条像素矩形（保证角落 `w,h <= 24px`，贴边厚度 `<= 24px`，贴合显示器物理外沿）。
pub fn compute_clamped_zone_indicator_rect(
    mon: &MonitorRectInfo,
    zone: HotZone,
    params: &HotZoneGeometryParams,
) -> GestureScreenRect {
    let raw = compute_zone_indicator_rect(mon, zone, params);
    if !raw.is_valid() || zone == HotZone::None {
        return raw;
    }
    let rc = mon.rc_monitor;
    let max_t = MAX_HOTZONE_INDICATOR_THICKNESS_PX;
    match zone {
        HotZone::TopLeft => GestureScreenRect::new(
            rc.left,
            rc.top,
            rc.left + raw.width().clamp(4, max_t),
            rc.top + raw.height().clamp(4, max_t),
        ),
        HotZone::TopRight => GestureScreenRect::new(
            rc.right - raw.width().clamp(4, max_t),
            rc.top,
            rc.right,
            rc.top + raw.height().clamp(4, max_t),
        ),
        HotZone::BottomLeft => GestureScreenRect::new(
            rc.left,
            rc.bottom - raw.height().clamp(4, max_t),
            rc.left + raw.width().clamp(4, max_t),
            rc.bottom,
        ),
        HotZone::BottomRight => GestureScreenRect::new(
            rc.right - raw.width().clamp(4, max_t),
            rc.bottom - raw.height().clamp(4, max_t),
            rc.right,
            rc.bottom,
        ),
        HotZone::TopEdge => GestureScreenRect::new(
            raw.left,
            rc.top,
            raw.right,
            rc.top + raw.height().clamp(4, max_t),
        ),
        HotZone::BottomEdge => GestureScreenRect::new(
            raw.left,
            rc.bottom - raw.height().clamp(4, max_t),
            raw.right,
            rc.bottom,
        ),
        HotZone::LeftEdge => GestureScreenRect::new(
            rc.left,
            raw.top,
            rc.left + raw.width().clamp(4, max_t),
            raw.bottom,
        ),
        HotZone::RightEdge => GestureScreenRect::new(
            rc.right - raw.width().clamp(4, max_t),
            raw.top,
            rc.right,
            raw.bottom,
        ),
        HotZone::None => raw,
    }
}

/// 按 `SPEC.md` §4.2 Group B/C 复合键规范返回 8 热区本地化名称。
pub fn localized_hotzone_name(zone: HotZone, i18n: &OverlayI18n) -> String {
    match zone {
        HotZone::TopLeft => i18n.tr("左上角", "Top Left"),
        HotZone::TopRight => i18n.tr("右上角", "Top Right"),
        HotZone::BottomLeft => i18n.tr("左下角", "Bottom Left"),
        HotZone::BottomRight => i18n.tr("右下角", "Bottom Right"),
        HotZone::TopEdge => i18n.tr("顶边", "Top"),
        HotZone::RightEdge => i18n.tr("右边", "Right"),
        HotZone::BottomEdge => i18n.tr("底边", "Bottom"),
        HotZone::LeftEdge => i18n.tr("左边", "Left"),
        HotZone::None => i18n.tr("屏幕触发角", "Hot Zone"),
    }
}

/// 构造紧贴角落顶点的扇形发光几何 (`ID2D1PathGeometry`)。
fn build_corner_sector_geometry(
    gfx: &SharedGraphics,
    zone: HotZone,
    rect: RectF,
    radius: f32,
) -> Option<ID2D1PathGeometry> {
    let r = radius.max(2.0);
    let (vertex, p_start, p_end) = match zone {
        HotZone::TopLeft => (
            PointF::new(rect.left, rect.top),
            PointF::new(rect.left + r, rect.top),
            PointF::new(rect.left, rect.top + r),
        ),
        HotZone::TopRight => (
            PointF::new(rect.right, rect.top),
            PointF::new(rect.right, rect.top + r),
            PointF::new(rect.right - r, rect.top),
        ),
        HotZone::BottomRight => (
            PointF::new(rect.right, rect.bottom),
            PointF::new(rect.right - r, rect.bottom),
            PointF::new(rect.right, rect.bottom - r),
        ),
        HotZone::BottomLeft => (
            PointF::new(rect.left, rect.bottom),
            PointF::new(rect.left, rect.bottom - r),
            PointF::new(rect.left + r, rect.bottom),
        ),
        _ => return None,
    };

    unsafe {
        let path = gfx.d2d_factory.CreatePathGeometry().ok()?;
        let sink = path.Open().ok()?;
        sink.BeginFigure(vertex.to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(p_start.to_vector2());
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p_end.to_vector2(),
            size: D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
        Some(path)
    }
}

/// 构造沿角落四分之一圆弧边界的高光描边几何 (`ID2D1PathGeometry`)。
fn build_corner_arc_stroke_geometry(
    gfx: &SharedGraphics,
    zone: HotZone,
    rect: RectF,
    radius: f32,
) -> Option<ID2D1PathGeometry> {
    let r = radius.max(2.0);
    let (p_start, p_end) = match zone {
        HotZone::TopLeft => (
            PointF::new(rect.left + r, rect.top),
            PointF::new(rect.left, rect.top + r),
        ),
        HotZone::TopRight => (
            PointF::new(rect.right, rect.top + r),
            PointF::new(rect.right - r, rect.top),
        ),
        HotZone::BottomRight => (
            PointF::new(rect.right - r, rect.bottom),
            PointF::new(rect.right, rect.bottom - r),
        ),
        HotZone::BottomLeft => (
            PointF::new(rect.left, rect.bottom - r),
            PointF::new(rect.left + r, rect.bottom),
        ),
        _ => return None,
    };

    unsafe {
        let path = gfx.d2d_factory.CreatePathGeometry().ok()?;
        let sink = path.Open().ok()?;
        sink.BeginFigure(p_start.to_vector2(), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p_end.to_vector2(),
            size: D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close().ok()?;
        Some(path)
    }
}

/// 在给定边界矩形内绘制单个热区（角落柔和发光弧线 / 贴边微晶发光条 + 实时驻留进度 + 150ms 脉冲高亮）。
#[allow(clippy::too_many_arguments)]
fn draw_hotzone_indicator_shape(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    zone: HotZone,
    bounds: RectF,
    dpi_scale: f32,
    dwell_progress: f32,
    pulsed: bool,
    palette: &ThemePalette,
) {
    if zone == HotZone::None || !bounds.is_valid() {
        return;
    }
    let scale = dpi_scale.clamp(1.0, 4.0);
    let dwell = if pulsed {
        1.0
    } else {
        dwell_progress.clamp(0.0, 1.0)
    };
    let accent = palette.accent;
    let boost = if pulsed { 0.30 } else { 0.08 + 0.20 * dwell };
    let core_col = ColorF::rgba(
        (accent.r + boost * (1.0 - accent.r)).clamp(0.0, 1.0),
        (accent.g + boost * (1.0 - accent.g)).clamp(0.0, 1.0),
        (accent.b + boost * (1.0 - accent.b)).clamp(0.0, 1.0),
        if palette.is_high_contrast {
            1.0
        } else if pulsed {
            0.94
        } else {
            0.64 + 0.28 * dwell
        },
    );
    let halo_col = accent.with_alpha(if palette.is_high_contrast {
        0.0
    } else if pulsed {
        0.44
    } else {
        0.22 + 0.20 * dwell
    });
    let rim_col = if palette.is_high_contrast {
        palette.panel_outer_border
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, if pulsed { 0.88 } else { 0.50 + 0.22 * dwell })
    };

    if zone.is_corner() {
        let max_r = bounds.width().min(bounds.height()).max(4.0);
        let active_r = max_r * (0.58 + 0.42 * dwell);
        if !palette.is_high_contrast
            && let Some(halo_geo) = build_corner_sector_geometry(gfx, zone, bounds, max_r)
            && let Some(halo_br) = create_solid_brush(rt, halo_col)
        {
            let b: ID2D1Brush = halo_br.cast().unwrap();
            unsafe {
                rt.FillGeometry(&halo_geo, &b, None);
            }
        }
        if let Some(core_geo) = build_corner_sector_geometry(gfx, zone, bounds, active_r)
            && let Some(core_br) = create_solid_brush(rt, core_col)
        {
            let b: ID2D1Brush = core_br.cast().unwrap();
            unsafe {
                rt.FillGeometry(&core_geo, &b, None);
            }
        }
        let arc_inset = (0.75 * scale).min(active_r * 0.25);
        if let Some(arc_geo) =
            build_corner_arc_stroke_geometry(gfx, zone, bounds, (active_r - arc_inset).max(2.0))
            && let Some(rim_br) = create_solid_brush(rt, rim_col)
        {
            let b: ID2D1Brush = rim_br.cast().unwrap();
            let round = gfx.get_or_create_round_stroke_style();
            let stroke_w = if palette.is_high_contrast {
                (1.6 * scale).min(3.5)
            } else if pulsed {
                (1.5 * scale).min(3.2)
            } else {
                (1.15 * scale).min(2.6)
            };
            unsafe {
                rt.DrawGeometry(&arc_geo, &b, stroke_w, round.as_ref());
            }
        }
        return;
    }

    // 4 贴边指示条：柔和半透明底条 + 中心向外扩展的驻留进度高亮芯 + DPI 感知圆角/高光边线
    let min_side = bounds.width().min(bounds.height());
    let radius = (min_side * 0.5).min(3.2 * scale).max(1.5);
    let is_horiz = matches!(zone, HotZone::TopEdge | HotZone::BottomEdge);

    if palette.is_high_contrast {
        fill_rounded_rect(rt, bounds, radius, core_col);
        let inset = (0.6 * scale).min(min_side * 0.2);
        draw_rounded_rect(
            rt,
            bounds.inset(inset, inset),
            (radius - inset).max(0.5),
            (1.4 * scale).min(3.0),
            rim_col,
        );
        return;
    }

    // 线性渐变柔和淡入淡出边条底座
    unsafe {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: halo_col.with_alpha(0.08).to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 0.22,
                color: core_col.scale_alpha(0.70).to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 0.50,
                color: core_col.to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 0.78,
                color: core_col.scale_alpha(0.70).to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: halo_col.with_alpha(0.08).to_d2d(),
            },
        ];
        let props = if is_horiz {
            D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: PointF::new(bounds.left, bounds.top).to_vector2(),
                endPoint: PointF::new(bounds.right, bounds.top).to_vector2(),
            }
        } else {
            D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: PointF::new(bounds.left, bounds.top).to_vector2(),
                endPoint: PointF::new(bounds.left, bounds.bottom).to_vector2(),
            }
        };
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
        {
            let rr = crate::render::d2d::rounded_rect(bounds.to_d2d(), radius);
            rt.FillRoundedRectangle(&rr, &grad);
        } else {
            fill_rounded_rect(rt, bounds, radius, core_col);
        }
    }

    // 驻留进度高光芯（从中心双向展开，直观提示热区悬停进度；150ms 触发脉冲时满幅增亮）
    let prog_frac = if pulsed { 1.0 } else { 0.18 + 0.82 * dwell };
    let inset_px = (0.6 * scale).min(min_side * 0.22);
    let prog_rect = if is_horiz {
        let pw = (bounds.width() * prog_frac).max(bounds.height());
        let px = bounds.left + (bounds.width() - pw) * 0.5;
        RectF::from_xywh(
            px,
            bounds.top + inset_px,
            pw,
            (bounds.height() - inset_px * 2.0).max(1.5),
        )
    } else {
        let ph = (bounds.height() * prog_frac).max(bounds.width());
        let py = bounds.top + (bounds.height() - ph) * 0.5;
        RectF::from_xywh(
            bounds.left + inset_px,
            py,
            (bounds.width() - inset_px * 2.0).max(1.5),
            ph,
        )
    };
    fill_rounded_rect(
        rt,
        prog_rect,
        (prog_rect.width().min(prog_rect.height()) * 0.5).max(1.0),
        rim_col.scale_alpha(if pulsed { 0.88 } else { 0.68 }),
    );
    if pulsed {
        let border_inset = (0.5 * scale).min(min_side * 0.18);
        draw_rounded_rect(
            rt,
            bounds.inset(border_inset, border_inset),
            (radius - border_inset).max(0.5),
            (1.1 * scale).min(2.4),
            rim_col.scale_alpha(0.75),
        );
    }
}

/// 统一 D2D 8 热区指示器渲染入口（实机 `<= 24px` 指示条与 `--snapshot-phase4` 共用）。
pub fn render_hotzone_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &HotZoneRenderParams<'_>,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    if params.zone == HotZone::None {
        return;
    }
    let scale = params.dpi_scale.clamp(1.0, 4.0);
    let ox = params.origin.0;
    let oy = params.origin.1;
    let w = params.rect_size.0.max(4.0);
    let h = params.rect_size.1.max(4.0);
    let bounds = RectF::from_xywh(ox, oy, w, h);

    if !params.show_label_capsule {
        draw_hotzone_indicator_shape(
            gfx,
            rt,
            params.zone,
            bounds,
            scale,
            params.dwell_progress,
            params.pulsed,
            palette,
        );
        return;
    }

    // 展示模式（`--snapshot-phase4` 或大区域预览）：先绘制贴边/角标微光条，再紧邻绘制本地化动作微晶胶囊
    let strip_thick = (if params.zone.is_corner() { 18.0 * scale } else { 8.0 * scale }).min(22.0);
    let indicator_bounds = match params.zone {
        HotZone::TopLeft => RectF::from_xywh(ox, oy, strip_thick, strip_thick),
        HotZone::TopRight => RectF::from_xywh(ox + w - strip_thick, oy, strip_thick, strip_thick),
        HotZone::BottomLeft => RectF::from_xywh(ox, oy + h - strip_thick, strip_thick, strip_thick),
        HotZone::BottomRight => {
            RectF::from_xywh(ox + w - strip_thick, oy + h - strip_thick, strip_thick, strip_thick)
        }
        HotZone::TopEdge => RectF::from_xywh(ox + w * 0.15, oy, w * 0.70, strip_thick),
        HotZone::BottomEdge => {
            RectF::from_xywh(ox + w * 0.15, oy + h - strip_thick, w * 0.70, strip_thick)
        }
        HotZone::LeftEdge => RectF::from_xywh(ox, oy + h * 0.15, strip_thick, h * 0.70),
        HotZone::RightEdge => {
            RectF::from_xywh(ox + w - strip_thick, oy + h * 0.15, strip_thick, h * 0.70)
        }
        HotZone::None => bounds,
    };

    draw_hotzone_indicator_shape(
        gfx,
        rt,
        params.zone,
        indicator_bounds,
        scale,
        params.dwell_progress,
        params.pulsed,
        palette,
    );

    let zone_name = localized_hotzone_name(params.zone, i18n);
    let label_text = if params.action_label.trim().is_empty() {
        zone_name
    } else {
        i18n.tr_fmt("{0} · {1}", "{0} · {1}", &[&zone_name, params.action_label.trim()])
    };

    let font_px = (12.0 * scale).max(11.8);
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
    let text_w = measure_text_width_dip(&gfx.dwrite_factory, &label_text, &fmt);
    let icon_sz = 13.0 * scale;
    let pad_x = 10.0 * scale;
    let cap_w = (pad_x * 2.0 + icon_sz + 6.0 * scale + text_w).min((w - 12.0).max(80.0));
    let cap_h = (30.0 * scale).max(26.0);

    let (cap_x, cap_y) = match params.zone {
        HotZone::TopLeft => (ox + 10.0 * scale, oy + 12.0 * scale),
        HotZone::TopRight => (ox + w - cap_w - 10.0 * scale, oy + 12.0 * scale),
        HotZone::BottomLeft => (ox + 10.0 * scale, oy + h - cap_h - 12.0 * scale),
        HotZone::BottomRight => (ox + w - cap_w - 10.0 * scale, oy + h - cap_h - 12.0 * scale),
        HotZone::TopEdge => (ox + (w - cap_w) * 0.5, oy + strip_thick + 8.0 * scale),
        HotZone::BottomEdge => (ox + (w - cap_w) * 0.5, oy + h - strip_thick - cap_h - 8.0 * scale),
        HotZone::LeftEdge => (ox + strip_thick + 8.0 * scale, oy + (h - cap_h) * 0.5),
        HotZone::RightEdge => (ox + w - strip_thick - cap_w - 8.0 * scale, oy + (h - cap_h) * 0.5),
        HotZone::None => (ox, oy),
    };
    let cap_rect = RectF::from_xywh(
        cap_x.clamp(ox + 2.0, (ox + w - cap_w - 2.0).max(ox + 2.0)),
        cap_y.clamp(oy + 2.0, (oy + h - cap_h - 2.0).max(oy + 2.0)),
        cap_w,
        cap_h,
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

    let icon = match params.zone {
        HotZone::TopEdge => VectorIconId::ActionArrowUp,
        HotZone::BottomEdge => VectorIconId::ActionArrowDown,
        HotZone::LeftEdge => VectorIconId::ActionArrowLeft,
        HotZone::RightEdge => VectorIconId::ActionArrowRight,
        _ => VectorIconId::PropSpotlightBorder,
    };
    let is_rtl = i18n.is_rtl();
    let icon_x = rtl_x(cap_rect.left, cap_rect.width(), cap_rect.left + pad_x, icon_sz, is_rtl);
    let icon_y = cap_rect.top + (cap_rect.height() - icon_sz) * 0.5;
    let accent_fg = resolve_wcag_accessible_fg(palette.accent_text, palette.panel_bg, palette);
    let text_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);

    render_vector_icon_d2d(
        gfx,
        rt,
        icon,
        RectF::from_xywh(icon_x, icon_y, icon_sz, icon_sz),
        accent_fg,
        Some(1.8),
    );
    let text_x_ltr = cap_rect.left + pad_x + icon_sz + 6.0 * scale;
    let text_w_avail = (cap_rect.right - pad_x - text_x_ltr).max(16.0);
    let text_x = rtl_x(cap_rect.left, cap_rect.width(), text_x_ltr, text_w_avail, is_rtl);
    draw_dwrite_text(
        rt,
        &label_text,
        &fmt,
        RectF::from_xywh(text_x, cap_rect.top, text_w_avail, cap_rect.height()),
        text_fg,
    );
}

//! 8 触发角柔和发光微方框 / 微晶贴边指示胶囊纯 Direct2D 渲染 (`overlays/gesture_hotzone/hotzone_render.rs`)。
//!
//! 严格对齐原 C++ `HotZoneIndicatorOverlay.cpp` 与 `test_hotcorner_edges_e2e.ps1` 契约：
//! - 支持全部 8 热区 (`TopLeft`, `TopEdge`, `TopRight`, `RightEdge`, `BottomRight`, `BottomEdge`, `BottomLeft`, `LeftEdge`)；
//! - 4 角落按 `14 DIP * dpi_scale` 自然缩放（200% DPI = `28x28`，安全上限 `64px` 绝不触发 Focus Assist），
//!   4 贴边严格保持厚度 `<= 24px`（`6 DIP * dpi_scale`），零抢焦、零穿透；
//! - 角落渲染全铺饱满 SDF 等效圆角方框（`radius = min * 0.65`）、贴边渲染全幅饱满胶囊（`radius = min * 0.92`），
//!   即使 `dwell_progress == 0` 常规悬停态亦保持与 `main` 1:1 一致的视觉饱满度 + 150ms 触发脉冲高亮；
//! - 全文接入 `OverlayI18n::tr` (`SPEC.md` §4.2 Group B/C)、5 档材质、WCAG AAA 高对比度与 RTL 镜像。

use t3k_gesture::{
    HotZone, HotZoneGeometryParams, MonitorRectInfo, ScreenRect as GestureScreenRect,
    compute_zone_indicator_rect,
};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::native_win::render_vector_icon_d2d;
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_dwrite_text, draw_glass_capsule_d2d, draw_rounded_rect, fill_rounded_rect,
    measure_text_width_dip, overlay_text_format, resolve_wcag_accessible_fg, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// `test_hotcorner_edges_e2e.ps1` 硬性门禁：4 贴边微光指示条厚度上限 (`<= 24px`)。
pub const MAX_HOTZONE_INDICATOR_THICKNESS_PX: i32 = 24;

/// 4 角落指示器物理像素安全上限（对齐 `main` `14 DIP` 在 100%~400% DPI 下的自然缩放，杜绝 Focus Assist 全屏误判）。
pub const MAX_HOTZONE_CORNER_SIZE_PX: i32 = 64;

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

/// 计算热区微光指示器物理像素矩形（4 角落按 `14 DIP * dpi_scale` 自然缩放，200% DPI = `28x28`；
/// 4 贴边厚度严守 `<= 24px`，均紧贴显示器物理外沿）。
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
    let max_edge_t = MAX_HOTZONE_INDICATOR_THICKNESS_PX;
    let max_corner = MAX_HOTZONE_CORNER_SIZE_PX;
    match zone {
        HotZone::TopLeft => GestureScreenRect::new(
            rc.left,
            rc.top,
            rc.left + raw.width().clamp(4, max_corner),
            rc.top + raw.height().clamp(4, max_corner),
        ),
        HotZone::TopRight => GestureScreenRect::new(
            rc.right - raw.width().clamp(4, max_corner),
            rc.top,
            rc.right,
            rc.top + raw.height().clamp(4, max_corner),
        ),
        HotZone::BottomLeft => GestureScreenRect::new(
            rc.left,
            rc.bottom - raw.height().clamp(4, max_corner),
            rc.left + raw.width().clamp(4, max_corner),
            rc.bottom,
        ),
        HotZone::BottomRight => GestureScreenRect::new(
            rc.right - raw.width().clamp(4, max_corner),
            rc.bottom - raw.height().clamp(4, max_corner),
            rc.right,
            rc.bottom,
        ),
        HotZone::TopEdge => GestureScreenRect::new(
            raw.left,
            rc.top,
            raw.right,
            rc.top + raw.height().clamp(4, max_edge_t),
        ),
        HotZone::BottomEdge => GestureScreenRect::new(
            raw.left,
            rc.bottom - raw.height().clamp(4, max_edge_t),
            raw.right,
            rc.bottom,
        ),
        HotZone::LeftEdge => GestureScreenRect::new(
            rc.left,
            raw.top,
            rc.left + raw.width().clamp(4, max_edge_t),
            raw.bottom,
        ),
        HotZone::RightEdge => GestureScreenRect::new(
            rc.right - raw.width().clamp(4, max_edge_t),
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

/// 在给定边界矩形内绘制单个热区（1:1 复刻 `main:HotZoneIndicatorOverlay.cpp:307-350`）：
/// - 角落：全铺 SDF 等效圆角方框（`radius = min(halfW, halfH) * 0.65`），即使 `dwell_progress == 0` 亦饱满清晰；
/// - 贴边：全幅饱满微光胶囊（`radius = min(halfW, halfH) * 0.92`），配合 `edgeHighlightPx = max(1, scale)` 高光内缘；
/// - 悬停驻留进度 (`dwell > 0`) 叠加柔和内核提亮，150ms 触发脉冲 (`pulsed`) 全幅增亮至 `0.92` + `0.48` 白边。
#[allow(clippy::too_many_arguments)]
fn draw_hotzone_indicator_shape(
    _gfx: &SharedGraphics,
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

    // 对齐 main SDF 矩形边界 `(halfW - 0.5, halfH - 0.5)`，保留 0.5px 抗锯齿余量
    let box_rc = if bounds.width() > 2.0 && bounds.height() > 2.0 {
        bounds.inset(0.5, 0.5)
    } else {
        bounds
    };
    let half_w = box_rc.width() * 0.5;
    let half_h = box_rc.height() * 0.5;
    let min_half = half_w.min(half_h).max(1.0);
    let radius = if zone.is_corner() {
        (min_half * 0.65).max(1.5)
    } else {
        (min_half * 0.92).max(1.5)
    };

    // 对齐 main `HotZoneIndicatorOverlay.cpp:312-322`：常规悬停态（含 dwell == 0）保持 0.72/0.78 饱满不透明度
    let base_alpha = if palette.is_high_contrast {
        1.0
    } else if pulsed {
        0.92
    } else if palette.is_dark {
        (0.72 + 0.14 * dwell).min(0.88)
    } else {
        (0.78 + 0.12 * dwell).min(0.90)
    };
    let glow_boost = if pulsed {
        0.28
    } else {
        0.08 + 0.14 * dwell
    };
    let accent = palette.accent;
    let core_r = (accent.r + glow_boost * (1.0 - accent.r)).clamp(0.0, 1.0);
    let core_g = (accent.g + glow_boost * (1.0 - accent.g)).clamp(0.0, 1.0);
    let core_b = (accent.b + glow_boost * (1.0 - accent.b)).clamp(0.0, 1.0);
    let core_col = ColorF::rgba(core_r, core_g, core_b, base_alpha);

    let rim_mix = if pulsed {
        0.48
    } else {
        0.26 + 0.14 * dwell
    };
    let rim_col = if palette.is_high_contrast {
        palette.panel_outer_border
    } else {
        ColorF::rgba(
            (core_r + rim_mix * (1.0 - core_r)).clamp(0.0, 1.0),
            (core_g + rim_mix * (1.0 - core_g)).clamp(0.0, 1.0),
            (core_b + rim_mix * (1.0 - core_b)).clamp(0.0, 1.0),
            base_alpha,
        )
    };

    // 1. 全铺饱满主底形（角落圆角方框 / 贴边饱满胶囊）
    fill_rounded_rect(rt, box_rc, radius, core_col);

    // 2. 悬停驻留进度视觉增强：仅在 dwell > 0.02 时在饱满底形内叠加柔和进度核心（绝不削减常规悬停态饱满度）
    if !palette.is_high_contrast && !pulsed && dwell > 0.02 {
        let inset_px = (0.75 * scale).min(min_half * 0.45);
        let prog_col = ColorF::rgba(1.0, 1.0, 1.0, (0.22 + 0.28 * dwell) * base_alpha);
        if zone.is_corner() {
            let inner = box_rc.inset(inset_px, inset_px);
            let frac = 0.45 + 0.55 * dwell;
            let pw = (inner.width() * frac).max(2.0);
            let ph = (inner.height() * frac).max(2.0);
            let prog_rc = RectF::from_xywh(
                inner.left + (inner.width() - pw) * 0.5,
                inner.top + (inner.height() - ph) * 0.5,
                pw,
                ph,
            );
            fill_rounded_rect(
                rt,
                prog_rc,
                (prog_rc.width().min(prog_rc.height()) * 0.32).max(1.0),
                prog_col,
            );
        } else {
            let is_horiz = matches!(zone, HotZone::TopEdge | HotZone::BottomEdge);
            let prog_rc = if is_horiz {
                let pw = (box_rc.width() * (0.25 + 0.75 * dwell)).max(box_rc.height());
                RectF::from_xywh(
                    box_rc.left + (box_rc.width() - pw) * 0.5,
                    box_rc.top + inset_px,
                    pw,
                    (box_rc.height() - inset_px * 2.0).max(1.5),
                )
            } else {
                let ph = (box_rc.height() * (0.25 + 0.75 * dwell)).max(box_rc.width());
                RectF::from_xywh(
                    box_rc.left + inset_px,
                    box_rc.top + (box_rc.height() - ph) * 0.5,
                    (box_rc.width() - inset_px * 2.0).max(1.5),
                    ph,
                )
            };
            fill_rounded_rect(
                rt,
                prog_rc,
                (prog_rc.width().min(prog_rc.height()) * 0.5).max(1.0),
                prog_col,
            );
        }
    }

    // 3. 1:1 边缘高亮内缘描边（对齐 main `edgeHighlightPx = max(1.0f, dpiScale)`）
    let edge_w = if palette.is_high_contrast {
        (1.6 * scale).min(3.5)
    } else {
        scale.clamp(1.0, 3.0)
    };
    let stroke_inset = (edge_w * 0.5).min(min_half * 0.48);
    draw_rounded_rect(
        rt,
        box_rc.inset(stroke_inset, stroke_inset),
        (radius - stroke_inset).max(0.5),
        edge_w,
        rim_col,
    );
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
    let strip_thick = if params.zone.is_corner() {
        (14.0 * scale).clamp(14.0, MAX_HOTZONE_CORNER_SIZE_PX as f32)
    } else {
        (6.0 * scale).clamp(6.0, MAX_HOTZONE_INDICATOR_THICKNESS_PX as f32)
    };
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

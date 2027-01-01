// ─────────────────────────────────────────────────────────────────────────────
// ui_native/widgets.rs — 纯原生 Direct2D 共享基础原语、16 语种 RTL 镜像布局、
//                        滚动状态与滚动条、按钮/胶囊/阴影卡/滑块/开关/下拉框/3 阶叠层缩略槽
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect,
};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::ui_native::theme::{ThemeFonts, ThemePalette, with_alpha};
use t3k_window_manager::core::geometry::clamp_finite_f32;
use t3k_window_manager::core::i18n::WindowKitLanguage;
use t3k_window_manager::pal::LayoutThumbData;
use windows::Foundation::Numerics::Vector2 as D2D_POINT_2F;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, ID2D1RenderTarget, ID2D1SolidColorBrush,
};

/// 轻量 DIP 矩形几何原语
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    #[inline]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    #[inline]
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    #[inline]
    pub fn contains(self, px: f32, py: f32) -> bool {
        self.w > 0.0
            && self.h > 0.0
            && px >= self.x
            && px < self.x + self.w
            && py >= self.y
            && py < self.y + self.h
    }

    #[inline]
    pub fn inset(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: (self.w - dx * 2.0).max(0.0),
            h: (self.h - dy * 2.0).max(0.0),
        }
    }

    #[inline]
    pub fn to_d2d(self) -> D2D_RECT_F {
        rect_f(
            self.x,
            self.y,
            self.x + self.w.max(0.0),
            self.y + self.h.max(0.0),
        )
    }
}

/// 16 语种 RTL 水平镜像坐标 helper：将容器内 LTR 子项 X 坐标按需镜像
#[inline]
pub fn rtl_x(
    container_x: f32,
    container_w: f32,
    child_x_ltr: f32,
    child_w: f32,
    is_rtl: bool,
) -> f32 {
    if is_rtl {
        container_x + container_w - (child_x_ltr - container_x) - child_w
    } else {
        child_x_ltr
    }
}

/// 16 语种 RTL 子矩形镜像 helper
#[inline]
pub fn rtl_rect(container: RectF, child_ltr: RectF, is_rtl: bool) -> RectF {
    RectF {
        x: rtl_x(container.x, container.w, child_ltr.x, child_ltr.w, is_rtl),
        y: child_ltr.y,
        w: child_ltr.w,
        h: child_ltr.h,
    }
}

#[inline]
pub fn natural_text_align(_is_rtl: bool) -> TextAlign {
    TextAlign::Leading
}

/// 通用单轴滚动状态（支持垂直列表与横向标签条、鼠标滚轮与自动滚入可视区）
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollState {
    pub offset: f32,
    pub content_size: f32,
    pub viewport_size: f32,
    pub dragging_thumb: bool,
    pub drag_start_mouse: f32,
    pub drag_start_offset: f32,
}

impl ScrollState {
    #[inline]
    pub fn max_offset(&self) -> f32 {
        (self.content_size - self.viewport_size).max(0.0)
    }

    #[inline]
    pub fn clamp(&mut self) {
        self.offset = clamp_finite_f32(self.offset, 0.0, self.max_offset());
    }

    pub fn set_metrics(&mut self, viewport: f32, content: f32) {
        self.viewport_size = viewport.max(0.0);
        self.content_size = content.max(self.viewport_size);
        self.clamp();
    }

    pub fn scroll_by(&mut self, delta: f32) -> bool {
        let prev = self.offset;
        self.offset = clamp_finite_f32(self.offset + delta, 0.0, self.max_offset());
        (self.offset - prev).abs() > 0.01
    }

    pub fn ensure_visible(&mut self, item_start: f32, item_size: f32) {
        if self.viewport_size <= 0.0 {
            self.offset = 0.0;
            return;
        }
        let item_end = item_start + item_size;
        if item_start < self.offset {
            self.offset = item_start;
        } else if item_end > self.offset + self.viewport_size {
            self.offset = item_end - self.viewport_size;
        }
        self.clamp();
    }

    pub fn v_thumb_rect(&self, viewport: RectF, is_rtl: bool) -> Option<RectF> {
        let max_off = self.max_offset();
        if max_off <= 0.5 || viewport.h <= 24.0 {
            return None;
        }
        let bar_w = 5.0;
        let track_h = (viewport.h - 8.0).max(16.0);
        let ratio = clamp_finite_f32(self.viewport_size / self.content_size.max(1.0), 0.08, 1.0);
        let thumb_h = clamp_finite_f32(track_h * ratio, 24.0, track_h);
        let travel = (track_h - thumb_h).max(1.0);
        let progress = clamp_finite_f32(self.offset / max_off, 0.0, 1.0);
        let ty = viewport.y + 4.0 + travel * progress;
        let tx = if is_rtl {
            viewport.x + 2.0
        } else {
            viewport.right() - bar_w - 2.0
        };
        Some(RectF::new(tx, ty, bar_w, thumb_h))
    }

    pub fn update_drag_v(&mut self, mouse_y: f32, viewport_h: f32) {
        let max_off = self.max_offset();
        if max_off <= 0.5 {
            return;
        }
        let track_h = (viewport_h - 8.0).max(16.0);
        let ratio = clamp_finite_f32(self.viewport_size / self.content_size.max(1.0), 0.08, 1.0);
        let thumb_h = clamp_finite_f32(track_h * ratio, 24.0, track_h);
        let travel = (track_h - thumb_h).max(1.0);
        let dy = mouse_y - self.drag_start_mouse;
        self.offset = clamp_finite_f32(
            self.drag_start_offset + (dy / travel) * max_off,
            0.0,
            max_off,
        );
    }

    pub fn draw_v_scrollbar(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        viewport: RectF,
        pal: &ThemePalette,
        is_rtl: bool,
        hovered: bool,
    ) {
        if let Some(thumb) = self.v_thumb_rect(viewport, is_rtl) {
            let color = if self.dragging_thumb || hovered {
                with_alpha(pal.text_muted, 0.72)
            } else {
                with_alpha(pal.text_muted, 0.38)
            };
            fill_rounded_rect(rt, brush, thumb, thumb.w * 0.5, color);
        }
    }
}

#[inline]
pub fn fill_rect(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    color: D2D1_COLOR_F,
) {
    if rect.w <= 0.0 || rect.h <= 0.0 || color.a <= 0.001 {
        return;
    }
    unsafe {
        brush.SetColor(&color);
        rt.FillRectangle(&rect.to_d2d(), brush);
    }
}

#[inline]
pub fn fill_rounded_rect(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    color: D2D1_COLOR_F,
) {
    if rect.w <= 0.0 || rect.h <= 0.0 || color.a <= 0.001 {
        return;
    }
    let r = clamp_finite_f32(radius, 0.0, (rect.w.min(rect.h)) * 0.5);
    unsafe {
        brush.SetColor(&color);
        if r <= 0.25 {
            rt.FillRectangle(&rect.to_d2d(), brush);
        } else {
            rt.FillRoundedRectangle(&rounded_rect(rect.to_d2d(), r), brush);
        }
    }
}

#[inline]
pub fn stroke_rounded_rect(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    stroke_width: f32,
    color: D2D1_COLOR_F,
) {
    if rect.w <= 0.0 || rect.h <= 0.0 || stroke_width <= 0.0 || color.a <= 0.001 {
        return;
    }
    let half = stroke_width * 0.5;
    let inset = rect.inset(half, half);
    if inset.w <= 0.0 || inset.h <= 0.0 {
        return;
    }
    let r = clamp_finite_f32((radius - half).max(0.0), 0.0, (inset.w.min(inset.h)) * 0.5);
    unsafe {
        brush.SetColor(&color);
        if r <= 0.25 {
            rt.DrawRectangle(&inset.to_d2d(), brush, stroke_width, None);
        } else {
            rt.DrawRoundedRectangle(&rounded_rect(inset.to_d2d(), r), brush, stroke_width, None);
        }
    }
}

pub fn draw_soft_shadow(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    offset_y: f32,
    spread: f32,
    shadow_color: D2D1_COLOR_F,
) {
    if shadow_color.a <= 0.005 || spread <= 0.5 {
        return;
    }
    let steps = 3;
    for i in 0..steps {
        let t = (i + 1) as f32 / steps as f32;
        let pad = spread * t;
        let alpha = shadow_color.a * (1.0 - t * 0.72) * 0.45;
        let r = RectF::new(
            rect.x - pad * 0.65,
            rect.y + offset_y * t - pad * 0.25,
            rect.w + pad * 1.3,
            rect.h + pad * 1.1,
        );
        fill_rounded_rect(
            rt,
            brush,
            r,
            radius + pad * 0.6,
            with_alpha(shadow_color, alpha),
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    text: &str,
    rect: RectF,
    lang: WindowKitLanguage,
    size_dip: f32,
    weight: TextWeight,
    align: TextAlign,
    para_align: TextParaAlign,
    color: D2D1_COLOR_F,
    wrap: bool,
    ellipsis: bool,
) {
    if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 || color.a <= 0.001 {
        return;
    }
    let Ok(fmt) = gfx.ui_text_format_styled(lang, size_dip, weight, align, para_align, wrap, ellipsis)
    else {
        return;
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        brush.SetColor(&color);
        rt.DrawText(
            &wide,
            &fmt,
            &rect.to_d2d(),
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

pub fn measure_ui_text_width(
    gfx: &SharedGraphics,
    text: &str,
    lang: WindowKitLanguage,
    size_dip: f32,
    weight: TextWeight,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let Ok(fmt) = gfx.ui_text_format_styled(
        lang,
        size_dip,
        weight,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        false,
    ) else {
        return text.chars().count() as f32 * size_dip * 0.6;
    };
    gfx.measure_text_width(text, &fmt)
        .unwrap_or_else(|| text.chars().count() as f32 * size_dip * 0.6)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_icon_label_button(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    bg: D2D1_COLOR_F,
    border: Option<D2D1_COLOR_F>,
    fg: D2D1_COLOR_F,
    icon: Option<(LucideIcon, f32, bool)>,
    label: &str,
    lang: WindowKitLanguage,
    font_size: f32,
    weight: TextWeight,
) {
    fill_rounded_rect(rt, brush, rect, radius, bg);
    if let Some(bc) = border {
        stroke_rounded_rect(rt, brush, rect, radius, 1.0, bc);
    }
    let text_w = measure_ui_text_width(gfx, label, lang, font_size, weight);
    let is_rtl = lang.is_rtl();
    match icon {
        Some((ic, ic_sz, filled)) if !label.is_empty() => {
            let gap = 6.0;
            let total_w = (ic_sz + gap + text_w).min((rect.w - 8.0).max(ic_sz));
            let start_x = rect.x + (rect.w - total_w) * 0.5;
            let ic_y = rect.y + (rect.h - ic_sz) * 0.5;
            if is_rtl {
                let ic_x = start_x + total_w - ic_sz;
                let tx_rect = RectF::new(start_x, rect.y, (total_w - ic_sz - gap).max(4.0), rect.h);
                icons.draw_icon(gfx, rt, brush, ic, ic_x, ic_y, ic_sz, fg, 1.9, filled);
                draw_text(
                    gfx, rt, brush, label, tx_rect, lang, font_size, weight, TextAlign::Center,
                    TextParaAlign::Center, fg, false, true,
                );
            } else {
                let tx_rect = RectF::new(
                    start_x + ic_sz + gap,
                    rect.y,
                    (total_w - ic_sz - gap).max(4.0),
                    rect.h,
                );
                icons.draw_icon(gfx, rt, brush, ic, start_x, ic_y, ic_sz, fg, 1.9, filled);
                draw_text(
                    gfx, rt, brush, label, tx_rect, lang, font_size, weight, TextAlign::Center,
                    TextParaAlign::Center, fg, false, true,
                );
            }
        }
        Some((ic, ic_sz, filled)) => {
            let ic_x = rect.x + (rect.w - ic_sz) * 0.5;
            let ic_y = rect.y + (rect.h - ic_sz) * 0.5;
            icons.draw_icon(gfx, rt, brush, ic, ic_x, ic_y, ic_sz, fg, 1.9, filled);
        }
        None => {
            draw_text(
                gfx,
                rt,
                brush,
                label,
                rect.inset(6.0, 0.0),
                lang,
                font_size,
                weight,
                TextAlign::Center,
                TextParaAlign::Center,
                fg,
                false,
                true,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_keycap_badge(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    text: &str,
    active: bool,
    pal: &ThemePalette,
    fonts: &ThemeFonts,
    lang: WindowKitLanguage,
) {
    let bg = if active { pal.qs_keycap_active_bg } else { pal.qs_keycap_bg };
    let border = if active { pal.accent_subtle_border } else { pal.qs_keycap_border };
    let fg = if active { pal.accent } else { pal.text_secondary };
    fill_rounded_rect(rt, brush, rect, radius, bg);
    stroke_rounded_rect(rt, brush, rect, radius, 1.0, border);
    draw_text(
        gfx,
        rt,
        brush,
        text,
        rect,
        lang,
        fonts.caption,
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        fg,
        false,
        false,
    );
}

#[allow(clippy::too_many_arguments, dead_code)]
pub fn draw_slider(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    min: f32,
    max: f32,
    value: f32,
    enabled: bool,
    hovered: bool,
    dragging: bool,
    pal: &ThemePalette,
) {
    draw_slider_rtl(rt, brush, rect, min, max, value, enabled, hovered, dragging, false, pal);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_slider_rtl(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    min: f32,
    max: f32,
    value: f32,
    enabled: bool,
    hovered: bool,
    dragging: bool,
    is_rtl: bool,
    pal: &ThemePalette,
) {
    let span = (max - min).max(1e-4);
    let ratio = clamp_finite_f32((value - min) / span, 0.0, 1.0);
    let thumb_r = if dragging { 8.5 } else if hovered { 8.0 } else { 7.0 };
    let track_l = rect.x + thumb_r;
    let track_r = (rect.right() - thumb_r).max(track_l + 4.0);
    let track_w = track_r - track_l;
    let cy = rect.y + rect.h * 0.5;
    let track_h = 4.0;

    let alpha_mul = if enabled { 1.0 } else { 0.45 };
    let track_rect = RectF::new(track_l, cy - track_h * 0.5, track_w, track_h);
    fill_rounded_rect(
        rt,
        brush,
        track_rect,
        2.0,
        with_alpha(pal.border_strong, pal.border_strong.a * alpha_mul),
    );

    let fill_w = track_w * ratio;
    if fill_w > 0.5 {
        let fill_x = if is_rtl { track_r - fill_w } else { track_l };
        let fill_rect_box = RectF::new(fill_x, cy - track_h * 0.5, fill_w, track_h);
        fill_rounded_rect(rt, brush, fill_rect_box, 2.0, with_alpha(pal.accent, alpha_mul));
    }

    let cx = if is_rtl { track_r - fill_w } else { track_l + fill_w };
    unsafe {
        brush.SetColor(&with_alpha(pal.card_bg, alpha_mul));
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: thumb_r,
                radiusY: thumb_r,
            },
            brush,
        );
        brush.SetColor(&with_alpha(pal.accent, alpha_mul));
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: thumb_r,
                radiusY: thumb_r,
            },
            brush,
            2.0,
            None,
        );
        let inner_r = if dragging { 4.2 } else { 3.5 };
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: inner_r,
                radiusY: inner_r,
            },
            brush,
        );
    }
}

#[allow(dead_code)]
pub fn slider_value_from_x(rect: RectF, mouse_x: f32, min: i32, max: i32, step: i32) -> i32 {
    slider_value_from_x_rtl(rect, mouse_x, min, max, step, false)
}

pub fn slider_value_from_x_rtl(
    rect: RectF,
    mouse_x: f32,
    min: i32,
    max: i32,
    step: i32,
    is_rtl: bool,
) -> i32 {
    let thumb_r = 8.0;
    let track_l = rect.x + thumb_r;
    let track_w = (rect.w - thumb_r * 2.0).max(4.0);
    let track_r = track_l + track_w;
    let raw_ratio = if is_rtl {
        (track_r - mouse_x) / track_w
    } else {
        (mouse_x - track_l) / track_w
    };
    let ratio = clamp_finite_f32(raw_ratio, 0.0, 1.0);
    let raw = min as f32 + ratio * (max - min) as f32;
    let s = step.max(1) as f32;
    let snapped = ((raw - min as f32) / s).round() * s + min as f32;
    let v = snapped.round() as i32;
    if v < min {
        min
    } else if v > max {
        max
    } else {
        v
    }
}

pub fn draw_switch(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    checked: bool,
    hovered: bool,
    is_rtl: bool,
    pal: &ThemePalette,
) {
    let r = rect.h * 0.5;
    if checked {
        let bg = if hovered { pal.accent_hover } else { pal.accent };
        fill_rounded_rect(rt, brush, rect, r, bg);
    } else {
        let bg = if hovered { pal.btn_secondary_hover } else { pal.well_bg };
        fill_rounded_rect(rt, brush, rect, r, bg);
        stroke_rounded_rect(rt, brush, rect, r, 1.2, pal.border_strong);
    }
    let knob_r = (rect.h * 0.5 - 3.5).max(4.0);
    let on_right = if is_rtl { !checked } else { checked };
    let cx = if on_right {
        rect.right() - r
    } else {
        rect.x + r
    };
    let cy = rect.y + r;
    let knob_col = if checked { pal.text_on_accent } else { pal.text_secondary };
    unsafe {
        brush.SetColor(&knob_col);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: knob_r,
                radiusY: knob_r,
            },
            brush,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_combo_box(
    gfx: &SharedGraphics,
    icons: &IconCache,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    current_label: &str,
    hovered: bool,
    open: bool,
    pal: &ThemePalette,
    fonts: &ThemeFonts,
    lang: WindowKitLanguage,
) {
    let bg = if hovered || open { pal.card_hover_bg } else { pal.input_bg };
    let border = if open { pal.accent } else { pal.border_strong };
    fill_rounded_rect(rt, brush, rect, 6.0, bg);
    stroke_rounded_rect(rt, brush, rect, 6.0, 1.0, border);
    let is_rtl = lang.is_rtl();
    let chev_sz = 14.0;
    let chev_x = if is_rtl {
        rect.x + 10.0
    } else {
        rect.right() - chev_sz - 10.0
    };
    let chev_y = rect.y + (rect.h - chev_sz) * 0.5;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::ChevronDown,
        chev_x,
        chev_y,
        chev_sz,
        pal.text_secondary,
        1.85,
        false,
    );
    let text_rect = if is_rtl {
        RectF::new(rect.x + 28.0, rect.y, (rect.w - 38.0).max(8.0), rect.h)
    } else {
        RectF::new(rect.x + 10.0, rect.y, (rect.w - 38.0).max(8.0), rect.h)
    };
    draw_text(
        gfx,
        rt,
        brush,
        current_label,
        text_rect,
        lang,
        fonts.body,
        TextWeight::Medium,
        natural_text_align(is_rtl),
        TextParaAlign::Center,
        pal.text_primary,
        false,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn draw_layout_thumbnail_well(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    thumbs: &[LayoutThumbData],
    is_no_layout: bool,
    is_layered: bool,
    active: bool,
    hotkey_badge: &str,
    pal: &ThemePalette,
    fonts: &ThemeFonts,
    lang: WindowKitLanguage,
) {
    fill_rounded_rect(rt, brush, rect, 6.0, pal.well_bg);
    if is_no_layout || pal.high_contrast {
        stroke_rounded_rect(rt, brush, rect, 6.0, 1.0, pal.border_subtle);
    }

    let inner = rect.inset(5.0, 5.0);
    if inner.w > 2.0 && inner.h > 2.0 {
        for z in thumbs {
            let zx = inner.x + z.rx * inner.w;
            let zy = inner.y + z.ry * inner.h;
            let zw = (z.rw * inner.w).max(4.0);
            let zh = (z.rh * inner.h).max(4.0);
            let tile = RectF::new(zx, zy, zw, zh);

            if is_layered && !pal.high_contrast {
                draw_soft_shadow(rt, brush, tile, 2.5, 1.0, 3.0, pal.zone_tile_shadow);
            }

            let fill_col = if active {
                if is_layered {
                    if z.layer <= 0 {
                        pal.zone_tile_active_layer0
                    } else if z.layer == 1 {
                        pal.zone_tile_active_layer1
                    } else {
                        pal.zone_tile_active_layer2
                    }
                } else {
                    pal.zone_tile_active_bg
                }
            } else if is_layered {
                if z.layer <= 0 {
                    pal.zone_tile_layer0
                } else if z.layer == 1 {
                    pal.zone_tile_layer1
                } else {
                    pal.zone_tile_layer2
                }
            } else {
                pal.zone_tile_bg
            };

            let stroke_col = if active {
                pal.zone_tile_active_stroke
            } else {
                pal.zone_tile_stroke
            };
            let stroke_w = if is_layered { 1.5 } else { 1.0 };
            fill_rounded_rect(rt, brush, tile, 2.5, fill_col);
            stroke_rounded_rect(rt, brush, tile, 2.5, stroke_w, stroke_col);
        }
    }

    if !hotkey_badge.is_empty() {
        let bh = 20.0 * fonts.ui_scale;
        let tw = measure_ui_text_width(gfx, hotkey_badge, lang, fonts.caption, TextWeight::Bold);
        let bw = (tw + 10.0).max(20.0 * fonts.ui_scale);
        let bx = if lang.is_rtl() {
            rect.x + 5.0
        } else {
            rect.right() - bw - 5.0
        };
        let badge_rect = RectF::new(bx, rect.y + 5.0, bw, bh);
        fill_rounded_rect(rt, brush, badge_rect, 4.0, pal.card_bg);
        stroke_rounded_rect(
            rt,
            brush,
            badge_rect,
            4.0,
            1.0,
            if active { pal.accent } else { pal.border_strong },
        );
        draw_text(
            gfx,
            rt,
            brush,
            hotkey_badge,
            badge_rect,
            lang,
            fonts.caption,
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            if active { pal.accent } else { pal.text_secondary },
            false,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtl_mirror_and_scroll_state_behave_deterministically() {
        let container = RectF::new(10.0, 20.0, 200.0, 40.0);
        let child = RectF::new(20.0, 24.0, 30.0, 20.0);
        let mirrored = rtl_rect(container, child, true);
        assert!((mirrored.x - 170.0).abs() < 1e-4);
        assert!((mirrored.y - 24.0).abs() < 1e-4);
        assert_eq!(rtl_rect(container, child, false), child);

        let mut sc = ScrollState::default();
        sc.set_metrics(200.0, 600.0);
        assert!((sc.max_offset() - 400.0).abs() < 1e-4);
        sc.ensure_visible(300.0, 50.0);
        assert!((sc.offset - 150.0).abs() < 1e-4);
        sc.ensure_visible(40.0, 50.0);
        assert!((sc.offset - 40.0).abs() < 1e-4);
        assert!(sc.v_thumb_rect(RectF::new(0.0, 0.0, 300.0, 200.0), false).is_some());
    }

    #[test]
    fn slider_quantization_snaps_to_step_within_bounds() {
        let r = RectF::new(0.0, 0.0, 216.0, 24.0);
        assert_eq!(slider_value_from_x(r, -50.0, 0, 64, 2), 0);
        assert_eq!(slider_value_from_x(r, 500.0, 0, 64, 2), 64);
        assert_eq!(slider_value_from_x(r, 108.0, 0, 64, 2), 32);
        assert_eq!(slider_value_from_x(r, 108.0, 1, 12, 1), 7);
        // RTL 镜像反转：最右侧对应 min，最左侧对应 max，中点保持对称
        assert_eq!(slider_value_from_x_rtl(r, -50.0, 0, 64, 2, true), 64);
        assert_eq!(slider_value_from_x_rtl(r, 500.0, 0, 64, 2, true), 0);
        assert_eq!(slider_value_from_x_rtl(r, 108.0, 0, 64, 2, true), 32);
        assert_eq!(slider_value_from_x_rtl(r, 18.0, 0, 64, 2, true), 60);
    }

    #[test]
    fn rect_f_inset_and_rtl_x_keep_symmetric_hit_testing() {
        let outer = RectF::new(100.0, 50.0, 200.0, 80.0);
        let inner = outer.inset(10.0, 5.0);
        assert_eq!(inner, RectF::new(110.0, 55.0, 180.0, 70.0));
        assert!(inner.contains(110.0, 55.0));
        assert!(!inner.contains(290.0, 55.0));

        // Over-inset clamps safely to zero width/height without underflow
        let collapsed = outer.inset(150.0, 60.0);
        assert_eq!(collapsed.w, 0.0);
        assert_eq!(collapsed.h, 0.0);
        assert!(!collapsed.contains(100.0, 50.0));

        // RTL mirror places child at symmetrical right offset
        let rx = rtl_x(100.0, 200.0, 112.0, 28.0, true);
        assert!((rx - 260.0).abs() < 1e-4);
        assert!((rtl_x(100.0, 200.0, 112.0, 28.0, false) - 112.0).abs() < 1e-4);
    }
}

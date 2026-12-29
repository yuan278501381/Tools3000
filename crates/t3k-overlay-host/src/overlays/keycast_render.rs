//! 按键回显纯 Direct2D / DirectWrite 渲染管线 (`overlays/keycast_render.rs`)。
//!
//! 从 `keycast_overlay.rs` 拆分以维持单文件 `<= 2200` 行上限与高内聚职责边界：
//! - 缓存常用 `IDWriteTextFormat` 与按帧复用的单 `ID2D1SolidColorBrush`，消除每帧 COM 重复创建开销；
//! - 所有 Keycast 文本格式强制使用 `ellipsis = false`（严禁挂载 `CreateEllipsisTrimmingSign`）；
//! - 连击 `×N` 徽章布局盒恒使用完整无截断宽度（测量宽 + `>= 6.0px` 安全 overhang 余量），
//!   展开动画仅控制外层胶囊裁剪与占位对齐，彻底消除 `...` 省略号；
//! - 导出紧致画布包围盒测量函数 `measure_keycast_compact_size`，避免常驻 `1804×376` 超大画布。

use std::cell::RefCell;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, ThemePalette, VectorIconId,
};
use t3k_keycast::{
    KeycastAnchor, KeycastCapsuleMetrics, KeycastHorizontalAlign, KeycastItem, KeycastRow,
    KeycastSettings, KeycastStyleTokens, KeycastVerticalAlign, compute_capsule_metrics,
    format_display_label, format_repeat_badge, is_function_key_token, is_modifier_token,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, IDWriteTextFormat,
};
use windows_numerics::Matrix3x2;

use crate::native_win::{color_to_d2d, rect_f_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::keycast_glyphs::{
    KeycastGlyphKind, draw_keycast_vector_glyph_d2d, draw_windows_logo_d2d,
    resolve_keycast_glyph_kind,
};
use crate::overlays::keycast_mouse_widget::{
    KeycastMouseWidgetState, measure_mouse_widget_capsule, render_skeuomorphic_mouse_capsule_d2d,
};
use crate::overlays::shared_ui::{
    create_solid_brush, measure_text_width_dip, overlay_text_format_with_ellipsis,
    resolve_wcag_accessible_fg, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 连击 `×N` 徽章安全 overhang 余量（DIP，严格 `>= 6.0px`）。
pub const REPEAT_BADGE_SAFE_OVERHANG_DIP: f32 = 8.0;
/// 连击 `×N` 展开进度阈值：测量与绘制严格统一，消除第 0 帧全宽 -> 第 1 帧缩回微跳。
pub const REPEAT_BADGE_PROGRESS_THRESHOLD: f32 = 0.05;

#[inline]
pub(crate) fn effective_repeat_badge_width_progress(badge_width_progress: f32) -> f32 {
    if badge_width_progress > REPEAT_BADGE_PROGRESS_THRESHOLD {
        badge_width_progress.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

#[derive(Clone)]
struct CachedKeycastFormats {
    font_size: i32,
    dpi_scale_bits: u32,
    locale: String,
    is_rtl: bool,
    main_fmt: IDWriteTextFormat,
    cap_fmt: IDWriteTextFormat,
    plus_fmt: IDWriteTextFormat,
    rep_fmt: IDWriteTextFormat,
    banner_fmt: IDWriteTextFormat,
}

thread_local! {
    static KEYCAST_FMT_CACHE: RefCell<Option<CachedKeycastFormats>> = const { RefCell::new(None) };
}

/// 冷路径清理 Keycast 线程局部 DirectWrite 格式缓存（随淡出后 1.5s 回收或主题/DPI 切换触发）。
pub fn clear_keycast_render_caches() {
    KEYCAST_FMT_CACHE.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

fn acquire_keycast_formats(
    gfx: &SharedGraphics,
    settings_font_size: i32,
    dpi_scale: f32,
    metrics: &KeycastCapsuleMetrics,
    i18n: &OverlayI18n,
) -> Option<CachedKeycastFormats> {
    let scale = dpi_scale.clamp(1.0, 4.0);
    let dpi_bits = scale.to_bits();
    let locale = i18n.dwrite_locale();
    let is_rtl = i18n.is_rtl();

    KEYCAST_FMT_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(ref cached) = *slot
            && cached.font_size == settings_font_size
            && cached.dpi_scale_bits == dpi_bits
            && cached.is_rtl == is_rtl
            && cached.locale == locale
        {
            return Some(cached.clone());
        }

        // 所有 Keycast 文本格式强制 ellipsis=false，严禁挂载 CreateEllipsisTrimmingSign
        let main_fmt = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            metrics.scaled_font_size,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .ok()?;
        let cap_fmt = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            metrics.keycap_font_size,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .ok()?;
        let plus_fmt = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            metrics.plus_font_size,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .ok()?;
        let rep_fmt = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            (metrics.scaled_font_size * 0.75).max(11.8 * scale),
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .ok()?;
        let banner_fmt = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            (13.0 * scale).max(11.8),
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .ok()?;

        let built = CachedKeycastFormats {
            font_size: settings_font_size,
            dpi_scale_bits: dpi_bits,
            locale: locale.to_string(),
            is_rtl,
            main_fmt,
            cap_fmt,
            plus_fmt,
            rep_fmt,
            banner_fmt,
        };
        *slot = Some(built.clone());
        Some(built)
    })
}

#[inline]
fn rgba_to_color_f(c: t3k_keycast::RgbaColor) -> ColorF {
    ColorF::rgba(c.r, c.g, c.b, c.a)
}

#[inline]
pub(crate) fn is_special_keycap_token(tok: &str) -> bool {
    if is_modifier_token(tok)
        || is_function_key_token(tok)
        || resolve_keycast_glyph_kind(tok).is_some()
    {
        return true;
    }
    matches!(
        tok,
        "Space"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Menu"
            | "Sleep"
            | "PlayPause"
            | "Enter"
            | "Return"
            | "Tab"
            | "Esc"
            | "Escape"
            | "Delete"
            | "Del"
            | "Insert"
            | "Ins"
            | "Home"
            | "End"
            | "PageUp"
            | "PgUp"
            | "PageDown"
            | "PgDn"
            | "PrintScreen"
            | "PrtSc"
            | "PrtScn"
            | "ScrollLock"
            | "ScrLk"
            | "Pause"
            | "NumLock"
            | "CapsLock"
            | "Caps"
    ) || tok.starts_with("Volume")
        || tok.starts_with("Media")
        || tok.starts_with("Browser")
        || tok.starts_with("Launch")
}

/// 纯 D2D Keycast 场景渲染参数（供实机 `Tools3000_KeycastOverlay` 与 `--snapshot-phase4` 共用）。
pub struct KeycastSceneRenderParams<'a> {
    pub rows: &'a [KeycastRow],
    pub mouse_widget: Option<&'a KeycastMouseWidgetState>,
    pub status_banner: Option<&'a crate::overlays::keycast_overlay::KeycastStatusBanner>,
    pub settings: &'a KeycastSettings,
    pub tokens: &'a KeycastStyleTokens,
    pub anchor: KeycastAnchor,
    pub viewport_size: (f32, f32),
    pub dpi_scale: f32,
    pub docked: bool,
}

/// 连击 `×N` 徽章布局几何（保证文本排版盒恒为完整无截断宽度）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RepeatBadgeLayoutRects {
    /// 文本绘制矩形（宽度恒等于 `rep_tw + safe_overhang`，绝不随 `prog` 压缩）。
    pub text_layout_rect: RectF,
    /// 外层胶囊展开裁剪矩形（随 `prog` 平滑展开）。
    pub clip_slot_rect: RectF,
    /// 下一个元素偏移增量。
    pub advance_x: f32,
    /// 安全 overhang 余量（`>= 6.0px`）。
    pub safe_overhang_px: f32,
}

/// 纯函数：计算连击 `×N` 徽章的无截断布局矩形与动画裁剪槽位。
#[allow(clippy::too_many_arguments)]
pub fn compute_repeat_badge_layout_rects(
    capsule_rect: RectF,
    cur_ltr: f32,
    rep_tw: f32,
    prog: f32,
    scaled_font_size: f32,
    cap_h: f32,
    center_y: f32,
    scale: f32,
    is_rtl: bool,
) -> RepeatBadgeLayoutRects {
    let clamped_prog = prog.clamp(0.0, 1.0);
    let safe_overhang = (REPEAT_BADGE_SAFE_OVERHANG_DIP * scale.max(1.0)).max(6.0);
    let full_badge_w = rep_tw + safe_overhang;
    let gap = scaled_font_size * 0.18 * clamped_prog;
    let slot_w = (full_badge_w * clamped_prog).max(1.0);
    let slot_x = rtl_x(
        capsule_rect.left,
        capsule_rect.width(),
        cur_ltr + gap,
        slot_w,
        is_rtl,
    );
    let top = center_y - cap_h * 0.5;
    let clip_slot_rect = RectF::from_xywh(slot_x, top, slot_w, cap_h);
    let text_x = if is_rtl {
        slot_x + slot_w - full_badge_w
    } else {
        slot_x
    };
    let text_layout_rect = RectF::from_xywh(text_x, top, full_badge_w, cap_h);
    RepeatBadgeLayoutRects {
        text_layout_rect,
        clip_slot_rect,
        advance_x: gap + slot_w,
        safe_overhang_px: safe_overhang,
    }
}

#[inline]
fn fill_rounded_with_brush(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    color: ColorF,
) {
    if !rect.is_valid() || color.a <= 0.002 {
        return;
    }
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    unsafe {
        brush.SetColor(&color_to_d2d(color));
        if r <= 0.25 {
            rt.FillRectangle(&rect_f_to_d2d(rect), brush);
        } else {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(rect), r), brush);
        }
    }
}

#[inline]
fn draw_rounded_with_brush(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    radius: f32,
    stroke_width: f32,
    color: ColorF,
) {
    if !rect.is_valid() || stroke_width <= 0.0 || color.a <= 0.002 {
        return;
    }
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    unsafe {
        brush.SetColor(&color_to_d2d(color));
        if r <= 0.25 {
            rt.DrawRectangle(&rect_f_to_d2d(rect), brush, stroke_width, None);
        } else {
            rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(rect), r), brush, stroke_width, None);
        }
    }
}

#[inline]
fn draw_text_with_brush(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    text: &str,
    format: &IDWriteTextFormat,
    rect: RectF,
    color: ColorF,
) {
    if text.is_empty() || !rect.is_valid() || color.a <= 0.002 {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let d2d_rc = rect_f_to_d2d(rect);
    unsafe {
        brush.SetColor(&color_to_d2d(color));
        rt.DrawText(
            &wide,
            format,
            &d2d_rc,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

/// 用缓存 DirectWrite 格式精确测量单个 `KeycastItem` 的胶囊渲染总宽度。
fn measure_keycast_item_with_formats(
    gfx: &SharedGraphics,
    item: &KeycastItem,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    fmts: &CachedKeycastFormats,
    scale: f32,
) -> f32 {
    let has_mod_bg = (settings.modifier_keycap_opacity as f32 / 100.0) > 0.01;
    let has_box = |tok: &str| -> bool {
        if tok == "Win" || is_modifier_token(tok) {
            has_mod_bg
        } else {
            is_special_keycap_token(tok)
        }
    };

    let mut total_w = metrics.padding_x;
    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let cur_has_box = has_box(tok);
        let tok_w = if tok == "Win" {
            if cur_has_box {
                metrics.win_width
            } else {
                metrics.scaled_font_size * 1.20
            }
        } else if is_modifier_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &fmts.cap_fmt);
            if cur_has_box {
                (tw + metrics.scaled_font_size * 0.85).max(metrics.win_width)
            } else {
                tw + metrics.scaled_font_size * 0.25
            }
        } else if let Some(glyph) = resolve_keycast_glyph_kind(tok) {
            if matches!(
                glyph,
                KeycastGlyphKind::Backspace | KeycastGlyphKind::MediaPlayPause
            ) {
                metrics.win_width * 1.12
            } else {
                metrics.win_width
            }
        } else if is_special_keycap_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &fmts.cap_fmt);
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            (tw + metrics.scaled_font_size * 0.70).max(min_w)
        } else {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &fmts.main_fmt);
            (tw + metrics.scaled_font_size * 0.40).max(metrics.scaled_font_size * 0.85)
        };
        total_w += tok_w;
        if idx + 1 < item.tokens.len() {
            let next_has_box = has_box(&item.tokens[idx + 1]);
            let lg = if cur_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.16
            };
            let rg = if next_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.18
            };
            total_w += lg + metrics.plus_width + rg;
        }
    }

    if item.repeat_count > 1 {
        let badge = format!("×{}", item.repeat_count);
        let bw = measure_text_width_dip(&gfx.dwrite_factory, &badge, &fmts.rep_fmt);
        let safe_overhang = (REPEAT_BADGE_SAFE_OVERHANG_DIP * scale.max(1.0)).max(6.0);
        let full_bw = bw + safe_overhang;
        let prog = effective_repeat_badge_width_progress(item.badge_width_progress);
        total_w += (metrics.scaled_font_size * 0.18 + full_bw) * prog;
        let _ = format_repeat_badge(item.repeat_count);
    }

    (total_w + metrics.padding_x).ceil()
}

/// 测量当前活跃行 + 鼠标部件 + 状态胶囊所需的紧致窗口尺寸 `(width, height)`，
/// 避免小组合（如 `Ctrl+F`）长期占用 `1804×376` 超大画布与 DIB 内存。
#[allow(clippy::too_many_arguments)]
pub fn measure_keycast_compact_size(
    gfx: &SharedGraphics,
    rows: &[KeycastRow],
    mouse_widget: Option<&KeycastMouseWidgetState>,
    status_banner: Option<&crate::overlays::keycast_overlay::KeycastStatusBanner>,
    settings: &KeycastSettings,
    dpi_scale: f32,
    docked: bool,
    max_bounds_size: (i32, i32),
    i18n: &OverlayI18n,
) -> (i32, i32) {
    let scale = dpi_scale.clamp(1.0, 4.0);
    let max_w = max_bounds_size.0.max(120);
    let max_h = max_bounds_size.1.max(64);
    let metrics = compute_capsule_metrics(settings.font_size, scale);
    let edge_pad = (if docked { 6.0 } else { 12.0 }) * scale;
    let top_safe_pad = (if docked { 8.0 } else { 14.0 }) * scale;
    let bottom_pad = (metrics.scaled_font_size * 0.35 + 10.0 * scale).max(12.0 * scale);
    let item_gap = (metrics.scaled_font_size * 0.45).max(8.0 * scale);

    let Some(fmts) = acquire_keycast_formats(gfx, settings.font_size, scale, &metrics, i18n) else {
        return (max_w.min((320.0 * scale).ceil() as i32), max_h.min((120.0 * scale).ceil() as i32));
    };

    if let Some(banner) = status_banner
        && banner.opacity > 0.02
    {
        let tw = measure_text_width_dip(&gfx.dwrite_factory, &banner.text, &fmts.banner_fmt);
        let icon_sz = 15.0 * scale;
        let cap_w = 24.0 * scale + icon_sz + 8.0 * scale + tw + edge_pad * 2.0 + 16.0 * scale;
        let cap_h = (36.0 * scale).max(30.0) + top_safe_pad + bottom_pad + 8.0 * scale;
        return (
            (cap_w.ceil() as i32).clamp(160, max_w),
            (cap_h.ceil() as i32).clamp(60, max_h),
        );
    }

    let visible_rows: Vec<&KeycastRow> = rows.iter().filter(|r| r.opacity >= 0.02).collect();
    let active_mouse = mouse_widget.filter(|m| m.is_visible());
    let mouse_dims =
        active_mouse.map(|m| measure_mouse_widget_capsule(gfx, m, &metrics, scale, i18n));

    if visible_rows.is_empty() {
        if let Some((mw, mh)) = mouse_dims {
            let need_w = (mw + edge_pad * 2.0 + 16.0 * scale).ceil() as i32;
            let need_h = (mh + top_safe_pad + bottom_pad + 8.0 * scale).ceil() as i32;
            return (need_w.clamp(110, max_w), need_h.clamp(64, max_h));
        }
        return (120.min(max_w), 64.min(max_h));
    }

    let mut max_row_w = 0.0f32;
    let mut max_slide_pad = 0.0f32;
    let mut max_y_pad = 0.0f32;
    let latest_idx = visible_rows.len() - 1;

    for (idx, row) in visible_rows.iter().enumerate() {
        let mut row_w = 0.0f32;
        for (item_i, it) in row.items.iter().enumerate() {
            if item_i > 0 {
                row_w += item_gap;
            }
            row_w += measure_keycast_item_with_formats(gfx, it, &metrics, settings, &fmts, scale);
            max_slide_pad = max_slide_pad.max(it.offset_x.abs() * scale);
            max_y_pad = max_y_pad.max(it.offset_y.abs() * scale);
        }
        if idx == latest_idx
            && let Some((mw, _)) = mouse_dims
        {
            row_w += item_gap + mw;
        }
        max_row_w = max_row_w.max(row_w);
        max_y_pad = max_y_pad.max(row.offset_y.abs() * scale);
    }

    let total_rows_h = if visible_rows.len() == 1 {
        metrics.capsule_height.max(mouse_dims.map_or(0.0, |d| d.1))
    } else {
        ((visible_rows.len() - 1) as f32) * metrics.row_step
            + metrics.capsule_height.max(mouse_dims.map_or(0.0, |d| d.1))
    };

    let anchor = KeycastAnchor::parse_or_default(&settings.position);
    let h_slide_factor = if anchor.horizontal_align() == KeycastHorizontalAlign::Center {
        2.0
    } else {
        1.0
    };
    let v_slide_factor = if !docked && anchor.vertical_align() == KeycastVerticalAlign::Middle {
        2.0
    } else {
        1.0
    };
    let need_w =
        (max_row_w + edge_pad * 2.0 + h_slide_factor * max_slide_pad + 18.0 * scale).ceil() as i32;
    let need_h = (total_rows_h + top_safe_pad + bottom_pad + v_slide_factor * max_y_pad + 12.0 * scale)
        .ceil() as i32;
    (need_w.clamp(120, max_w), need_h.clamp(64, max_h))
}

#[allow(clippy::too_many_arguments)]
fn draw_keycast_item_capsule(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fmts: &CachedKeycastFormats,
    item: &KeycastItem,
    capsule_rect: RectF,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    tokens: &KeycastStyleTokens,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
    scale: f32,
    alpha: f32,
) {
    if alpha <= 0.01 || !capsule_rect.is_valid() {
        return;
    }

    let mut old_xform = Matrix3x2::default();
    let has_scale = (item.scale - 1.0).abs() > 0.005;
    if has_scale {
        unsafe {
            rt.GetTransform(&mut old_xform);
            let cx = capsule_rect.left + capsule_rect.width() * 0.5;
            let cy = capsule_rect.top + capsule_rect.height() * 0.5;
            let s = item.scale.clamp(0.45, 1.35);
            let scale_mat = Matrix3x2::translation(-cx, -cy)
                * Matrix3x2::scale(s, s)
                * Matrix3x2::translation(cx, cy);
            rt.SetTransform(&(scale_mat * old_xform));
        }
    }

    let high_contrast = tokens.high_contrast_aaa || palette.is_high_contrast;
    let user_bg_alpha = if high_contrast {
        1.0
    } else {
        (settings.opacity.clamp(20, 100) as f32) / 100.0
    };
    let cap_bg = rgba_to_color_f(tokens.capsule_bg).with_alpha(user_bg_alpha * alpha);
    let cap_border_alpha = if high_contrast {
        alpha
    } else {
        (user_bg_alpha * 0.40).min(0.35) * alpha
    };
    let cap_border = rgba_to_color_f(tokens.capsule_border).with_alpha(cap_border_alpha);
    let cap_border_w = if high_contrast {
        (2.0 * scale).max(2.0)
    } else {
        metrics.border_width
    };
    fill_rounded_with_brush(rt, brush, capsule_rect, metrics.capsule_radius, cap_bg);
    draw_rounded_with_brush(
        rt,
        brush,
        capsule_rect,
        metrics.capsule_radius,
        cap_border_w,
        cap_border,
    );

    let is_rtl = i18n.is_rtl();
    let cap_h = metrics.cap_height;
    let center_y = capsule_rect.top + capsule_rect.height() * 0.5;
    let keycap_alpha = (settings.modifier_keycap_opacity as f32 / 100.0).clamp(0.0, 1.0);
    let has_mod_bg = high_contrast || keycap_alpha > 0.01;
    let has_box = |tok: &str| -> bool {
        if tok == "Win" || is_modifier_token(tok) {
            has_mod_bg
        } else {
            is_special_keycap_token(tok)
        }
    };

    let mod_fill_a = if high_contrast {
        alpha
    } else {
        keycap_alpha * alpha
    };
    let mod_bg = rgba_to_color_f(tokens.modifier_keycap_bg).with_alpha(mod_fill_a);
    let mod_border_a = if high_contrast {
        alpha
    } else {
        (keycap_alpha * 1.5 + 0.08).min(1.0) * alpha
    };
    let mod_border = rgba_to_color_f(tokens.modifier_keycap_border).with_alpha(mod_border_a);
    let mod_fg = rgba_to_color_f(tokens.modifier_text_color).with_alpha(0.96 * alpha);

    let func_bg = rgba_to_color_f(tokens.func_key_bg).scale_alpha(alpha);
    let func_border = rgba_to_color_f(tokens.func_key_border).scale_alpha(alpha);
    let main_fg = rgba_to_color_f(tokens.text_color).with_alpha(0.98 * alpha);
    let plus_fg = rgba_to_color_f(tokens.plus_color).scale_alpha(0.85 * alpha);
    let logo_size = cap_h * 0.58;

    let mut cur_ltr = capsule_rect.left + metrics.padding_x;

    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let cur_has_box = has_box(tok);

        if tok == "Win" {
            let btn_w = if cur_has_box {
                metrics.win_width
            } else {
                metrics.scaled_font_size * 1.20
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            if cur_has_box {
                fill_rounded_with_brush(rt, brush, krect, metrics.cap_radius, mod_bg);
                draw_rounded_with_brush(
                    rt,
                    brush,
                    krect,
                    metrics.cap_radius,
                    metrics.border_width,
                    mod_border,
                );
            }
            draw_windows_logo_d2d(
                gfx,
                rt,
                krect.left + krect.width() * 0.5,
                center_y,
                logo_size,
                if cur_has_box { mod_fg } else { main_fg },
            );
            cur_ltr += btn_w;
        } else if is_modifier_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &fmts.cap_fmt);
            let btn_w = if cur_has_box {
                (tw + metrics.scaled_font_size * 0.85).max(metrics.win_width)
            } else {
                tw + metrics.scaled_font_size * 0.25
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            if cur_has_box {
                fill_rounded_with_brush(rt, brush, krect, metrics.cap_radius, mod_bg);
                draw_rounded_with_brush(
                    rt,
                    brush,
                    krect,
                    metrics.cap_radius,
                    metrics.border_width,
                    mod_border,
                );
            }
            draw_text_with_brush(
                rt,
                brush,
                disp,
                &fmts.cap_fmt,
                krect,
                if cur_has_box { mod_fg } else { main_fg },
            );
            cur_ltr += btn_w;
        } else if let Some(glyph) = resolve_keycast_glyph_kind(tok) {
            let btn_w = if matches!(
                glyph,
                KeycastGlyphKind::Backspace | KeycastGlyphKind::MediaPlayPause
            ) {
                metrics.win_width * 1.12
            } else {
                metrics.win_width
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            fill_rounded_with_brush(rt, brush, krect, metrics.cap_radius, func_bg);
            draw_rounded_with_brush(
                rt,
                brush,
                krect,
                metrics.cap_radius,
                metrics.border_width,
                func_border,
            );
            let glyph_sz = (logo_size * 1.05).max(metrics.keycap_font_size * 0.92);
            let g_rect = RectF::from_xywh(
                krect.left + (btn_w - glyph_sz) * 0.5,
                center_y - glyph_sz * 0.5,
                glyph_sz,
                glyph_sz,
            );
            let sw = (glyph_sz * 0.095).max(1.6 * scale);
            draw_keycast_vector_glyph_d2d(
                gfx,
                rt,
                glyph,
                g_rect,
                sw,
                main_fg.with_alpha(0.95 * alpha),
            );
            cur_ltr += btn_w;
        } else if is_special_keycap_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &fmts.cap_fmt);
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            let btn_w = (tw + metrics.scaled_font_size * 0.70).max(min_w);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            fill_rounded_with_brush(rt, brush, krect, metrics.cap_radius, func_bg);
            draw_rounded_with_brush(
                rt,
                brush,
                krect,
                metrics.cap_radius,
                metrics.border_width,
                func_border,
            );
            draw_text_with_brush(rt, brush, disp, &fmts.cap_fmt, krect, main_fg);
            cur_ltr += btn_w;
        } else {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &fmts.main_fmt);
            let btn_w = (tw + metrics.scaled_font_size * 0.40).max(metrics.scaled_font_size * 0.85);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            draw_text_with_brush(rt, brush, disp, &fmts.main_fmt, krect, main_fg);
            cur_ltr += btn_w;
        }

        if idx + 1 < item.tokens.len() {
            let next_has_box = has_box(&item.tokens[idx + 1]);
            let lg = if cur_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.16
            };
            let rg = if next_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.18
            };
            cur_ltr += lg;
            let plus_x = rtl_x(
                capsule_rect.left,
                capsule_rect.width(),
                cur_ltr,
                metrics.plus_width,
                is_rtl,
            );
            draw_text_with_brush(
                rt,
                brush,
                "+",
                &fmts.plus_fmt,
                RectF::from_xywh(plus_x, center_y - cap_h * 0.5, metrics.plus_width, cap_h),
                plus_fg,
            );
            cur_ltr += metrics.plus_width + rg;
        }
    }

    // 2. 连击 `×N` 徽章（文本布局盒恒用完整宽度 + >= 6px 余量，展开动画仅控制外层裁剪槽位，绝不截成 `...`）
    if item.repeat_count > 1 {
        let prog = effective_repeat_badge_width_progress(item.badge_width_progress);
        let badge_op = if item.badge_opacity > 0.05 {
            item.badge_opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let final_a = (alpha * badge_op * 0.98).clamp(0.0, 1.0);
        let badge_txt = format!("×{}", item.repeat_count);
        let rep_tw = measure_text_width_dip(&gfx.dwrite_factory, &badge_txt, &fmts.rep_fmt);
        let layout = compute_repeat_badge_layout_rects(
            capsule_rect,
            cur_ltr,
            rep_tw,
            prog,
            metrics.scaled_font_size,
            cap_h,
            center_y,
            scale,
            is_rtl,
        );

        if final_a > 0.01 && layout.clip_slot_rect.width() > 1.0 {
            let need_slot_clip = prog < 0.999;
            if need_slot_clip {
                unsafe {
                    rt.PushAxisAlignedClip(
                        &rect_f_to_d2d(layout.clip_slot_rect),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                }
            }

            let mut b_old = Matrix3x2::default();
            let has_b_scale = (item.badge_scale - 1.0).abs() > 0.01;
            if has_b_scale {
                unsafe {
                    rt.GetTransform(&mut b_old);
                    let bcx = layout.text_layout_rect.left + layout.text_layout_rect.width() * 0.5;
                    let bcy = center_y;
                    let bs = item.badge_scale.clamp(0.45, 1.50);
                    let s_mat = Matrix3x2::translation(-bcx, -bcy)
                        * Matrix3x2::scale(bs, bs)
                        * Matrix3x2::translation(bcx, bcy);
                    rt.SetTransform(&(s_mat * b_old));
                }
            }
            let badge_fg = if high_contrast {
                rgba_to_color_f(tokens.plus_color).with_alpha(final_a)
            } else {
                rgba_to_color_f(tokens.repeat_badge_text).with_alpha(final_a)
            };
            draw_text_with_brush(
                rt,
                brush,
                &badge_txt,
                &fmts.rep_fmt,
                layout.text_layout_rect,
                badge_fg,
            );
            if has_b_scale {
                unsafe {
                    rt.SetTransform(&b_old);
                }
            }
            if need_slot_clip {
                unsafe {
                    rt.PopAxisAlignedClip();
                }
            }
        }
    }

    if has_scale {
        unsafe {
            rt.SetTransform(&old_xform);
        }
    }
}

/// 统一 D2D Keycast 场景渲染入口（实机 `Tools3000_KeycastOverlay` 与 `--snapshot-phase4` 共用）。
pub fn render_keycast_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &KeycastSceneRenderParams<'_>,
    palette: &ThemePalette,
    _floating_style: FloatingOverlayStyle,
    _backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let scale = params.dpi_scale.clamp(1.0, 4.0);
    let vw = params.viewport_size.0.max(48.0);
    let vh = params.viewport_size.1.max(36.0);
    let metrics = compute_capsule_metrics(params.settings.font_size, scale);
    let Some(fmts) =
        acquire_keycast_formats(gfx, params.settings.font_size, scale, &metrics, i18n)
    else {
        return;
    };
    let Some(brush) = create_solid_brush(rt, ColorF::WHITE) else {
        return;
    };

    let is_rtl = i18n.is_rtl();
    let h_align = match (params.anchor.horizontal_align(), is_rtl) {
        (KeycastHorizontalAlign::Left, true) => KeycastHorizontalAlign::Right,
        (KeycastHorizontalAlign::Right, true) => KeycastHorizontalAlign::Left,
        (other, _) => other,
    };
    let v_align = params.anchor.vertical_align();
    let is_bottom = v_align == KeycastVerticalAlign::Bottom || params.docked;
    let is_middle = !params.docked && v_align == KeycastVerticalAlign::Middle;
    let edge_pad = if params.docked { 6.0 } else { 12.0 } * scale;
    let top_safe_pad = if params.docked { 8.0 } else { 14.0 } * scale;
    let item_gap = (metrics.scaled_font_size * 0.45).max(8.0 * scale);
    let max_avail = (vw - edge_pad * 2.0).max(48.0);
    let high_contrast = params.tokens.high_contrast_aaa || palette.is_high_contrast;

    // 1. `Toggle Keycast` / `recording.keycastToggle` 瞬态状态胶囊
    if let Some(banner) = params.status_banner
        && banner.opacity > 0.02
    {
        let tw = measure_text_width_dip(&gfx.dwrite_factory, &banner.text, &fmts.banner_fmt);
        let icon_sz = 15.0 * scale;
        let cap_w = (24.0 * scale + icon_sz + 8.0 * scale + tw).min(max_avail.max(80.0));
        let cap_h = (36.0 * scale).max(30.0);
        let cx = match h_align {
            KeycastHorizontalAlign::Left => edge_pad,
            KeycastHorizontalAlign::Center => (vw - cap_w) * 0.5,
            KeycastHorizontalAlign::Right => vw - edge_pad - cap_w,
        };
        let cy = match v_align {
            KeycastVerticalAlign::Top => top_safe_pad,
            KeycastVerticalAlign::Middle => (vh - cap_h) * 0.5,
            KeycastVerticalAlign::Bottom => (vh - cap_h - 10.0 * scale).max(4.0),
        };
        let rect = RectF::from_xywh(cx, cy, cap_w, cap_h);
        let user_a = if high_contrast {
            1.0
        } else {
            (params.settings.opacity.clamp(20, 100) as f32) / 100.0
        };
        fill_rounded_with_brush(
            rt,
            &brush,
            rect,
            cap_h * 0.5,
            rgba_to_color_f(params.tokens.capsule_bg).with_alpha(user_a * banner.opacity),
        );
        draw_rounded_with_brush(
            rt,
            &brush,
            rect,
            cap_h * 0.5,
            if high_contrast {
                (2.0 * scale).max(2.0)
            } else {
                metrics.border_width
            },
            rgba_to_color_f(params.tokens.capsule_border).with_alpha(
                (if high_contrast { 1.0 } else { 0.35 }) * banner.opacity,
            ),
        );
        let ix = rtl_x(
            rect.left,
            rect.width(),
            rect.left + 12.0 * scale,
            icon_sz,
            is_rtl,
        );
        let icon_col = if banner.enabled {
            rgba_to_color_f(params.tokens.modifier_keycap_bg).with_alpha(banner.opacity)
        } else {
            rgba_to_color_f(params.tokens.plus_color).with_alpha(banner.opacity)
        };
        render_vector_icon_d2d(
            gfx,
            rt,
            VectorIconId::ActionKeycast,
            RectF::from_xywh(ix, rect.top + (cap_h - icon_sz) * 0.5, icon_sz, icon_sz),
            icon_col,
            Some((1.8 * scale).max(1.5)),
        );
        let tx_ltr = rect.left + 12.0 * scale + icon_sz + 8.0 * scale;
        let tx_w = (rect.right - 12.0 * scale - tx_ltr).max(16.0);
        let tx = rtl_x(rect.left, rect.width(), tx_ltr, tx_w, is_rtl);
        let fg = resolve_wcag_accessible_fg(
            rgba_to_color_f(params.tokens.text_color),
            rgba_to_color_f(params.tokens.capsule_bg),
            palette,
        )
        .with_alpha(0.98 * banner.opacity);
        draw_text_with_brush(
            rt,
            &brush,
            &banner.text,
            &fmts.banner_fmt,
            RectF::from_xywh(tx, rect.top, tx_w, cap_h),
            fg,
        );
        return;
    }

    let visible_rows: Vec<&KeycastRow> = params
        .rows
        .iter()
        .filter(|r| r.opacity >= 0.02)
        .collect();
    let active_mouse = params.mouse_widget.filter(|m| m.is_visible());
    let mouse_dims =
        active_mouse.map(|m| measure_mouse_widget_capsule(gfx, m, &metrics, scale, i18n));

    if visible_rows.is_empty() {
        if let (Some(mouse), Some((mw, mh))) = (active_mouse, mouse_dims) {
            let eff_w = mw.min(max_avail);
            let mx = match h_align {
                KeycastHorizontalAlign::Left => edge_pad,
                KeycastHorizontalAlign::Center => ((vw - eff_w) * 0.5).max(edge_pad),
                KeycastHorizontalAlign::Right => (vw - edge_pad - eff_w).max(edge_pad),
            };
            let my = if is_bottom {
                (vh - mh - metrics.scaled_font_size * 0.35).max(4.0 * scale)
            } else if is_middle {
                ((vh - mh) * 0.5).max(4.0 * scale)
            } else {
                top_safe_pad
            };
            render_skeuomorphic_mouse_capsule_d2d(
                gfx,
                rt,
                mouse,
                RectF::from_xywh(mx, my, eff_w, mh),
                &metrics,
                params.settings,
                params.tokens,
                palette,
                scale,
                i18n,
            );
        }
        return;
    }

    let visible_count = visible_rows.len();
    let latest_row_idx = visible_count - 1;
    let middle_total_h =
        ((visible_count.saturating_sub(1)) as f32) * metrics.row_step + metrics.capsule_height;
    let middle_base_y = ((vh - middle_total_h) * 0.5).max(4.0 * scale);
    let mut current_y = top_safe_pad;

    for (r_idx, row) in visible_rows.iter().enumerate() {
        let attach_mouse = r_idx == latest_row_idx && active_mouse.is_some();
        let item_widths: Vec<f32> = row
            .items
            .iter()
            .map(|it| {
                measure_keycast_item_with_formats(
                    gfx,
                    it,
                    &metrics,
                    params.settings,
                    &fmts,
                    scale,
                )
            })
            .collect();
        let kb_row_w: f32 = item_widths.iter().sum::<f32>()
            + (item_widths.len().saturating_sub(1) as f32) * item_gap;
        let combined_row_w = if let (true, Some((mw, _))) = (attach_mouse, mouse_dims) {
            kb_row_w + item_gap + mw
        } else {
            kb_row_w
        };

        let row_fit_scale = if combined_row_w > max_avail && combined_row_w > 1.0 {
            max_avail / combined_row_w
        } else {
            1.0
        };

        let (start_x, pivot_x) = match h_align {
            KeycastHorizontalAlign::Left => (edge_pad, edge_pad),
            KeycastHorizontalAlign::Center => ((vw - combined_row_w) * 0.5, vw * 0.5),
            KeycastHorizontalAlign::Right => (vw - edge_pad - combined_row_w, vw - edge_pad),
        };

        let actual_y = if is_bottom {
            let base_y = vh - metrics.capsule_height - metrics.scaled_font_size * 0.35;
            base_y - ((visible_count - 1 - r_idx) as f32) * metrics.row_step + row.offset_y * scale
        } else if is_middle {
            let max_y = (vh - metrics.capsule_height - 4.0 * scale).max(4.0 * scale);
            (middle_base_y + (r_idx as f32) * metrics.row_step + row.offset_y * scale)
                .clamp(4.0 * scale, max_y)
        } else {
            (current_y + row.offset_y * scale).max(4.0 * scale)
        };

        let mut row_base_xform = Matrix3x2::default();
        if row_fit_scale < 0.999 {
            unsafe {
                rt.GetTransform(&mut row_base_xform);
                let py = actual_y + metrics.capsule_height * 0.5;
                let mat = Matrix3x2::translation(-pivot_x, -py)
                    * Matrix3x2::scale(row_fit_scale, row_fit_scale)
                    * Matrix3x2::translation(pivot_x, py);
                rt.SetTransform(&(mat * row_base_xform));
            }
        }

        let mut cur_x = start_x;
        for (item, &iw) in row.items.iter().zip(item_widths.iter()) {
            let item_alpha = (row.opacity * item.opacity).clamp(0.0, 1.0);
            if item_alpha < 0.01 {
                cur_x += iw + item_gap;
                continue;
            }
            let draw_x = if is_rtl {
                rtl_x(start_x, combined_row_w, cur_x, iw, true) + item.offset_x * scale
            } else {
                cur_x + item.offset_x * scale
            };
            let mut draw_y = actual_y + item.offset_y * scale;
            if !is_bottom {
                draw_y = draw_y.max(3.0 * scale);
            }
            let cap_rect = RectF::from_xywh(draw_x, draw_y, iw, metrics.capsule_height);
            draw_keycast_item_capsule(
                gfx,
                rt,
                &brush,
                &fmts,
                item,
                cap_rect,
                &metrics,
                params.settings,
                params.tokens,
                palette,
                i18n,
                scale,
                item_alpha,
            );
            cur_x += iw + item_gap;
        }

        if attach_mouse
            && let (Some(mouse), Some((mw, mh))) = (active_mouse, mouse_dims)
        {
            let mouse_x = if is_rtl {
                rtl_x(start_x, combined_row_w, cur_x, mw, true)
            } else {
                cur_x
            };
            let mouse_y = actual_y + (metrics.capsule_height - mh) * 0.5;
            let clamped_my = if !is_bottom {
                mouse_y.max(3.0 * scale)
            } else {
                mouse_y
            };
            render_skeuomorphic_mouse_capsule_d2d(
                gfx,
                rt,
                mouse,
                RectF::from_xywh(mouse_x, clamped_my, mw, mh),
                &metrics,
                params.settings,
                params.tokens,
                palette,
                scale,
                i18n,
            );
        }

        if row_fit_scale < 0.999 {
            unsafe {
                rt.SetTransform(&row_base_xform);
            }
        }
        if !is_bottom {
            current_y += metrics.row_step;
        }
    }
}

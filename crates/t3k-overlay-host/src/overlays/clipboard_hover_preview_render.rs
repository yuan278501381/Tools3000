//! 剪贴板悬停预览纯 D2D 渲染子模块 (`clipboard_hover_preview_render.rs`)。
//!
//! 1:1 对齐 `main:src/ui/ClipboardHoverPreviewWindow.cpp`：
//! - 卡片四边预留 `shadow_pad = 12 * s` 透明边缘承载 3 层柔和外投影，零硬切脏角；
//! - 极简直铺布局（无冗余顶栏与嵌套内框），最大化释放图片与正文预览净高；
//! - 全字号统一走 `overlay_dpi_scaled_font_px(base, s)`，High-DPI 100%~200%+ 下排版比例一致；
//! - 亮/暗双主题下透明 PNG 均自动铺设柔和对比棋盘格底托；
//! - 超 24 行正文另起 `\n...`，文件行按文件名实测宽动态给父目录留足宽度。

use std::cell::RefCell;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, SharedGpuContext,
    ThemePalette, VectorIconId,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, ID2D1RenderTarget,
};
use windows_numerics::Vector2;

use super::{
    ClipboardHoverPreviewPolicy, ClipboardHoverPreviewSceneModel, HoverImageLayout,
    HoverImageLayoutKind, HoverPreviewKind, MAX_FILE_PREVIEW_ROWS, MAX_TEXT_PREVIEW_LINES,
    crop_image_buf_top, detect_image_has_transparency,
};
use crate::native_win::{color_to_d2d, draw_image_buf_d2d, rect_f_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_badge_pill_d2d, draw_dwrite_text, draw_line, draw_rounded_rect,
    draw_themed_window_card_d2d, fill_rounded_rect, measure_text_width_dip,
    overlay_dpi_scaled_font_px, overlay_text_format, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::bitmap_cache::{D2dBitmapCache, compute_image_buf_cache_key};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};

thread_local! {
    static HOVER_PREVIEW_BITMAP_CACHE: RefCell<D2dBitmapCache> =
        RefCell::new(D2dBitmapCache::new(4, 16 * 1024 * 1024));
}

/// 释放剪贴板悬停预览 GPU 纹理缓存（隐藏或抑制态 0 显存常驻）。
pub(crate) fn release_hover_preview_bitmap_cache() {
    HOVER_PREVIEW_BITMAP_CACHE.with(|c| c.borrow_mut().clear());
}

/// 解析 `#RGB` / `#RRGGBB` / `#RRGGBBAA` 十六进制色值为 `(r, g, b, a)`。
pub(crate) fn parse_hex_color_rgba(raw: &str) -> Option<(u8, u8, u8, u8)> {
    let t = raw.trim().trim_start_matches('#');
    let h = |s: &str| u8::from_str_radix(s, 16).ok();
    match t.len() {
        3 => Some((h(&t[0..1])? * 17, h(&t[1..2])? * 17, h(&t[2..3])? * 17, 255)),
        6 => Some((h(&t[0..2])?, h(&t[2..4])?, h(&t[4..6])?, 255)),
        8 => Some((h(&t[0..2])?, h(&t[2..4])?, h(&t[4..6])?, h(&t[6..8])?)),
        _ => None,
    }
}

fn rgb_to_hsl_tuple(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let rf = (r as f32) / 255.0;
    let gf = (g as f32) / 255.0;
    let bf = (b as f32) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let l = (max + min) * 0.5;
    let s = if delta < 1e-6 {
        0.0
    } else {
        delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6)
    };
    let h = if delta < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    (
        (h.round() as u16) % 360,
        (s * 100.0).round().clamp(0.0, 100.0) as u8,
        (l * 100.0).round().clamp(0.0, 100.0) as u8,
    )
}

fn format_compact_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// 文本预览安全裁剪（1:1 对齐 `main:buildPreviewTextSnippet`）：
/// 限制 2400 字符与 `MAX_TEXT_PREVIEW_LINES (24)` 行，超行另起 `\n...`。
pub(crate) fn build_preview_text_snippet(raw: &str) -> String {
    let mut bounded: String = raw.chars().take(2400).collect();
    let truncated_by_len = raw.chars().count() > 2400;
    if truncated_by_len {
        bounded.push_str("...");
    }

    let mut out = String::with_capacity(bounded.len() + 8);
    let mut newline_count = 0usize;
    for ch in bounded.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            newline_count += 1;
            if newline_count >= MAX_TEXT_PREVIEW_LINES {
                out.push_str("\n...");
                break;
            }
        }
        out.push(ch);
    }
    out
}

/// 亮/暗双主题透明 PNG 对比底托（暗色浅灰细棋盘格，亮色柔和冷灰细棋盘格，防止黑白透明图隐形）。
fn draw_transparent_png_contrast_backing(
    rt: &ID2D1RenderTarget,
    dst_rect: RectF,
    s: f32,
    is_dark: bool,
) {
    let (base_col, tile_col) = if is_dark {
        (
            ColorF::rgb_u8(226, 232, 240, 0.94),
            ColorF::rgb_u8(203, 213, 225, 0.76),
        )
    } else {
        (
            ColorF::rgb_u8(252, 253, 255, 0.96),
            ColorF::rgb_u8(224, 230, 238, 0.80),
        )
    };
    fill_rounded_rect(rt, dst_rect, 7.0 * s, base_col);
    let tile = (10.0 * s).clamp(8.0, 18.0);
    let Ok(tile_brush) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(tile_col), None) })
    else {
        return;
    };
    unsafe {
        rt.PushAxisAlignedClip(&rect_f_to_d2d(dst_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let cols = ((dst_rect.width() / tile).ceil() as usize).min(240);
    let rows = ((dst_rect.height() / tile).ceil() as usize).min(240);
    for r in 0..rows {
        let y0 = dst_rect.top + (r as f32) * tile;
        let y1 = (y0 + tile).min(dst_rect.bottom);
        for c in 0..cols {
            if (r + c) % 2 == 0 {
                continue;
            }
            let x0 = dst_rect.left + (c as f32) * tile;
            let x1 = (x0 + tile).min(dst_rect.right);
            unsafe {
                rt.FillRectangle(&rect_f(x0, y0, x1, y1), &tile_brush);
            }
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }
}

fn draw_long_image_fade_band_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    dst_rect: RectF,
    s: f32,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let fade_h = (52.0 * s).min(dst_rect.height() * 0.36).max(28.0 * s);
    let band = RectF::new(
        dst_rect.left,
        dst_rect.bottom - fade_h,
        dst_rect.right,
        dst_rect.bottom,
    );
    let is_dark = palette.panel_bg.r < 0.35;
    let base_rgb = if is_dark {
        ColorF::rgb_u8(16, 18, 26, 0.0)
    } else {
        ColorF::rgb_u8(244, 247, 252, 0.0)
    };
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: color_to_d2d(base_rgb.with_alpha(0.0)),
        },
        D2D1_GRADIENT_STOP {
            position: 0.55,
            color: color_to_d2d(base_rgb.with_alpha(0.58)),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: color_to_d2d(base_rgb.with_alpha(0.92)),
        },
    ];
    let drew_grad = unsafe {
        rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            .ok()
            .and_then(|coll| {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 {
                        x: band.left,
                        y: band.top,
                    },
                    endPoint: Vector2 {
                        x: band.left,
                        y: band.bottom,
                    },
                };
                rt.CreateLinearGradientBrush(&props, None, &coll).ok()
            })
            .map(|grad_brush| rt.FillRectangle(&rect_f_to_d2d(band), &grad_brush))
            .is_some()
    };
    if !drew_grad {
        fill_rounded_rect(rt, band, 6.0 * s, base_rgb.with_alpha(0.76));
    }

    let hint = i18n.tr("长图预览", "Long image preview");
    let pill_h = 22.0 * s;
    let pill_w = (108.0 * s).min((dst_rect.width() - 16.0 * s).max(64.0 * s));
    let pill_rect = RectF::from_xywh(
        dst_rect.left + (dst_rect.width() - pill_w) * 0.5,
        dst_rect.bottom - pill_h - 6.0 * s,
        pill_w,
        pill_h,
    );
    draw_badge_pill_d2d(
        gfx,
        rt,
        pill_rect,
        pill_h * 0.5,
        &hint,
        ColorF::rgba(0.08, 0.10, 0.14, 0.82),
        Some(ColorF::rgba(1.0, 1.0, 1.0, 0.22)),
        ColorF::rgba(0.98, 0.99, 1.0, 0.98),
        overlay_dpi_scaled_font_px(11.8, s),
        i18n,
    );
}

/// 纯 D2D 渲染剪贴板悬停富媒体预览卡（供运行时与 M4 `--snapshot-phase4` 离线快拍共用）。
#[allow(clippy::too_many_arguments)]
pub fn render_clipboard_hover_preview_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &ClipboardHoverPreviewSceneModel,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.clamp(0.75, 4.0);
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();
    let item = &model.item;
    let is_dark = palette.panel_bg.r < 0.35;

    // P0-CH-2: 窗口四边预留 shadow_pad = 12*s 透明边缘承载 3 层柔阴影，零硬切脏角
    let desired_sp = (ClipboardHoverPreviewPolicy::SHADOW_PAD_DIP * s).round();
    let shadow_pad = if rect_w > desired_sp * 2.0 + 48.0 && rect_h > desired_sp * 2.0 + 48.0 {
        desired_sp
    } else {
        0.0
    };
    let card_rect = RectF::new(
        shadow_pad,
        shadow_pad,
        (rect_w - shadow_pad).max(shadow_pad + 1.0),
        (rect_h - shadow_pad).max(shadow_pad + 1.0),
    );
    let radius = 12.0 * s;

    if shadow_pad > 0.0 && !palette.is_high_contrast {
        for layer in (1..=3).rev() {
            let lf = layer as f32;
            let expand = lf * 2.5 * s;
            let dy = lf * 1.4 * s;
            let alpha = if is_dark { 0.14 / lf } else { 0.09 / lf };
            let sh_rc = RectF::new(
                card_rect.left - expand,
                card_rect.top - expand + dy,
                card_rect.right + expand,
                card_rect.bottom + expand + dy,
            );
            fill_rounded_rect(
                rt,
                sh_rc,
                radius + expand * 0.5,
                ColorF::rgba(0.0, 0.0, 0.0, alpha),
            );
        }
    }

    draw_themed_window_card_d2d(rt, card_rect, radius, palette, style, bg_ctx, false);

    let body_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
    let mut text_align = if rtl {
        TextAlign::Trailing
    } else {
        TextAlign::Leading
    };
    let mut resolved_img_layout: Option<HoverImageLayout> = item.image_layout;

    let (pad_x, pad_y, footer_h) = if item.kind == HoverPreviewKind::Image {
        (
            ClipboardHoverPreviewPolicy::IMAGE_PAD_DIP * s,
            ClipboardHoverPreviewPolicy::IMAGE_PAD_DIP * s,
            ClipboardHoverPreviewPolicy::IMAGE_FOOTER_H_DIP * s,
        )
    } else {
        (14.0 * s, 12.0 * s, 26.0 * s)
    };

    match item.kind {
        HoverPreviewKind::Image => {
            // P1-CH-2: 对齐 main 极简直铺，无冗余顶栏与嵌套内框，释放最大图片净高
            let img_box = RectF::new(
                card_rect.left + pad_x,
                card_rect.top + pad_y,
                (card_rect.right - pad_x).max(card_rect.left + pad_x + 16.0),
                (card_rect.bottom - pad_y - footer_h).max(card_rect.top + pad_y + 16.0),
            );
            if let Some(ref img) = item.image_buf {
                let orig_w = item.image_width.max(img.width()).max(1) as i32;
                let orig_h = item.image_height.max(img.height()).max(1) as i32;
                let layout = resolved_img_layout.unwrap_or_else(|| {
                    ClipboardHoverPreviewPolicy::solve_image_layout(
                        orig_w,
                        orig_h,
                        img_box.width().round().max(1.0) as i32,
                        img_box.height().round().max(1.0) as i32,
                    )
                });
                resolved_img_layout = Some(layout);

                let dw = (layout.dst_w as f32).min(img_box.width()).max(1.0);
                let dh = (layout.dst_h as f32).min(img_box.height()).max(1.0);
                let dx = img_box.left + (img_box.width() - dw) * 0.5;
                let dy = if layout.kind == HoverImageLayoutKind::LongVerticalTopCrop {
                    img_box.top
                } else {
                    img_box.top + (img_box.height() - dh) * 0.5
                };
                let dst_rect = RectF::new(dx, dy, dx + dw, dy + dh);

                // P1-CH-2: 亮/暗双主题均铺舞台底托，含透明像素时铺细腻棋盘格对比底托
                let has_alpha = item.has_alpha || detect_image_has_transparency(img);
                if has_alpha {
                    draw_transparent_png_contrast_backing(rt, dst_rect, s, is_dark);
                } else {
                    let stage_col = if is_dark {
                        ColorF::rgba(0.15, 0.16, 0.19, 1.0)
                    } else {
                        ColorF::rgba(0.94, 0.95, 0.97, 1.0)
                    };
                    fill_rounded_rect(rt, dst_rect, 7.0 * s, stage_col);
                }

                if layout.kind == HoverImageLayoutKind::LongVerticalTopCrop
                    && img.height() > (layout.src_crop_h.max(1) as u32)
                {
                    let crop_h = (layout.src_crop_h.max(1) as u32).min(img.height());
                    let src_rc = RectF::new(0.0, 0.0, img.width() as f32, crop_h as f32);
                    let drawn = HOVER_PREVIEW_BITMAP_CACHE.with(|cache| {
                        let epoch = SharedGpuContext::global().device_generation();
                        let key = compute_image_buf_cache_key(img);
                        cache.borrow_mut().draw_tiled_image_subrect_cached(
                            rt, epoch, key, img, src_rc, dst_rect, 1.0,
                        )
                    });
                    if !drawn {
                        let cropped = crop_image_buf_top(img, crop_h);
                        draw_image_buf_d2d(rt, &cropped, dst_rect, 1.0);
                    }
                } else {
                    let drawn = HOVER_PREVIEW_BITMAP_CACHE.with(|cache| {
                        let epoch = SharedGpuContext::global().device_generation();
                        let key = compute_image_buf_cache_key(img);
                        cache
                            .borrow_mut()
                            .draw_image_cached(rt, epoch, key, img, dst_rect, 0.0, 0, 1.0)
                    });
                    if !drawn {
                        draw_image_buf_d2d(rt, img, dst_rect, 1.0);
                    }
                }

                match layout.kind {
                    HoverImageLayoutKind::StandardContain if layout.zoom_percent < 100 => {
                        let z_label = format!("{}%", layout.zoom_percent);
                        let pill_w = 50.0 * s;
                        let pill_h = 22.0 * s;
                        let pill_rect = RectF::new(
                            (dst_rect.right - pill_w - 6.0 * s).max(img_box.left),
                            (dst_rect.bottom - pill_h - 6.0 * s).max(img_box.top),
                            dst_rect.right - 6.0 * s,
                            dst_rect.bottom - 6.0 * s,
                        );
                        draw_badge_pill_d2d(
                            gfx,
                            rt,
                            pill_rect,
                            pill_h * 0.5,
                            &z_label,
                            ColorF::rgba(0.08, 0.09, 0.11, 0.78),
                            Some(ColorF::rgba(1.0, 1.0, 1.0, 0.22)),
                            ColorF::rgba(0.98, 0.99, 1.0, 1.0),
                            overlay_dpi_scaled_font_px(11.8, s),
                            i18n,
                        );
                    }
                    HoverImageLayoutKind::LongVerticalTopCrop => {
                        draw_long_image_fade_band_d2d(gfx, rt, dst_rect, s, palette, i18n);
                    }
                    _ => {}
                }
            }
        }
        HoverPreviewKind::Color => {
            let content_box = RectF::new(
                card_rect.left + pad_x,
                card_rect.top + pad_y,
                (card_rect.right - pad_x).max(card_rect.left + pad_x + 48.0),
                (card_rect.bottom - footer_h - pad_y * 0.7).max(card_rect.top + pad_y + 48.0),
            );
            let raw_hex = if !item.color_hex.is_empty() {
                item.color_hex.as_str()
            } else {
                item.content.trim()
            };
            let (r, g, b, a) = parse_hex_color_rgba(raw_hex).unwrap_or((59, 130, 246, 255));
            let swatch_color = ColorF::rgba(
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                a as f32 / 255.0,
            );
            let swatch_h = (content_box.height() * 0.48).clamp(44.0 * s, 88.0 * s);
            let swatch_rect = RectF::new(
                content_box.left,
                content_box.top,
                content_box.right,
                content_box.top + swatch_h,
            );
            if a < 255 {
                draw_transparent_png_contrast_backing(rt, swatch_rect, s, is_dark);
            }
            fill_rounded_rect(rt, swatch_rect, 8.0 * s, swatch_color);
            draw_rounded_rect(rt, swatch_rect, 8.0 * s, (1.0 * s).max(1.0), palette.chip_border);

            let (h_deg, sat_pct, lit_pct) = rgb_to_hsl_tuple(r, g, b);
            let hex_fmt = if a == 255 {
                format!("#{r:02X}{g:02X}{b:02X}")
            } else {
                format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
            };
            let color_lines = format!(
                "HEX  {hex_fmt}\nRGB  rgb({r}, {g}, {b})\nHSL  hsl({h_deg}, {sat_pct}%, {lit_pct}%)"
            );
            let text_box = RectF::new(
                content_box.left,
                swatch_rect.bottom + 8.0 * s,
                content_box.right,
                content_box.bottom,
            );
            unsafe {
                rt.PushAxisAlignedClip(&rect_f_to_d2d(text_box), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                Some("Cascadia Code"),
                overlay_dpi_scaled_font_px(12.0, s),
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                draw_dwrite_text(rt, &color_lines, &fmt, text_box, body_fg);
            }
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
        HoverPreviewKind::FileList => {
            let inner = RectF::new(
                card_rect.left + pad_x,
                card_rect.top + pad_y,
                (card_rect.right - pad_x).max(card_rect.left + pad_x + 60.0),
                (card_rect.bottom - footer_h - pad_y * 0.7).max(card_rect.top + pad_y + 24.0),
            );
            let row_h = 22.0 * s;
            let mut y = inner.top;
            let fmt_row = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                overlay_dpi_scaled_font_px(12.5, s),
                TextWeight::Medium,
                text_align,
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok();
            let fmt_parent = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                overlay_dpi_scaled_font_px(11.8, s),
                TextWeight::Medium,
                if rtl {
                    TextAlign::Leading
                } else {
                    TextAlign::Trailing
                },
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok();

            unsafe {
                rt.PushAxisAlignedClip(&rect_f_to_d2d(inner), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let total_files = item.file_paths.len();
            let max_show = total_files.min(MAX_FILE_PREVIEW_ROWS);
            let mut rendered = 0usize;
            for (idx, path) in item.file_paths.iter().take(max_show).enumerate() {
                let reserve_more = if total_files > max_show { row_h } else { 0.0 };
                if y + row_h + reserve_more > inner.bottom {
                    break;
                }
                let icon_sz = 15.0 * s;
                let icon_raw = RectF::from_xywh(
                    inner.left + 1.0 * s,
                    y + (row_h - icon_sz) * 0.5,
                    icon_sz,
                    icon_sz,
                );
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionOpenFolder,
                    rtl_rect(card_rect, icon_raw, rtl),
                    palette.accent,
                    None,
                );
                let (numbered_name, parent_hint) =
                    ClipboardHoverPreviewPolicy::format_file_preview_row(idx + 1, path);
                let text_left = icon_raw.right + 7.0 * s;
                let avail_w = (inner.right - text_left - 2.0 * s).max(40.0 * s);
                // 按文件名实测宽度动态切分列宽，尽量完整呈现 42 字符尾部父目录路径
                let (name_w, parent_w) = if parent_hint.is_empty() {
                    (avail_w, 0.0)
                } else {
                    let measured_name = fmt_row
                        .as_ref()
                        .map(|f| measure_text_width_dip(&gfx.dwrite_factory, &numbered_name, f))
                        .unwrap_or(avail_w * 0.45);
                    let gap = 8.0 * s;
                    let clamped_name =
                        (measured_name + 4.0 * s).clamp(avail_w * 0.28, avail_w * 0.62);
                    let rem_parent = (avail_w - clamped_name - gap).max(0.0);
                    if rem_parent >= 48.0 * s {
                        (clamped_name, rem_parent)
                    } else {
                        (avail_w, 0.0)
                    }
                };
                let label_raw = RectF::from_xywh(text_left, y, name_w, row_h);
                if let Some(ref fmt) = fmt_row {
                    draw_dwrite_text(
                        rt,
                        &numbered_name,
                        fmt,
                        rtl_rect(card_rect, label_raw, rtl),
                        body_fg,
                    );
                }
                if parent_w > 0.0
                    && let Some(ref pfmt) = fmt_parent
                {
                    let parent_raw = RectF::new(
                        (inner.right - parent_w - 2.0 * s).max(label_raw.right + 4.0 * s),
                        y,
                        inner.right - 2.0 * s,
                        y + row_h,
                    );
                    draw_dwrite_text(
                        rt,
                        &parent_hint,
                        pfmt,
                        rtl_rect(card_rect, parent_raw, rtl),
                        sec_fg,
                    );
                }
                y += row_h;
                rendered += 1;
            }
            if total_files > rendered
                && let Some(ref fmt) = fmt_row
            {
                let more_n = (total_files - rendered).to_string();
                let more_txt =
                    i18n.tr_fmt("... 另有 {0} 个文件", "... +{0} more files", &[&more_n]);
                draw_dwrite_text(
                    rt,
                    &more_txt,
                    fmt,
                    rtl_rect(
                        card_rect,
                        RectF::new(inner.left + 22.0 * s, y, inner.right - 2.0 * s, y + row_h),
                        rtl,
                    ),
                    sec_fg,
                );
            }
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
        HoverPreviewKind::Text | HoverPreviewKind::Code => {
            if item.kind == HoverPreviewKind::Code {
                text_align = TextAlign::Leading;
            }
            let clip_body = RectF::new(
                card_rect.left + pad_x,
                card_rect.top + pad_y,
                (card_rect.right - pad_x).max(card_rect.left + pad_x + 48.0),
                (card_rect.bottom - footer_h - pad_y * 0.7).max(card_rect.top + pad_y + 24.0),
            );
            let snippet = build_preview_text_snippet(&item.content);
            unsafe {
                rt.PushAxisAlignedClip(
                    &rect_f_to_d2d(clip_body),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                if item.kind == HoverPreviewKind::Code {
                    Some("Cascadia Code")
                } else {
                    None
                },
                overlay_dpi_scaled_font_px(
                    if item.kind == HoverPreviewKind::Code {
                        12.5
                    } else {
                        13.0
                    },
                    s,
                ),
                TextWeight::Medium,
                text_align,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                draw_dwrite_text(rt, &snippet, &fmt, clip_body, body_fg);
            }
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
    }

    // 非图片模式在底栏上方绘制细腻分割线（1:1 对齐 main:916-929）
    let footer_top = if item.kind == HoverPreviewKind::Image {
        card_rect.bottom - footer_h - pad_y * 0.35
    } else {
        let div_y = card_rect.bottom - footer_h - pad_y * 0.35;
        let div_col = if is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            ColorF::rgba(0.08, 0.10, 0.14, 0.08)
        };
        draw_line(
            rt,
            PointF::new(card_rect.left + pad_x, div_y),
            PointF::new(card_rect.right - pad_x, div_y),
            (1.0 * s).max(1.0),
            div_col,
        );
        div_y + 2.0 * s
    };
    let footer_bottom = (card_rect.bottom - 3.0 * s).max(footer_top + 14.0 * s);

    let footer_left = match item.kind {
        HoverPreviewKind::FileList => {
            let count_s = item.file_paths.len().to_string();
            i18n.tr_fmt("{0} 个文件", "{0} files", &[&count_s])
        }
        HoverPreviewKind::Image => {
            let mut parts: Vec<String> = Vec::new();
            if !item.note.trim().is_empty() {
                let truncated_note: String = item.note.trim().chars().take(24).collect();
                parts.push(truncated_note);
            }
            if item.image_width > 0 && item.image_height > 0 {
                let dim = match resolved_img_layout {
                    Some(l) if l.kind == HoverImageLayoutKind::LongVerticalTopCrop => {
                        format!(
                            "{}×{} px · {}% · {}",
                            item.image_width,
                            item.image_height,
                            l.zoom_percent,
                            i18n.tr("长图", "Long")
                        )
                    }
                    Some(l) if l.zoom_percent < 100 => {
                        format!(
                            "{}×{} px · {}%",
                            item.image_width, item.image_height, l.zoom_percent
                        )
                    }
                    _ => format!("{}×{} px · 1:1", item.image_width, item.image_height),
                };
                parts.push(dim);
            }
            let sz = format_compact_bytes(item.file_size_bytes);
            if !sz.is_empty() {
                parts.push(sz);
            }
            if parts.is_empty() {
                i18n.tr("预览图像", "Preview Image")
            } else {
                parts.join(" · ")
            }
        }
        HoverPreviewKind::Color => {
            if !item.color_hex.is_empty() {
                item.color_hex.clone()
            } else {
                item.content.trim().to_string()
            }
        }
        HoverPreviewKind::Text | HoverPreviewKind::Code => {
            let cc = item.char_count.to_string();
            let lc = item.line_count.to_string();
            i18n.tr_fmt("{0} 字符 · {1} 行", "{0} chars · {1} lines", &[&cc, &lc])
        }
    };
    let footer_right = if item.kind == HoverPreviewKind::Image {
        i18n.tr("Space 查看原图", "Space QuickLook")
    } else if !item.source_app.is_empty() && !item.timestamp_label.is_empty() {
        format!("{} · {}", item.source_app, item.timestamp_label)
    } else if !item.source_app.is_empty() {
        item.source_app.clone()
    } else if !item.language_hint.is_empty() {
        item.language_hint.clone()
    } else {
        item.timestamp_label.clone()
    };

    let footer_font_px = overlay_dpi_scaled_font_px(
        if item.kind == HoverPreviewKind::Image {
            12.0
        } else {
            11.8
        },
        s,
    );
    let hint_w = if footer_right.is_empty() {
        0.0
    } else {
        (124.0 * s).min((card_rect.width() - pad_x * 2.0) * 0.44)
    };
    let left_raw = RectF::new(
        card_rect.left + pad_x,
        footer_top,
        (card_rect.right - pad_x - hint_w - if hint_w > 0.0 { 6.0 * s } else { 0.0 })
            .max(card_rect.left + pad_x + 60.0 * s),
        footer_bottom,
    );
    let left_rect = rtl_rect(card_rect, left_raw, rtl);
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        footer_font_px,
        TextWeight::Medium,
        if rtl {
            TextAlign::Trailing
        } else {
            TextAlign::Leading
        },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(rt, &footer_left, &fmt, left_rect, sec_fg);
    }
    if !footer_right.is_empty()
        && let Ok(fmt_r) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            footer_font_px,
            TextWeight::Medium,
            if rtl {
                TextAlign::Leading
            } else {
                TextAlign::Trailing
            },
            TextParaAlign::Center,
            false,
            i18n,
        )
    {
        let right_raw = RectF::new(
            card_rect.right - pad_x - hint_w,
            footer_top,
            card_rect.right - pad_x,
            footer_bottom,
        );
        let right_rect = rtl_rect(card_rect, right_raw, rtl);
        let right_col = if item.kind == HoverPreviewKind::Image {
            palette.accent_text
        } else {
            sec_fg
        };
        draw_dwrite_text(rt, &footer_right, &fmt_r, right_rect, right_col);
    }
}

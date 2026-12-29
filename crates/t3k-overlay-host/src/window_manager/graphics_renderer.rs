// ─────────────────────────────────────────────────────────────────────────────
// window_manager/graphics_renderer.rs — 原 WindowKit 边框/分区叠加层/布局预览 D2D 渲染桥
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{
    SharedGraphics, rect_f, render_layered_window_d2d, render_layered_window_d2d_alpha, rgb_a,
    rgba, rounded_rect, update_layered_window_alpha_only,
};
use std::cell::RefCell;
use t3k_window_manager::core::geometry::clamp_finite_f32;
use t3k_window_manager::pal::{
    BorderRenderParams, LayoutHubPreviewRenderParams, OverlayGraphicsRenderer,
    SnapOverlayRenderParams,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{ID2D1RenderTarget, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS,
};

thread_local! {
    static WM_SHARED_GFX: RefCell<Option<SharedGraphics>> = const { RefCell::new(None) };
}

fn with_wm_gfx<F>(f: F) -> bool
where
    F: FnOnce(&SharedGraphics) -> bool,
{
    WM_SHARED_GFX.with(|cell| {
        let mut guard = cell.borrow_mut();
        match SharedGraphics::ensure(&mut guard) {
            Some(gfx) => f(gfx),
            None => false,
        }
    })
}

/// 释放窗口管理层 D2D 共享工厂（冷路径内存修剪）。
pub fn release_wm_shared_graphics_cold_path() {
    WM_SHARED_GFX.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

#[derive(Debug, Default)]
pub struct NativeOverlayGraphicsRenderer;

impl OverlayGraphicsRenderer for NativeOverlayGraphicsRenderer {
    fn render_border_window(&self, params: &BorderRenderParams) -> bool {
        if params.hwnd.is_invalid() || params.overlay_w <= 0 || params.overlay_h <= 0 {
            return false;
        }
        with_wm_gfx(|gfx| {
            render_layered_window_d2d(
                gfx,
                params.hwnd,
                params.overlay_x,
                params.overlay_y,
                params.overlay_w,
                params.overlay_h,
                |rt| draw_border_geometry(rt, params),
            )
            .is_ok()
        })
    }

    fn render_snap_zones_overlay(&self, params: &SnapOverlayRenderParams) -> bool {
        let mw = params.monitor_rect.width();
        let mh = params.monitor_rect.height();
        if params.hwnd.is_invalid() || mw <= 0 || mh <= 0 {
            return false;
        }
        with_wm_gfx(|gfx| {
            render_layered_window_d2d_alpha(
                gfx,
                params.hwnd,
                params.monitor_rect.left,
                params.monitor_rect.top,
                mw,
                mh,
                params.overlay_alpha,
                |rt| draw_snap_zones_scene(gfx, rt, params),
            )
            .is_ok()
        })
    }

    fn update_layered_alpha(&self, hwnd: HWND, alpha: u8) {
        if !hwnd.is_invalid() {
            update_layered_window_alpha_only(hwnd, alpha);
        }
    }

    fn render_layout_hub_preview(&self, params: &LayoutHubPreviewRenderParams) -> bool {
        let mw = params.monitor_rect.width();
        let mh = params.monitor_rect.height();
        if params.hwnd.is_invalid() || mw <= 0 || mh <= 0 {
            return false;
        }
        with_wm_gfx(|gfx| {
            render_layered_window_d2d(
                gfx,
                params.hwnd,
                params.monitor_rect.left,
                params.monitor_rect.top,
                mw,
                mh,
                |rt| draw_layout_hub_preview_scene(gfx, rt, params),
            )
            .is_ok()
        })
    }
}

fn draw_border_geometry(rt: &ID2D1RenderTarget, params: &BorderRenderParams) {
    let Ok(brush): Result<ID2D1SolidColorBrush, _> =
        (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) })
    else {
        return;
    };
    let radius = if params.is_zoomed {
        0.0
    } else {
        clamp_finite_f32(params.radius, 0.0, 28.0)
    };
    let stroke_r = rect_f(
        params.stroke_left,
        params.stroke_top,
        params.stroke_right,
        params.stroke_bottom,
    );

    if params.glow_alpha > 0.005 && params.glow_width > 0.5 {
        let steps = 3;
        for i in 1..=steps {
            let frac = i as f32 / steps as f32;
            let expand = params.glow_width * frac * 0.65;
            let alpha = clamp_finite_f32(params.glow_alpha * (1.0 - frac * 0.65) * 0.55, 0.0, 1.0);
            let gr = rect_f(
                (stroke_r.left - expand).max(0.5),
                (stroke_r.top - expand).max(0.5),
                (stroke_r.right + expand).min(params.overlay_w as f32 - 0.5),
                (stroke_r.bottom + expand).min(params.overlay_h as f32 - 0.5),
            );
            let col = rgb_a(params.color_rgb, alpha);
            unsafe {
                brush.SetColor(&col);
                if radius > 0.5 {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(gr, radius + expand * 0.5),
                        &brush,
                        (params.glow_width * 0.45).max(1.5),
                        None,
                    );
                } else {
                    rt.DrawRectangle(&gr, &brush, (params.glow_width * 0.45).max(1.5), None);
                }
            }
        }
    }

    if params.stroke_alpha > 0.005 {
        let stroke_col = rgb_a(params.color_rgb, clamp_finite_f32(params.stroke_alpha, 0.0, 1.0));
        let bw = clamp_finite_f32(params.border_width, 1.0, 12.0);
        unsafe {
            brush.SetColor(&stroke_col);
            if radius > 0.5 {
                rt.DrawRoundedRectangle(&rounded_rect(stroke_r, radius), &brush, bw, None);
            } else {
                rt.DrawRectangle(&stroke_r, &brush, bw, None);
            }
        }
    }
}

fn draw_snap_zones_scene(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &SnapOverlayRenderParams,
) {
    let Ok(brush): Result<ID2D1SolidColorBrush, _> =
        (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) })
    else {
        return;
    };
    let origin_x = params.monitor_rect.left as f32;
    let origin_y = params.monitor_rect.top as f32;
    let mw = params.monitor_rect.width().max(1) as f32;
    let scale = clamp_finite_f32(params.dpi_scale, 1.0, 5.0);
    let radius = 8.0 * scale;

    // 半透明蒙层基底
    let scrim: D2D1_COLOR_F = if params.dark {
        rgba(0.05, 0.06, 0.09, 0.24)
    } else {
        rgba(0.95, 0.96, 0.98, 0.18)
    };
    unsafe {
        rt.Clear(Some(&scrim));
    }

    let font_fmt = gfx
        .create_text_format_ex(
            "Segoe UI Variable Text",
            "en-US",
            (18.0 * scale).max(12.0),
            true,
            false,
            true,
            false,
        )
        .ok();
    if let Some(ref fmt) = font_fmt {
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
    }

    let mut hovered_count = 0usize;
    let mut merged_l = f32::INFINITY;
    let mut merged_t = f32::INFINITY;
    let mut merged_r = f32::NEG_INFINITY;
    let mut merged_b = f32::NEG_INFINITY;

    for zone in &params.zones {
        let l = (zone.rect.left as f32) - origin_x;
        let t = (zone.rect.top as f32) - origin_y;
        let r = (zone.rect.right as f32) - origin_x;
        let b = (zone.rect.bottom as f32) - origin_y;
        if r - l < 4.0 || b - t < 4.0 {
            continue;
        }
        if zone.hovered {
            hovered_count += 1;
            merged_l = merged_l.min(l);
            merged_t = merged_t.min(t);
            merged_r = merged_r.max(r);
            merged_b = merged_b.max(b);
        }
        let w = clamp_finite_f32(zone.weight, 0.0, 1.0);
        let fill_alpha = if zone.hovered {
            0.38 + 0.12 * w
        } else if params.dark {
            0.18 + 0.14 * w
        } else {
            0.22 + 0.14 * w
        };
        let fill_col = if zone.hovered || w > 0.02 {
            rgb_a(params.accent_rgb, fill_alpha)
        } else if params.dark {
            rgba(0.14, 0.16, 0.22, 0.45)
        } else {
            rgba(0.96, 0.97, 0.99, 0.56)
        };
        let stroke_col = if zone.hovered {
            rgb_a(params.accent_rgb, 0.96)
        } else if params.dark {
            rgba(1.0, 1.0, 1.0, 0.34)
        } else {
            rgba(0.12, 0.14, 0.18, 0.34)
        };
        let zr = rect_f(l, t, r, b);
        let rr = rounded_rect(zr, radius.min((r - l).min(b - t) * 0.25));
        unsafe {
            brush.SetColor(&fill_col);
            rt.FillRoundedRectangle(&rr, &brush);
            brush.SetColor(&stroke_col);
            rt.DrawRoundedRectangle(&rr, &brush, if zone.hovered { 2.5 * scale } else { 1.5 * scale }, None);
        }

        if let Some(ref fmt) = font_fmt {
            let label = if zone.label.is_empty() {
                (zone.index + 1).to_string()
            } else {
                zone.label.clone()
            };
            let wide: Vec<u16> = label.encode_utf16().collect();
            let text_col = if zone.hovered {
                rgba(1.0, 1.0, 1.0, 0.98)
            } else if params.dark {
                rgba(0.94, 0.95, 0.98, 0.85)
            } else {
                rgba(0.10, 0.12, 0.16, 0.85)
            };
            unsafe {
                brush.SetColor(&text_col);
                rt.DrawText(
                    &wide,
                    fmt,
                    &zr,
                    &brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    // 跨区 / 按住 Ctrl 多选 >= 2 个分区时，绘制统一外发光联合包围盒大框（1:1 对齐 main:snap_zones.rs:1244-1255）
    if hovered_count >= 2 && merged_r - merged_l > 4.0 && merged_b - merged_t > 4.0 {
        let mr = rect_f(
            merged_l + 2.0,
            merged_t + 2.0,
            merged_r - 2.0,
            merged_b - 2.0,
        );
        let mrr = rounded_rect(mr, (radius * 0.6).min((mr.right - mr.left).min(mr.bottom - mr.top) * 0.25));
        unsafe {
            brush.SetColor(&rgb_a(params.accent_rgb, 0.24));
            rt.DrawRoundedRectangle(&mrr, &brush, 6.0 * scale, None);
            brush.SetColor(&rgb_a(params.accent_rgb, 0.94));
            rt.DrawRoundedRectangle(&mrr, &brush, 2.8 * scale, None);
        }
    }

    if let Some(ref ind) = params.indicator_text {
        let ia = clamp_finite_f32(params.indicator_alpha, 0.0, 1.0);
        if ia > 0.01 && !ind.is_empty()
            && let Ok(ind_fmt) = gfx.create_text_format_ex(
                "Segoe UI Variable Text",
                "en-US",
                (14.0 * scale).max(12.0),
                true,
                false,
                true,
                false,
            ) {
                let wide: Vec<u16> = ind.encode_utf16().collect();
                let text_w = unsafe {
                    gfx.dwrite_factory
                        .CreateTextLayout(&wide, &ind_fmt, 900.0, 40.0 * scale)
                        .ok()
                        .and_then(|lo| {
                            let mut m = DWRITE_TEXT_METRICS::default();
                            lo.GetMetrics(&mut m).ok().map(|()| m.width)
                        })
                        .unwrap_or(180.0 * scale)
                };
                let pw = (text_w + 36.0 * scale).min(mw * 0.8);
                let ph = 36.0 * scale;
                let px = (mw - pw) * 0.5;
                let py = 24.0 * scale;
                let pill_r = rect_f(px, py, px + pw, py + ph);
                let pill_bg = if params.dark {
                    rgba(0.10, 0.12, 0.16, 0.92 * ia)
                } else {
                    rgba(0.98, 0.98, 0.99, 0.94 * ia)
                };
                let pill_fg = if params.dark {
                    rgba(0.96, 0.97, 0.99, ia)
                } else {
                    rgba(0.10, 0.12, 0.16, ia)
                };
                unsafe {
                    brush.SetColor(&pill_bg);
                    rt.FillRoundedRectangle(&rounded_rect(pill_r, ph * 0.5), &brush);
                    brush.SetColor(&rgb_a(params.accent_rgb, 0.85 * ia));
                    rt.DrawRoundedRectangle(&rounded_rect(pill_r, ph * 0.5), &brush, 1.5 * scale, None);
                    brush.SetColor(&pill_fg);
                    rt.DrawText(
                        &wide,
                        &ind_fmt,
                        &pill_r,
                        &brush,
                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
    }
}

fn draw_layout_hub_preview_scene(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &LayoutHubPreviewRenderParams,
) {
    let Ok(brush): Result<ID2D1SolidColorBrush, _> =
        (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) })
    else {
        return;
    };
    let origin_x = params.monitor_rect.left as f32;
    let origin_y = params.monitor_rect.top as f32;
    let scale = clamp_finite_f32(params.dpi_scale, 1.0, 5.0);
    let scrim = if params.dark {
        rgba(0.04, 0.05, 0.08, 0.36)
    } else {
        rgba(0.94, 0.96, 0.99, 0.32)
    };
    unsafe {
        rt.Clear(Some(&scrim));
    }
    let num_fmt = gfx
        .create_text_format_ex(
            "Segoe UI Variable Text",
            "en-US",
            (24.0 * scale).max(14.0),
            true,
            false,
            true,
            false,
        )
        .ok();
    if let Some(ref fmt) = num_fmt {
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
    }
    let text_col = if params.dark {
        rgba(0.96, 0.98, 1.0, 0.92)
    } else {
        rgba(0.10, 0.13, 0.19, 0.90)
    };
    for (idx, z) in params.zones.iter().enumerate() {
        let l = (z.left as f32) - origin_x;
        let t = (z.top as f32) - origin_y;
        let r = (z.right as f32) - origin_x;
        let b = (z.bottom as f32) - origin_y;
        if r - l < 4.0 || b - t < 4.0 {
            continue;
        }
        let zr = rect_f(l, t, r, b);
        let rr = rounded_rect(zr, 8.0 * scale);
        unsafe {
            brush.SetColor(&rgb_a(params.accent_rgb, 0.28));
            rt.FillRoundedRectangle(&rr, &brush);
            brush.SetColor(&rgb_a(params.accent_rgb, 0.90));
            rt.DrawRoundedRectangle(&rr, &brush, 2.0 * scale, None);
            if let Some(ref fmt) = num_fmt {
                let label: Vec<u16> = (idx + 1).to_string().encode_utf16().collect();
                brush.SetColor(&text_col);
                rt.DrawText(
                    &label,
                    fmt,
                    &zr,
                    &brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }
}

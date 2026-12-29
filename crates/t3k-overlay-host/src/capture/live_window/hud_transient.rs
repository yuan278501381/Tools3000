//! 截图与录屏全部瞬态/辅助 HUD (`hud_transient.rs`)。
//!
//! 1:1 复刻 `main` 如下 8 项瞬态与交互 HUD：
//! 1. `draw_floating_toast_d2d` (`CaptureRendererMarkup.cpp:958-1118`)：选定态滚轮调参数/操作反馈/Ctrl 拼图提示微晶浮岛；
//! 2. `draw_smart_alignment_guides_d2d` (`CaptureRendererAvoidance.cpp:238-277`)：居中智能对齐参考虚线；
//! 3. `draw_eraser_and_brush_cursor_d2d` (`CaptureRendererHud.cpp:48-135`)：橡皮擦与自由涂抹画笔黑白双环实时半径圈；
//! 4. `draw_dynamic_magnifier_reticle_d2d` (`CaptureRendererHud.cpp:138-285`)：放大镜工具实时光学瞄准器/预览镜；
//! 5. `draw_hierarchy_badge_d2d` (`CaptureRendererHud.cpp:2400-2485`)：预选态窗口层级切换微晶胶囊；
//! 6. `draw_qr_chip_d2d` (`CaptureRendererHud.cpp:580-780`)：选区边缘 QR 快捷悬浮胶囊（多码切换/复制/打开链接）；
//! 7. `draw_crosshair_d2d` (`CaptureRendererHud.cpp::drawCrosshair`)：预选态极克制双层十字参考线；
//! 8. `draw_record_mode_dock_d2d` (`CaptureRendererAvoidance.cpp:279-428`)：录屏取景顶部三段模式切换舱。

use t3k_capture_markup::{MarkupColor, MarkupPreferences, MarkupTool, NumberBadgeShape};
use t3k_graphics::{
    CaptureHudPalette, ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle,
    ImageBuf, MonitorWorkArea, RectF, RectI, SurfaceMaterial, ThemePalette, VectorIconId,
    draw_glass_panel,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_ELLIPSE, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    ID2D1Bitmap, ID2D1Geometry, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::capture::live_window::hud_size::measure_hud_text_width;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms, rect_f_to_d2d,
    render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

/// 选区边缘 QR 悬浮胶囊可点击热区布局（物理屏幕坐标）。
#[derive(Debug, Clone, Copy, Default)]
pub struct QrChipLayout {
    pub chip_rect: RectF,
    pub copy_rect: RectF,
    pub open_rect: RectF,
    pub cycle_rect: RectF,
}

/// 录屏取景顶部三段模式选择舱热区布局（物理屏幕坐标）。
#[derive(Debug, Clone, Copy, Default)]
pub struct RecordModeDockLayout {
    pub dock_rect: RectF,
    pub btn_region_rect: RectF,
    pub btn_window_rect: RectF,
    pub btn_fullscreen_rect: RectF,
}

/// 剔除日志/机器前缀（如 `[OK] `、`[INFO] `），1:1 对齐 `ToastStyle::stripMachineStatusPrefix`。
pub fn strip_machine_status_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    for prefix in ["[OK]", "[INFO]", "[WARN]", "[ERROR]", "[DONE]"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim();
        }
    }
    trimmed
}

/// 1. 选定态居中微晶浮动 Toast（1:1 复刻 `main:CaptureRendererMarkup.cpp:958-1118`）。
///
/// 在选区锁定态下渲染滚轮调粗细/字号/圆角/马赛克、操作反馈或按住 Ctrl 触发多区拼图引导，
/// 含自动避让顶部尺寸栏/主副工具栏/弹出菜单 + 末尾 300ms 平滑线性淡出。
#[allow(clippy::too_many_arguments)]
pub fn draw_floating_toast_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    host_mon: MonitorWorkArea,
    has_locked_sel: bool,
    ctrl_collage_hint: bool,
    toast_text: &str,
    toast_until_ms: u64,
    avoid_rects: &[RectF],
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> RectF {
    let now = now_epoch_ms();
    let active_msg = !toast_text.is_empty() && toast_until_ms > now;
    if !ctrl_collage_hint && !active_msg {
        return RectF::default();
    }

    let i18n = OverlayI18n::global();
    let clean_msg = if ctrl_collage_hint {
        format!(
            "{}  ·  {}",
            i18n.tr("多区拼图", "Collage"),
            i18n.tr("在选区外拖动", "Drag outside the selection")
        )
    } else {
        strip_machine_status_prefix(toast_text).to_string()
    };
    if clean_msg.is_empty() {
        return RectF::default();
    }

    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let font_px = 14.0 * scale;
    let text_w = measure_hud_text_width(gfx, &clean_msg, font_px, TextWeight::SemiBold, None);
    let text_h = 22.0 * scale;

    let pad_h = 22.0 * scale;
    let pad_v = 10.0 * scale;
    let dot_zone = 18.0 * scale;
    let toast_w = (text_w + dot_zone + pad_h * 2.0).max(148.0 * scale);
    let toast_h = (text_h + pad_v * 2.0).max(40.0 * scale);

    let host = host_mon.bounds;
    let margin = 12.0 * scale;
    let left = (host.left + (host.width() - toast_w) * 0.5)
        .clamp(host.left + margin, (host.right - toast_w - margin).max(host.left + margin));
    let mut top = host.top + 34.0 * scale;

    if has_locked_sel {
        for _ in 0..3 {
            for obs in avoid_rects {
                if !obs.is_valid() {
                    continue;
                }
                let x_hit = left < obs.right + 8.0 * scale && left + toast_w > obs.left - 8.0 * scale;
                let y_hit = top < obs.bottom + 8.0 * scale && top + toast_h > obs.top - 8.0 * scale;
                if x_hit && y_hit {
                    top = obs.bottom + 10.0 * scale;
                }
            }
        }
        if top + toast_h > host.top + host.height() * 0.68 {
            top = (host.bottom - toast_h - 42.0 * scale).max(host.top + margin);
        }
    }
    top = top.clamp(
        host.top + margin,
        (host.bottom - toast_h - margin).max(host.top + margin),
    );

    let toast_screen = RectF::from_xywh(left, top, toast_w, toast_h);
    let toast_local = RectF::new(
        toast_screen.left - bounds.left as f32,
        toast_screen.top - bounds.top as f32,
        toast_screen.right - bounds.left as f32,
        toast_screen.bottom - bounds.top as f32,
    );

    // 末尾 300ms 线性淡出
    let alpha = if ctrl_collage_hint {
        1.0
    } else {
        let remaining = toast_until_ms.saturating_sub(now);
        if remaining < 300 {
            (remaining as f32 / 300.0).clamp(0.0, 1.0)
        } else {
            1.0
        }
    };
    if alpha <= 0.01 {
        return RectF::default();
    }

    let mut pushed_layer = false;
    if alpha < 0.999
        && let Ok(layer) = unsafe { rt.CreateLayer(None) }
    {
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: rect_f_to_d2d(toast_local.expand(18.0 * scale, 18.0 * scale)),
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: alpha,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        unsafe {
            rt.PushLayer(&params, &layer);
        }
        pushed_layer = true;
    }

    let panel_style =
        GlassPanelStyle::from_capabilities(palette.is_dark, scale, floating_style, material, caps);
    draw_glass_panel(
        rt,
        toast_local,
        12.0 * scale,
        &panel_style,
        palette,
        backdrop,
        caps.transparency_enabled,
    );

    // 左侧翡翠绿发光状态灯 + 高对比加粗微晶文字
    let mid_y = (toast_local.top + toast_local.bottom) * 0.5;
    let content_w = dot_zone + text_w;
    let start_x = toast_local.left + (toast_w - content_w) * 0.5;
    let dot_center = Vector2 {
        x: start_x + 5.0 * scale,
        y: mid_y,
    };
    if let Ok(glow_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.06, 0.73, 0.51, 0.26)), None)
    } {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: dot_center,
                    radiusX: 7.5 * scale,
                    radiusY: 7.5 * scale,
                },
                &glow_br,
            );
        }
    }
    if let Ok(dot_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.13, 0.85, 0.60, 1.0)), None)
    } {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: dot_center,
                    radiusX: 4.0 * scale,
                    radiusY: 4.0 * scale,
                },
                &dot_br,
            );
        }
    }

    let txt_col = if palette.is_dark {
        ColorF::rgba(0.98, 0.99, 1.0, 0.98)
    } else {
        ColorF::rgba(0.10, 0.12, 0.16, 0.98)
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &clean_msg,
        RectF::new(
            start_x + dot_zone,
            toast_local.top,
            toast_local.right - 8.0 * scale,
            toast_local.bottom,
        ),
        txt_col,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );

    if pushed_layer {
        unsafe {
            rt.PopLayer();
        }
    }
    toast_screen
}

/// 2. 智能对齐参考虚线（1:1 复刻 `main:CaptureRendererAvoidance.cpp:238-277`）。
pub fn draw_smart_alignment_guides_d2d(
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    sel_screen: RectI,
    host_mon: MonitorWorkArea,
) {
    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let Ok(guide_br) = (unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SMART_ALIGNMENT_GUIDE), None)
    }) else {
        return;
    };

    let sel_cx = (sel_screen.left + sel_screen.right) as f32 * 0.5;
    let sel_cy = (sel_screen.top + sel_screen.bottom) as f32 * 0.5;
    let gb = host_mon.bounds;
    let mid_x = (gb.left + gb.right) * 0.5;
    let mid_y = (gb.top + gb.bottom) * 0.5;

    let ox = bounds.left as f32;
    let oy = bounds.top as f32;
    let seg = 6.0 * scale;
    let sp = 4.0 * scale;
    let tol = 4.0 * scale;

    if (sel_cy - mid_y).abs() < tol {
        let mut x = gb.left;
        while x < gb.right {
            let x2 = (x + seg).min(gb.right);
            unsafe {
                rt.DrawLine(
                    Vector2 { x: x - ox, y: mid_y - oy },
                    Vector2 { x: x2 - ox, y: mid_y - oy },
                    &guide_br,
                    1.0 * scale,
                    None,
                );
            }
            x += seg + sp;
        }
    }

    if (sel_cx - mid_x).abs() < tol {
        let mut y = gb.top;
        while y < gb.bottom {
            let y2 = (y + seg).min(gb.bottom);
            unsafe {
                rt.DrawLine(
                    Vector2 { x: mid_x - ox, y: y - oy },
                    Vector2 { x: mid_x - ox, y: y2 - oy },
                    &guide_br,
                    1.0 * scale,
                    None,
                );
            }
            y += seg + sp;
        }
    }
}

/// 3. 橡皮擦与自由涂抹画笔（马赛克/模糊/消除）黑白双环圆形实时光标（1:1 复刻 `CaptureRendererHud.cpp:48-135`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_eraser_and_brush_cursor_d2d(
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    sel_screen: RectI,
    cursor_screen: (i32, i32),
    active_tool: Option<MarkupTool>,
    prefs: &MarkupPreferences,
    scale: f32,
    blocked_rects: &[RectF],
) {
    let Some(tool) = active_tool else {
        return;
    };
    let show_eraser = tool == MarkupTool::Eraser;
    let show_effect_brush = prefs.effect_freehand_mode
        && matches!(tool, MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint);
    if !show_eraser && !show_effect_brush {
        return;
    }

    let cx_s = cursor_screen.0 as f32;
    let cy_s = cursor_screen.1 as f32;
    let srf = sel_screen.to_rect_f();
    if cx_s < srf.left || cx_s > srf.right || cy_s < srf.top || cy_s > srf.bottom {
        return;
    }
    for r in blocked_rects {
        if r.is_valid() && cx_s >= r.left && cx_s <= r.right && cy_s >= r.top && cy_s <= r.bottom {
            return;
        }
    }

    let safe_scale = scale.clamp(0.85, 5.0);
    let radius = if show_eraser {
        (prefs.eraser_radius as f32).clamp(6.0, 120.0) * safe_scale
    } else {
        (prefs.effect_brush_width as f32 * 0.5).clamp(4.0, 64.0) * safe_scale
    };

    let center = Vector2 {
        x: cx_s - bounds.left as f32,
        y: cy_s - bounds.top as f32,
    };
    let el = D2D1_ELLIPSE {
        point: center,
        radiusX: radius,
        radiusY: radius,
    };

    if let Ok(outer_dark) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.05, 0.07, 0.12, 0.78)), None)
    } && let Ok(inner_white) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.96)), None)
    } {
        unsafe {
            // 黑白双环高对比，深浅任意底色恒定清晰
            rt.DrawEllipse(&el, &outer_dark, 2.4 * safe_scale, None);
            rt.DrawEllipse(&el, &inner_white, 1.2 * safe_scale, None);
            // 极克制中心十字微点
            let arm = 3.0 * safe_scale;
            rt.DrawLine(
                Vector2 { x: center.x - arm, y: center.y },
                Vector2 { x: center.x + arm, y: center.y },
                &outer_dark,
                1.6 * safe_scale,
                None,
            );
            rt.DrawLine(
                Vector2 { x: center.x, y: center.y - arm },
                Vector2 { x: center.x, y: center.y + arm },
                &outer_dark,
                1.6 * safe_scale,
                None,
            );
            rt.DrawLine(
                Vector2 { x: center.x - arm, y: center.y },
                Vector2 { x: center.x + arm, y: center.y },
                &inner_white,
                0.9 * safe_scale,
                None,
            );
            rt.DrawLine(
                Vector2 { x: center.x, y: center.y - arm },
                Vector2 { x: center.x, y: center.y + arm },
                &inner_white,
                0.9 * safe_scale,
                None,
            );
        }
    }
}

/// 4. 放大镜工具实时光学瞄准器 / 预览镜（1:1 复刻 `CaptureRendererHud.cpp:138-285`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_dynamic_magnifier_reticle_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    sel_screen: RectI,
    frozen: Option<&ImageBuf>,
    cursor_screen: (i32, i32),
    prefs: &MarkupPreferences,
    scale: f32,
    blocked_rects: &[RectF],
) {
    let cx_s = cursor_screen.0 as f32;
    let cy_s = cursor_screen.1 as f32;
    let srf = sel_screen.to_rect_f();
    if cx_s < srf.left || cx_s > srf.right || cy_s < srf.top || cy_s > srf.bottom {
        return;
    }
    for r in blocked_rects {
        if r.is_valid() && cx_s >= r.left && cx_s <= r.right && cy_s >= r.top && cy_s <= r.bottom {
            return;
        }
    }

    let ui_scale = scale.clamp(1.0, 5.0);
    let cx = cx_s - bounds.left as f32;
    let cy = cy_s - bounds.top as f32;
    let r = (prefs.dynamic_magnifier_radius as f32).clamp(28.0, 180.0) * ui_scale;
    let mag_scale = prefs.dynamic_magnifier_scale.clamp(1.5, 6.0);
    let is_square = prefs.current_magnifier_shape == NumberBadgeShape::RoundedSquare;
    let col = markup_color_to_colorf(prefs.current_magnifier_color, 0.94);

    if prefs.magnifier_callout_mode {
        // 引出式局部放大镜：光标处绘制极简精准取景瞄准环 + 四向十字刻度
        let src_r = (r / mag_scale).clamp(14.0 * ui_scale, r * 0.75);
        let dark_halo = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.04, 0.06, 0.10, 0.45)), None)
        };
        let rim = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) };
        let tick = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.85)), None)
        };
        if let (Ok(halo), Ok(rim_br), Ok(tick_br)) = (dark_halo, rim, tick) {
            let dst = rect_f(cx - src_r, cy - src_r, cx + src_r, cy + src_r);
            let corner_r = src_r * 0.28;
            unsafe {
                if is_square {
                    let rr = rounded_rect(dst, corner_r);
                    rt.DrawRoundedRectangle(&rr, &halo, 3.2 * ui_scale, None);
                    rt.DrawRoundedRectangle(&rr, &rim_br, 1.6 * ui_scale, None);
                } else {
                    let el = D2D1_ELLIPSE {
                        point: Vector2 { x: cx, y: cy },
                        radiusX: src_r,
                        radiusY: src_r,
                    };
                    rt.DrawEllipse(&el, &halo, 3.2 * ui_scale, None);
                    rt.DrawEllipse(&el, &rim_br, 1.6 * ui_scale, None);
                }
                let arm = 5.5 * ui_scale;
                let gap = 2.0 * ui_scale;
                for (p1, p2) in [
                    (Vector2 { x: cx - arm, y: cy }, Vector2 { x: cx - gap, y: cy }),
                    (Vector2 { x: cx + gap, y: cy }, Vector2 { x: cx + arm, y: cy }),
                    (Vector2 { x: cx, y: cy - arm }, Vector2 { x: cx, y: cy - gap }),
                    (Vector2 { x: cx, y: cy + gap }, Vector2 { x: cx, y: cy + arm }),
                ] {
                    rt.DrawLine(p1, p2, &halo, 2.2 * ui_scale, None);
                    rt.DrawLine(p1, p2, &tick_br, 1.1 * ui_scale, None);
                }
            }
        }
        return;
    }

    // 内嵌式实时光学放大镜：D2D 几何裁剪层 + 采样冻屏放大图像 + 主题色外框 + 中心微光准星
    let dst_rect = RectF::new(cx - r, cy - r, cx + r, cy + r);
    let corner_r = r * 0.28;
    let clip_geo: Option<ID2D1Geometry> = unsafe {
        if is_square {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(rect_f_to_d2d(dst_rect), corner_r))
                .ok()
                .and_then(|g| g.cast().ok())
        } else {
            gfx.d2d_factory
                .CreateEllipseGeometry(&D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                })
                .ok()
                .and_then(|g| g.cast().ok())
        }
    };

    if let (Some(geo), Some(img)) = (clip_geo, frozen)
        && let Ok(layer) = unsafe { rt.CreateLayer(None) }
    {
        let src_r = (r / mag_scale).max(4.0);
        let src_l = (cx - src_r).floor().max(0.0) as u32;
        let src_t = (cy - src_r).floor().max(0.0) as u32;
        let src_r_px = (cx + src_r).ceil().min(img.width() as f32) as u32;
        let src_b_px = (cy + src_r).ceil().min(img.height() as f32) as u32;
        if src_r_px > src_l + 2 && src_b_px > src_t + 2 {
            let sub_w = src_r_px - src_l;
            let sub_h = src_b_px - src_t;
            let mut sub_bytes = vec![0u8; (sub_w * sub_h * 4) as usize];
            for row_i in 0..sub_h {
                let srow = img.row(src_t + row_i);
                let s_off = (src_l * 4) as usize;
                let d_off = (row_i * sub_w * 4) as usize;
                let copy_len = (sub_w * 4) as usize;
                if s_off + copy_len <= srow.len() {
                    sub_bytes[d_off..d_off + copy_len]
                        .copy_from_slice(&srow[s_off..s_off + copy_len]);
                }
            }
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bmp_res: windows::core::Result<ID2D1Bitmap> = unsafe {
                rt.CreateBitmap(
                    D2D_SIZE_U { width: sub_w, height: sub_h },
                    Some(sub_bytes.as_ptr().cast()),
                    sub_w * 4,
                    &props,
                )
            };
            if let Ok(bmp) = bmp_res {
                let params = D2D1_LAYER_PARAMETERS {
                    contentBounds: rect_f_to_d2d(dst_rect),
                    geometricMask: std::mem::ManuallyDrop::new(Some(geo)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                unsafe {
                    rt.PushLayer(&params, &layer);
                    rt.DrawBitmap(
                        &bmp,
                        Some(&rect_f_to_d2d(dst_rect)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                    rt.PopLayer();
                }
            }
        }
    }

    let rim_w = (prefs.current_stroke_width as f32 * ui_scale).max(2.2 * ui_scale);
    if let Ok(halo) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.04, 0.06, 0.10, 0.38)), None)
    } && let Ok(rim_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) }
        && let Ok(cross_br) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.55)), None)
        }
    {
        unsafe {
            if is_square {
                let rr = rounded_rect(rect_f_to_d2d(dst_rect), corner_r);
                rt.DrawRoundedRectangle(&rr, &halo, rim_w + 2.2 * ui_scale, None);
                rt.DrawRoundedRectangle(&rr, &rim_br, rim_w, None);
            } else {
                let el = D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                };
                rt.DrawEllipse(&el, &halo, rim_w + 2.2 * ui_scale, None);
                rt.DrawEllipse(&el, &rim_br, rim_w, None);
            }
            let arm = 4.5 * ui_scale;
            let gap = 1.8 * ui_scale;
            rt.DrawLine(Vector2 { x: cx - arm, y: cy }, Vector2 { x: cx - gap, y: cy }, &cross_br, ui_scale, None);
            rt.DrawLine(Vector2 { x: cx + gap, y: cy }, Vector2 { x: cx + arm, y: cy }, &cross_br, ui_scale, None);
            rt.DrawLine(Vector2 { x: cx, y: cy - arm }, Vector2 { x: cx, y: cy - gap }, &cross_br, ui_scale, None);
            rt.DrawLine(Vector2 { x: cx, y: cy + gap }, Vector2 { x: cx, y: cy + arm }, &cross_br, ui_scale, None);
        }
    }
}

/// 5. 预选态窗口吸附层级切换徽章（1:1 复刻 `CaptureRendererHud.cpp:2400-2485`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_hierarchy_badge_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    snap_rect: RectI,
    host_mon: MonitorWorkArea,
    cursor_screen: (i32, i32),
    size_hud_rect: RectF,
    badge_text: &str,
    fade_until_ms: u64,
    palette: &ThemePalette,
) -> RectF {
    let now = now_epoch_ms();
    if badge_text.is_empty() || fade_until_ms <= now {
        return RectF::default();
    }
    let remaining = fade_until_ms.saturating_sub(now);
    let alpha = if remaining < 300 {
        (remaining as f32 / 300.0).clamp(0.0, 1.0)
    } else {
        1.0
    };
    if alpha <= 0.01 {
        return RectF::default();
    }

    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let font_px = 13.0 * scale;
    let tw = measure_hud_text_width(gfx, badge_text, font_px, TextWeight::Medium, None);
    let pad_h = 12.0 * scale;
    let dot_zone = 12.0 * scale;
    let badge_w = (tw + pad_h * 2.0 + dot_zone).max(96.0 * scale);
    let badge_h = 30.0 * scale;
    let margin = 10.0 * scale;
    let host = host_mon.bounds;
    let wr = snap_rect.to_rect_f();

    let center_x = (wr.left + (wr.width() - badge_w) * 0.5)
        .clamp(host.left + margin, (host.right - badge_w - margin).max(host.left + margin));
    let right_x = (wr.right - badge_w)
        .clamp(host.left + margin, (host.right - badge_w - margin).max(host.left + margin));
    let after_hud_x = (size_hud_rect.right + 12.0 * scale)
        .clamp(host.left + margin, (host.right - badge_w - margin).max(host.left + margin));
    let top_out_y = wr.top - badge_h - 10.0 * scale;
    let top_in_y = wr.top + 10.0 * scale;
    let bot_out_y = wr.bottom + 10.0 * scale;
    let bot_in_y = wr.bottom - badge_h - 10.0 * scale;

    let top_y = if top_out_y >= host.top + margin {
        top_out_y
    } else {
        top_in_y
    };
    let bot_y = if bot_out_y + badge_h <= host.bottom - margin {
        bot_out_y
    } else {
        bot_in_y
    };

    let cbox = RectF::new(
        cursor_screen.0 as f32 - 24.0 * scale,
        cursor_screen.1 as f32 - 24.0 * scale,
        cursor_screen.0 as f32 + 24.0 * scale,
        cursor_screen.1 as f32 + 24.0 * scale,
    );
    let candidates = [
        RectF::from_xywh(center_x, top_y, badge_w, badge_h),
        RectF::from_xywh(after_hud_x, top_y, badge_w, badge_h),
        RectF::from_xywh(right_x, top_y, badge_w, badge_h),
        RectF::from_xywh(center_x, bot_y, badge_w, badge_h),
    ];
    let badge_screen = candidates
        .into_iter()
        .find(|cand| {
            cand.intersection_area(size_hud_rect.expand(4.0 * scale, 4.0 * scale)) <= 0.0
                && cand.intersection_area(cbox) <= 0.0
        })
        .unwrap_or(candidates[0]);

    let local = RectF::new(
        badge_screen.left - bounds.left as f32,
        badge_screen.top - bounds.top as f32,
        badge_screen.right - bounds.left as f32,
        badge_screen.bottom - bounds.top as f32,
    );
    let r = 9.5 * scale;
    if let Ok(sh) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(
                0.06,
                0.09,
                0.16,
                (if palette.is_dark { 0.28 } else { 0.11 }) * alpha,
            )),
            None,
        )
    } {
        let sh_rc = RectF::new(local.left, local.top + 2.0 * scale, local.right, local.bottom + 3.5 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), r), &sh);
        }
    }
    if let Ok(bg) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg.with_alpha(palette.panel_bg.a * alpha)), None)
    } && let Ok(bd) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border.with_alpha(palette.panel_border.a * alpha)), None)
    } {
        let rr = rounded_rect(rect_f_to_d2d(local), r);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, 1.0 * scale, None);
        }
    }
    if let Ok(dot) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(palette.accent.with_alpha(alpha)), None)
    } {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: local.left + pad_h + 3.5 * scale,
                        y: (local.top + local.bottom) * 0.5,
                    },
                    radiusX: 3.5 * scale,
                    radiusY: 3.5 * scale,
                },
                &dot,
            );
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        badge_text,
        RectF::new(
            local.left + pad_h + dot_zone,
            local.top,
            local.right - pad_h + 4.0 * scale,
            local.bottom,
        ),
        palette.primary_text.with_alpha(palette.primary_text.a * alpha),
        font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
    badge_screen
}

/// 6. 选区边缘 QR 快捷悬浮胶囊（1:1 复刻 `CaptureRendererHud.cpp:580-780`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_qr_chip_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    sel_screen: RectI,
    host_mon: MonitorWorkArea,
    cursor_screen: (i32, i32),
    qr_results: &[String],
    active_idx: usize,
    avoid_rects: &[RectF],
    palette: &ThemePalette,
) -> QrChipLayout {
    if qr_results.is_empty() {
        return QrChipLayout::default();
    }
    let idx = active_idx % qr_results.len();
    let content = qr_results[idx].trim();
    if content.is_empty() {
        return QrChipLayout::default();
    }

    let i18n = OverlayI18n::global();
    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let is_url = content.starts_with("http://") || content.starts_with("https://");
    let has_multi = qr_results.len() > 1;
    let display_msg: String = {
        let single = content.replace(['\r', '\n'], " ");
        let chars: Vec<char> = single.chars().collect();
        if chars.len() > 36 {
            let mut s: String = chars[..34].iter().collect();
            s.push_str("...");
            s
        } else {
            single
        }
    };

    let font_px = 12.5 * scale;
    let badge_px = 11.8 * scale;
    let copy_lbl = i18n.tr("复制", "Copy");
    let open_lbl = i18n.tr("打开", "Open");
    let cycle_lbl = format!("{}/{}", idx + 1, qr_results.len());

    let copy_btn_w = (measure_hud_text_width(gfx, &copy_lbl, badge_px, TextWeight::SemiBold, None)
        + 14.0 * scale)
        .max(40.0 * scale);
    let open_btn_w = if is_url {
        (measure_hud_text_width(gfx, &open_lbl, badge_px, TextWeight::SemiBold, None) + 14.0 * scale)
            .max(40.0 * scale)
    } else {
        0.0
    };
    let cycle_w = if has_multi {
        (measure_hud_text_width(gfx, &cycle_lbl, badge_px, TextWeight::Medium, None) + 12.0 * scale)
            .max(32.0 * scale)
    } else {
        0.0
    };
    let sep_gap = 4.0 * scale;
    let msg_w = measure_hud_text_width(gfx, &display_msg, font_px, TextWeight::Medium, None)
        .min(230.0 * scale);
    let chip_w = (26.0 * scale
        + msg_w
        + 8.0 * scale
        + if has_multi { cycle_w + sep_gap } else { 0.0 }
        + copy_btn_w
        + if is_url { open_btn_w + sep_gap } else { 0.0 }
        + 10.0 * scale)
        .clamp(160.0 * scale, (host_mon.bounds.width() - 24.0 * scale).max(200.0 * scale));
    let chip_h = 28.0 * scale;

    let sr = sel_screen.to_rect_f();
    let host = host_mon.bounds;
    let m = 8.0 * scale;
    let clamp_x = |x: f32| x.clamp(host.left + m, (host.right - chip_w - m).max(host.left + m));
    let clamp_y = |y: f32| y.clamp(host.top + m, (host.bottom - chip_h - m).max(host.top + m));
    let candidates = [
        RectF::from_xywh(clamp_x(sr.left), clamp_y(sr.bottom + 8.0 * scale), chip_w, chip_h),
        RectF::from_xywh(clamp_x(sr.right - chip_w), clamp_y(sr.top - chip_h - 8.0 * scale), chip_w, chip_h),
        RectF::from_xywh(clamp_x(sr.left + 8.0 * scale), clamp_y(sr.bottom - chip_h - 8.0 * scale), chip_w, chip_h),
        RectF::from_xywh(clamp_x(sr.left + 8.0 * scale), clamp_y(sr.top + 8.0 * scale), chip_w, chip_h),
    ];
    let chosen = candidates
        .into_iter()
        .find(|cand| {
            avoid_rects
                .iter()
                .all(|obs| !obs.is_valid() || cand.intersection_area(obs.expand(4.0 * scale, 4.0 * scale)) <= 0.0)
        })
        .unwrap_or(candidates[0]);

    let mut right_cursor = chosen.right - 3.5 * scale;
    let inner_top = chosen.top + 3.0 * scale;
    let inner_bottom = chosen.bottom - 3.0 * scale;

    let mut open_rect = RectF::default();
    if is_url && right_cursor - chosen.left > open_btn_w + 64.0 * scale {
        open_rect = RectF::new(right_cursor - open_btn_w, inner_top, right_cursor, inner_bottom);
        right_cursor = open_rect.left - sep_gap;
    }
    let copy_rect = RectF::new(chosen.left, chosen.top, right_cursor, chosen.bottom);
    let mut copy_pill_screen = RectF::default();
    if right_cursor - chosen.left > copy_btn_w + 48.0 * scale {
        copy_pill_screen = RectF::new(right_cursor - copy_btn_w, inner_top, right_cursor, inner_bottom);
        right_cursor = copy_pill_screen.left - sep_gap;
    }
    let mut cycle_rect = RectF::default();
    if has_multi && right_cursor - chosen.left > cycle_w + 42.0 * scale {
        cycle_rect = RectF::new(
            right_cursor - cycle_w,
            inner_top + 1.0 * scale,
            right_cursor,
            inner_bottom - 1.0 * scale,
        );
        right_cursor = cycle_rect.left - 4.0 * scale;
    }

    let to_local = |r: RectF| {
        RectF::new(
            r.left - bounds.left as f32,
            r.top - bounds.top as f32,
            r.right - bounds.left as f32,
            r.bottom - bounds.top as f32,
        )
    };
    let local = to_local(chosen);
    let cur_pt = t3k_graphics::PointF::new(cursor_screen.0 as f32, cursor_screen.1 as f32);
    let chip_hovered = chosen.contains_point(cur_pt);

    if let Ok(sh) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(0.06, 0.09, 0.16, if palette.is_dark { 0.28 } else { 0.10 })),
            None,
        )
    } {
        let sh_rc = RectF::new(local.left, local.top + 1.5 * scale, local.right, local.bottom + 2.8 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), 7.0 * scale), &sh);
        }
    }
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
        && let Ok(bd) = unsafe {
            rt.CreateSolidColorBrush(
                &color_to_d2d(if chip_hovered {
                    palette.accent_border
                } else {
                    palette.panel_border
                }),
                None,
            )
        }
    {
        let rr = rounded_rect(rect_f_to_d2d(local), 7.0 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, 1.0 * scale, None);
        }
    }

    let icon_rc = RectF::new(
        local.left + 6.5 * scale,
        local.top + 5.0 * scale,
        local.left + 21.5 * scale,
        local.bottom - 5.0 * scale,
    );
    render_vector_icon_d2d(gfx, rt, VectorIconId::PropQrCode, icon_rc, palette.accent_text, None);

    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: true,
        ..Default::default()
    };
    let text_l = local.left + 25.0 * scale;
    let text_r = (right_cursor - bounds.left as f32 - 2.0 * scale).max(text_l + 8.0);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &display_msg,
        RectF::new(text_l, local.top, text_r, local.bottom),
        palette.primary_text,
        font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &text_opts,
    );

    let draw_sub_pill = |screen_rc: RectF, label: &str, accent_style: bool| {
        if !screen_rc.is_valid() {
            return;
        }
        let lrc = to_local(screen_rc);
        let hovered = screen_rc.contains_point(cur_pt);
        let bg_col = if hovered {
            palette.accent_hover_bg
        } else if accent_style {
            palette.accent_soft_bg
        } else {
            palette.chip_bg
        };
        if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(lrc), 5.0 * scale), &bg);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            label,
            lrc,
            if accent_style || hovered {
                palette.accent_text
            } else {
                palette.secondary_text
            },
            badge_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &text_opts,
        );
    };

    if cycle_rect.is_valid() {
        draw_sub_pill(cycle_rect, &cycle_lbl, false);
    }
    if copy_pill_screen.is_valid() {
        draw_sub_pill(copy_pill_screen, &copy_lbl, true);
    }
    if open_rect.is_valid() {
        draw_sub_pill(open_rect, &open_lbl, true);
    }

    QrChipLayout {
        chip_rect: chosen,
        copy_rect,
        open_rect,
        cycle_rect,
    }
}

/// 7. 预选态全屏极克制双层十字参考线（1:1 对齐 `CaptureRendererHud.cpp::drawCrosshair`）。
pub fn draw_crosshair_d2d(
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    host_mon: MonitorWorkArea,
    cursor_screen: (i32, i32),
) {
    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let cx = (cursor_screen.0 - bounds.left) as f32 + 0.5;
    let cy = (cursor_screen.1 - bounds.top) as f32 + 0.5;
    let l = host_mon.bounds.left - bounds.left as f32;
    let t = host_mon.bounds.top - bounds.top as f32;
    let r = host_mon.bounds.right - bounds.left as f32;
    let b = host_mon.bounds.bottom - bounds.top as f32;

    if let Ok(dark_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.02, 0.04, 0.08, 0.28)), None)
    } && let Ok(light_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.52)), None)
    } {
        unsafe {
            rt.DrawLine(Vector2 { x: l, y: cy }, Vector2 { x: r, y: cy }, &dark_br, 2.0 * scale, None);
            rt.DrawLine(Vector2 { x: cx, y: t }, Vector2 { x: cx, y: b }, &dark_br, 2.0 * scale, None);
            rt.DrawLine(Vector2 { x: l, y: cy }, Vector2 { x: r, y: cy }, &light_br, 1.0 * scale, None);
            rt.DrawLine(Vector2 { x: cx, y: t }, Vector2 { x: cx, y: b }, &light_br, 1.0 * scale, None);
        }
    }
}

/// 8. 录屏取景顶部三段模式选择舱（1:1 复刻 `CaptureRendererAvoidance.cpp:279-428`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_record_mode_dock_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    host_mon: MonitorWorkArea,
    cursor_screen: (i32, i32),
    record_scope_idx: usize,
    multi_monitor: bool,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> RecordModeDockLayout {
    let i18n = OverlayI18n::global();
    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let lbl_region = i18n.tr("框选区域", "Region");
    let lbl_window = i18n.tr("选窗口", "Window");
    let lbl_full = i18n.tr("全屏", "Fullscreen");

    let font_px = 13.0 * scale;
    let pad_x = 12.0 * scale;
    let icon_span = 14.0 * scale;
    let icon_gap = 6.0 * scale;
    let chev_span = 12.0 * scale;
    let seg_w = |lbl: &str, has_chev: bool| -> f32 {
        let tw = measure_hud_text_width(gfx, lbl, font_px, TextWeight::Medium, None);
        pad_x * 2.0 + icon_span + icon_gap + tw + if has_chev { chev_span } else { 0.0 }
    };
    let w_reg = seg_w(&lbl_region, false);
    let w_win = seg_w(&lbl_window, true);
    let w_full = seg_w(&lbl_full, multi_monitor);

    let inner_pad = 4.0 * scale;
    let seg_gap = 4.0 * scale;
    let dock_w = inner_pad * 2.0 + w_reg + w_win + w_full + seg_gap * 2.0;
    let dock_h = 40.0 * scale;
    let host = host_mon.bounds;
    let dock_x = host.left + (host.width() - dock_w) * 0.5;
    let dock_y = host.top + 18.0 * scale;
    let dock_screen = RectF::from_xywh(dock_x, dock_y, dock_w, dock_h);

    let seg_top = dock_y + inner_pad;
    let seg_bot = dock_y + dock_h - inner_pad;
    let x0 = dock_x + inner_pad;
    let x1 = x0 + w_reg + seg_gap;
    let x2 = x1 + w_win + seg_gap;
    let btn_region = RectF::new(x0, seg_top, x0 + w_reg, seg_bot);
    let btn_window = RectF::new(x1, seg_top, x1 + w_win, seg_bot);
    let btn_full = RectF::new(x2, seg_top, x2 + w_full, seg_bot);

    let to_local = |r: RectF| {
        RectF::new(
            r.left - bounds.left as f32,
            r.top - bounds.top as f32,
            r.right - bounds.left as f32,
            r.bottom - bounds.top as f32,
        )
    };
    let dock_local = to_local(dock_screen);
    let panel_style =
        GlassPanelStyle::from_capabilities(palette.is_dark, scale, floating_style, material, caps);
    draw_glass_panel(
        rt,
        dock_local,
        12.0 * scale,
        &panel_style,
        palette,
        backdrop,
        caps.transparency_enabled,
    );

    let cur_pt = t3k_graphics::PointF::new(cursor_screen.0 as f32, cursor_screen.1 as f32);
    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        ..Default::default()
    };

    let draw_seg = |idx: usize, r_screen: RectF, lbl: &str, active: bool, has_chev: bool| {
        let r = to_local(r_screen);
        let hovered = r_screen.contains_point(cur_pt);
        if active {
            if let Ok(bg) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::RECORD_CORAL_SOFT_BG), None)
            } && let Ok(bd) = unsafe {
                rt.CreateSolidColorBrush(
                    &color_to_d2d(CaptureHudPalette::RECORD_CORAL_PRIMARY.with_alpha(0.45)),
                    None,
                )
            } {
                let rr = rounded_rect(rect_f_to_d2d(r), 8.0 * scale);
                unsafe {
                    rt.FillRoundedRectangle(&rr, &bg);
                    rt.DrawRoundedRectangle(&rr, &bd, 1.0 * scale, None);
                }
            }
        } else if hovered
            && let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
        {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(r), 8.0 * scale), &bg);
            }
        }

        let fg = if active {
            CaptureHudPalette::RECORD_CORAL_PRIMARY
        } else {
            palette.primary_text
        };
        let cy = (r.top + r.bottom) * 0.5;
        let ix = r.left + pad_x;
        let isz = 12.0 * scale;
        let itop = cy - isz * 0.5;
        if let Ok(ic) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fg), None) } {
            let sw = 1.4 * scale;
            unsafe {
                if idx == 0 {
                    // 框选区域虚线方框图标
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f(ix, itop, ix + isz, itop + isz), 2.0 * scale),
                        &ic,
                        sw,
                        None,
                    );
                } else if idx == 1 {
                    // 选窗口带标题栏图标
                    let wr = rect_f(ix, itop + 0.5 * scale, ix + isz, itop + isz - 0.5 * scale);
                    rt.DrawRoundedRectangle(&rounded_rect(wr, 2.2 * scale), &ic, sw, None);
                    let bar_y = wr.top + 3.8 * scale;
                    rt.DrawLine(Vector2 { x: wr.left, y: bar_y }, Vector2 { x: wr.right, y: bar_y }, &ic, 1.2 * scale, None);
                } else {
                    // 全屏显示器+底座图标
                    let mr = rect_f(ix, itop + 0.5 * scale, ix + isz, itop + isz - 3.0 * scale);
                    rt.DrawRoundedRectangle(&rounded_rect(mr, 1.8 * scale), &ic, sw, None);
                    let mx = (mr.left + mr.right) * 0.5;
                    rt.DrawLine(Vector2 { x: mx, y: mr.bottom }, Vector2 { x: mx, y: itop + isz }, &ic, sw, None);
                    rt.DrawLine(Vector2 { x: mx - 3.5 * scale, y: itop + isz }, Vector2 { x: mx + 3.5 * scale, y: itop + isz }, &ic, sw, None);
                }
            }
        }

        let text_l = ix + icon_span + icon_gap - 2.0 * scale;
        let text_r = (r.right - pad_x - if has_chev { chev_span } else { 0.0 } + 2.0 * scale)
            .max(text_l + 8.0);
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            lbl,
            RectF::new(text_l, r.top, text_r, r.bottom),
            fg,
            font_px,
            if active { TextWeight::SemiBold } else { TextWeight::Medium },
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );

        if has_chev && let Ok(cb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fg), None) } {
            let cx = r.right - pad_x - 2.5 * scale;
            let cw = 3.2 * scale;
            let ch = 2.0 * scale;
            unsafe {
                rt.DrawLine(Vector2 { x: cx - cw, y: cy - ch * 0.5 }, Vector2 { x: cx, y: cy + ch }, &cb, 1.4 * scale, None);
                rt.DrawLine(Vector2 { x: cx, y: cy + ch }, Vector2 { x: cx + cw, y: cy - ch * 0.5 }, &cb, 1.4 * scale, None);
            }
        }
    };

    draw_seg(0, btn_region, &lbl_region, record_scope_idx == 0, false);
    draw_seg(1, btn_window, &lbl_window, record_scope_idx == 1, true);
    draw_seg(2, btn_full, &lbl_full, record_scope_idx == 2, multi_monitor);

    RecordModeDockLayout {
        dock_rect: dock_screen,
        btn_region_rect: btn_region,
        btn_window_rect: btn_window,
        btn_fullscreen_rect: btn_full,
    }
}

#[inline]
fn markup_color_to_colorf(c: MarkupColor, alpha: f32) -> ColorF {
    ColorF::rgb_u8(c.r, c.g, c.b, alpha)
}

/// 统一渲染截图/录屏全部瞬态辅助 HUD（收口于 `hud_transient.rs`，保持 `live_window/mod.rs` 精简可读）。
pub struct CaptureTransientHudInput<'a> {
    pub bounds: RectI,
    pub sel: Option<RectI>,
    pub snap_rect: Option<RectI>,
    pub frozen: Option<&'a ImageBuf>,
    pub cursor_pos: (i32, i32),
    pub is_rec: bool,
    pub modeless: bool,
    pub dragging_sel: bool,
    pub resizing_sel: bool,
    pub active_tool: Option<MarkupTool>,
    pub prefs: &'a MarkupPreferences,
    pub ctrl_held: bool,
    pub toast_text: &'a str,
    pub toast_until_ms: u64,
    pub hierarchy_badge_text: &'a str,
    pub hierarchy_badge_until_ms: u64,
    pub qr_results: &'a [String],
    pub qr_active_idx: usize,
    pub record_scope_idx: usize,
    pub multi_monitor: bool,
    pub cursor_mon: MonitorWorkArea,
    pub sel_mon: MonitorWorkArea,
    pub size_hud_rect: RectF,
    pub primary_toolbar_rect: RectF,
    pub secondary_toolbar_rect: RectF,
    pub side_bar_rect: RectF,
    pub active_popup_rect: RectF,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureTransientHudOutput {
    pub qr_chip: QrChipLayout,
    pub record_dock: RecordModeDockLayout,
}

/// 绘制全部瞬态与辅助 HUD（十字参考线 / 智能对齐虚线 / 录屏三段模式舱 / 橡皮擦笔刷圈 / 动态放大镜 / 层级胶囊 / QR 胶囊 / 选定态浮动 Toast）。
#[allow(clippy::too_many_arguments)]
pub fn draw_capture_transient_huds_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureTransientHudInput<'_>,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> CaptureTransientHudOutput {
    let mut out = CaptureTransientHudOutput::default();

    // 1. 预选态极克制十字参考线
    if !input.modeless && input.sel.is_none() && !input.dragging_sel {
        draw_crosshair_d2d(rt, input.bounds, input.cursor_mon, input.cursor_pos);
    }

    // 2. 智能居中对齐参考虚线（拖拽/调整选区时）
    if let Some(s) = input.sel
        && (input.dragging_sel || input.resizing_sel)
    {
        draw_smart_alignment_guides_d2d(rt, input.bounds, s, input.sel_mon);
    }

    // 3. 录屏取景顶部三段模式切换舱
    if input.is_rec && !input.dragging_sel {
        out.record_dock = draw_record_mode_dock_d2d(
            gfx,
            rt,
            input.bounds,
            input.sel_mon,
            input.cursor_pos,
            input.record_scope_idx,
            input.multi_monitor,
            palette,
            floating_style,
            material,
            backdrop,
            caps,
        );
    }

    // 4. 标注实时光学光标（橡皮擦 / 自由涂抹笔刷双环 + 动态放大镜瞄准器）
    let blocked = [
        input.size_hud_rect,
        input.primary_toolbar_rect,
        input.secondary_toolbar_rect,
        input.side_bar_rect,
        input.active_popup_rect,
    ];
    if let Some(s) = input.sel
        && !input.dragging_sel
        && let Some(tool) = input.active_tool
    {
        draw_eraser_and_brush_cursor_d2d(
            rt,
            input.bounds,
            s,
            input.cursor_pos,
            Some(tool),
            input.prefs,
            input.sel_mon.dpi_scale,
            &blocked,
        );
        if tool == MarkupTool::Magnifier {
            draw_dynamic_magnifier_reticle_d2d(
                gfx,
                rt,
                input.bounds,
                s,
                input.frozen,
                input.cursor_pos,
                input.prefs,
                input.sel_mon.dpi_scale,
                &blocked,
            );
        }
    }

    // 5. 预选态窗口层级切换胶囊
    if input.sel.is_none()
        && !input.dragging_sel
        && let Some(sr) = input.snap_rect
    {
        let _ = draw_hierarchy_badge_d2d(
            gfx,
            rt,
            input.bounds,
            sr,
            input.cursor_mon,
            input.cursor_pos,
            input.size_hud_rect,
            input.hierarchy_badge_text,
            input.hierarchy_badge_until_ms,
            palette,
        );
    }

    // 6. 选区边缘 QR 快捷悬浮胶囊
    if let Some(s) = input.sel
        && !input.dragging_sel
        && !input.is_rec
        && !input.qr_results.is_empty()
    {
        out.qr_chip = draw_qr_chip_d2d(
            gfx,
            rt,
            input.bounds,
            s,
            input.sel_mon,
            input.cursor_pos,
            input.qr_results,
            input.qr_active_idx,
            &blocked,
            palette,
        );
    }

    // 7. 选定态居中微晶浮动 Toast（滚轮调粗细/字号/圆角、操作反馈、按住 Ctrl 拼图引导）
    if input.sel.is_some() {
        let ctrl_collage_hint = input.ctrl_held
            && !input.is_rec
            && !input.modeless
            && !input.dragging_sel
            && input.active_tool.is_none()
            && !input.active_popup_rect.is_valid();
        let avoid = [
            input.size_hud_rect,
            input.primary_toolbar_rect,
            input.secondary_toolbar_rect,
            input.active_popup_rect,
            out.record_dock.dock_rect,
        ];
        let _ = draw_floating_toast_d2d(
            gfx,
            rt,
            input.bounds,
            input.sel_mon,
            true,
            ctrl_collage_hint,
            input.toast_text,
            input.toast_until_ms,
            &avoid,
            palette,
            floating_style,
            material,
            backdrop,
            caps,
        );
    }

    out
}

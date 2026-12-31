//! 60FPS 电影片头级录屏倒计时窗 (`Tools3000_RecordingCountdown` — `recording_indicator/countdown.rs`)。
//!
//! 1:1 复刻原正式版 `RecordingIndicator.cpp::renderCountdownLayered`：
//! - 严格保持 `WDA_NONE` (`exclude_from_capture = false`)，杜绝 Win11 DWM 下 `ULW_ALPHA` 隐身；
//! - 窗口尺寸严格对齐 `CountdownVisualMetrics::{kWindowWidthCompact=220, kWindowWidthWithTip=360, kWindowHeight=204}`
//!   乘以全栈 `native_win::compute_effective_ui_scale`（与 `test_capture_recording_e2e.ps1` 误差 <= 4px）；
//! - 居中于录制选区（或当前光标所在显示器中央）；
//! - 60FPS（16ms）驱动切拍方徽章微脉冲 (`cardScale`)、单圈微光涟漪 (`520ms`, `maxExpand=18`, `peakAlpha=0.34`)、
//!   三段焦段数字 (`58` DIP `Segoe UI Variable Display` + `tnum` 等宽数字) 与底部演播室呼吸微提示胶囊。

use std::ffi::c_void;
use std::mem::size_of;

use t3k_graphics::{ColorF, RectF, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_GRADIENT_STOP, D2D1_COLOR_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_TEXT_RANGE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics, IDC_ARROW, SM_CXSCREEN,
    SM_CYSCREEN, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_NCHITTEST,
};
use windows::core::PCWSTR;
use windows_numerics::{Matrix3x2, Vector2};

use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, load_sandbox_config,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

use super::metrics::{
    CountdownVisualMetrics, compute_countdown_window_rect, evaluate_countdown_motion,
};
use super::{CLASS_RECORDING_COUNTDOWN, RecordingIndicator};

#[inline]
fn scale_matrix(sx: f32, sy: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: sx,
        m12: 0.0,
        m21: 0.0,
        m22: sy,
        m31: 0.0,
        m32: 0.0,
    }
}

#[inline]
fn scale_around_matrix(sx: f32, sy: f32, cx: f32, cy: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: sx,
        m12: 0.0,
        m21: 0.0,
        m22: sy,
        m31: cx * (1.0 - sx),
        m32: cy * (1.0 - sy),
    }
}

#[inline]
fn translation_matrix(tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        m31: tx,
        m32: ty,
    }
}

#[inline]
fn mul_matrix(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31,
        m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

/// 基于当前录屏会话快照解析倒计时胶囊底部微提示文案（同源读取会话态，绝不读磁盘旧配置）。
pub fn resolve_countdown_effect_tip_for_session(
    studio_mode: bool,
    zoom_mode: i32,
    show_click_effects: bool,
    i18n: &OverlayI18n,
) -> String {
    if studio_mode {
        if zoom_mode == 2 {
            return i18n.tr(
                "点击鼠标 3D 立体缩放 · 录后可调",
                "Click for 3D zoom · Editable",
            );
        }
        if zoom_mode == 1 {
            return i18n.tr(
                "点击鼠标自动平滑缩放 · 录后可调",
                "Click to auto-zoom · Editable",
            );
        }
        return i18n.tr(
            "鼠标平滑轨迹 · 录后可加缩放",
            "Smooth cursor · Zoom editable",
        );
    }

    if show_click_effects {
        i18n.tr("鼠标点击动效已开启", "Click effects active")
    } else {
        String::new()
    }
}

/// 从沙箱配置解析演播室 / 点击动效微提示文案（兼容默认探针，缺省 `studioMode = true`）。
#[allow(dead_code)]
pub fn resolve_countdown_effect_tip(i18n: &OverlayI18n) -> String {
    let cfg = load_sandbox_config();
    let rec = cfg.get("recording");
    let studio_mode = rec
        .and_then(|r| r.get("studioMode"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let auto_zoom = rec
        .and_then(|r| r.get("studioAutoZoom"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let zoom_mode = if auto_zoom {
        rec.and_then(|r| r.get("studioZoomMode"))
            .and_then(|v| v.as_i64())
            .unwrap_or(1) as i32
    } else {
        0
    };
    let click_ripple = rec
        .and_then(|r| r.get("showClickEffects"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    resolve_countdown_effect_tip_for_session(studio_mode, zoom_mode, click_ripple, i18n)
}

fn query_monitor_rect_for_target(target: Option<RectI>) -> (RectI, (i32, i32)) {
    let has_target = target.is_some_and(|tgt| tgt.width() > 0 && tgt.height() > 0);
    let mut cursor = POINT::default();
    let anchor = if let Some(tgt) = target
        && tgt.width() > 0
        && tgt.height() > 0
    {
        (tgt.left + tgt.width() / 2, tgt.top + tgt.height() / 2)
    } else if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
        (cursor.x, cursor.y)
    } else {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
        (sw / 2, sh / 2)
    };
    let mon = unsafe {
        MonitorFromPoint(
            POINT {
                x: anchor.0,
                y: anchor.1,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mon_rect = if !mon.is_invalid() && unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        let rc = if has_target { mi.rcMonitor } else { mi.rcWork };
        RectI::new(rc.left, rc.top, rc.right, rc.bottom)
    } else {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
        RectI::new(0, 0, sw, sh)
    };
    (mon_rect, anchor)
}

fn resolve_countdown_digit_font(gfx: &SharedGraphics) -> &'static str {
    let Ok(Some(col)) = (unsafe {
        let mut col = None;
        gfx.dwrite_factory
            .GetSystemFontCollection(&mut col, false)
            .map(|()| col)
    }) else {
        return "Segoe UI";
    };
    for candidate in ["Segoe UI Variable Display", "Segoe UI"] {
        let wide: Vec<u16> = candidate.encode_utf16().chain(std::iter::once(0)).collect();
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        if unsafe {
            col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
                .is_ok()
        } && exists.as_bool()
        {
            return candidate;
        }
    }
    "Segoe UI"
}

fn measure_text_width(gfx: &SharedGraphics, text: &str, size_dip: f32, weight: TextWeight, family: &str, locale: &str, rtl: bool) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let Ok(fmt) = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            size_dip,
            weight,
            TextAlign::Leading,
            TextParaAlign::Center,
            rtl,
            false,
            false,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                locale,
                size_dip,
                weight,
                TextAlign::Leading,
                TextParaAlign::Center,
                rtl,
                false,
                false,
            )
        })
    else {
        return text.chars().count() as f32 * (size_dip * 0.6);
    };
    gfx.measure_text_width(text, &fmt)
        .unwrap_or_else(|| text.chars().count() as f32 * (size_dip * 0.6))
}

/// 渲染并呈现 60FPS `Tools3000_RecordingCountdown` 倒计时窗。
pub(super) fn render_countdown_window_locked(guard: &mut RecordingIndicator, now_ms: u64) {
    let count = guard.floating_bar.countdown_remaining_sec;
    if count == 0 {
        crate::native_win::hide_native_window("recording_countdown", guard.countdown_hwnd_raw);
        return;
    }

    if guard.countdown_start_ms == 0 {
        guard.countdown_start_ms = now_ms;
    }
    if count != guard.countdown_last_digit {
        guard.countdown_last_digit = count;
        guard.countdown_digit_ms = now_ms;
    }
    if count > guard.countdown_initial_total {
        guard.countdown_initial_total = count;
    }

    let i18n = OverlayI18n::global();
    let is_gif = guard.session_format.eq_ignore_ascii_case("gif");
    let effect_tip = resolve_countdown_effect_tip_for_session(
        guard.session_studio_mode && !is_gif,
        guard.session_zoom_mode,
        guard.session_show_click_effects,
        i18n,
    );
    let has_effect_tip = !effect_tip.is_empty();

    let target_opt = if guard.border.target_rect.width() > 0 && guard.border.target_rect.height() > 0
    {
        Some(guard.border.target_rect)
    } else {
        None
    };
    let (mon_rect, anchor_pt) = query_monitor_rect_for_target(target_opt);
    let ui_scale = compute_effective_ui_scale_for_point(anchor_pt).max(1.0);
    let c_rect = compute_countdown_window_rect(target_opt, mon_rect, has_effect_tip, ui_scale);

    let Ok(c_hwnd) = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut guard.countdown_hwnd_raw,
        CLASS_RECORDING_COUNTDOWN,
        "Tools3000 Recording Countdown",
        Some(countdown_wnd_proc),
        IDC_ARROW,
        c_rect,
        true,
        true,
        false,
        0,
    ) else {
        return;
    };

    let sub_sec_ms = now_ms.saturating_sub(guard.countdown_digit_ms) as f32;
    let total_elapsed_ms = now_ms.saturating_sub(guard.countdown_start_ms) as f32;
    let initial_total = guard.countdown_initial_total.max(1);

    let _ = crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        "recording_countdown",
        c_hwnd,
        c_rect,
        CountdownVisualMetrics::CARD_CORNER_RADIUS as i32,
        255,
        true,
        Some(true),
        None,
        |gfx, rt, palette, _style, _bg_ctx| {
            draw_countdown_scene_d2d(
                gfx,
                rt,
                c_rect.width() as f32 / ui_scale,
                ui_scale,
                count,
                initial_total,
                sub_sec_ms,
                total_elapsed_ms,
                &effect_tip,
                palette.is_high_contrast,
                palette.panel_bg,
                palette.primary_text,
                palette.panel_outer_border,
                i18n,
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub fn draw_countdown_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    logical_w: f32,
    ui_scale: f32,
    count: u32,
    initial_total: u32,
    sub_sec_ms: f32,
    total_elapsed_ms: f32,
    effect_tip: &str,
    is_high_contrast: bool,
    hc_bg: ColorF,
    hc_fg: ColorF,
    hc_border: ColorF,
    i18n: &OverlayI18n,
) {
    let motion = evaluate_countdown_motion(sub_sec_ms, total_elapsed_ms);
    // 严格保留 DComp StaticSurface::BeginDraw 预设的图集偏移矩阵 origin_xf，严禁裸覆盖抹零！
    let mut origin_xf = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut origin_xf);
    }
    let base_xf = mul_matrix(scale_matrix(ui_scale, ui_scale), origin_xf);
    unsafe {
        rt.SetTransform(&base_xf);
        let clear = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        rt.Clear(Some(&clear));
    }

    let cx = logical_w * 0.5;
    let cy = CountdownVisualMetrics::CARD_CENTER_Y;
    let half_card = CountdownVisualMetrics::CARD_SIZE * 0.5;
    let card_r = CountdownVisualMetrics::CARD_CORNER_RADIUS;
    let card_left = cx - half_card;
    let card_top = cy - half_card;
    let card_right = cx + half_card;
    let card_bottom = cy + half_card;
    let card_rect = rect_f(card_left, card_top, card_right, card_bottom);
    let card_rr = rounded_rect(card_rect, card_r);
    let is_final_beat = count == 1;

    let card_xf = mul_matrix(scale_around_matrix(motion.card_scale, motion.card_scale, cx, cy), base_xf);

    unsafe {
        // 1. 极克制自然贴地 3 层柔和投影
        if !is_high_contrast {
            rt.SetTransform(&card_xf);
            const SHADOW_LAYERS: [(f32, f32, f32); 3] = [
                (9.0, 12.0, 0.055),
                (4.5, 6.5, 0.115),
                (1.0, 2.0, 0.220),
            ];
            for (expand, y_off, alpha) in SHADOW_LAYERS {
                if let Ok(sh_br) =
                    rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.01, 0.02, 0.04, alpha)), None)
                {
                    let r = card_r + expand * 0.75;
                    let s_rc = rect_f(
                        card_left - expand,
                        card_top - expand * 0.35 + y_off,
                        card_right + expand,
                        card_bottom + expand + y_off,
                    );
                    rt.FillRoundedRectangle(&rounded_rect(s_rc, r), &sh_br);
                }
            }
            rt.SetTransform(&base_xf);
        }

        // 2. 切拍单圈极克制同形微光涟漪（前 520ms 轻柔舒展消散）
        if motion.pulse_alpha > 0.004 {
            let exp = motion.pulse_expand;
            let r = card_r + exp;
            let pulse_col = if is_high_contrast {
                hc_border.with_alpha(motion.pulse_alpha.max(0.45))
            } else if is_final_beat {
                ColorF::rgba(1.00, 0.86, 0.86, motion.pulse_alpha)
            } else {
                ColorF::rgba(1.00, 1.00, 1.00, motion.pulse_alpha)
            };
            if let Ok(pulse_br) = rt.CreateSolidColorBrush(&color_to_d2d(pulse_col), None) {
                let p_rc = rect_f(
                    card_left - exp,
                    card_top - exp,
                    card_right + exp,
                    card_bottom + exp,
                );
                rt.DrawRoundedRectangle(&rounded_rect(p_rc, r), &pulse_br, motion.pulse_stroke, None);
            }
        }

        // 3. 居中曜石 Squircle 方徽章主体
        rt.SetTransform(&card_xf);
        if is_high_contrast {
            if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(hc_bg), None) {
                rt.FillRoundedRectangle(&card_rr, &bg_br);
            }
            if let Ok(bd_br) = rt.CreateSolidColorBrush(&color_to_d2d(hc_border), None) {
                rt.DrawRoundedRectangle(&card_rr, &bd_br, 2.0, None);
            }
        } else {
            // 3.1 深邃曜石垂直微渐变底面
            let body_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.00,
                    color: color_to_d2d(ColorF::rgba(0.090, 0.110, 0.157, 0.925)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.50,
                    color: color_to_d2d(ColorF::rgba(0.067, 0.082, 0.118, 0.935)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.00,
                    color: color_to_d2d(ColorF::rgba(0.043, 0.055, 0.082, 0.945)),
                },
            ];
            let body_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: cx, y: card_top },
                endPoint: Vector2 { x: cx, y: card_bottom },
            };
            if let Ok(sc) = rt.CreateGradientStopCollection(&body_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&body_props, None, &sc)
            {
                rt.FillRoundedRectangle(&card_rr, &grad);
            }

            // 3.2 顶部哑光微晶柔光面
            let sheen_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.00,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.055)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.00,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.0)),
                },
            ];
            let sheen_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: cx, y: card_top },
                endPoint: Vector2 {
                    x: cx,
                    y: card_top + CountdownVisualMetrics::CARD_SIZE * 0.44,
                },
            };
            if let Ok(sc) = rt.CreateGradientStopCollection(&sheen_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&sheen_props, None, &sc)
            {
                rt.FillRoundedRectangle(&card_rr, &grad);
            }

            // 3.3 极细暗色外嵌边
            if let Ok(anchor_br) =
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.34)), None)
            {
                rt.DrawRoundedRectangle(&card_rr, &anchor_br, 0.8, None);
            }

            // 3.4 内沿 1px 顶部微亮玻璃折射高光边
            let rim_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.00,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.28)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.22,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.10)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.60,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.05)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.00,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.03)),
                },
            ];
            if let Ok(sc) = rt.CreateGradientStopCollection(&rim_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&body_props, None, &sc)
            {
                let rim_rr = rounded_rect(
                    rect_f(
                        card_left + 0.55,
                        card_top + 0.55,
                        card_right - 0.55,
                        card_bottom - 0.55,
                    ),
                    card_r - 0.55,
                );
                rt.DrawRoundedRectangle(&rim_rr, &grad, 1.0, None);
            }

            // 3.5 顶边中段一线光学折射丝光
            let hl_left = card_left + card_r * 0.85;
            let hl_right = card_right - card_r * 0.85;
            let hl_y = card_top + 0.9;
            let hl_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.00,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.50,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.30)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.00,
                    color: color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.0)),
                },
            ];
            let hl_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: hl_left, y: hl_y },
                endPoint: Vector2 { x: hl_right, y: hl_y },
            };
            if let Ok(sc) = rt.CreateGradientStopCollection(&hl_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&hl_props, None, &sc)
            {
                rt.DrawLine(
                    Vector2 { x: hl_left, y: hl_y },
                    Vector2 { x: hl_right, y: hl_y },
                    &grad,
                    1.0,
                    None,
                );
            }
        }

        // 4. 中心超大等宽无衬线数字 (Segoe UI Variable Display + tnum + 三段焦段曲线)
        let digit_font = resolve_countdown_digit_font(gfx);
        if let Ok(fmt) = gfx.create_text_format_styled_raw(
            digit_font,
            "en-US",
            CountdownVisualMetrics::DIGIT_FONT_SIZE,
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            false,
        ) {
            let num_str = count.to_string();
            let wide: Vec<u16> = num_str.encode_utf16().collect();
            let num_box_w = 104.0_f32;
            let num_box_h = 76.0_f32;
            let num_cx = cx;
            let num_cy = cy - 7.0;
            let origin = Vector2 {
                x: cx - num_box_w * 0.5,
                y: num_cy - num_box_h * 0.5,
            };
            if let Ok(layout) = gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, num_box_w, num_box_h) {
                if let Ok(typo) = gfx.dwrite_factory.CreateTypography() {
                    let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                        nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                        parameter: 1,
                    });
                    let _ = layout.SetTypography(
                        &typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: wide.len() as u32,
                        },
                    );
                }

                let digit_xf = mul_matrix(
                    mul_matrix(
                        scale_around_matrix(motion.digit_scale, motion.digit_scale, num_cx, num_cy),
                        translation_matrix(0.0, motion.digit_offset_y),
                    ),
                    card_xf,
                );
                rt.SetTransform(&digit_xf);

                if !is_high_contrast
                    && let Ok(sh_br) = rt.CreateSolidColorBrush(
                        &color_to_d2d(ColorF::rgba(0.0, 0.01, 0.03, 0.34 * motion.digit_alpha)),
                        None,
                    )
                {
                    rt.DrawTextLayout(
                        Vector2 {
                            x: origin.x,
                            y: origin.y + 1.8,
                        },
                        &layout,
                        &sh_br,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }

                let fill_col = if is_high_contrast {
                    hc_fg.with_alpha(motion.digit_alpha.max(0.85))
                } else {
                    ColorF::rgba(0.985, 0.990, 1.000, motion.digit_alpha)
                };
                if let Ok(fill_br) = rt.CreateSolidColorBrush(&color_to_d2d(fill_col), None) {
                    rt.DrawTextLayout(origin, &layout, &fill_br, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                rt.SetTransform(&card_xf);
            }
        }

        // 4.2 数字下方极简节拍指示珠 (3 -> 2 -> 1)
        let total_beats = initial_total.clamp(1, 5) as i32;
        let active_beats = (count as i32).clamp(1, total_beats);
        let dot_gap = 9.5_f32;
        let start_dot_x = cx - ((total_beats - 1) as f32) * dot_gap * 0.5;
        let dot_y = card_bottom - 17.0;
        for i in 0..total_beats {
            let lit = i < active_beats;
            let is_lead = i == active_beats - 1;
            let pt = Vector2 {
                x: start_dot_x + (i as f32) * dot_gap,
                y: dot_y,
            };
            let (dot_col, dot_r) = if lit {
                if is_lead {
                    (
                        if is_final_beat {
                            ColorF::rgba(0.937, 0.267, 0.267, 0.95)
                        } else if is_high_contrast {
                            hc_fg
                        } else {
                            ColorF::rgba(1.0, 1.0, 1.0, 0.92)
                        },
                        if is_final_beat { 2.4 } else { 2.3 },
                    )
                } else {
                    (
                        if is_high_contrast {
                            hc_fg.with_alpha(0.75)
                        } else {
                            ColorF::rgba(1.0, 1.0, 1.0, 0.56)
                        },
                        2.0,
                    )
                }
            } else {
                (ColorF::rgba(1.0, 1.0, 1.0, 0.16), 1.8)
            };
            if let Ok(dot_br) = rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt,
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    &dot_br,
                );
            }
        }

        // 5. 徽章下方演播室微提示胶囊（呼吸珊瑚红点 + [Space] + 16 语种跳过 + 可选动效提示）
        rt.SetTransform(&base_xf);
        let family = i18n.preferred_font_family();
        let locale = i18n.dwrite_locale();
        let rtl = i18n.is_rtl();
        let key_label = "Space";
        let skip_word = i18n.tr("跳过", "Skip");

        let key_w = measure_text_width(
            gfx,
            key_label,
            CountdownVisualMetrics::HINT_KEY_FONT_SIZE,
            TextWeight::SemiBold,
            family,
            "en-US",
            false,
        )
        .max(32.0)
            + 12.0;
        let key_w = key_w.max(44.0);
        let skip_w = measure_text_width(
            gfx,
            &skip_word,
            CountdownVisualMetrics::HINT_FONT_SIZE,
            TextWeight::Medium,
            family,
            locale,
            rtl,
        );
        let has_effect_tip = !effect_tip.is_empty();
        let tip_w = if has_effect_tip {
            measure_text_width(
                gfx,
                effect_tip,
                CountdownVisualMetrics::HINT_FONT_SIZE,
                TextWeight::Medium,
                family,
                locale,
                rtl,
            )
        } else {
            0.0
        };
        let divider_extra = if has_effect_tip { 15.0 + tip_w } else { 0.0 };

        let pad_left = 10.0_f32;
        let pad_right = 12.0_f32;
        let dot_dia = 6.4_f32;
        let dot_gap = 7.0_f32;
        let key_gap = 6.0_f32;
        let pill_h = CountdownVisualMetrics::HINT_PILL_HEIGHT;
        let pill_r = pill_h * 0.5;
        let raw_pill_w =
            pad_left + dot_dia + dot_gap + key_w + key_gap + skip_w + divider_extra + pad_right;
        let pill_w = raw_pill_w.clamp(118.0, (logical_w - 12.0).max(118.0));
        let pill_left = cx - pill_w * 0.5;
        let pill_right = cx + pill_w * 0.5;
        let pill_top = card_bottom + CountdownVisualMetrics::HINT_TOP_GAP;
        let pill_bottom = pill_top + pill_h;
        let pill_mid_y = (pill_top + pill_bottom) * 0.5;

        if !is_high_contrast
            && let Ok(sh_br) =
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.01, 0.02, 0.04, 0.20)), None)
        {
            rt.FillRoundedRectangle(
                &rounded_rect(
                    rect_f(pill_left - 0.5, pill_top + 2.0, pill_right + 0.5, pill_bottom + 3.5),
                    pill_r + 0.5,
                ),
                &sh_br,
            );
        }

        let cap_rc = rounded_rect(rect_f(pill_left, pill_top, pill_right, pill_bottom), pill_r);
        let cap_bg_col = if is_high_contrast {
            hc_bg
        } else {
            ColorF::rgba(0.067, 0.082, 0.118, 0.86)
        };
        if let Ok(cap_bg) = rt.CreateSolidColorBrush(&color_to_d2d(cap_bg_col), None) {
            rt.FillRoundedRectangle(&cap_rc, &cap_bg);
        }
        let cap_rim_col = if is_high_contrast {
            hc_border
        } else {
            ColorF::rgba(1.0, 1.0, 1.0, 0.13)
        };
        if let Ok(cap_rim) = rt.CreateSolidColorBrush(&color_to_d2d(cap_rim_col), None) {
            rt.DrawRoundedRectangle(
                &rounded_rect(
                    rect_f(
                        pill_left + 0.5,
                        pill_top + 0.5,
                        pill_right - 0.5,
                        pill_bottom - 0.5,
                    ),
                    pill_r - 0.5,
                ),
                &cap_rim,
                0.85,
                None,
            );
        }

        // 珊瑚红微呼吸圆点
        let dot_x = if rtl {
            pill_right - pad_left - dot_dia * 0.5
        } else {
            pill_left + pad_left + dot_dia * 0.5
        };
        let dot_pt = Vector2 { x: dot_x, y: pill_mid_y };
        if let Ok(halo_br) = rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(0.937, 0.267, 0.267, 0.18 * motion.rec_dot_alpha)),
            None,
        ) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: dot_pt,
                    radiusX: 5.0,
                    radiusY: 5.0,
                },
                &halo_br,
            );
        }
        if let Ok(core_br) = rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(0.937, 0.267, 0.267, motion.rec_dot_alpha)),
            None,
        ) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: dot_pt,
                    radiusX: 3.1,
                    radiusY: 3.1,
                },
                &core_br,
            );
        }

        // [Space] 键帽 + 跳过 + 可选动效提示（支持 RTL 镜像）
        let (key_x, skip_x, sep_x, tip_rect) = if rtl {
            let kx = pill_right - pad_left - dot_dia - dot_gap - key_w;
            let sx = kx - k_gap_or_default(key_gap) - skip_w;
            let spx = sx - 7.5;
            let tr = RectF::new(pill_left + 10.0, pill_top, (spx - 7.5).max(pill_left + 12.0), pill_bottom);
            (kx, sx, spx, tr)
        } else {
            let kx = pill_left + pad_left + dot_dia + dot_gap;
            let sx = kx + key_w + key_gap;
            let spx = sx + skip_w + 7.5;
            let tr = RectF::new(spx + 7.5, pill_top, (pill_right - 10.0).max(spx + 12.0), pill_bottom);
            (kx, sx, spx, tr)
        };

        let key_top = pill_top + 4.0;
        let key_bot = pill_bottom - 4.0;
        let key_rc = rounded_rect(rect_f(key_x, key_top, key_x + key_w, key_bot), 4.5);
        if let Ok(k_bg) =
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.10)), None)
        {
            rt.FillRoundedRectangle(&key_rc, &k_bg);
        }
        if let Ok(k_bd) =
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.17)), None)
        {
            rt.DrawRoundedRectangle(&key_rc, &k_bd, 0.75, None);
        }

        let txt_primary = if is_high_contrast {
            hc_fg
        } else {
            ColorF::rgba(1.0, 1.0, 1.0, 0.92)
        };
        let txt_skip = if is_high_contrast {
            hc_fg
        } else {
            ColorF::rgba(0.92, 0.94, 0.98, 0.80)
        };
        let txt_tip = if is_high_contrast {
            hc_fg
        } else {
            ColorF::rgba(0.84, 0.88, 0.95, 0.66)
        };

        if let Ok(k_fmt) = gfx.create_text_format_styled_raw(
            family,
            "en-US",
            CountdownVisualMetrics::HINT_KEY_FONT_SIZE,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            false,
        ) && let Ok(k_br) = rt.CreateSolidColorBrush(&color_to_d2d(txt_primary), None)
        {
            let kw: Vec<u16> = key_label.encode_utf16().collect();
            rt.DrawText(
                &kw,
                &k_fmt,
                &key_rc.rect,
                &k_br,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }

        if let Ok(h_fmt) = gfx.create_text_format_styled_raw(
            family,
            locale,
            CountdownVisualMetrics::HINT_FONT_SIZE,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            rtl,
            false,
            true,
        ) {
            if let Ok(s_br) = rt.CreateSolidColorBrush(&color_to_d2d(txt_skip), None) {
                let sw_u16: Vec<u16> = skip_word.encode_utf16().collect();
                let s_rect = rect_f(skip_x, pill_top, skip_x + skip_w + 4.0, pill_bottom);
                rt.DrawText(
                    &sw_u16,
                    &h_fmt,
                    &s_rect,
                    &s_br,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }

            if has_effect_tip && tip_rect.width() > 6.0 {
                if let Ok(sep_br) =
                    rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.16)), None)
                {
                    rt.DrawLine(
                        Vector2 {
                            x: sep_x,
                            y: pill_top + 7.0,
                        },
                        Vector2 {
                            x: sep_x,
                            y: pill_bottom - 7.0,
                        },
                        &sep_br,
                        0.9,
                        None,
                    );
                }
                if let Ok(t_br) = rt.CreateSolidColorBrush(&color_to_d2d(txt_tip), None) {
                    let tw_u16: Vec<u16> = effect_tip.encode_utf16().collect();
                    let t_rect = rect_f(tip_rect.left, tip_rect.top, tip_rect.right, tip_rect.bottom);
                    rt.DrawText(
                        &tw_u16,
                        &h_fmt,
                        &t_rect,
                        &t_br,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        Default::default(),
                    );
                }
            }
        }
        rt.SetTransform(&origin_xf);
    }
}

#[inline]
const fn k_gap_or_default(v: f32) -> f32 {
    v
}

unsafe extern "system" fn countdown_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(windows::Win32::UI::WindowsAndMessaging::HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let _ = super::cancel_recording_and_hide();
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_SPACE.0 => {
            super::skip_countdown();
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Ok(mut guard) = super::state_lock().try_lock()
                && guard.countdown_hwnd_raw == hwnd.0 as usize
            {
                guard.countdown_hwnd_raw = 0;
                guard.floating_bar.countdown_remaining_sec = 0;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(super) fn destroy_countdown_window_locked(guard: &mut RecordingIndicator) {
    crate::native_win::destroy_native_window("recording_countdown", &mut guard.countdown_hwnd_raw);
    guard.countdown_last_digit = 0;
    guard.countdown_start_ms = 0;
    guard.countdown_digit_ms = 0;
    let _ = size_of::<c_void>();
}

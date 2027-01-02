//! `Tools3000_ScrollCaptureOverlay` — 长截图穿透取景边框窗与状态横幅。
//!
//! 职责：
//! - `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`；
//! - 绘制外部围绕选区的状态边框（自动滚动翠绿 / 手动就绪主题强调色或红色 / 过快警告琥珀金 / 续接脉冲）与柔和外发光，
//!   内部 100% 透明不遮挡底层滚动内容；
//! - 驱动 25ms (`TIMER_SCROLL_POLL_ID`) 抓帧轮询与自动滚动定时器。

use std::ffi::c_void;

use t3k_graphics::{ColorF, FloatingOverlayStyle, RectF, RectI, ThemePalette};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, KillTimer, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SetTimer,
    WM_CLOSE, WM_DESTROY, WM_HELP, WM_KEYDOWN, WM_MENUCHAR, WM_NCHITTEST, WM_SYSCOMMAND, WM_TIMER,
    HTTRANSPARENT,
};

use crate::dcomp_surface::{
    OverlaySurfaceTier, ensure_dcomp_popup_window, present_dcomp_or_layered_d2d_window,
};
use crate::native_win::{
    apply_display_affinity, color_to_d2d, draw_themed_card_d2d, draw_themed_text_d2d, now_epoch_ms,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

use super::{
    CLASS_SCROLL_BANNER, CLASS_SCROLL_OVERLAY, ScrollCaptureOverlay, ScrollRuntimeState,
    stop_scroll_capture_live,
};

pub const TIMER_SCROLL_POLL_ID: usize = 1;
pub const SCROLL_POLL_INTERVAL_MS: u32 = 25;
pub const FRAME_PAD_DIP: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameBorderVisualState {
    AutoScrolling,
    ManualReady,
    PausedOrWarning,
    ResyncFlash,
}

impl FrameBorderVisualState {
    pub fn resolve(ov: &ScrollCaptureOverlay, now_ms: u64) -> Self {
        if now_ms < ov.resync_flash_until_ms {
            Self::ResyncFlash
        } else if now_ms < ov.resync_alert_until_ms
            || ov.runtime_state == ScrollRuntimeState::HoldAtBottom
        {
            Self::PausedOrWarning
        } else if ov.runtime_state == ScrollRuntimeState::AutoScrolling && !ov.paused {
            Self::AutoScrolling
        } else {
            Self::ManualReady
        }
    }

    pub fn border_color(self, palette: &ThemePalette) -> ColorF {
        match self {
            Self::AutoScrolling | Self::ResyncFlash => ColorF::rgba(0.13, 0.80, 0.44, 1.0),
            Self::PausedOrWarning => ColorF::rgba(0.96, 0.62, 0.04, 1.0),
            Self::ManualReady => {
                // 保持经典取景红/主题高辨识度边界（默认鲜明珊瑚红，高对比度跟随主题强调色）
                if palette.is_high_contrast {
                    palette.accent
                } else {
                    ColorF::rgba(0.94, 0.27, 0.27, 1.0)
                }
            }
        }
    }
}

pub fn frame_window_rect(capture_rect: RectI, dpi_scale: f32) -> RectI {
    let pad = (FRAME_PAD_DIP * dpi_scale.max(1.0)).ceil() as i32;
    RectI::new(
        capture_rect.left - pad,
        capture_rect.top - pad,
        capture_rect.right + pad,
        capture_rect.bottom + pad,
    )
}

pub fn draw_scroll_frame_scene_d2d(
    rt: &ID2D1RenderTarget,
    win_w: f32,
    win_h: f32,
    pad: f32,
    visual_state: FrameBorderVisualState,
    dpi_scale: f32,
    palette: &ThemePalette,
) {
    let s = dpi_scale.max(1.0);
    let inner = RectF::new(
        pad,
        pad,
        (win_w - pad).max(pad + 4.0),
        (win_h - pad).max(pad + 4.0),
    );
    let stroke_col = visual_state.border_color(palette);
    let glow_alpha = match visual_state {
        FrameBorderVisualState::ResyncFlash => 0.34,
        FrameBorderVisualState::AutoScrolling => 0.22,
        FrameBorderVisualState::PausedOrWarning => 0.24,
        FrameBorderVisualState::ManualReady => 0.20,
    };

    // 外扩柔和光晕（绝不落入 capture_frame_rect 内部，保证 0 遮挡抓帧内容）
    for layer in 0..3 {
        let expand = (1.5 + layer as f32 * 1.8) * s;
        let alpha = glow_alpha * (1.0 - (layer as f32) * 0.32);
        let glow_col = ColorF::rgba(stroke_col.r, stroke_col.g, stroke_col.b, alpha);
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(glow_col), None) } {
            let rr = rounded_rect(
                rect_f(
                    inner.left - expand,
                    inner.top - expand,
                    inner.right + expand,
                    inner.bottom + expand,
                ),
                (4.0 + expand * 0.4) * s,
            );
            unsafe {
                rt.DrawRoundedRectangle(&rr, &br, 1.5 * s, None);
            }
        }
    }

    // 紧贴选区外沿的清晰 2.5px 主取景框（中线偏外 1.25px，确保内部像素完全纯净）
    let stroke_w = 2.5 * s;
    let half = stroke_w * 0.5;
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(stroke_col), None) } {
        let outer = rect_f(
            inner.left - half,
            inner.top - half,
            inner.right + half,
            inner.bottom + half,
        );
        unsafe {
            rt.DrawRectangle(&outer, &br, stroke_w, None);
        }
    }

    // 四角 L 型精密角标（外侧加粗锚定）
    let arm = (12.0 * s).min(inner.width() * 0.2).min(inner.height() * 0.2);
    if arm >= 4.0 {
        let corner_w = 3.2 * s;
        let c_off = stroke_w;
        let l = inner.left - c_off;
        let t = inner.top - c_off;
        let r = inner.right + c_off;
        let b = inner.bottom + c_off;
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(stroke_col), None) } {
            unsafe {
                let p = |x: f32, y: f32| windows_numerics::Vector2 { x, y };
                rt.DrawLine(p(l, t), p(l + arm, t), &br, corner_w, None);
                rt.DrawLine(p(l, t), p(l, t + arm), &br, corner_w, None);
                rt.DrawLine(p(r, t), p(r - arm, t), &br, corner_w, None);
                rt.DrawLine(p(r, t), p(r, t + arm), &br, corner_w, None);
                rt.DrawLine(p(l, b), p(l + arm, b), &br, corner_w, None);
                rt.DrawLine(p(l, b), p(l, b - arm), &br, corner_w, None);
                rt.DrawLine(p(r, b), p(r - arm, b), &br, corner_w, None);
                rt.DrawLine(p(r, b), p(r, b - arm), &br, corner_w, None);
            }
        }
    }
}

pub fn render_frame_window(ov: &mut ScrollCaptureOverlay) -> Result<(), String> {
    let s = ov.dpi_scale.max(1.0);
    let pad = (FRAME_PAD_DIP * s).ceil();
    let win_rect = frame_window_rect(ov.capture_frame_rect, s);
    let was_created = ov.hwnd_raw == 0;
    let frame_hwnd = ensure_dcomp_popup_window(
        &mut ov.hwnd_raw,
        CLASS_SCROLL_OVERLAY,
        "Tools3000 Scroll Capture",
        Some(scroll_frame_wnd_proc),
        IDC_ARROW,
        win_rect,
        true,
        true,
        true,
        0,
    )?;
    apply_display_affinity(frame_hwnd, true);
    if was_created || !ov.poll_timer_active {
        unsafe {
            let _ = SetTimer(Some(frame_hwnd), TIMER_SCROLL_POLL_ID, SCROLL_POLL_INTERVAL_MS, None);
        }
        ov.poll_timer_active = true;
    }

    let now_ms = now_epoch_ms();
    let vstate = FrameBorderVisualState::resolve(ov, now_ms);
    present_dcomp_or_layered_d2d_window(
        OverlaySurfaceTier::StaticSurface,
        "scroll_capture_overlay",
        frame_hwnd,
        win_rect,
        0,
        255,
        true,
        None,
        |_gfx, rt, palette, _style| {
            let w = win_rect.width().max(1) as f32;
            let h = win_rect.height().max(1) as f32;
            draw_scroll_frame_scene_d2d(rt, w, h, pad, vstate, s, palette);
        },
    )?;

    render_status_banner(ov, now_ms)?;
    super::enforce_scroll_z_order(ov);
    Ok(())
}

pub fn render_status_banner(ov: &mut ScrollCaptureOverlay, now_ms: u64) -> Result<(), String> {
    let show = now_ms < ov.banner_until_ms && !ov.banner_text.is_empty();
    if !show {
        if ov.banner_hwnd_raw != 0 {
            crate::native_win::hide_native_window("scroll_status_banner", ov.banner_hwnd_raw);
        }
        return Ok(());
    }
    let s = ov.dpi_scale.max(1.0);
    let work = super::auto_scroll::query_work_area_for_rect(ov.capture_frame_rect);
    let bw = ((ov.banner_text.chars().count() as f32) * 11.0 * s + 36.0 * s)
        .clamp(180.0 * s, 420.0 * s)
        .round() as i32;
    let bh = (32.0 * s).round() as i32;
    let cx = (ov.capture_frame_rect.left + ov.capture_frame_rect.right) / 2;
    let bx = (cx - bw / 2).clamp(work.left + 8, (work.right - bw - 8).max(work.left + 8));
    let by = (ov.capture_frame_rect.top - bh - (12.0 * s).round() as i32)
        .max(work.top + 8)
        .min((work.bottom - bh - 8).max(work.top + 8));
    let mut rect = RectI::from_xywh(bx, by, bw, bh);
    if ov.control_bar_hwnd_raw != 0 && ov.control_bar_rect.width() > 0 {
        let cb = ov.control_bar_rect;
        let overlaps_cb = rect.left < cb.right + 6
            && rect.right > cb.left - 6
            && rect.top < cb.bottom + 6
            && rect.bottom > cb.top - 6;
        if overlaps_cb {
            let gap = (8.0 * s).round() as i32;
            let above_y = cb.top - bh - gap;
            let alt_y = if above_y >= work.top + 8 {
                above_y
            } else {
                (cb.bottom + gap).min((work.bottom - bh - 8).max(work.top + 8))
            };
            rect = RectI::from_xywh(bx, alt_y, bw, bh);
        }
    }
    let hwnd = ensure_dcomp_popup_window(
        &mut ov.banner_hwnd_raw,
        CLASS_SCROLL_BANNER,
        "Tools3000 Scroll Banner",
        Some(scroll_banner_wnd_proc),
        IDC_ARROW,
        rect,
        true,
        true,
        true,
        0,
    )?;
    apply_display_affinity(hwnd, true);
    let txt = ov.banner_text.clone();
    let tone = ov.banner_tone;
    present_dcomp_or_layered_d2d_window(
        OverlaySurfaceTier::StaticSurface,
        "scroll_status_banner",
        hwnd,
        rect,
        10,
        246,
        true,
        None,
        |gfx, rt, palette, style| {
            draw_status_banner_scene_d2d(gfx, rt, bw as f32, bh as f32, &txt, tone, s, palette, style);
        },
    )?;
    super::enforce_scroll_z_order(ov);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn draw_status_banner_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    w: f32,
    h: f32,
    text: &str,
    tone: u8,
    dpi_scale: f32,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
) {
    let s = dpi_scale.max(1.0);
    draw_themed_card_d2d(rt, w, h, 10.0 * s, palette, style);
    let dot_col = match tone {
        1 => ColorF::rgba(0.96, 0.62, 0.04, 1.0),
        2 => ColorF::rgba(0.13, 0.80, 0.44, 1.0),
        _ => palette.accent,
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) } {
        let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: windows_numerics::Vector2 {
                x: 14.0 * s,
                y: h * 0.5,
            },
            radiusX: 3.5 * s,
            radiusY: 3.5 * s,
        };
        unsafe {
            rt.FillEllipse(&ell, &br);
        }
    }
    draw_themed_text_d2d(
        gfx,
        rt,
        text,
        RectF::new(24.0 * s, 2.0 * s, (w - 10.0 * s).max(28.0), h - 2.0 * s),
        palette.primary_text,
        12.0 * s,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
    );
}

pub fn kill_frame_poll_timer(hwnd_raw: usize) {
    if hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SCROLL_POLL_ID);
        }
    }
}

pub unsafe extern "system" fn scroll_frame_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_TIMER if wparam.0 == TIMER_SCROLL_POLL_ID => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().try_lock()
                && g.visible
            {
                g.tick_poll_and_auto_scroll();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if super::handle_scroll_transient_keydown(wparam.0 as u16) {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            stop_scroll_capture_live();
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SCROLL_POLL_ID);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn scroll_banner_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ui_native/workspace_overlays.rs — Workspaces v2 摆拍捕获卡片与启动进度浮窗
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{
    HwndRenderSurface, SharedGraphics, TextAlign, TextParaAlign, TextWeight, exp_damp_f32, rgba,
};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::ui_native::chrome::{
    FramelessChromeSpec, NativeCursorKind, apply_frameless_chrome, apply_native_cursor,
    begin_native_window_move, create_frameless_popup_window, forget_frameless_chrome,
    handle_frameless_chrome_message, position_frameless_window, window_dpi,
};
use crate::ui_native::theme::{ThemeFonts, ThemePalette, with_alpha};
use crate::ui_native::widgets::{
    RectF, draw_icon_label_button, draw_text, fill_rounded_rect, rtl_rect, stroke_rounded_rect,
};
use crate::ui_native::{
    SlintUiEvent, WorkspaceCaptureViewState, WorkspaceProgressViewState, push_ui_event,
};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;
use t3k_system::RuntimeCapabilitiesHub;
use t3k_window_manager::core::geometry::{RectI, clamp_finite_f32};
use t3k_window_manager::core::i18n::UiKey;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, IsWindow, KillTimer, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SetForegroundWindow, SetTimer, ShowWindow, WM_CLOSE, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_TIMER,
};

const CAPTURE_CARD_CLASS: &str = "Tools3000_WindowKit_CaptureCard";
const PROGRESS_CARD_CLASS: &str = "Tools3000_WindowKit_WorkspaceProgress";
const TIMER_PROGRESS_SMOOTH: usize = 301;
const PROGRESS_ANIM_INTERVAL_MS: u32 = 16;

#[inline]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureHit {
    None,
    DragArea,
    CloseBtn,
    CaptureBtn,
    CancelBtn,
}

#[derive(Default, Clone, Copy)]
struct CaptureLayout {
    close_btn: RectF,
    capture_btn: RectF,
    cancel_btn: RectF,
}

pub struct WorkspaceCaptureNativeWindow {
    hwnd: HWND,
    surface: HwndRenderSurface,
    visible: bool,
    state: Option<WorkspaceCaptureViewState>,
    hover: CaptureHit,
    pressed: CaptureHit,
    mouse_tracked: bool,
    layout: CaptureLayout,
}

impl WorkspaceCaptureNativeWindow {
    pub fn show_or_update(
        slot: &mut Option<Self>,
        state: WorkspaceCaptureViewState,
        _gfx: &SharedGraphics,
    ) -> Result<(), String> {
        let r = state.window_rect;
        let w = r.width().max(340);
        let h = r.height().max(140);
        let rect = RectI::from_xywh(r.left, r.top, w, h);

        if slot.is_none() {
            let hwnd = create_frameless_popup_window(
                CAPTURE_CARD_CLASS,
                "Tools3000_WindowKit_CaptureCard",
                rect,
                false,
                true,
                true,
                false,
                Some(capture_wnd_proc),
            )?;
            let dpi = window_dpi(hwnd);
            *slot = Some(Self {
                hwnd,
                surface: HwndRenderSurface::new(hwnd, w as u32, h as u32, dpi),
                visible: false,
                state: None,
                hover: CaptureHit::None,
                pressed: CaptureHit::None,
                mouse_tracked: false,
                layout: CaptureLayout::default(),
            });
        }

        let Some(win) = slot.as_mut() else {
            return Ok(());
        };
        let dark = state.theme.dark;
        win.state = Some(state);
        win.visible = true;
        let hwnd = win.hwnd;
        let dpi = window_dpi(hwnd);
        win.surface.resize(w as u32, h as u32, dpi);
        position_frameless_window(hwnd, rect, true, false);
        apply_frameless_chrome(hwnd, dark, w, h, false, 8);
        mark_window_visible("workspace_capture", hwnd, w, h, 8, now_ms());
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.hover = CaptureHit::None;
        self.pressed = CaptureHit::None;
        mark_window_hidden("workspace_capture", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn destroy(&mut self) {
        self.visible = false;
        self.surface.release();
        forget_frameless_chrome(self.hwnd);
        mark_window_hidden("workspace_capture", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        self.hwnd = HWND::default();
    }

    pub fn refresh_theme(&mut self) {
        if self.hwnd.0.is_null() || !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        let dark = self.state.as_ref().map(|s| s.theme.dark).unwrap_or(false);
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc).is_ok() } {
            apply_frameless_chrome(
                self.hwnd,
                dark,
                (rc.right - rc.left).max(1),
                (rc.bottom - rc.top).max(1),
                false,
                8,
            );
        }
        if self.visible {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn chrome_spec(&self) -> FramelessChromeSpec {
        let dark = self.state.as_ref().map(|s| s.theme.dark).unwrap_or(false);
        FramelessChromeSpec {
            dark,
            radius_dip: 8,
            resizable: false,
            no_activate: false,
            min_width_dip: 340,
            min_height_dip: 140,
        }
    }

    fn compute_layout(&self, w: f32, h: f32, s: f32, is_rtl: bool) -> CaptureLayout {
        let pad_x = 18.0;
        let pad_top = 12.0;
        let pad_bot = 18.0;
        let top_h = 26.0 * s;
        let close_sz = 26.0 * s;
        let root = RectF::new(0.0, 0.0, w, h);

        let close_ltr = RectF::new(w - pad_x - close_sz, pad_top, close_sz, close_sz);
        let btn_h = 36.0 * s;
        let btn_y = (h - pad_bot - btn_h).max(pad_top + top_h + 12.0);
        let gap = 10.0;
        let btn_w = ((w - pad_x * 2.0 - gap) * 0.5).max(80.0);
        let cap_ltr = RectF::new(pad_x, btn_y, btn_w, btn_h);
        let can_ltr = RectF::new(pad_x + btn_w + gap, btn_y, btn_w, btn_h);

        CaptureLayout {
            close_btn: rtl_rect(root, close_ltr, is_rtl),
            capture_btn: rtl_rect(root, cap_ltr, is_rtl),
            cancel_btn: rtl_rect(root, can_ltr, is_rtl),
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> CaptureHit {
        if self.layout.close_btn.contains(x, y) {
            return CaptureHit::CloseBtn;
        }
        if self.layout.capture_btn.contains(x, y) {
            return CaptureHit::CaptureBtn;
        }
        if self.layout.cancel_btn.contains(x, y) {
            return CaptureHit::CancelBtn;
        }
        CaptureHit::DragArea
    }

    fn paint(&mut self, gfx: &SharedGraphics, icons: &IconCache) {
        let Some(state) = self.state.clone() else {
            return;
        };
        let pal = ThemePalette::for_runtime(state.theme.dark, &state.theme.accent_hex);
        let fonts = ThemeFonts::from_ui_scale(state.theme.ui_scale);
        self.surface.set_translucent(pal.translucent_backdrop);
        let lang = state.theme.lang;
        let is_rtl = lang.is_rtl();
        let (w, h) = self.surface.logical_size();
        let eff_scale = self.surface.dpi_scale() * fonts.ui_scale;
        let layout = self.compute_layout(w, h, fonts.ui_scale, is_rtl);
        self.layout = layout;

        let hover = self.hover;
        let pressed = self.pressed;
        let busy = state.busy;
        let txt_title = lang.text(UiKey::CapTitle);
        let txt_hint = lang.cap_hint(state.detected_windows);
        let txt_capture = lang.text(UiKey::CapBtnCapture);
        let txt_cancel = lang.text(UiKey::HubCancel);

        let _ = self.surface.render(gfx, eff_scale, |rt, brush, _epoch| {
            let root = RectF::new(0.0, 0.0, w, h);
            let clear_col = if pal.translucent_backdrop {
                rgba(0.0, 0.0, 0.0, 0.0)
            } else {
                pal.modal_bg
            };
            unsafe {
                rt.Clear(Some(&clear_col));
            }
            fill_rounded_rect(rt, brush, root, 8.0, pal.modal_bg);
            stroke_rounded_rect(rt, brush, root, 8.0, 1.0, pal.border_strong);

            let s = fonts.ui_scale;
            let pad_x = 18.0;
            let pad_top = 12.0;
            let top_h = 26.0 * s;
            let icon_sz = 16.0 * s;
            let icon_ltr = RectF::new(pad_x, pad_top + (top_h - icon_sz) * 0.5, icon_sz, icon_sz);
            let icon_r = rtl_rect(root, icon_ltr, is_rtl);
            icons.draw_icon(
                gfx,
                rt,
                brush,
                LucideIcon::Layers,
                icon_r.x,
                icon_r.y,
                icon_sz,
                pal.accent,
                1.85,
                false,
            );

            let title_ltr = RectF::new(
                pad_x + icon_sz + 8.0,
                pad_top,
                (w - pad_x * 2.0 - icon_sz - 8.0 - 26.0 * s - 8.0).max(40.0),
                top_h,
            );
            let title_r = rtl_rect(root, title_ltr, is_rtl);
            draw_text(
                gfx,
                rt,
                brush,
                txt_title,
                title_r,
                lang,
                (13.5 * s).max(12.0),
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                pal.text_primary,
                false,
                true,
            );

            let cls_bg = if hover == CaptureHit::CloseBtn {
                pal.btn_ghost_hover
            } else {
                with_alpha(pal.modal_bg, 0.0)
            };
            fill_rounded_rect(rt, brush, layout.close_btn, 6.0, cls_bg);
            let x_sz = 14.0 * s;
            icons.draw_icon(
                gfx,
                rt,
                brush,
                LucideIcon::Close,
                layout.close_btn.x + (layout.close_btn.w - x_sz) * 0.5,
                layout.close_btn.y + (layout.close_btn.h - x_sz) * 0.5,
                x_sz,
                pal.text_secondary,
                1.85,
                false,
            );

            let hint_top = pad_top + top_h + 8.0;
            let hint_h = (layout.capture_btn.y - hint_top - 8.0).max(24.0);
            let hint_r = RectF::new(pad_x, hint_top, (w - pad_x * 2.0).max(40.0), hint_h);
            draw_text(
                gfx,
                rt,
                brush,
                &txt_hint,
                hint_r,
                lang,
                fonts.body,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                pal.text_primary,
                true,
                false,
            );

            let cap_bg = if busy {
                with_alpha(pal.accent, 0.65)
            } else if pressed == CaptureHit::CaptureBtn {
                pal.accent_pressed
            } else if hover == CaptureHit::CaptureBtn {
                pal.accent_hover
            } else {
                pal.accent
            };
            draw_icon_label_button(
                gfx,
                icons,
                rt,
                brush,
                layout.capture_btn,
                6.0,
                cap_bg,
                None,
                pal.text_on_accent,
                None,
                txt_capture,
                lang,
                fonts.body,
                TextWeight::SemiBold,
            );

            let can_bg = if hover == CaptureHit::CancelBtn {
                pal.btn_secondary_hover
            } else {
                pal.btn_secondary_bg
            };
            draw_icon_label_button(
                gfx,
                icons,
                rt,
                brush,
                layout.cancel_btn,
                6.0,
                can_bg,
                if pal.high_contrast {
                    Some(pal.border_strong)
                } else {
                    None
                },
                pal.text_primary,
                None,
                txt_cancel,
                lang,
                fonts.body,
                TextWeight::SemiBold,
            );
        });
    }
}

pub struct WorkspaceProgressNativeWindow {
    hwnd: HWND,
    surface: HwndRenderSurface,
    visible: bool,
    state: Option<WorkspaceProgressViewState>,
    displayed_progress: f32,
    target_progress: f32,
    last_anim_at: Instant,
    timer_running: bool,
}

impl WorkspaceProgressNativeWindow {
    pub fn show_or_update(
        slot: &mut Option<Self>,
        state: WorkspaceProgressViewState,
        _gfx: &SharedGraphics,
    ) -> Result<(), String> {
        let r = state.window_rect;
        let w = r.width().max(300);
        let h = r.height().max(76);
        let rect = RectI::from_xywh(r.left, r.top, w, h);

        if slot.is_none() {
            let hwnd = create_frameless_popup_window(
                PROGRESS_CARD_CLASS,
                "Tools3000_WindowKit_WorkspaceProgress",
                rect,
                false,
                true,
                true,
                true,
                Some(progress_wnd_proc),
            )?;
            let dpi = window_dpi(hwnd);
            *slot = Some(Self {
                hwnd,
                surface: HwndRenderSurface::new(hwnd, w as u32, h as u32, dpi),
                visible: false,
                state: None,
                displayed_progress: 0.0,
                target_progress: 0.0,
                last_anim_at: Instant::now(),
                timer_running: false,
            });
        }

        let Some(win) = slot.as_mut() else {
            return Ok(());
        };
        let target = clamp_finite_f32(state.progress, 0.0, 1.0);
        let dark = state.theme.dark;
        let was_visible = win.visible;
        win.state = Some(state);
        win.visible = true;
        win.target_progress = target;

        let reduced_motion = RuntimeCapabilitiesHub::global().snapshot().reduced_motion;
        if !was_visible || reduced_motion {
            win.displayed_progress = target;
            win.stop_timer();
        } else if (win.displayed_progress - target).abs() > 0.002 {
            win.last_anim_at = Instant::now();
            win.start_timer();
        }

        let hwnd = win.hwnd;
        let dpi = window_dpi(hwnd);
        win.surface.resize(w as u32, h as u32, dpi);
        position_frameless_window(hwnd, rect, true, true);
        apply_frameless_chrome(hwnd, dark, w, h, false, 8);
        mark_window_visible("workspace_progress", hwnd, w, h, 8, now_ms());
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.stop_timer();
        self.displayed_progress = 0.0;
        self.target_progress = 0.0;
        mark_window_hidden("workspace_progress", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn destroy(&mut self) {
        self.visible = false;
        self.stop_timer();
        self.surface.release();
        forget_frameless_chrome(self.hwnd);
        mark_window_hidden("workspace_progress", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        self.hwnd = HWND::default();
    }

    pub fn refresh_theme(&mut self) {
        if self.hwnd.0.is_null() || !unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            return;
        }
        let dark = self.state.as_ref().map(|s| s.theme.dark).unwrap_or(false);
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc).is_ok() } {
            apply_frameless_chrome(
                self.hwnd,
                dark,
                (rc.right - rc.left).max(1),
                (rc.bottom - rc.top).max(1),
                false,
                8,
            );
        }
        if self.visible {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn start_timer(&mut self) {
        if !self.timer_running && !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(
                    Some(self.hwnd),
                    TIMER_PROGRESS_SMOOTH,
                    PROGRESS_ANIM_INTERVAL_MS,
                    None,
                );
            }
            self.timer_running = true;
        }
    }

    fn stop_timer(&mut self) {
        if self.timer_running && !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_PROGRESS_SMOOTH);
            }
            self.timer_running = false;
        }
    }

    fn tick_smooth_progress(&mut self) {
        let dt_ms = self.last_anim_at.elapsed().as_secs_f32() * 1000.0;
        self.last_anim_at = Instant::now();
        self.displayed_progress =
            exp_damp_f32(self.displayed_progress, self.target_progress, dt_ms, 55.0);
        if (self.displayed_progress - self.target_progress).abs() < 0.002 {
            self.displayed_progress = self.target_progress;
            self.stop_timer();
        }
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn chrome_spec(&self) -> FramelessChromeSpec {
        let dark = self.state.as_ref().map(|s| s.theme.dark).unwrap_or(false);
        FramelessChromeSpec {
            dark,
            radius_dip: 8,
            resizable: false,
            no_activate: true,
            min_width_dip: 300,
            min_height_dip: 76,
        }
    }

    fn paint(&mut self, gfx: &SharedGraphics, icons: &IconCache) {
        let Some(state) = self.state.clone() else {
            return;
        };
        let pal = ThemePalette::for_runtime(state.theme.dark, &state.theme.accent_hex);
        let fonts = ThemeFonts::from_ui_scale(state.theme.ui_scale);
        self.surface.set_translucent(pal.translucent_backdrop);
        let lang = state.theme.lang;
        let is_rtl = lang.is_rtl();
        let (w, h) = self.surface.logical_size();
        let eff_scale = self.surface.dpi_scale() * fonts.ui_scale;
        let progress = clamp_finite_f32(self.displayed_progress, 0.0, 1.0);

        let _ = self.surface.render(gfx, eff_scale, |rt, brush, _epoch| {
            let root = RectF::new(0.0, 0.0, w, h);
            let clear_col = if pal.translucent_backdrop {
                rgba(0.0, 0.0, 0.0, 0.0)
            } else {
                pal.card_bg
            };
            unsafe {
                rt.Clear(Some(&clear_col));
            }
            fill_rounded_rect(rt, brush, root, 8.0, pal.card_bg);
            stroke_rounded_rect(rt, brush, root, 8.0, 1.0, pal.border_strong);

            let s = fonts.ui_scale;
            let pad_x = 16.0;
            let pad_top = 12.0;
            let pad_bot = 14.0;
            let bar_h = 6.0;
            let bar_y = (h - pad_bot - bar_h).max(pad_top + 24.0);
            let row_h = (bar_y - pad_top - 8.0).max(20.0);

            let ic_sz = 16.0 * s;
            let ic_ltr = RectF::new(pad_x, pad_top + (row_h - ic_sz) * 0.5, ic_sz, ic_sz);
            let ic_r = rtl_rect(root, ic_ltr, is_rtl);
            icons.draw_icon(
                gfx,
                rt,
                brush,
                LucideIcon::Layers,
                ic_r.x,
                ic_r.y,
                ic_sz,
                pal.accent,
                1.85,
                false,
            );

            let status_size = (12.5 * s).max(12.0);
            let status_w = crate::ui_native::widgets::measure_ui_text_width(
                gfx,
                &state.status_text,
                lang,
                status_size,
                TextWeight::Medium,
            )
            .min(w * 0.55)
            .max(24.0);

            let status_ltr = RectF::new(w - pad_x - status_w, pad_top, status_w, row_h);
            let status_r = rtl_rect(root, status_ltr, is_rtl);
            draw_text(
                gfx,
                rt,
                brush,
                &state.status_text,
                status_r,
                lang,
                status_size,
                TextWeight::Medium,
                TextAlign::Trailing,
                TextParaAlign::Center,
                pal.text_secondary,
                false,
                true,
            );

            let name_w = (w - pad_x * 2.0 - ic_sz - status_w - 16.0).max(32.0);
            let name_ltr = RectF::new(pad_x + ic_sz + 8.0, pad_top, name_w, row_h);
            let name_r = rtl_rect(root, name_ltr, is_rtl);
            draw_text(
                gfx,
                rt,
                brush,
                &state.workspace_name,
                name_r,
                lang,
                fonts.body,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                pal.text_primary,
                false,
                true,
            );

            let track = RectF::new(pad_x, bar_y, (w - pad_x * 2.0).max(20.0), bar_h);
            fill_rounded_rect(rt, brush, track, 3.0, pal.well_bg);
            if progress > 0.002 {
                let fill_w = (track.w * progress).max(6.0).min(track.w);
                let fill_x = if is_rtl {
                    track.right() - fill_w
                } else {
                    track.x
                };
                fill_rounded_rect(
                    rt,
                    brush,
                    RectF::new(fill_x, track.y, fill_w, bar_h),
                    3.0,
                    pal.accent,
                );
            }
        });
    }
}

thread_local! {
    pub(crate) static WS_CAP_SLOT: RefCell<Option<WorkspaceCaptureNativeWindow>> = const { RefCell::new(None) };
    pub(crate) static WS_PROG_SLOT: RefCell<Option<WorkspaceProgressNativeWindow>> = const { RefCell::new(None) };
}

unsafe extern "system" fn capture_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let spec = WS_CAP_SLOT.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|o| o.as_ref().map(|w| w.chrome_spec()))
                    .unwrap_or_default()
            });
            if let Some(handled) = handle_frameless_chrome_message(hwnd, msg, wparam, lparam, spec) {
                return handled;
            }

            match msg {
                WM_SIZE => {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let w = (rc.right - rc.left).max(1);
                    let h = (rc.bottom - rc.top).max(1);
                    let dpi = window_dpi(hwnd);
                    WS_CAP_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.surface.resize(w as u32, h as u32, dpi);
                            }
                    });
                    apply_frameless_chrome(hwnd, spec.dark, w, h, false, spec.radius_dip);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    crate::ui_native::with_shared_gfx(|gfx, icons| {
                        WS_CAP_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.paint(gfx, icons);
                                }
                        });
                    });
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_MOUSEMOVE => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let mut need_track = false;
                    let mut changed = false;
                    WS_CAP_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                if !win.mouse_tracked {
                                    win.mouse_tracked = true;
                                    need_track = true;
                                }
                                let scale = win.surface.dpi_scale();
                                let hit = win.hit_test(px / scale, py / scale);
                                if hit != win.hover {
                                    win.hover = hit;
                                    changed = true;
                                }
                            }
                    });
                    if need_track {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    if changed {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_MOUSELEAVE => {
                    WS_CAP_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.mouse_tracked = false;
                                win.hover = CaptureHit::None;
                                win.pressed = CaptureHit::None;
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_SETCURSOR => {
                    let hit = WS_CAP_SLOT.with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|o| o.as_ref().map(|w| w.hover))
                            .unwrap_or(CaptureHit::None)
                    });
                    let kind = match hit {
                        CaptureHit::CloseBtn | CaptureHit::CaptureBtn | CaptureHit::CancelBtn => {
                            NativeCursorKind::Hand
                        }
                        CaptureHit::DragArea => NativeCursorKind::Grab,
                        CaptureHit::None => NativeCursorKind::Arrow,
                    };
                    apply_native_cursor(hwnd, kind);
                    LRESULT(1)
                }
                WM_LBUTTONDOWN => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let hit = WS_CAP_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let scale = win.surface.dpi_scale();
                                let h = win.hit_test(px / scale, py / scale);
                                win.pressed = h;
                                return h;
                            }
                        CaptureHit::None
                    });
                    if hit == CaptureHit::DragArea {
                        begin_native_window_move(hwnd);
                    } else {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let action = WS_CAP_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let scale = win.surface.dpi_scale();
                                let h = win.hit_test(px / scale, py / scale);
                                let was = win.pressed;
                                win.pressed = CaptureHit::None;
                                let busy = win.state.as_ref().map(|s| s.busy).unwrap_or(false);
                                if h == was {
                                    return match h {
                                        CaptureHit::CaptureBtn if !busy => {
                                            Some(SlintUiEvent::CaptureConfirm)
                                        }
                                        CaptureHit::CancelBtn | CaptureHit::CloseBtn => {
                                            Some(SlintUiEvent::CaptureCancel)
                                        }
                                        _ => None,
                                    };
                                }
                            }
                        None
                    });
                    if let Some(ev) = action {
                        push_ui_event(ev);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_KEYDOWN => {
                    let vk = wparam.0 as u16;
                    if vk == VK_ESCAPE.0 {
                        push_ui_event(SlintUiEvent::CaptureCancel);
                        return LRESULT(0);
                    }
                    if vk == VK_RETURN.0 {
                        let busy = WS_CAP_SLOT.with(|c| {
                            c.try_borrow()
                                .ok()
                                .and_then(|o| {
                                    o.as_ref().and_then(|w| w.state.as_ref()).map(|s| s.busy)
                                })
                                .unwrap_or(false)
                        });
                        if !busy {
                            push_ui_event(SlintUiEvent::CaptureConfirm);
                        }
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_CLOSE => {
                    WS_CAP_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.hide();
                            }
                    });
                    push_ui_event(SlintUiEvent::CaptureCancel);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }));
        res.unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
    }
}

unsafe extern "system" fn progress_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let spec = WS_PROG_SLOT.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|o| o.as_ref().map(|w| w.chrome_spec()))
                    .unwrap_or_default()
            });
            if let Some(handled) = handle_frameless_chrome_message(hwnd, msg, wparam, lparam, spec) {
                return handled;
            }

            match msg {
                WM_SIZE => {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let w = (rc.right - rc.left).max(1);
                    let h = (rc.bottom - rc.top).max(1);
                    let dpi = window_dpi(hwnd);
                    WS_PROG_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.surface.resize(w as u32, h as u32, dpi);
                            }
                    });
                    apply_frameless_chrome(hwnd, spec.dark, w, h, false, spec.radius_dip);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_TIMER => {
                    if wparam.0 == TIMER_PROGRESS_SMOOTH {
                        WS_PROG_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.tick_smooth_progress();
                                }
                        });
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    crate::ui_native::with_shared_gfx(|gfx, icons| {
                        WS_PROG_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.paint(gfx, icons);
                                }
                        });
                    });
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_CLOSE => {
                    WS_PROG_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.hide();
                            }
                    });
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }));
        res.unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
    }
}

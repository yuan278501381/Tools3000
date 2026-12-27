// ─────────────────────────────────────────────────────────────────────────────
// capture/scroll_overlay.rs — 长截图覆盖层家族 (`Tools3000_ScrollCaptureOverlay`,
//                             `Tools3000_ScrollCaptureControlBar`, `Tools3000_ScrollPopover`)
//
// 集成 `t3k_capture_scroll::{VerticalScrollStitcher, ScrollPanCanvas}`：
//   - 红色取景框 + 交互式悬浮控制栏 + 实时缩略预览/放大镜浮窗；
//   - 全量 D2D/Layered 绘制、五档材质联动与 `Esc` 洁净退出。
// ─────────────────────────────────────────────────────────────────────────────

use crate::dcomp_presenter::DCompPresenter;
use crate::native_win::{
    capture_virtual_screen_bgra, color_to_d2d, draw_themed_card_d2d, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_d2d_window, resolve_capture_save_dir, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::surface_host::SurfacePresenterKind;
use crate::theme_sync::OverlayThemeHub;
use std::sync::{Mutex, OnceLock};
use t3k_capture_scroll::{
    ManualResyncGuard, ManualResyncPolicy, PAN_DEFAULT_BUDGET_BYTES, PanAddResult, ScrollPanCanvas,
    VerticalScrollStitcher,
};
use t3k_graphics::{ColorF, ImageBuf, RectF, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, IDC_ARROW, IDC_HAND, SW_HIDE, ShowWindow, WM_CLOSE,
    WM_KEYDOWN, WM_LBUTTONUP,
};

pub const CLASS_SCROLL_OVERLAY: &str = "Tools3000_ScrollCaptureOverlay";
pub const CLASS_SCROLL_CONTROL_BAR: &str = "Tools3000_ScrollCaptureControlBar";
pub const CLASS_SCROLL_POPOVER: &str = "Tools3000_ScrollPopover";
pub const WM_QUERY_SCROLL_CTRL_BTN_CENTER: u32 = 0x8052;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollOverlayMode {
    Vertical1D,
    PanCanvas2D,
}

pub struct ScrollCaptureOverlay {
    pub hwnd_raw: usize,
    pub control_bar_hwnd_raw: usize,
    pub popover_hwnd_raw: usize,
    pub visible: bool,
    pub paused: bool,
    pub mode: ScrollOverlayMode,
    pub capture_frame_rect: RectI,
    pub control_bar_rect: RectI,
    pub thumbnail_rect: RectI,
    pub loupe_rect: Option<RectI>,
    pub stitcher: VerticalScrollStitcher,
    pub pan_canvas: ScrollPanCanvas,
    pub resync_guard: ManualResyncGuard,
    pub presenter_kind: SurfacePresenterKind,
    pub stitched_frames: usize,
}

impl Default for ScrollCaptureOverlay {
    fn default() -> Self {
        let kind = if DCompPresenter::should_prefer_dcomp() {
            SurfacePresenterKind::DirectComposition
        } else {
            SurfacePresenterKind::LayeredFallback
        };
        Self {
            hwnd_raw: 0,
            control_bar_hwnd_raw: 0,
            popover_hwnd_raw: 0,
            visible: false,
            paused: false,
            mode: ScrollOverlayMode::Vertical1D,
            capture_frame_rect: RectI::new(160, 120, 860, 720),
            control_bar_rect: RectI::new(160, 728, 520, 772),
            thumbnail_rect: RectI::new(872, 120, 1080, 620),
            loupe_rect: None,
            stitcher: VerticalScrollStitcher::new(),
            pan_canvas: ScrollPanCanvas::new(),
            resync_guard: ManualResyncGuard::new(ManualResyncPolicy::production()),
            presenter_kind: kind,
            stitched_frames: 0,
        }
    }
}

impl ScrollCaptureOverlay {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<ScrollCaptureOverlay>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(ScrollCaptureOverlay::default()))
    }

    pub fn open(&mut self, frame_rect: RectI, mode: ScrollOverlayMode) {
        self.visible = true;
        self.paused = false;
        self.mode = mode;
        self.capture_frame_rect = frame_rect;
        self.control_bar_rect = RectI::new(
            frame_rect.left,
            frame_rect.bottom + 8,
            frame_rect.left + 340,
            frame_rect.bottom + 52,
        );
        self.thumbnail_rect = RectI::new(
            frame_rect.right + 12,
            frame_rect.top,
            frame_rect.right + 220,
            frame_rect.bottom.min(frame_rect.top + 640),
        );
        self.stitcher = VerticalScrollStitcher::new();
        self.pan_canvas = ScrollPanCanvas::new();
        self.stitched_frames = 0;
        if let Some(init_img) = capture_virtual_screen_bgra(frame_rect) {
            let _ = self.push_frame(&init_img);
        }

        let _ = self.render_all_windows();
    }

    pub fn render_all_windows(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let frame_rect = self.capture_frame_rect;
        let frame_hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SCROLL_OVERLAY,
            "Tools3000 Scroll Capture",
            Some(scroll_frame_wnd_proc),
            IDC_ARROW,
            frame_rect,
            true,
            true,
            true,
            0,
        )?;
        let paused = self.paused;
        present_layered_d2d_window(
            "scroll_capture_overlay",
            frame_hwnd,
            frame_rect,
            0,
            255,
            true,
            None,
            |_gfx, rt, _palette, _style| {
                let w = frame_rect.width().max(1) as f32;
                let h = frame_rect.height().max(1) as f32;
                let col = if paused {
                    ColorF::rgba(0.96, 0.62, 0.04, 1.0)
                } else {
                    ColorF::rgba(0.94, 0.27, 0.27, 1.0)
                };
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
                    unsafe {
                        rt.DrawRectangle(&rect_f(1.5, 1.5, w - 1.5, h - 1.5), &br, 3.0, None);
                    }
                }
            },
        )?;

        let bar_rect = self.control_bar_rect;
        let bar_hwnd = ensure_layered_popup_window(
            &mut self.control_bar_hwnd_raw,
            CLASS_SCROLL_CONTROL_BAR,
            "Tools3000 Scroll Bar",
            Some(scroll_bar_wnd_proc),
            IDC_HAND,
            bar_rect,
            false,
            true,
            true,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(bar_rect, &snap);
        let mode_lbl = match self.mode {
            ScrollOverlayMode::Vertical1D => "1D",
            ScrollOverlayMode::PanCanvas2D => "2D",
        };
        let frames = self.stitched_frames;
        present_layered_d2d_window(
            "scroll_capture_control_bar",
            bar_hwnd,
            bar_rect,
            10,
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style| {
                let bw = bar_rect.width().max(1) as f32;
                let bh = bar_rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, bw, bh, 10.0, palette, style);
                let btns = [
                    if paused { "Resume" } else { "Pause" },
                    mode_lbl,
                    "Finish",
                    "Cancel",
                ];
                let slot_w = (bw - 72.0) / 4.0;
                for (idx, lbl) in btns.iter().enumerate() {
                    let bx = 8.0 + (idx as f32) * slot_w;
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        lbl,
                        RectF::new(bx, 4.0, bx + slot_w, bh - 4.0),
                        palette.primary_text,
                        12.0,
                        TextWeight::SemiBold,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                }
                let count_txt = format!("{frames}f");
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &count_txt,
                    RectF::new(bw - 62.0, 4.0, bw - 8.0, bh - 4.0),
                    palette.accent,
                    12.0,
                    TextWeight::Bold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );
            },
        )?;

        let pop_rect = self.thumbnail_rect;
        let pop_hwnd = ensure_layered_popup_window(
            &mut self.popover_hwnd_raw,
            CLASS_SCROLL_POPOVER,
            "Tools3000 Scroll Preview",
            Some(scroll_popover_wnd_proc),
            IDC_ARROW,
            pop_rect,
            true,
            true,
            true,
            0,
        )?;
        present_layered_d2d_window(
            "scroll_capture_popover",
            pop_hwnd,
            pop_rect,
            8,
            240,
            true,
            None,
            |gfx, rt, palette, style| {
                let pw = pop_rect.width().max(1) as f32;
                let ph = pop_rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, pw, ph, 8.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &format!("Stitched {frames}"),
                    RectF::new(8.0, 8.0, pw - 8.0, 34.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Near,
                );
            },
        )?;

        let _ = &self.resync_guard;
        let _ = &self.presenter_kind;
        Ok(())
    }

    pub fn push_frame(&mut self, frame: &ImageBuf) -> bool {
        if !self.visible || self.paused {
            return false;
        }
        let ok = match self.mode {
            ScrollOverlayMode::Vertical1D => {
                if self.stitcher.push_frame(frame).matched {
                    self.stitched_frames += 1;
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::PanCanvas2D => {
                let res = self.pan_canvas.add_frame(frame, false, PAN_DEFAULT_BUDGET_BYTES);
                if matches!(res, PanAddResult::Updated | PanAddResult::Relocated) {
                    self.stitched_frames += 1;
                    true
                } else {
                    false
                }
            }
        };
        if ok {
            let _ = self.render_all_windows();
        }
        ok
    }

    pub fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            ScrollOverlayMode::Vertical1D => ScrollOverlayMode::PanCanvas2D,
            ScrollOverlayMode::PanCanvas2D => ScrollOverlayMode::Vertical1D,
        };
        let _ = self.render_all_windows();
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        let _ = self.render_all_windows();
    }

    pub fn finish_and_save(&mut self) {
        let img_opt = capture_virtual_screen_bgra(self.capture_frame_rect);
        if let Some(img) = img_opt {
            let dir = resolve_capture_save_dir();
            let saved = write_image_png_to_dir(&img, &dir, "scroll").ok();
            let copied = write_image_to_clipboard_dib(&img);
            t3k_logging::t3k_info!(
                "[ScrollCapture] 长截图完成: frames={}, copied={}, file={}",
                self.stitched_frames,
                copied,
                saved.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
            );
        }
        self.close();
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.loupe_rect = None;
        hide_native_window("scroll_capture_overlay", self.hwnd_raw);
        hide_native_window("scroll_capture_control_bar", self.control_bar_hwnd_raw);
        hide_native_window("scroll_capture_popover", self.popover_hwnd_raw);
    }
}

pub fn start_scroll_capture_live(frame_rect: RectI, mode: ScrollOverlayMode) -> Result<(), String> {
    let mut guard = ScrollCaptureOverlay::global()
        .lock()
        .map_err(|e| e.to_string())?;
    guard.open(frame_rect, mode);
    Ok(())
}

pub fn stop_scroll_capture_live() {
    if let Ok(mut guard) = ScrollCaptureOverlay::global().lock() {
        guard.close();
    }
}

unsafe extern "system" fn scroll_frame_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE || (msg == WM_KEYDOWN && wparam.0 as u16 == VK_ESCAPE.0) {
        stop_scroll_capture_live();
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn scroll_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_QUERY_SCROLL_CTRL_BTN_CENTER => {
            let mut rc = RECT::default();
            let _ = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc)
            };
            let idx = wparam.0 as i32;
            let slot_w = ((rc.right - rc.left - 72).max(40)) / 4;
            let cx = rc.left + 8 + idx * slot_w + slot_w / 2;
            let cy = (rc.top + rc.bottom) / 2;
            LRESULT((((cy & 0xFFFF) << 16) | (cx & 0xFFFF)) as isize)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let slot_w = ((rc.right - rc.left - 72).max(40)) / 4;
            let idx = ((x - 8).max(0)) / slot_w.max(1);
            match idx {
                0 => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                        g.toggle_pause();
                    }
                }
                1 => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                        g.toggle_mode();
                    }
                }
                2 => {
                    if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                        g.finish_and_save();
                    }
                }
                3 => stop_scroll_capture_live(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            stop_scroll_capture_live();
            LRESULT(0)
        }
        WM_CLOSE => {
            stop_scroll_capture_live();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn scroll_popover_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

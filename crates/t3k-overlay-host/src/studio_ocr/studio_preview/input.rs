//! 演播室无边框 Win32 消息路由、E2E 命中测试、鼠标拖拽与全快捷键交互。

use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use t3k_capture_record::{
    StudioAnnotationKind, StudioCaptionSegment, StudioExportFormat, StudioSessionStore,
    StudioZoomMode, safe_clamp_f32, safe_clamp_f64,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
    MonitorFromWindow, ScreenToClient, ValidateRect,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_SHIFT,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetCursorPos, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW,
    IDC_HAND, IDC_SIZEALL, IDC_SIZENWSE, IDC_SIZEWE, IsZoomed, KillTimer, LoadCursorW, MINMAXINFO,
    MNC_CLOSE,
    NCCALCSIZE_PARAMS, SC_CONTEXTHELP, SC_KEYMENU, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowPos, ShowWindow, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_GETMINMAXINFO, WM_HELP,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCPAINT, WM_PAINT,
    WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_THEMECHANGED,
    WM_TIMER,
};

use crate::overlay_i18n::OverlayI18n;
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::{
    OverlayThemeHub, apply_overlay_rounded_corners, handle_overlay_nc_message,
};

use super::drawers::{BACKDROP_CATALOG, DrawerAction, DrawerTab, SliderId, hit_test_drawer};
use super::export_ui::{ModalAction, hit_test_modal};
use super::render::{
    HEADER_HEIGHT_DIP, StudioHitLayout, compute_studio_hit_layout_with_scroll, hex_from_argb,
    hit_test_header,
};
use super::timeline::{hit_rect, hit_test_timeline, x_to_timeline_sec};
use super::video_decoder::spawn_background_media_loader;
use super::{
    HoverPart, InlineEditTarget, ShellPickTarget, StudioPreviewWindow, TIMER_PLAYBACK_ID,
    TIMER_STABILITY_ID, WM_STUDIO_WORKER_EVENT, WorkerWakeEvent, global_studio_preview,
    release_studio_gpu_resources_for_hwnd,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DragState {
    None,
    ScrubTimeline,
    TimelineZoomSlider,
    AvVolumeSlider,
    DrawerSlider(SliderId),
    ZoomSegMove {
        idx: usize,
        grab_offset_ms: i64,
    },
    ZoomSegLeft {
        idx: usize,
    },
    ZoomSegRight {
        idx: usize,
    },
    AnnotSegMove {
        idx: usize,
        grab_offset_ms: i64,
    },
    AnnotSegLeft {
        idx: usize,
    },
    AnnotSegRight {
        idx: usize,
    },
    ClipTrimLeft {
        idx: usize,
    },
    ClipTrimRight {
        idx: usize,
    },
    StageAnnotMove {
        idx: usize,
        offset_x: f32,
        offset_y: f32,
    },
    StageAnnotResizeStart {
        idx: usize,
    },
    StageAnnotResizeEnd {
        idx: usize,
    },
    StageZoomFocus {
        idx: usize,
    },
    StageWatermarkMove,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct InlineTextEditState {
    pub target: InlineEditTarget,
    pub buffer: String,
    pub cursor_chars: usize,
}

impl InlineTextEditState {
    pub fn start(&mut self, target: InlineEditTarget, initial: String) {
        self.cursor_chars = initial.chars().count();
        self.target = target;
        self.buffer = initial;
    }

    pub fn cancel(&mut self) {
        self.target = InlineEditTarget::None;
        self.buffer.clear();
        self.cursor_chars = 0;
    }

    fn byte_index_at_char(&self, char_idx: usize) -> usize {
        self.buffer
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.buffer.len())
    }

    pub fn insert_str(&mut self, text: &str) {
        let cur_len = self.buffer.chars().count();
        let avail = 120usize.saturating_sub(cur_len);
        if avail == 0 {
            return;
        }
        let clipped: String = text
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(avail)
            .collect();
        if clipped.is_empty() {
            return;
        }
        let pos = self.cursor_chars.min(cur_len);
        let byte_pos = self.byte_index_at_char(pos);
        self.buffer.insert_str(byte_pos, &clipped);
        self.cursor_chars = pos + clipped.chars().count();
    }

    pub fn backspace(&mut self) {
        let cur_len = self.buffer.chars().count();
        let pos = self.cursor_chars.min(cur_len);
        if pos == 0 {
            return;
        }
        let b0 = self.byte_index_at_char(pos - 1);
        let b1 = self.byte_index_at_char(pos);
        self.buffer.replace_range(b0..b1, "");
        self.cursor_chars = pos - 1;
    }

    pub fn delete_forward(&mut self) {
        let cur_len = self.buffer.chars().count();
        let pos = self.cursor_chars.min(cur_len);
        if pos >= cur_len {
            return;
        }
        let b0 = self.byte_index_at_char(pos);
        let b1 = self.byte_index_at_char(pos + 1);
        self.buffer.replace_range(b0..b1, "");
    }
}

pub(crate) fn get_hwnd_dpi_scale(hwnd: HWND) -> f32 {
    if hwnd.is_invalid() {
        return 1.0;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        (dpi as f32 / 96.0).max(1.0)
    }
}

fn signed_lo_word(l: isize) -> i32 {
    ((l & 0xFFFF) as i16) as i32
}

fn signed_hi_word(l: isize) -> i32 {
    (((l >> 16) & 0xFFFF) as i16) as i32
}

fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn is_shift_down() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

fn slider_ratio_in_rect(r: D2D_RECT_F, lx: f32) -> f32 {
    let w = (r.right - r.left).max(1.0);
    safe_clamp_f32((lx - r.left) / w, 0.0, 1.0)
}

pub(crate) fn classify_studio_cursor(drag: &DragState, hov: &HoverPart) -> windows::core::PCWSTR {
    match drag {
        DragState::ClipTrimLeft { .. }
        | DragState::ClipTrimRight { .. }
        | DragState::ZoomSegLeft { .. }
        | DragState::ZoomSegRight { .. }
        | DragState::AnnotSegLeft { .. }
        | DragState::AnnotSegRight { .. } => return IDC_SIZEWE,
        DragState::StageAnnotResizeStart { .. } | DragState::StageAnnotResizeEnd { .. } => {
            return IDC_SIZENWSE;
        }
        DragState::StageAnnotMove { .. }
        | DragState::StageZoomFocus { .. }
        | DragState::StageWatermarkMove
        | DragState::ZoomSegMove { .. }
        | DragState::AnnotSegMove { .. } => return IDC_SIZEALL,
        DragState::ScrubTimeline
        | DragState::TimelineZoomSlider
        | DragState::AvVolumeSlider
        | DragState::DrawerSlider(_) => return IDC_HAND,
        DragState::None => {}
    }
    match hov {
        HoverPart::TimelineClipHandleL(_)
        | HoverPart::TimelineClipHandleR(_)
        | HoverPart::TimelineZoomHandleL(_)
        | HoverPart::TimelineZoomHandleR(_)
        | HoverPart::TimelineAnnotHandleL(_)
        | HoverPart::TimelineAnnotHandleR(_) => IDC_SIZEWE,
        HoverPart::StageAnnotHandleStart(_) | HoverPart::StageAnnotHandleEnd(_) => IDC_SIZENWSE,
        HoverPart::TimelineClip(_) | HoverPart::TimelineZoomSeg(_) | HoverPart::TimelineAnnotSeg(_) => {
            IDC_SIZEALL
        }
        HoverPart::None | HoverPart::ModalBackdrop => IDC_ARROW,
        _ => IDC_HAND,
    }
}

// ── Win32 窗口过程 ─────────────────────────────────────────────────────────────

pub(crate) unsafe extern "system" fn studio_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => unsafe {
            if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool() {
                let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                let mon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if !mon.is_invalid() && GetMonitorInfoW(mon, &mut mi).as_bool() {
                    params.rgrc[0] = mi.rcWork;
                }
                return LRESULT(0);
            }
            let _ = handle_overlay_nc_message(hwnd, msg, wparam, lparam);
            LRESULT(0)
        },

        WM_GETMINMAXINFO => unsafe {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let s = get_hwnd_dpi_scale(hwnd);
            mmi.ptMinTrackSize.x = (1020.0 * s).round() as i32;
            mmi.ptMinTrackSize.y = (650.0 * s).round() as i32;
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !mon.is_invalid() && GetMonitorInfoW(mon, &mut mi).as_bool() {
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            LRESULT(0)
        },

        WM_NCHITTEST => unsafe {
            let sx = signed_lo_word(lparam.0);
            let sy = signed_hi_word(lparam.0);
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_ok() {
                let s = get_hwnd_dpi_scale(hwnd);
                let zoomed = IsZoomed(hwnd).as_bool();
                if !zoomed {
                    let border = (6.0 * s).round() as i32;
                    let corner = (10.0 * s).round() as i32;
                    let on_left = sx - wr.left < border;
                    let on_right = wr.right - sx < border;
                    let on_top = sy - wr.top < border;
                    let on_bottom = wr.bottom - sy < border;
                    let near_left = sx - wr.left < corner;
                    let near_right = wr.right - sx < corner;
                    let near_top = sy - wr.top < corner;
                    let near_bottom = wr.bottom - sy < corner;

                    if (on_top && near_left) || (on_left && near_top) {
                        return LRESULT(HTTOPLEFT as isize);
                    }
                    if (on_top && near_right) || (on_right && near_top) {
                        return LRESULT(HTTOPRIGHT as isize);
                    }
                    if (on_bottom && near_left) || (on_left && near_bottom) {
                        return LRESULT(HTBOTTOMLEFT as isize);
                    }
                    if (on_bottom && near_right) || (on_right && near_bottom) {
                        return LRESULT(HTBOTTOMRIGHT as isize);
                    }
                    if on_left {
                        return LRESULT(HTLEFT as isize);
                    }
                    if on_right {
                        return LRESULT(HTRIGHT as isize);
                    }
                    if on_top {
                        return LRESULT(HTTOP as isize);
                    }
                    if on_bottom {
                        return LRESULT(HTBOTTOM as isize);
                    }
                }

                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let lx = pt.x as f32 / s;
                let ly = pt.y as f32 / s;

                if ly <= HEADER_HEIGHT_DIP {
                    if let Ok(guard) = global_studio_preview().try_lock() {
                        if guard.export_modal_open || guard.close_confirm_open {
                            return LRESULT(HTCLIENT as isize);
                        }
                        let mut cr = RECT::default();
                        let _ = GetClientRect(hwnd, &mut cr);
                        let cw = (cr.right - cr.left).max(1) as f32 / s;
                        let ch = (cr.bottom - cr.top).max(1) as f32 / s;
                        let snap = guard.to_snapshot();
                        let lo = compute_studio_hit_layout_with_scroll(
                            cw,
                            ch,
                            &snap,
                            guard.drawer_scroll_y,
                        );
                        if hit_test_header(&lo.header, lx, ly).is_some() {
                            return LRESULT(HTCLIENT as isize);
                        }
                    } else {
                        let cw = (wr.right - wr.left).max(1) as f32 / s;
                        if lx >= cw - 390.0 {
                            return LRESULT(HTCLIENT as isize);
                        }
                    }
                    return LRESULT(HTCAPTION as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        },

        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u16 as u32 == HTCLIENT {
                let mut cur_id = IDC_ARROW;
                if let Ok(guard) = global_studio_preview().try_lock() {
                    cur_id = classify_studio_cursor(&guard.drag_state, &guard.hovered_part);
                }
                if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SYSCOMMAND => {
            let cmd = wparam.0 & 0xFFF0;
            if cmd == SC_KEYMENU as usize || cmd == SC_CONTEXTHELP as usize {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),

        WM_HELP => LRESULT(1),

        WM_SIZE => {
            let pw = (lparam.0 & 0xFFFF) as u32;
            let ph = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let s = get_hwnd_dpi_scale(hwnd);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.is_maximized = zoomed;
                if pw > 0 && ph > 0 {
                    guard.window_rect.right = guard.window_rect.left + pw as i32;
                    guard.window_rect.bottom = guard.window_rect.top + ph as i32;
                }
            }
            if pw > 0 && ph > 0 {
                let dpi = (s * 96.0).round() as u32;
                super::resize_studio_gpu_surface(hwnd.0 as usize, pw, ph, dpi);
            }
            let radius = if zoomed { 0 } else { (10.0 * s).round() as i32 };
            apply_overlay_rounded_corners(hwnd, pw as i32, ph as i32, radius);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_DPICHANGED => unsafe {
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        },

        WM_NCACTIVATE | WM_NCPAINT => {
            if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
                return res;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        WM_THEMECHANGED | WM_SETTINGCHANGE | WM_DWMCOMPOSITIONCHANGED => {
            if msg == WM_DWMCOMPOSITIONCHANGED {
                let _ = handle_overlay_nc_message(hwnd, msg, wparam, lparam);
            }
            let snap = OverlayThemeHub::global().refresh_local_environment();
            if let Ok(guard) = global_studio_preview().try_lock() {
                guard.sync_dwm_surface(&snap);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_PAINT => unsafe {
            let _ = ValidateRect(Some(hwnd), None);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                let _ = guard.render_preview_window();
            }
            LRESULT(0)
        },

        WM_TIMER => {
            let timer_id = wparam.0;
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                if timer_id == TIMER_PLAYBACK_ID {
                    guard.on_playback_timer_tick();
                } else if timer_id == TIMER_STABILITY_ID {
                    guard.on_stability_timer_tick();
                }
            }
            LRESULT(0)
        }

        WM_STUDIO_WORKER_EVENT => {
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.drain_worker_events();
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let (lx, ly) = client_lparam_to_dip(hwnd, lparam);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_mouse_down(hwnd, lx, ly);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_LBUTTONDBLCLK => {
            let (lx, ly) = client_lparam_to_dip(hwnd, lparam);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_mouse_dblclick(hwnd, lx, ly);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_RBUTTONDOWN => {
            let (lx, ly) = client_lparam_to_dip(hwnd, lparam);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_right_mouse_down(hwnd, lx, ly);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let (lx, ly) = client_lparam_to_dip(hwnd, lparam);
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut guard) = global_studio_preview().try_lock()
                && guard.handle_mouse_move(hwnd, lx, ly)
            {
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_mouse_up(hwnd);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.hovered_part = HoverPart::None;
                guard.hover_timeline_sec = None;
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let delta = signed_hi_word(wparam.0 as isize);
            let sx = signed_lo_word(lparam.0);
            let sy = signed_hi_word(lparam.0);
            let mut pt = POINT { x: sx, y: sy };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let s = get_hwnd_dpi_scale(hwnd);
            let lx = pt.x as f32 / s;
            let ly = pt.y as f32 / s;
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_mouse_wheel(hwnd, lx, ly, delta);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_KEYDOWN => {
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_key_down(hwnd, wparam.0 as u32);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_CHAR => {
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.handle_char_input(wparam.0 as u32);
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_CLOSE => {
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.request_close();
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_DESTROY => unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_PLAYBACK_ID);
            let _ = KillTimer(Some(hwnd), TIMER_STABILITY_ID);
            release_studio_gpu_resources_for_hwnd(hwnd.0 as usize);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                guard.playing = false;
                guard.visible = false;
                guard.audio_player.close();
                guard.hwnd_raw = 0;
            }
            mark_window_hidden("studio_preview_window", hwnd, now_ms());
            LRESULT(0)
        },

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn client_lparam_to_dip(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let s = get_hwnd_dpi_scale(hwnd);
    let px = signed_lo_word(lparam.0) as f32;
    let py = signed_hi_word(lparam.0) as f32;
    (px / s, py / s)
}

// ── 窗口交互逻辑 ───────────────────────────────────────────────────────────────

impl StudioPreviewWindow {
    pub(crate) fn current_hit_layout(&self, hwnd: HWND) -> StudioHitLayout {
        let s = get_hwnd_dpi_scale(hwnd);
        let mut cr = RECT::default();
        let (cw, ch) = if !hwnd.is_invalid() && unsafe { GetClientRect(hwnd, &mut cr).is_ok() } {
            (
                ((cr.right - cr.left).max(640) as f32) / s,
                ((cr.bottom - cr.top).max(480) as f32) / s,
            )
        } else {
            (
                (self.window_rect.width().max(1020) as f32) / s,
                (self.window_rect.height().max(650) as f32) / s,
            )
        };
        let snap = self.to_snapshot();
        compute_studio_hit_layout_with_scroll(cw, ch, &snap, self.drawer_scroll_y)
    }

    pub(crate) fn request_close(&mut self) {
        if !self.has_unsaved_edits || self.should_bypass_close_dialog() {
            if let Some(ref dir) = self.last_recovery_dir {
                StudioSessionStore::clear_recovery_directory(dir);
            }
            self.close_window();
        } else {
            self.close_confirm_open = true;
        }
    }

    pub(crate) fn on_playback_timer_tick(&mut self) {
        let now = now_ms();
        let dt = if self.last_tick_ms == 0 {
            0.016
        } else {
            safe_clamp_f64((now.saturating_sub(self.last_tick_ms)) as f64 / 1000.0, 0.004, 0.1)
        };
        self.last_tick_ms = now;

        if self.preparing_session
            && !self.raw_video_path.is_empty()
            && std::fs::metadata(&self.raw_video_path)
                .map(|m| m.len() >= 1024)
                .unwrap_or(false)
        {
            self.preparing_session = false;
            self.sync_window_title();
            let gen_tok = self.generation_token.load(Ordering::Acquire);
            self.bg_loader_handle = spawn_background_media_loader(
                self.raw_video_path.clone(),
                self.source_width,
                self.source_height,
                gen_tok,
                std::sync::Arc::clone(&self.generation_token),
                std::sync::Arc::clone(&self.pending_worker_events),
                self.hwnd_raw,
            );
            let _ = self.render_preview_window();
        }

        if self.playing {
            let dur = self.decoder.duration_sec.max(0.5);
            let mut next = self.playhead_sec + dt * self.playback_speed;
            if next >= dur {
                if self.loop_playback {
                    next = 0.0;
                    self.audio_player
                        .sync_playback(true, next, self.playback_speed as f32, true);
                } else {
                    next = dur;
                    self.playing = false;
                    self.audio_player
                        .sync_playback(false, next, self.playback_speed as f32, false);
                }
            } else {
                self.audio_player
                    .sync_playback(true, next, self.playback_speed as f32, false);
            }
            self.playhead_sec = next;
            let _ = self.decoder.decode_frame_at_sec(self.playhead_sec);
            let _ = self.render_preview_window();
        }
    }

    pub(crate) fn on_stability_timer_tick(&mut self) {
        let now = now_ms();
        if self.recovery_tracker.poll_reached_stability(now)
            && let Some(ref dir) = self.last_recovery_dir
        {
            let epoch_sec = (now / 1000) as i64;
            let _ = StudioSessionStore::mark_recovery_stable_in_dir(dir, epoch_sec);
            self.recovery_poison_warning.clear();
        }
    }

    pub(crate) fn drain_worker_events(&mut self) {
        let events: Vec<WorkerWakeEvent> = {
            let mut q = self
                .pending_worker_events
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *q)
        };
        let cur_gen = self.generation_token.load(Ordering::Acquire);
        for ev in events {
            match ev {
                WorkerWakeEvent::MediaDecoded {
                    generation,
                    duration_ms,
                    width,
                    height,
                    thumbnails,
                    waveform_peaks,
                    audio_pcm,
                } => {
                    if generation != cur_gen {
                        continue;
                    }
                    self.preparing_session = false;
                    if width >= 16 && height >= 16 {
                        self.source_width = width;
                        self.source_height = height;
                    }
                    self.decoder.duration_sec = (duration_ms as f64 / 1000.0).max(0.5);
                    self.decoder.has_real_video = true;
                    self.decoder.waveform_peaks = waveform_peaks.clone();
                    self.timeline.audio_waveform_peaks = waveform_peaks;
                    self.decoder.thumbnails = thumbnails
                        .into_iter()
                        .map(|(timestamp_sec, w, h, bgra)| super::video_decoder::ThumbnailEntry {
                            timestamp_sec,
                            width: w,
                            height: h,
                            bgra,
                        })
                        .collect();
                    if let Some(pcm) = audio_pcm {
                        let ok = self.audio_player.open_pcm_stream(
                            pcm.sample_rate,
                            pcm.channels,
                            pcm.samples_f32,
                        );
                        self.decoder.has_audio_stream = ok;
                        self.audio_player.set_volume(self.preview_volume);
                        self.audio_player.set_muted(self.preview_muted);
                    }
                    self.ensure_default_clip();
                    self.sync_window_title();
                }
                WorkerWakeEvent::ShellDialogPicked {
                    generation,
                    target,
                    path,
                } => {
                    if generation != cur_gen {
                        continue;
                    }
                    match target {
                        ShellPickTarget::CustomBackdrop => {
                            self.render_config.custom_background_path = path;
                            self.has_unsaved_edits = true;
                        }
                        ShellPickTarget::WatermarkLogo => {
                            self.render_config.watermark.image_path_utf8 = path;
                            self.render_config.watermark.enabled = true;
                            self.has_unsaved_edits = true;
                        }
                        ShellPickTarget::ExportFolder => {
                            self.export_dir = path;
                        }
                    }
                }
                WorkerWakeEvent::ExportFinished {
                    generation,
                    success,
                    canceled,
                    output_path,
                    file_bytes,
                    error,
                } => {
                    if generation != cur_gen {
                        continue;
                    }
                    let err_low = error.trim().to_ascii_lowercase();
                    let is_canceled = canceled
                        || (!success && matches!(err_low.as_str(), "canceled" | "cancelled"));
                    if is_canceled {
                        self.export_active = false;
                        self.export_percent = 0.0;
                        self.export_progress = t3k_capture_record::ExportProgressState::Canceled;
                        self.export_stage_text.clear();
                        self.export_completed_card = false;
                        self.export_toast_text.clear();
                    } else {
                        self.export_active = false;
                        self.export_percent = if success { 100.0 } else { 0.0 };
                        self.export_progress = if success {
                            t3k_capture_record::ExportProgressState::DoneOk
                        } else {
                            t3k_capture_record::ExportProgressState::DoneFail
                        };
                        if success {
                            self.export_result_path = output_path;
                            self.export_result_bytes = file_bytes;
                            self.has_unsaved_edits = false;
                            if self.export_auto_close {
                                self.finish_exported_session_and_close();
                            } else {
                                self.export_modal_open = true;
                                self.export_completed_card = true;
                            }
                        } else {
                            self.export_toast_text = if error.is_empty() {
                                OverlayI18n::global().tr("导出失败，请重试", "Export failed")
                            } else {
                                error
                            };
                        }
                    }
                }
            }
        }
    }

    fn handle_right_mouse_down(&mut self, hwnd: HWND, lx: f32, ly: f32) {
        if self.export_modal_open || self.export_active || self.close_confirm_open {
            return;
        }
        let lo = self.current_hit_layout(hwnd);
        let Some(hit) = hit_test_timeline(&lo.timeline, lx, ly) else {
            return;
        };
        match hit {
            HoverPart::TimelineAnnotSeg(idx) if idx < self.timeline.annotations.len() => {
                self.push_undo_snapshot();
                self.timeline.annotations.remove(idx);
                self.selected_annot_idx = None;
                self.inline_edit.cancel();
                self.has_unsaved_edits = true;
            }
            HoverPart::TimelineZoomSeg(idx) if idx < self.timeline.zoom_segments.len() => {
                self.push_undo_snapshot();
                self.timeline.zoom_segments.remove(idx);
                self.selected_zoom_idx = None;
                self.has_unsaved_edits = true;
            }
            HoverPart::TimelineClip(idx)
                if self.video_clips.len() > 1 && idx < self.video_clips.len() =>
            {
                self.push_undo_snapshot();
                self.video_clips.remove(idx);
                self.selected_clip_idx = Some(idx.min(self.video_clips.len() - 1));
                self.sync_cut_segments_from_video_clips();
                self.has_unsaved_edits = true;
            }
            _ => {}
        }
    }

    fn handle_mouse_down(&mut self, hwnd: HWND, lx: f32, ly: f32) {
        let lo = self.current_hit_layout(hwnd);
        self.inline_edit.cancel();

        if let Some(HoverPart::ModalControl(idx)) = hit_test_modal(&lo.modal, lx, ly) {
            if let Some(ctrl) = lo.modal.controls.get(idx).cloned()
                && ctrl.enabled
            {
                self.execute_modal_action(ctrl.action);
            }
            return;
        }
        if self.export_modal_open || self.close_confirm_open {
            return;
        }

        if let Some(hp) = hit_test_header(&lo.header, lx, ly) {
            match hp {
                HoverPart::HeaderClose => self.request_close(),
                HoverPart::HeaderMaximize => self.toggle_maximize_restore(hwnd),
                HoverPart::HeaderMinimize => unsafe {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                },
                HoverPart::HeaderExport => {
                    self.export_modal_open = true;
                    self.export_completed_card = false;
                    self.export_toast_text.clear();
                }
                HoverPart::HeaderKeepRaw => {
                    self.keep_raw_on_close = !self.keep_raw_on_close;
                }
                HoverPart::HeaderRawMode => {
                    self.raw_mode_preview = !self.raw_mode_preview;
                }
                _ => {}
            }
            return;
        }

        if let Some(HoverPart::DrawerControl(idx)) = hit_test_drawer(&lo.drawer, lx, ly)
            && let Some(ctrl) = lo.drawer.controls.get(idx).cloned()
        {
            self.execute_drawer_action(hwnd, ctrl.action, ctrl.rect, lx);
            return;
        }

        if let Some(tp) = hit_test_timeline(&lo.timeline, lx, ly) {
            self.execute_timeline_hit(hwnd, &lo, tp, lx);
            return;
        }

        if hit_rect(lo.canvas_rect, lx, ly) {
            self.handle_stage_mouse_down(hwnd, &lo, lx, ly);
        }
    }

    fn handle_mouse_dblclick(&mut self, hwnd: HWND, lx: f32, ly: f32) {
        let lo = self.current_hit_layout(hwnd);
        if ly <= HEADER_HEIGHT_DIP
            && hit_test_header(&lo.header, lx, ly).is_none()
            && !self.export_modal_open
            && !self.close_confirm_open
        {
            self.toggle_maximize_restore(hwnd);
            return;
        }
        if hit_rect(lo.timeline.track_z1_rect, lx, ly) {
            self.playhead_sec = x_to_timeline_sec(
                lx,
                lo.timeline.lanes_rect,
                self.decoder.duration_sec,
                self.timeline_zoom,
                self.timeline_scroll_px,
            );
            self.add_zoom_at_playhead(0.5, 0.5);
            return;
        }
        if let Some(HoverPart::TimelineAnnotSeg(idx)) = hit_test_timeline(&lo.timeline, lx, ly)
            && let Some(ann) = self.timeline.annotations.get(idx)
            && is_text_like_annotation(ann.kind)
        {
            self.selected_annot_idx = Some(idx);
            self.active_drawer = DrawerTab::Annotations;
            self.drawer_collapsed = false;
            self.inline_edit
                .start(InlineEditTarget::AnnotationText(idx), ann.text.clone());
            return;
        }
        if hit_rect(lo.canvas_rect, lx, ly) {
            let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
            let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
            let nx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.0, 1.0);
            let ny = safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.0, 1.0);
            let cur_ms = (self.playhead_sec * 1000.0).round().max(0.0) as i64;
            if let Some((idx, txt)) = self
                .timeline
                .annotations
                .iter()
                .enumerate()
                .rev()
                .find_map(|(idx, ann)| {
                    let ax0 = ann.x0.min(ann.x1);
                    let ay0 = ann.y0.min(ann.y1);
                    let ax1 = ann.x0.max(ann.x1).max(ax0 + 0.08);
                    let ay1 = ann.y0.max(ann.y1).max(ay0 + 0.08);
                    (ann.enabled
                        && is_text_like_annotation(ann.kind)
                        && cur_ms >= ann.start_ms
                        && cur_ms <= ann.end_ms
                        && nx >= ax0
                        && nx <= ax1
                        && ny >= ay0
                        && ny <= ay1)
                        .then(|| (idx, ann.text.clone()))
                })
            {
                self.selected_annot_idx = Some(idx);
                self.active_drawer = DrawerTab::Annotations;
                self.drawer_collapsed = false;
                self.inline_edit
                    .start(InlineEditTarget::AnnotationText(idx), txt);
            }
        }
    }

    fn handle_mouse_move(&mut self, hwnd: HWND, lx: f32, ly: f32) -> bool {
        let lo = self.current_hit_layout(hwnd);
        match self.drag_state.clone() {
            DragState::None => {
                let next_hov = hit_test_modal(&lo.modal, lx, ly)
                    .or_else(|| hit_test_header(&lo.header, lx, ly))
                    .or_else(|| hit_test_drawer(&lo.drawer, lx, ly))
                    .or_else(|| hit_test_timeline(&lo.timeline, lx, ly))
                    .unwrap_or(HoverPart::None);

                let next_sec = if hit_rect(lo.timeline.lanes_rect, lx, ly)
                    && !self.export_modal_open
                    && !self.close_confirm_open
                {
                    Some(x_to_timeline_sec(
                        lx,
                        lo.timeline.lanes_rect,
                        self.decoder.duration_sec,
                        self.timeline_zoom,
                        self.timeline_scroll_px,
                    ))
                } else {
                    None
                };

                let changed = next_hov != self.hovered_part || next_sec != self.hover_timeline_sec;
                self.hovered_part = next_hov;
                self.hover_timeline_sec = next_sec;
                return changed;
            }
            DragState::ScrubTimeline => {
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                self.playhead_sec = sec;
                self.audio_player
                    .sync_playback(self.playing, self.playhead_sec, self.playback_speed as f32, true);
                let _ = self.decoder.decode_frame_at_sec(self.playhead_sec);
                return true;
            }
            DragState::TimelineZoomSlider => {
                let t = slider_ratio_in_rect(lo.timeline.zoom_slider_rect, lx);
                self.timeline_zoom = safe_clamp_f32(1.0 + t * 5.0, 1.0, 6.0);
                return true;
            }
            DragState::AvVolumeSlider => {
                let t = slider_ratio_in_rect(lo.timeline.av_volume_slider, lx);
                self.preview_volume = t;
                if t > 0.02 && self.preview_muted {
                    self.preview_muted = false;
                    self.audio_player.set_muted(false);
                }
                self.audio_player.set_volume(t);
                return true;
            }
            DragState::DrawerSlider(sid) => {
                if let Some(ctrl) = lo
                    .drawer
                    .controls
                    .iter()
                    .find(|c| c.action == DrawerAction::Slider(sid))
                {
                    let t = slider_ratio_in_rect(ctrl.rect, lx);
                    self.apply_slider_ratio(sid, t);
                    return true;
                }
            }
            DragState::ZoomSegMove { idx, grab_offset_ms } => {
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    let len = (seg.end_ms - seg.start_ms).max(200);
                    let ns = ((sec * 1000.0).round() as i64 - grab_offset_ms)
                        .clamp(0, (dur_ms - len).max(0));
                    seg.start_ms = ns;
                    seg.end_ms = (ns + len).min(dur_ms);
                    return true;
                }
            }
            DragState::ZoomSegLeft { idx } => {
                let ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    seg.start_ms = ms.min(seg.end_ms - 250).max(0);
                    return true;
                }
            }
            DragState::ZoomSegRight { idx } => {
                let ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    seg.end_ms = ms.clamp(seg.start_ms + 250, dur_ms);
                    return true;
                }
            }
            DragState::AnnotSegMove { idx, grab_offset_ms } => {
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    let len = (ann.end_ms - ann.start_ms).max(200);
                    let ns = ((sec * 1000.0).round() as i64 - grab_offset_ms)
                        .clamp(0, (dur_ms - len).max(0));
                    ann.start_ms = ns;
                    ann.end_ms = (ns + len).min(dur_ms);
                    self.has_unsaved_edits = true;
                    return true;
                }
            }
            DragState::AnnotSegLeft { idx } => {
                let ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.start_ms = ms.min(ann.end_ms - 200).max(0);
                    self.has_unsaved_edits = true;
                    return true;
                }
            }
            DragState::AnnotSegRight { idx } => {
                let ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.end_ms = ms.clamp(ann.start_ms + 200, dur_ms);
                    self.has_unsaved_edits = true;
                    return true;
                }
            }
            DragState::ClipTrimLeft { idx } => {
                let ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                if let Some(c) = self.video_clips.get_mut(idx) {
                    c.src_start_ms = ms.min(c.src_end_ms - 200).max(0);
                    self.sync_cut_segments_from_video_clips();
                    return true;
                }
            }
            DragState::ClipTrimRight { idx } => {
                let ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(c) = self.video_clips.get_mut(idx) {
                    c.src_end_ms = ms.clamp(c.src_start_ms + 200, dur_ms);
                    self.sync_cut_segments_from_video_clips();
                    return true;
                }
            }
            DragState::StageAnnotMove {
                idx,
                offset_x,
                offset_y,
            } => {
                let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
                let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
                let nx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw - offset_x, 0.02, 0.90);
                let ny = safe_clamp_f32((ly - lo.canvas_rect.top) / ch - offset_y, 0.02, 0.90);
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    let w = ann.x1 - ann.x0;
                    let h = ann.y1 - ann.y0;
                    ann.x0 = nx;
                    ann.y0 = ny;
                    ann.x1 = safe_clamp_f32(nx + w, 0.04, 0.98);
                    ann.y1 = safe_clamp_f32(ny + h, 0.04, 0.98);
                    self.has_unsaved_edits = true;
                    return true;
                }
            }
            DragState::StageAnnotResizeStart { idx } => {
                let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
                let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
                let nx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.02, 0.96);
                let ny = safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.02, 0.96);
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.x0 = nx;
                    ann.y0 = ny;
                    self.has_unsaved_edits = true;
                    return true;
                }
            }
            DragState::StageAnnotResizeEnd { idx } => {
                let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
                let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
                let nx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.04, 0.98);
                let ny = safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.04, 0.98);
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.x1 = nx;
                    ann.y1 = ny;
                    self.has_unsaved_edits = true;
                    return true;
                }
            }
            DragState::StageZoomFocus { idx } => {
                let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
                let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
                let fx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.05, 0.95)
                    * (self.source_width.max(16) as f32);
                let fy = safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.05, 0.95)
                    * (self.source_height.max(16) as f32);
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    seg.focus_x = fx;
                    seg.focus_y = fy;
                    return true;
                }
            }
            DragState::StageWatermarkMove => {
                let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
                let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
                self.render_config.watermark.anchor = 4;
                self.render_config.watermark.custom_norm_x =
                    safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.04, 0.96);
                self.render_config.watermark.custom_norm_y =
                    safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.04, 0.96);
                return true;
            }
        }
        false
    }

    fn handle_mouse_up(&mut self, _hwnd: HWND) {
        if self.drag_state != DragState::None {
            self.drag_state = DragState::None;
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    fn handle_mouse_wheel(&mut self, hwnd: HWND, lx: f32, ly: f32, delta: i32) {
        if self.export_modal_open || self.close_confirm_open {
            return;
        }
        let lo = self.current_hit_layout(hwnd);
        if hit_rect(lo.timeline.panel_rect, lx, ly) {
            if is_ctrl_down() {
                let step = if delta > 0 { 0.35 } else { -0.35 };
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom + step, 1.0, 6.0);
            } else {
                let lanes_w = (lo.timeline.lanes_rect.right - lo.timeline.lanes_rect.left).max(1.0);
                let max_scroll = (lanes_w * (self.timeline_zoom - 1.0)).max(0.0);
                if max_scroll > 1.0 {
                    let step = if delta > 0 { -60.0 } else { 60.0 };
                    self.timeline_scroll_px =
                        safe_clamp_f32(self.timeline_scroll_px + step, 0.0, max_scroll);
                } else {
                    self.step_frame(if delta > 0 { -2 } else { 2 });
                }
            }
        } else if !self.drawer_collapsed && hit_rect(lo.drawer.drawer_rect, lx, ly) {
            if lo.drawer.content_max_scroll > 0.5 {
                let step = if delta > 0 { -42.0 } else { 42.0 };
                self.drawer_scroll_y = safe_clamp_f32(
                    self.drawer_scroll_y + step,
                    0.0,
                    lo.drawer.content_max_scroll,
                );
            }
        } else if hit_rect(lo.stage_rect, lx, ly) {
            self.adjust_zoom_factor_delta(if delta > 0 { 0.1 } else { -0.1 });
        }
    }

    pub(super) fn execute_modal_action(&mut self, action: ModalAction) {
        let i18n = OverlayI18n::global();
        match action {
            ModalAction::CloseExportModal => {
                if self.export_active {
                    self.cancel_active_export_async();
                }
                self.export_modal_open = false;
                self.export_completed_card = false;
                self.inline_edit.cancel();
            }
            ModalAction::EditFilename => {
                self.inline_edit
                    .start(InlineEditTarget::ExportFilename, self.export_name.clone());
            }
            ModalAction::BrowseSaveDir => {
                self.request_shell_dialog_async(ShellPickTarget::ExportFolder);
            }
            ModalAction::SelectFormat(fmt) => {
                if fmt == StudioExportFormat::WebmVp9 {
                    self.export_toast_text = i18n.tr(
                        "当前版本暂不支持 WebM VP9 导出",
                        "WebM VP9 export is unavailable in this build",
                    );
                } else {
                    self.export_opts.format = fmt;
                    self.export_toast_text.clear();
                }
            }
            ModalAction::SelectResolution(res) => self.export_opts.resolution = res,
            ModalAction::SelectFps(fps) => self.export_opts.fps = fps,
            ModalAction::SelectQuality(q) => self.export_opts.quality = q,
            ModalAction::ToggleGifProgressBar => {
                self.export_opts.gif_show_progress_bar = !self.export_opts.gif_show_progress_bar;
            }
            ModalAction::ToggleGifNoLoop => {
                self.export_opts.gif_loop_count =
                    if self.export_opts.gif_loop_count == 1 { 0 } else { 1 };
            }
            ModalAction::ToggleSavePrefs => self.export_save_prefs = !self.export_save_prefs,
            ModalAction::ToggleAutoClose => self.export_auto_close = !self.export_auto_close,
            ModalAction::StartExport => {
                let _ = self.start_async_export();
            }
            ModalAction::DeliveryCopyFile
            | ModalAction::DeliveryOpenFile
            | ModalAction::DeliveryShowInFolder
            | ModalAction::DeliveryExportAnother
            | ModalAction::DeliveryDoneClose => {
                self.perform_delivery_action(action);
            }
            ModalAction::CloseConfirmCancel => self.close_confirm_open = false,
            ModalAction::CloseConfirmDiscard => {
                self.close_confirm_open = false;
                self.has_unsaved_edits = false;
                if let Some(ref dir) = self.last_recovery_dir {
                    StudioSessionStore::clear_recovery_directory(dir);
                }
                self.close_window();
            }
            ModalAction::CloseConfirmSaveExit => {
                self.close_confirm_open = false;
                self.export_modal_open = true;
            }
            ModalAction::CloseConfirmToggleSkip => {
                self.skip_studio_next_time = !self.skip_studio_next_time;
            }
        }
    }

    pub(super) fn execute_drawer_action(
        &mut self,
        hwnd: HWND,
        action: DrawerAction,
        ctrl_rect: D2D_RECT_F,
        lx: f32,
    ) {
        match action {
            DrawerAction::RailTab(tab) => {
                if self.active_drawer == tab {
                    self.drawer_collapsed = !self.drawer_collapsed;
                } else {
                    self.active_drawer = tab;
                    self.drawer_collapsed = false;
                    self.drawer_scroll_y = 0.0;
                }
            }
            DrawerAction::ToggleCollapse => self.drawer_collapsed = !self.drawer_collapsed,
            DrawerAction::Aspect(a) => {
                self.render_config.aspect_ratio = a;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ToggleAutoFrame => {
                self.render_config.auto_frame_enabled = !self.render_config.auto_frame_enabled;
                self.has_unsaved_edits = true;
            }
            DrawerAction::Slider(sid) => {
                let t = slider_ratio_in_rect(ctrl_rect, lx);
                self.apply_slider_ratio(sid, t);
                self.drag_state = DragState::DrawerSlider(sid);
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            DrawerAction::CycleBorderColor => {
                const BORDER_COLORS: [&str; 5] =
                    ["#FFFFFF", "#E2E8F0", "#38BDF8", "#10B981", "#111827"];
                let pos = BORDER_COLORS
                    .iter()
                    .position(|&c| c.eq_ignore_ascii_case(&self.render_config.inset_border_color_hex))
                    .map(|i| (i + 1) % BORDER_COLORS.len())
                    .unwrap_or(0);
                self.render_config.inset_border_color_hex = BORDER_COLORS[pos].to_string();
                self.has_unsaved_edits = true;
            }
            DrawerAction::BackdropCat(cat) => self.backdrop_category = cat,
            DrawerAction::SelectBackdropPreset(id) => {
                let key = BACKDROP_CATALOG
                    .get(id)
                    .map(|p| p.key)
                    .unwrap_or("mesh_champagne_gold");
                self.render_config.background_preset_key = key.to_string();
                self.render_config.custom_background_path.clear();
                self.has_unsaved_edits = true;
            }
            DrawerAction::PickCustomBackdrop => {
                self.request_shell_dialog_async(ShellPickTarget::CustomBackdrop);
            }
            DrawerAction::ZoomMode(m) => {
                self.render_config.zoom_mode = m;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ZoomPreset(p) => {
                self.render_config.apply_zoom_preset(p);
                self.has_unsaved_edits = true;
            }
            DrawerAction::ToggleLockCameraWhileZoomed => {
                self.render_config.lock_camera_while_zoomed =
                    !self.render_config.lock_camera_while_zoomed;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ToggleMotionBlur => {
                self.render_config.motion_blur_enabled = !self.render_config.motion_blur_enabled;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ToggleSmoothCursor => {
                self.render_config.smooth_cursor_enabled =
                    !self.render_config.smooth_cursor_enabled;
                self.has_unsaved_edits = true;
            }
            DrawerAction::CursorScale(sc) => {
                self.render_config.cursor_scale = sc;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ToggleCursorHalo => {
                self.render_config.cursor_highlight_halo =
                    !self.render_config.cursor_highlight_halo;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ToggleClickRipple => {
                self.render_config.show_click_ripple = !self.render_config.show_click_ripple;
                self.has_unsaved_edits = true;
            }
            DrawerAction::ClickEffect(ef) => {
                self.render_config.click_effect_style = ef;
                self.has_unsaved_edits = true;
            }
            DrawerAction::SelectAnnotTool(kind) => {
                self.active_annot_tool = kind;
                if matches!(kind, StudioAnnotationKind::Text | StudioAnnotationKind::StepBadge) {
                    self.add_annotation_at_playhead(kind, 0.36, 0.38, 0.24, 0.14);
                }
            }
            DrawerAction::SelectAnnotColor(argb) => {
                self.active_annot_color = argb;
                if let Some(ai) = self.selected_annot_idx
                    && let Some(item) = self.timeline.annotations.get_mut(ai)
                {
                    item.color_hex = hex_from_argb(argb);
                    self.has_unsaved_edits = true;
                }
            }
            DrawerAction::EditAnnotText => {
                if let Some(ai) = self.selected_annot_idx
                    && let Some(item) = self.timeline.annotations.get(ai)
                {
                    self.inline_edit
                        .start(InlineEditTarget::AnnotationText(ai), item.text.clone());
                } else {
                    self.add_annotation_at_playhead(
                        StudioAnnotationKind::Text,
                        0.32,
                        0.40,
                        0.32,
                        0.12,
                    );
                    if let Some(ai) = self.selected_annot_idx {
                        let txt = self.timeline.annotations[ai].text.clone();
                        self.inline_edit
                            .start(InlineEditTarget::AnnotationText(ai), txt);
                    }
                }
            }
            DrawerAction::ToggleAudioMute => self.toggle_preview_mute(),
            DrawerAction::ToggleAutoCaptions => {
                self.render_config.auto_captions_enabled =
                    !self.render_config.auto_captions_enabled;
                if self.render_config.auto_captions_enabled && self.timeline.captions.is_empty() {
                    self.push_undo_snapshot();
                    self.timeline.captions.push(StudioCaptionSegment {
                        start_ms: 0,
                        end_ms: (self.decoder.duration_sec * 1000.0).round() as i64,
                        text: OverlayI18n::global().tr("自动字幕已启用", "Auto captions enabled"),
                    });
                }
            }
            DrawerAction::ToggleWatermark => {
                self.render_config.watermark.enabled = !self.render_config.watermark.enabled;
                self.has_unsaved_edits = true;
            }
            DrawerAction::WatermarkMode(m) => {
                self.render_config.watermark.enabled = true;
                self.render_config.watermark.mode = m as i32;
                if m == 1 && self.render_config.watermark.text_template.is_empty() {
                    self.render_config.watermark.text_template = "Tools3000 {date}".to_string();
                } else if m == 2 && self.render_config.watermark.text_template.is_empty() {
                    self.render_config.watermark.text_template = "{user} · CONFIDENTIAL".to_string();
                }
                self.has_unsaved_edits = true;
            }
            DrawerAction::PickWatermarkLogo => {
                self.request_shell_dialog_async(ShellPickTarget::WatermarkLogo);
            }
            DrawerAction::WatermarkAnchor(a) => {
                self.render_config.watermark.anchor = a as i32;
                let (xr, yr) = match a {
                    0 => (0.06, 0.06),
                    1 => (0.94, 0.06),
                    2 => (0.06, 0.94),
                    3 => (0.94, 0.94),
                    _ => (0.50, 0.50),
                };
                self.render_config.watermark.custom_norm_x = xr;
                self.render_config.watermark.custom_norm_y = yr;
                self.has_unsaved_edits = true;
            }
            DrawerAction::EditWatermarkText => {
                self.inline_edit.start(
                    InlineEditTarget::WatermarkText,
                    self.render_config.watermark.text_template.clone(),
                );
            }
            DrawerAction::InsertWatermarkToken(ti) => {
                self.render_config.watermark.enabled = true;
                if self.render_config.watermark.mode == 0 {
                    self.render_config.watermark.mode = 1;
                }
                let tok = match ti {
                    0 => "{user}",
                    1 => "{host}",
                    2 => "{date}",
                    3 => "CONFIDENTIAL",
                    4 => "\n",
                    _ => "{user}@{host}\n{date}",
                };
                if ti == 5 {
                    self.render_config.watermark.text_template = tok.to_string();
                } else {
                    if !self.render_config.watermark.text_template.is_empty() && ti != 4 {
                        self.render_config.watermark.text_template.push(' ');
                    }
                    self.render_config.watermark.text_template.push_str(tok);
                }
                self.has_unsaved_edits = true;
            }
        }
    }

    fn apply_slider_ratio(&mut self, sid: SliderId, t: f32) {
        let t01 = safe_clamp_f32(t, 0.0, 1.0);
        match sid {
            SliderId::Padding => self.render_config.padding_ratio = t01 * 0.28,
            SliderId::BorderWidth => self.render_config.inset_border_width = t01 * 12.0,
            SliderId::CornerRadius => self.render_config.corner_radius = t01 * 48.0,
            SliderId::Shadow => self.render_config.shadow_intensity = t01,
            SliderId::BgBlur => self.render_config.background_blur = t01 * 40.0,
            SliderId::ZoomFactor => {
                let z = 1.25 + t01 * 1.75;
                self.render_config.default_zoom_factor = z;
                if let Some(zi) = self.selected_zoom_idx
                    && let Some(seg) = self.timeline.zoom_segments.get_mut(zi)
                {
                    seg.target_zoom = z;
                }
            }
            SliderId::ZoomPacing => self.render_config.zoom_pacing = t01,
            SliderId::AutoZoomSensitivity => self.render_config.auto_zoom_sensitivity = t01,
            SliderId::FocusDim => self.render_config.focus_spotlight_dim = t01 * 0.75,
            SliderId::AudioGain => self.audio_gain = t01 * 2.0,
            SliderId::MicGain => self.mic_gain = t01 * 2.0,
            SliderId::WatermarkScale => self.render_config.watermark.scale = 0.5 + t01 * 1.5,
            SliderId::WatermarkOpacity => self.render_config.watermark.opacity = t01,
        }
        self.has_unsaved_edits = true;
    }

    fn execute_timeline_hit(
        &mut self,
        hwnd: HWND,
        lo: &StudioHitLayout,
        tp: HoverPart,
        lx: f32,
    ) {
        match tp {
            HoverPart::TimelineAddMark => {
                self.active_drawer = DrawerTab::Annotations;
                self.drawer_collapsed = false;
                self.add_annotation_at_playhead(self.active_annot_tool, 0.30, 0.30, 0.32, 0.22);
            }
            HoverPart::TimelineAddZoom => {
                self.active_drawer = DrawerTab::Camera;
                self.drawer_collapsed = false;
                if self.render_config.zoom_mode == StudioZoomMode::None {
                    self.render_config.zoom_mode = StudioZoomMode::Zoom2D;
                }
                self.add_zoom_at_playhead(0.5, 0.5);
            }
            HoverPart::TimelineSplit => {
                let _ = self.split_at_playhead();
            }
            HoverPart::TimelineDelete => {
                let _ = self.delete_selected_item();
            }
            HoverPart::TimelineClipSpeed => self.cycle_selected_clip_speed(),
            HoverPart::TimelineUndo => {
                let _ = self.undo_timeline();
            }
            HoverPart::TimelineRedo => {
                let _ = self.redo_timeline();
            }
            HoverPart::TimelineJumpStart => {
                self.playhead_sec = 0.0;
                self.audio_player
                    .sync_playback(self.playing, 0.0, self.playback_speed as f32, true);
                let _ = self.decoder.decode_frame_at_sec(0.0);
            }
            HoverPart::TimelineStepBack => self.step_frame(-1),
            HoverPart::TimelinePlayPause => self.toggle_play(),
            HoverPart::TimelineStepFwd => self.step_frame(1),
            HoverPart::TimelineSpeed => self.cycle_playback_speed(),
            HoverPart::TimelineLoop => self.loop_playback = !self.loop_playback,
            HoverPart::TimelineZoomFit => {
                self.timeline_zoom = 1.0;
                self.timeline_scroll_px = 0.0;
            }
            HoverPart::TimelineZoomOut => {
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom - 0.5, 1.0, 6.0);
            }
            HoverPart::TimelineZoomIn => {
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom + 0.5, 1.0, 6.0);
            }
            HoverPart::TimelineZoomSlider => {
                let t = slider_ratio_in_rect(lo.timeline.zoom_slider_rect, lx);
                self.timeline_zoom = safe_clamp_f32(1.0 + t * 5.0, 1.0, 6.0);
                self.drag_state = DragState::TimelineZoomSlider;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineAvMute => self.toggle_preview_mute(),
            HoverPart::TimelineAvVolume => {
                let t = slider_ratio_in_rect(lo.timeline.av_volume_slider, lx);
                self.preview_volume = t;
                self.audio_player.set_volume(t);
                self.drag_state = DragState::AvVolumeSlider;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineZoomSeg(idx) => {
                self.selected_zoom_idx = Some(idx);
                self.selected_annot_idx = None;
                self.push_undo_snapshot();
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let start_ms = self
                    .timeline
                    .zoom_segments
                    .get(idx)
                    .map(|z| z.start_ms)
                    .unwrap_or(0);
                self.drag_state = DragState::ZoomSegMove {
                    idx,
                    grab_offset_ms: (sec * 1000.0).round() as i64 - start_ms,
                };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineZoomHandleL(idx) => {
                self.selected_zoom_idx = Some(idx);
                self.push_undo_snapshot();
                self.drag_state = DragState::ZoomSegLeft { idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineZoomHandleR(idx) => {
                self.selected_zoom_idx = Some(idx);
                self.push_undo_snapshot();
                self.drag_state = DragState::ZoomSegRight { idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineAnnotHandleL(idx) => {
                self.selected_annot_idx = Some(idx);
                self.selected_zoom_idx = None;
                self.push_undo_snapshot();
                self.drag_state = DragState::AnnotSegLeft { idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineAnnotHandleR(idx) => {
                self.selected_annot_idx = Some(idx);
                self.selected_zoom_idx = None;
                self.push_undo_snapshot();
                self.drag_state = DragState::AnnotSegRight { idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineAnnotSeg(idx) => {
                self.selected_annot_idx = Some(idx);
                self.selected_zoom_idx = None;
                self.push_undo_snapshot();
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let start_ms = self
                    .timeline
                    .annotations
                    .get(idx)
                    .map(|a| a.start_ms)
                    .unwrap_or(0);
                self.drag_state = DragState::AnnotSegMove {
                    idx,
                    grab_offset_ms: (sec * 1000.0).round() as i64 - start_ms,
                };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineClipHandleL(idx) => {
                self.ensure_default_clip();
                self.selected_clip_idx = Some(idx);
                self.push_undo_snapshot();
                self.drag_state = DragState::ClipTrimLeft { idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineClipHandleR(idx) => {
                self.ensure_default_clip();
                self.selected_clip_idx = Some(idx);
                self.push_undo_snapshot();
                self.drag_state = DragState::ClipTrimRight { idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineClip(idx) => {
                self.selected_clip_idx = Some(idx);
                self.selected_zoom_idx = None;
                self.selected_annot_idx = None;
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                self.playhead_sec = sec;
                self.audio_player
                    .sync_playback(self.playing, sec, self.playback_speed as f32, true);
                let _ = self.decoder.decode_frame_at_sec(sec);
                self.drag_state = DragState::ScrubTimeline;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineScrub => {
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.decoder.duration_sec,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                self.playhead_sec = sec;
                self.audio_player
                    .sync_playback(self.playing, sec, self.playback_speed as f32, true);
                let _ = self.decoder.decode_frame_at_sec(sec);
                self.drag_state = DragState::ScrubTimeline;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            _ => {}
        }
    }

    fn handle_stage_mouse_down(
        &mut self,
        hwnd: HWND,
        lo: &StudioHitLayout,
        lx: f32,
        ly: f32,
    ) {
        let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
        let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
        let nx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.02, 0.98);
        let ny = safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.02, 0.98);

        if self.active_drawer == DrawerTab::Camera
            && let Some(zi) = self.selected_zoom_idx
            && zi < self.timeline.zoom_segments.len()
        {
            self.push_undo_snapshot();
            self.timeline.zoom_segments[zi].focus_x = nx * (self.source_width.max(16) as f32);
            self.timeline.zoom_segments[zi].focus_y = ny * (self.source_height.max(16) as f32);
            self.drag_state = DragState::StageZoomFocus { idx: zi };
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        if self.active_drawer == DrawerTab::Watermark && self.render_config.watermark.enabled {
            self.render_config.watermark.anchor = 4;
            self.render_config.watermark.custom_norm_x = nx;
            self.render_config.watermark.custom_norm_y = ny;
            self.has_unsaved_edits = true;
            self.drag_state = DragState::StageWatermarkMove;
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        let cur_ms = (self.playhead_sec * 1000.0).round().max(0.0) as i64;
        // 优先检测已选中标注的起止/角点拖拽调节手柄（半径 10 DIP）
        if let Some(sel_idx) = self.selected_annot_idx
            && let Some(ann) = self.timeline.annotations.get(sel_idx)
            && ann.enabled
            && cur_ms >= ann.start_ms
            && cur_ms <= ann.end_ms
        {
            let hx0 = lo.canvas_rect.left + ann.x0 * cw;
            let hy0 = lo.canvas_rect.top + ann.y0 * ch;
            let hx1 = lo.canvas_rect.left + ann.x1 * cw;
            let hy1 = lo.canvas_rect.top + ann.y1 * ch;
            if (lx - hx0).hypot(ly - hy0) <= 11.0 {
                self.push_undo_snapshot();
                self.drag_state = DragState::StageAnnotResizeStart { idx: sel_idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                return;
            }
            if (lx - hx1).hypot(ly - hy1) <= 11.0 {
                self.push_undo_snapshot();
                self.drag_state = DragState::StageAnnotResizeEnd { idx: sel_idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                return;
            }
        }
        let hit_annot = self
            .timeline
            .annotations
            .iter()
            .enumerate()
            .rev()
            .find_map(|(idx, ann)| {
                let ax0 = ann.x0.min(ann.x1);
                let ay0 = ann.y0.min(ann.y1);
                let ax1 = ann.x0.max(ann.x1).max(ax0 + 0.08);
                let ay1 = ann.y0.max(ann.y1).max(ay0 + 0.08);
                (ann.enabled
                    && cur_ms >= ann.start_ms
                    && cur_ms <= ann.end_ms
                    && nx >= ax0
                    && nx <= ax1
                    && ny >= ay0
                    && ny <= ay1)
                    .then_some((idx, nx - ann.x0, ny - ann.y0))
            });
        if let Some((idx, offset_x, offset_y)) = hit_annot {
            self.selected_annot_idx = Some(idx);
            self.selected_zoom_idx = None;
            self.push_undo_snapshot();
            self.drag_state = DragState::StageAnnotMove {
                idx,
                offset_x,
                offset_y,
            };
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        if self.active_drawer == DrawerTab::Annotations {
            self.add_annotation_at_playhead(self.active_annot_tool, nx, ny, 0.22, 0.16);
        }
    }

    pub(crate) fn toggle_preview_mute(&mut self) {
        self.preview_muted = !self.preview_muted;
        self.audio_player.set_muted(self.preview_muted);
    }

    pub(crate) fn toggle_maximize_restore(&mut self, hwnd: HWND) {
        if hwnd.is_invalid() {
            return;
        }
        unsafe {
            let zoomed = IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            self.is_maximized = !zoomed;
        }
    }

    fn handle_key_down(&mut self, _hwnd: HWND, vk: u32) {
        const VK_BACK: u32 = 0x08;
        const VK_RETURN: u32 = 0x0D;
        const VK_ESCAPE: u32 = 0x1B;
        const VK_SPACE: u32 = 0x20;
        const VK_END: u32 = 0x23;
        const VK_HOME: u32 = 0x24;
        const VK_LEFT: u32 = 0x25;
        const VK_UP: u32 = 0x26;
        const VK_RIGHT: u32 = 0x27;
        const VK_DOWN: u32 = 0x28;
        const VK_DELETE: u32 = 0x2E;
        const VK_ADD: u32 = 0x6B;
        const VK_SUBTRACT: u32 = 0x6D;
        const VK_OEM_PLUS: u32 = 0xBB;
        const VK_OEM_MINUS: u32 = 0xBD;
        const VK_OEM_4: u32 = 0xDB;
        const VK_OEM_6: u32 = 0xDD;

        if self.inline_edit.target != InlineEditTarget::None {
            let ctrl = is_ctrl_down();
            match vk {
                VK_BACK => {
                    self.inline_edit.backspace();
                    self.commit_inline_buffer(false);
                }
                VK_DELETE => {
                    self.inline_edit.delete_forward();
                    self.commit_inline_buffer(false);
                }
                VK_LEFT => {
                    self.inline_edit.cursor_chars = self.inline_edit.cursor_chars.saturating_sub(1);
                }
                VK_RIGHT => {
                    let max_c = self.inline_edit.buffer.chars().count();
                    self.inline_edit.cursor_chars = (self.inline_edit.cursor_chars + 1).min(max_c);
                }
                VK_HOME => self.inline_edit.cursor_chars = 0,
                VK_END => self.inline_edit.cursor_chars = self.inline_edit.buffer.chars().count(),
                0x43 if ctrl => {
                    let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                        &self.inline_edit.buffer,
                    );
                }
                0x58 if ctrl => {
                    let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                        &self.inline_edit.buffer,
                    );
                    self.inline_edit.buffer.clear();
                    self.inline_edit.cursor_chars = 0;
                    self.commit_inline_buffer(false);
                }
                0x56 if ctrl => {
                    if let Some(clip) = read_unicode_text_from_clipboard() {
                        self.inline_edit.insert_str(&clip);
                        self.commit_inline_buffer(false);
                    }
                }
                VK_RETURN => {
                    self.commit_inline_buffer(true);
                }
                VK_ESCAPE => {
                    self.inline_edit.cancel();
                }
                _ => {}
            }
            return;
        }

        if self.close_confirm_open {
            match vk {
                VK_ESCAPE => self.close_confirm_open = false,
                VK_RETURN => {
                    self.close_confirm_open = false;
                    self.export_modal_open = true;
                }
                _ => {}
            }
            return;
        }

        if self.export_modal_open {
            let ctrl = is_ctrl_down();
            match vk {
                VK_ESCAPE => {
                    if self.export_active {
                        self.cancel_active_export_async();
                    }
                    self.export_modal_open = false;
                    self.export_completed_card = false;
                }
                0x43 if ctrl && self.export_completed_card && !self.export_result_path.is_empty() => {
                    let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                        &self.export_result_path,
                    );
                }
                VK_RETURN => {
                    if self.export_completed_card {
                        self.finish_exported_session_and_close();
                    } else if !self.export_active {
                        let _ = self.start_async_export();
                    }
                }
                _ => {}
            }
            return;
        }

        let ctrl = is_ctrl_down();
        let shift = is_shift_down();
        match vk {
            VK_SPACE => self.toggle_play(),
            0x53 => {
                let _ = self.split_at_playhead();
            }
            0x42 if ctrl => {
                let _ = self.split_at_playhead();
            }
            VK_DELETE | VK_BACK => {
                let _ = self.delete_selected_item();
            }
            0x5A if ctrl => {
                if shift {
                    let _ = self.redo_timeline();
                } else {
                    let _ = self.undo_timeline();
                }
            }
            0x59 if ctrl => {
                let _ = self.redo_timeline();
            }
            0x45 if ctrl => {
                self.export_modal_open = true;
                self.export_completed_card = false;
            }
            0x5A if !ctrl => {
                self.add_zoom_at_playhead(0.5, 0.5);
            }
            0x4D => self.toggle_preview_mute(),
            VK_HOME => {
                self.playhead_sec = 0.0;
                self.audio_player
                    .sync_playback(self.playing, 0.0, self.playback_speed as f32, true);
                let _ = self.decoder.decode_frame_at_sec(0.0);
            }
            VK_END => {
                let dur = self.decoder.duration_sec.max(0.5);
                self.playhead_sec = dur;
                self.audio_player
                    .sync_playback(self.playing, dur, self.playback_speed as f32, true);
                let _ = self.decoder.decode_frame_at_sec(dur);
            }
            VK_OEM_PLUS | VK_ADD if ctrl => {
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom + 0.5, 1.0, 6.0);
            }
            VK_OEM_MINUS | VK_SUBTRACT if ctrl => {
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom - 0.5, 1.0, 6.0);
            }
            0x30 if ctrl => {
                self.timeline_zoom = 1.0;
                self.timeline_scroll_px = 0.0;
            }
            VK_LEFT => self.step_frame(if shift { -15 } else { -1 }),
            VK_RIGHT => self.step_frame(if shift { 15 } else { 1 }),
            VK_OEM_4 => self.jump_to_keyframe(false),
            VK_OEM_6 => self.jump_to_keyframe(true),
            VK_UP => self.adjust_zoom_factor_delta(0.15),
            VK_DOWN => self.adjust_zoom_factor_delta(-0.15),
            VK_RETURN if ctrl => {
                self.export_modal_open = true;
                self.export_completed_card = false;
            }
            VK_ESCAPE => self.request_close(),
            _ => {}
        }
    }

    fn handle_char_input(&mut self, ch_code: u32) {
        if self.inline_edit.target == InlineEditTarget::None {
            return;
        }
        if ch_code < 0x20 || ch_code == 0x7F {
            return;
        }
        if let Some(ch) = char::from_u32(ch_code) {
            let mut s = [0u8; 4];
            self.inline_edit.insert_str(ch.encode_utf8(&mut s));
            self.commit_inline_buffer(false);
        }
    }

    fn commit_inline_buffer(&mut self, close_editor: bool) {
        match self.inline_edit.target {
            InlineEditTarget::None => {}
            InlineEditTarget::WatermarkText => {
                self.render_config.watermark.text_template = self.inline_edit.buffer.clone();
                if self.render_config.watermark.mode == 0 {
                    self.render_config.watermark.mode = 1;
                }
                self.render_config.watermark.enabled = true;
                self.has_unsaved_edits = true;
            }
            InlineEditTarget::ExportFilename => {
                self.export_name = self.inline_edit.buffer.clone();
            }
            InlineEditTarget::AnnotationText(idx) => {
                if let Some(item) = self.timeline.annotations.get_mut(idx) {
                    item.text = self.inline_edit.buffer.clone();
                    self.has_unsaved_edits = true;
                }
            }
        }
        if close_editor {
            self.inline_edit.cancel();
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_text_like_annotation(kind: StudioAnnotationKind) -> bool {
    matches!(
        kind,
        StudioAnnotationKind::Text
            | StudioAnnotationKind::TextPlain
            | StudioAnnotationKind::TextBubble
            | StudioAnnotationKind::TextDashed
            | StudioAnnotationKind::TextNeon
            | StudioAnnotationKind::StepBadge
    )
}

fn read_unicode_text_from_clipboard() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let res = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let hmem = windows::Win32::Foundation::HGLOBAL(h.0);
            let ptr = GlobalLock(hmem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 4096 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let txt = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hmem);
            Some(txt)
        });
        let _ = CloseClipboard();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_right_click_deletes_zoom_segment_with_undo_support() {
        let mut win = StudioPreviewWindow::default();
        win.decoder.duration_sec = 4.0;
        win.add_zoom_at_playhead(0.5, 0.5);
        assert_eq!(win.timeline.zoom_segments.len(), 1);
        let lo = win.current_hit_layout(HWND::default());
        let zrect = lo.timeline.zoom_rects[0].rect;
        let cx = (zrect.left + zrect.right) * 0.5;
        let cy = (zrect.top + zrect.bottom) * 0.5;
        win.handle_right_mouse_down(HWND::default(), cx, cy);
        assert!(win.timeline.zoom_segments.is_empty());
        assert!(win.undo_timeline());
        assert_eq!(win.timeline.zoom_segments.len(), 1);
    }
}

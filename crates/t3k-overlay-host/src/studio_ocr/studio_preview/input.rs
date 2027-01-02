//! 演播室无边框 Win32 消息路由、E2E 命中测试、鼠标拖拽与全快捷键交互。

use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use t3k_capture_record::{
    STUDIO_BACKDROP_PRESETS, StudioAnnotationKind, StudioSessionStore, StudioTimelineAnalyzer,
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
    VK_CONTROL, VK_MENU, VK_SHIFT,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetCursorPos, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW,
    IDC_HAND, IDC_SIZEALL, IDC_SIZENWSE, IDC_SIZEWE, IsZoomed, KillTimer, LoadCursorW, MINMAXINFO,
    MNC_CLOSE,
    NCCALCSIZE_PARAMS, SC_CONTEXTHELP, SC_KEYMENU, SW_MINIMIZE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowPos, ShowWindow, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_GETMINMAXINFO, WM_HELP,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCPAINT, WM_PAINT,
    WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_THEMECHANGED,
    WM_TIMER,
};

use crate::overlay_i18n::OverlayI18n;
use crate::render::frame_pacer::{
    DEFAULT_MAX_MOUSEMOVE_COALESCE, InteractiveFramePacer, coalesce_pending_mouse_moves,
};
use crate::surface_host::mark_window_hidden;

const TIMER_STUDIO_PACING_TAIL_ID: usize = 9003;

thread_local! {
    static STUDIO_PREVIEW_PACER: RefCell<InteractiveFramePacer> =
        RefCell::new(InteractiveFramePacer::new());
}
use crate::theme_sync::{
    OverlayThemeHub, apply_overlay_rounded_corners, handle_overlay_nc_message,
};

use super::drawers::{DrawerAction, DrawerTab, SliderId, hit_test_drawer};
use super::export_ui::{ModalAction, copy_file_hdrop_to_clipboard, hit_test_modal};
use super::frame_prefetch::{STUDIO_HIRES_UPGRADE_IDLE_MS, StudioFramePrefetcher};
pub(crate) use super::inline_edit::{InlineTextEditState, estimate_char_index_at_x};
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

fn find_active_inline_edit_rect(
    target: InlineEditTarget,
    lo: &StudioHitLayout,
) -> Option<D2D_RECT_F> {
    match target {
        InlineEditTarget::None => None,
        InlineEditTarget::ExportFilename => lo
            .modal
            .controls
            .iter()
            .find(|c| c.action == ModalAction::EditFilename)
            .map(|c| c.rect),
        InlineEditTarget::WatermarkText => lo
            .drawer
            .controls
            .iter()
            .find(|c| c.action == DrawerAction::EditWatermarkText)
            .map(|c| c.rect),
        InlineEditTarget::AnnotationText(_) => lo
            .drawer
            .controls
            .iter()
            .find(|c| c.action == DrawerAction::EditAnnotText)
            .map(|c| c.rect),
    }
}

pub(crate) fn get_hwnd_dpi_scale(hwnd: HWND) -> f32 {
    if hwnd.is_invalid() {
        return 1.0;
    }
    // dpi-ssot: Direct2D RenderTarget physical DPI & WM_* lparam-to-DIP coordinate conversion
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

pub(super) fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

pub(super) fn is_shift_down() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

pub(super) fn is_alt_down() -> bool {
    unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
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
            let base_min_x = (1020.0 * s).round() as i32;
            let base_min_y = (650.0 * s).round() as i32;
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !mon.is_invalid() && GetMonitorInfoW(mon, &mut mi).as_bool() {
                let work_w = (mi.rcWork.right - mi.rcWork.left).max(400);
                let work_h = (mi.rcWork.bottom - mi.rcWork.top).max(320);
                mmi.ptMinTrackSize.x = base_min_x.min((work_w as f32 * 0.92).round() as i32);
                mmi.ptMinTrackSize.y = base_min_y.min((work_h as f32 * 0.92).round() as i32);
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = work_w;
                mmi.ptMaxSize.y = work_h;
            } else {
                mmi.ptMinTrackSize.x = base_min_x;
                mmi.ptMinTrackSize.y = base_min_y;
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
            STUDIO_PREVIEW_PACER
                .with(|p| p.borrow_mut().on_paint_started(hwnd, TIMER_STUDIO_PACING_TAIL_ID));
            let _ = ValidateRect(Some(hwnd), None);
            if let Ok(mut guard) = global_studio_preview().try_lock() {
                let _ = guard.render_preview_window();
            }
            LRESULT(0)
        },

        WM_TIMER => {
            let timer_id = wparam.0;
            if timer_id == TIMER_STUDIO_PACING_TAIL_ID {
                STUDIO_PREVIEW_PACER
                    .with(|p| p.borrow_mut().on_tail_timer(hwnd, TIMER_STUDIO_PACING_TAIL_ID));
                return LRESULT(0);
            }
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
            let (_latest_w, latest_l) =
                coalesce_pending_mouse_moves(hwnd, wparam, lparam, DEFAULT_MAX_MOUSEMOVE_COALESCE);
            let (lx, ly) = client_lparam_to_dip(hwnd, latest_l);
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
                STUDIO_PREVIEW_PACER.with(|p| {
                    p.borrow_mut()
                        .request_invalidate(hwnd, TIMER_STUDIO_PACING_TAIL_ID, false);
                });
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
            STUDIO_PREVIEW_PACER
                .with(|p| p.borrow_mut().reset(hwnd, TIMER_STUDIO_PACING_TAIL_ID));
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
            if self.frame_prefetcher.is_none() {
                self.frame_prefetcher = StudioFramePrefetcher::spawn(
                    self.raw_video_path.clone(),
                    self.source_width,
                    self.source_height,
                    gen_tok,
                    std::sync::Arc::clone(&self.generation_token),
                    std::sync::Arc::clone(&self.pending_worker_events),
                    self.hwnd_raw,
                );
            }
            let _ = self.render_preview_window();
        }

        if self.playing {
            let kept_dur = self.kept_duration_sec();
            let mut next = self.playhead_sec + dt * self.playback_speed;
            let mut force_seek = false;
            if next >= kept_dur {
                if self.loop_playback {
                    next = 0.0;
                    force_seek = true;
                } else {
                    next = kept_dur;
                    self.playing = false;
                }
            }
            self.playhead_sec = next;
            self.sync_preview_media_at_playhead(force_seek);
            let _ = self.render_preview_window();
        } else if self.preparing_session || self.is_coach_card_animating(now) {
            // 双环旋转光学快门准备卡或 7 幕动态微缩教学卡处于活跃态时，60FPS 驱动顺滑动效
            let _ = self.render_preview_window();
        } else if self.drag_state == DragState::None
            && let Some(upgrade_sec) = self
                .prefetch_upgrade_tracker
                .poll_should_upgrade(now, STUDIO_HIRES_UPGRADE_IDLE_MS)
        {
            if let Some(ref pf) = self.frame_prefetcher {
                pf.request_src_sec_tiered(upgrade_sec, false);
            } else {
                let _ = self.decoder.decode_frame_at_sec_tiered(upgrade_sec, false);
            }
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
        // `#556` 500ms 防抖异步自动保存当前演播室草稿
        if let Some(dirty_since) = self.recovery_dirty_since_ms
            && now.saturating_sub(dirty_since) >= 500
            && !self.raw_video_path.is_empty()
        {
            self.recovery_dirty_since_ms = None;
            if let Some(ref dir) = self.last_recovery_dir {
                super::persistence::spawn_async_recovery_save(
                    dir.clone(),
                    self.build_recovery_session(),
                );
            }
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
                        self.audio_player
                            .set_volume((self.preview_volume * self.audio_gain).clamp(0.0, 2.0));
                        self.audio_player.set_muted(self.preview_muted);
                    }
                    self.ensure_default_clip();
                    self.sync_window_title();
                }
                WorkerWakeEvent::PreviewFrameReady { generation, frame } => {
                    if generation != cur_gen {
                        continue;
                    }
                    if !frame.is_proxy {
                        self.prefetch_upgrade_tracker.mark_hires_satisfied();
                    }
                    self.decoder.last_decoded_sec = frame.timestamp_sec;
                    self.decoder.cached_frame = Some(frame);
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
                            self.mark_dirty_for_autosave();
                        }
                        ShellPickTarget::WatermarkLogo => {
                            self.render_config.watermark.image_path_utf8 = path;
                            self.render_config.watermark.enabled = true;
                            self.mark_dirty_for_autosave();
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
                            self.session_exported_paths.insert(
                                super::persistence::normalize_path_key(&self.export_result_path),
                            );
                            self.export_result_bytes = file_bytes;
                            self.has_unsaved_edits = false;
                            self.recovery_dirty_since_ms = None;
                            if !cfg!(test)
                                && super::persistence::resolve_auto_copy_on_export_enabled()
                            {
                                let _ = copy_file_hdrop_to_clipboard(&self.export_result_path);
                            }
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

    pub(super) fn handle_right_mouse_down(&mut self, hwnd: HWND, lx: f32, ly: f32) {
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
                StudioTimelineAnalyzer::resequence_auto_step_badges(&mut self.timeline.annotations);
                self.mark_dirty_for_autosave();
            }
            HoverPart::TimelineZoomSeg(idx) if idx < self.timeline.zoom_segments.len() => {
                self.push_undo_snapshot();
                self.timeline.zoom_segments.remove(idx);
                self.selected_zoom_idx = None;
                self.mark_dirty_for_autosave();
            }
            HoverPart::TimelineClip(idx)
                if self.video_clips.len() > 1 && idx < self.video_clips.len() =>
            {
                self.push_undo_snapshot();
                self.video_clips.remove(idx);
                self.selected_clip_idx = Some(idx.min(self.video_clips.len() - 1));
                self.sync_cut_segments_from_video_clips();
                self.sync_preview_media_at_playhead(true);
                self.mark_dirty_for_autosave();
            }
            _ => {}
        }
    }

    fn handle_mouse_down(&mut self, hwnd: HWND, lx: f32, ly: f32) {
        let lo = self.current_hit_layout(hwnd);
        if self.inline_edit.target != InlineEditTarget::None
            && let Some(edit_rect) = find_active_inline_edit_rect(self.inline_edit.target, &lo)
            && hit_rect(edit_rect, lx, ly)
        {
            let idx = estimate_char_index_at_x(&self.inline_edit.buffer, edit_rect, lx);
            self.inline_edit.begin_mouse_drag(idx);
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }
        self.inline_edit.cancel();

        if let Some(HoverPart::ModalControl(idx)) = hit_test_modal(&lo.modal, lx, ly) {
            if let Some(ctrl) = lo.modal.controls.get(idx).cloned()
                && ctrl.enabled
            {
                let entering_filename = ctrl.action == ModalAction::EditFilename;
                let ctrl_rect = ctrl.rect;
                self.execute_modal_action(ctrl.action);
                if entering_filename && self.inline_edit.target == InlineEditTarget::ExportFilename {
                    let idx = estimate_char_index_at_x(&self.inline_edit.buffer, ctrl_rect, lx);
                    self.inline_edit.begin_mouse_drag(idx);
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                }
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
            let entering_text = matches!(
                ctrl.action,
                DrawerAction::EditAnnotText | DrawerAction::EditWatermarkText
            );
            let ctrl_rect = ctrl.rect;
            self.execute_drawer_action(hwnd, ctrl.action, ctrl.rect, lx);
            if entering_text && self.inline_edit.target != InlineEditTarget::None {
                let idx = estimate_char_index_at_x(&self.inline_edit.buffer, ctrl_rect, lx);
                self.inline_edit.begin_mouse_drag(idx);
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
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
                self.kept_duration_sec(),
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
            let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                &self.video_clips,
                (self.playhead_sec * 1000.0).round().max(0.0) as i64,
            );
            let (nx, ny) = self.stage_dip_to_video_norm(&lo, cur_ms, lx, ly);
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
        if self.inline_edit.mouse_selecting && self.inline_edit.target != InlineEditTarget::None {
            if let Some(edit_rect) = find_active_inline_edit_rect(self.inline_edit.target, &lo) {
                let idx = estimate_char_index_at_x(&self.inline_edit.buffer, edit_rect, lx);
                self.inline_edit.update_mouse_drag(idx);
                return true;
            }
            return false;
        }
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
                        self.kept_duration_sec(),
                        self.timeline_zoom,
                        self.timeline_scroll_px,
                    ))
                } else {
                    None
                };

                let changed = next_hov != self.hovered_part || next_sec != self.hover_timeline_sec;
                if next_hov != self.hovered_part {
                    self.hover_changed_ms = now_ms();
                }
                self.hovered_part = next_hov;
                self.hover_timeline_sec = next_sec;
                return changed;
            }
            DragState::ScrubTimeline => {
                let kept_dur = self.kept_duration_sec();
                let raw_sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let raw_ms = (raw_sec * 1000.0).round() as i64;
                let snapped_ms = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(false);
                    let th_ms = ((kept_dur * 1000.0) / (self.timeline_zoom as f64 * 90.0))
                        .clamp(45.0, 180.0) as i64;
                    StudioTimelineAnalyzer::snap_kept_time_ms(raw_ms, &anchors, th_ms)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped_ms.map(|m| m as f64 / 1000.0);
                self.playhead_sec = (snapped_ms.unwrap_or(raw_ms) as f64 / 1000.0).clamp(0.0, kept_dur);
                self.sync_preview_media_at_playhead(true);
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
                    self.render_config.audio_muted = false;
                    self.audio_player.set_muted(false);
                }
                self.audio_player
                    .set_volume((t * self.audio_gain).clamp(0.0, 2.0));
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
                let kept_dur = self.kept_duration_sec();
                let raw_kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let cand_kept = (raw_kept_ms - grab_offset_ms).max(0);
                let snapped_kept = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(true);
                    let th_ms = ((kept_dur * 1000.0) / (self.timeline_zoom as f64 * 90.0))
                        .clamp(45.0, 180.0) as i64;
                    StudioTimelineAnalyzer::snap_kept_time_ms(cand_kept, &anchors, th_ms)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped_kept.map(|m| m as f64 / 1000.0);
                let src_start = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    snapped_kept.unwrap_or(cand_kept),
                );
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    let len = (seg.end_ms - seg.start_ms).max(200);
                    let ns = src_start.clamp(0, (dur_ms - len).max(0));
                    seg.start_ms = ns;
                    seg.end_ms = (ns + len).min(dur_ms);
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::ZoomSegLeft { idx } => {
                let kept_dur = self.kept_duration_sec();
                let raw_kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let snapped = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(true);
                    StudioTimelineAnalyzer::snap_kept_time_ms(raw_kept_ms, &anchors, 80)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped.map(|m| m as f64 / 1000.0);
                let ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    snapped.unwrap_or(raw_kept_ms),
                );
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    seg.start_ms = ms.min(seg.end_ms - 250).max(0);
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::ZoomSegRight { idx } => {
                let kept_dur = self.kept_duration_sec();
                let raw_kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let snapped = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(true);
                    StudioTimelineAnalyzer::snap_kept_time_ms(raw_kept_ms, &anchors, 80)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped.map(|m| m as f64 / 1000.0);
                let ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    snapped.unwrap_or(raw_kept_ms),
                );
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(seg) = self.timeline.zoom_segments.get_mut(idx) {
                    seg.end_ms = ms.clamp(seg.start_ms + 250, dur_ms);
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::AnnotSegMove { idx, grab_offset_ms } => {
                let kept_dur = self.kept_duration_sec();
                let raw_kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let cand_kept = (raw_kept_ms - grab_offset_ms).max(0);
                let snapped = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(true);
                    StudioTimelineAnalyzer::snap_kept_time_ms(cand_kept, &anchors, 80)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped.map(|m| m as f64 / 1000.0);
                let src_start = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    snapped.unwrap_or(cand_kept),
                );
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    let len = (ann.end_ms - ann.start_ms).max(200);
                    let ns = src_start.clamp(0, (dur_ms - len).max(0));
                    ann.start_ms = ns;
                    ann.end_ms = (ns + len).min(dur_ms);
                    StudioTimelineAnalyzer::resequence_auto_step_badges(
                        &mut self.timeline.annotations,
                    );
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::AnnotSegLeft { idx } => {
                let kept_dur = self.kept_duration_sec();
                let raw_kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let snapped = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(true);
                    StudioTimelineAnalyzer::snap_kept_time_ms(raw_kept_ms, &anchors, 80)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped.map(|m| m as f64 / 1000.0);
                let ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    snapped.unwrap_or(raw_kept_ms),
                );
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.start_ms = ms.min(ann.end_ms - 200).max(0);
                    StudioTimelineAnalyzer::resequence_auto_step_badges(
                        &mut self.timeline.annotations,
                    );
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::AnnotSegRight { idx } => {
                let kept_dur = self.kept_duration_sec();
                let raw_kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let snapped = if !is_alt_down() {
                    let anchors = self.collect_kept_snap_anchors_ms(true);
                    StudioTimelineAnalyzer::snap_kept_time_ms(raw_kept_ms, &anchors, 80)
                } else {
                    None
                };
                self.active_snap_kept_sec = snapped.map(|m| m as f64 / 1000.0);
                let ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    snapped.unwrap_or(raw_kept_ms),
                );
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.end_ms = ms.clamp(ann.start_ms + 200, dur_ms);
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::ClipTrimLeft { idx } => {
                let kept_dur = self.kept_duration_sec();
                let kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&self.video_clips, kept_ms);
                if let Some(c) = self.video_clips.get_mut(idx) {
                    c.src_start_ms = ms.min(c.src_end_ms - 200).max(0);
                    self.sync_cut_segments_from_video_clips();
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::ClipTrimRight { idx } => {
                let kept_dur = self.kept_duration_sec();
                let kept_ms = (x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    kept_dur,
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                ) * 1000.0)
                    .round() as i64;
                let ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&self.video_clips, kept_ms);
                let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
                if let Some(c) = self.video_clips.get_mut(idx) {
                    c.src_end_ms = ms.clamp(c.src_start_ms + 200, dur_ms);
                    self.sync_cut_segments_from_video_clips();
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::StageAnnotMove {
                idx,
                offset_x,
                offset_y,
            } => {
                let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    (self.playhead_sec * 1000.0).round().max(0.0) as i64,
                );
                let (vx, vy) = self.stage_dip_to_video_norm(&lo, cur_ms, lx, ly);
                let nx = safe_clamp_f32(vx - offset_x, 0.02, 0.90);
                let ny = safe_clamp_f32(vy - offset_y, 0.02, 0.90);
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    let w = ann.x1 - ann.x0;
                    let h = ann.y1 - ann.y0;
                    ann.x0 = nx;
                    ann.y0 = ny;
                    ann.x1 = safe_clamp_f32(nx + w, 0.04, 0.98);
                    ann.y1 = safe_clamp_f32(ny + h, 0.04, 0.98);
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::StageAnnotResizeStart { idx } => {
                let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    (self.playhead_sec * 1000.0).round().max(0.0) as i64,
                );
                let (vx, vy) = self.stage_dip_to_video_norm(&lo, cur_ms, lx, ly);
                let nx = safe_clamp_f32(vx, 0.02, 0.96);
                let ny = safe_clamp_f32(vy, 0.02, 0.96);
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.x0 = nx;
                    ann.y0 = ny;
                    self.mark_dirty_for_autosave();
                    return true;
                }
            }
            DragState::StageAnnotResizeEnd { idx } => {
                let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
                    &self.video_clips,
                    (self.playhead_sec * 1000.0).round().max(0.0) as i64,
                );
                let (vx, vy) = self.stage_dip_to_video_norm(&lo, cur_ms, lx, ly);
                let nx = safe_clamp_f32(vx, 0.04, 0.98);
                let ny = safe_clamp_f32(vy, 0.04, 0.98);
                if let Some(ann) = self.timeline.annotations.get_mut(idx) {
                    ann.x1 = nx;
                    ann.y1 = ny;
                    self.mark_dirty_for_autosave();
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
        self.active_snap_kept_sec = None;
        if self.inline_edit.mouse_selecting {
            self.inline_edit.end_mouse_drag();
            unsafe {
                let _ = ReleaseCapture();
            }
        }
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
                self.export_opts.format = fmt;
                self.export_toast_text.clear();
            }
            ModalAction::SelectResolution(res) => self.export_opts.resolution = res,
            ModalAction::SelectFps(fps) => self.export_opts.fps = fps,
            ModalAction::SelectQuality(q) => self.export_opts.quality = q,
            ModalAction::ToggleGifProgressBar => {
                self.export_opts.gif_show_progress_bar = !self.export_opts.gif_show_progress_bar;
            }
            ModalAction::ToggleGifNoLoop => {
                self.export_opts.gif_loop_count =
                    if self.export_opts.gif_loop_count != 0 { 0 } else { -1 };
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
                super::persistence::persist_skip_studio_next_time(self.skip_studio_next_time);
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
            DrawerAction::BackdropCat(cat) => {
                self.backdrop_category = cat;
                self.backdrop_page = 0;
            }
            DrawerAction::BackdropPagePrev => self.step_backdrop_page(-1),
            DrawerAction::BackdropPageNext => self.step_backdrop_page(1),
            DrawerAction::SelectBackdropPreset(id) => {
                let key = STUDIO_BACKDROP_PRESETS
                    .get(id)
                    .map(|p| p.key)
                    .unwrap_or("mesh_champagne_gold");
                self.render_config.background_preset_key = key.to_string();
                self.render_config.custom_background_path.clear();
                self.mark_dirty_for_autosave();
            }
            DrawerAction::PickCustomBackdrop => {
                self.request_shell_dialog_async(ShellPickTarget::CustomBackdrop);
            }
            DrawerAction::ZoomMode(m) => {
                self.render_config.zoom_mode = m;
                self.render_config.auto_zoom_enabled = m != StudioZoomMode::None;
                self.rebuild_auto_zoom_segments_preserving_manual();
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ZoomPreset(p) => {
                self.render_config.apply_zoom_preset(p);
                self.rebuild_auto_zoom_segments_preserving_manual();
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ToggleLockCameraWhileZoomed => {
                self.render_config.lock_camera_while_zoomed =
                    !self.render_config.lock_camera_while_zoomed;
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ToggleMotionBlur => {
                self.render_config.motion_blur_enabled = !self.render_config.motion_blur_enabled;
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ToggleSmoothCursor => {
                self.render_config.smooth_cursor_enabled =
                    !self.render_config.smooth_cursor_enabled;
                self.mark_dirty_for_autosave();
            }
            DrawerAction::CursorScale(sc) => {
                self.render_config.cursor_scale = sc;
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ToggleCursorHalo => {
                self.render_config.cursor_highlight_halo =
                    !self.render_config.cursor_highlight_halo;
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ToggleClickRipple => {
                self.render_config.show_click_ripple = !self.render_config.show_click_ripple;
                self.mark_dirty_for_autosave();
            }
            DrawerAction::ClickEffect(ef) => {
                self.render_config.click_effect_style = ef;
                self.mark_dirty_for_autosave();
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
                // 严禁插入 [Voice #N] 等假占位文案：仅切换显示开关，真实字幕来自 ASR 转写或外部真实字幕轨道
                self.render_config.auto_captions_enabled =
                    !self.render_config.auto_captions_enabled;
                self.mark_dirty_for_autosave();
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
                self.rebuild_auto_zoom_segments_preserving_manual();
            }
            SliderId::ZoomPacing => self.render_config.zoom_pacing = t01,
            SliderId::AutoZoomSensitivity => {
                self.render_config.auto_zoom_sensitivity = t01;
                self.rebuild_auto_zoom_segments_preserving_manual();
            }
            SliderId::FocusDim => self.render_config.focus_spotlight_dim = t01 * 0.75,
            SliderId::AudioGain => {
                let g = t01 * 2.0;
                self.audio_gain = g;
                self.render_config.audio_volume = g;
                self.audio_player
                    .set_volume((self.preview_volume * self.audio_gain).clamp(0.0, 2.0));
            }
            SliderId::MicGain => {
                let g = t01 * 2.0;
                self.mic_gain = g;
                self.render_config.mic_volume = g;
            }
            SliderId::WatermarkScale => self.render_config.watermark.scale = 0.5 + t01 * 1.5,
            SliderId::WatermarkOpacity => self.render_config.watermark.opacity = t01,
        }
        self.mark_dirty_for_autosave();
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
                self.sync_preview_media_at_playhead(true);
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
                self.audio_player
                    .set_volume((t * self.audio_gain).clamp(0.0, 2.0));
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
                    self.kept_duration_sec(),
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let start_kept_ms = self
                    .timeline
                    .zoom_segments
                    .get(idx)
                    .and_then(|z| {
                        StudioTimelineAnalyzer::map_source_to_kept_ms(&self.video_clips, z.start_ms)
                    })
                    .unwrap_or(0);
                self.drag_state = DragState::ZoomSegMove {
                    idx,
                    grab_offset_ms: (sec * 1000.0).round() as i64 - start_kept_ms,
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
                    self.kept_duration_sec(),
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                let start_kept_ms = self
                    .timeline
                    .annotations
                    .get(idx)
                    .and_then(|a| {
                        StudioTimelineAnalyzer::map_source_to_kept_ms(&self.video_clips, a.start_ms)
                    })
                    .unwrap_or(0);
                self.drag_state = DragState::AnnotSegMove {
                    idx,
                    grab_offset_ms: (sec * 1000.0).round() as i64 - start_kept_ms,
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
                    self.kept_duration_sec(),
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                self.playhead_sec = sec;
                self.sync_preview_media_at_playhead(true);
                self.drag_state = DragState::ScrubTimeline;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            HoverPart::TimelineScrub => {
                let sec = x_to_timeline_sec(
                    lx,
                    lo.timeline.lanes_rect,
                    self.kept_duration_sec(),
                    self.timeline_zoom,
                    self.timeline_scroll_px,
                );
                self.playhead_sec = sec;
                self.sync_preview_media_at_playhead(true);
                self.drag_state = DragState::ScrubTimeline;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            _ => {}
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

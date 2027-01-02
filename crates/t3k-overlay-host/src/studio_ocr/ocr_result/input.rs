//! OCR 结果工作台 Win32 原生消息分发与鼠标 / 拖拽 / IME 同步管线 (`studio_ocr/ocr_result/input.rs`)：
//! - 统一扣除 30px 上下文条的 `img_vp` 坐标系与 DPI 缩放 `bottom_clearance`；
//! - 全按钮按下/释放反悔容错 (`PressedTarget`) + 文本/行号拖拽越界平滑自动滚屏；
//! - 完整 `WM_KILLFOCUS`、`WM_CAPTURECHANGED`、`WM_TIMER`（反馈自动消退 / 旋转遮罩动画 / 离线模型进度轮询）
//!   与全部 `WM_APP_*` 异步回调封送；
//! - 键盘快捷键、光标/命中分类与按钮分发位于 `input_keyboard.rs` 并重导出公共策略函数。

pub use super::input_keyboard::{classify_nchittest, classify_ocr_cursor};

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use t3k_ocr::ui::result_window::{OcrResultViewMath, OcrZoomBarButton};
use t3k_ocr::ui::workbench_doc::DocumentTextPos;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::UI::Input::Ime::{
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC, IME_COMPOSITION_STRING,
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY,
    VK_CONTROL, VK_RETURN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetCursorPos, GetWindowRect, HTCAPTION, HTCLIENT, IDC_ARROW,
    IsZoomed, KillTimer, LoadCursorW, MINMAXINFO, MNC_CLOSE, NCCALCSIZE_PARAMS, PostMessageW,
    SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowPos,
    ShowWindow, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_DWMCOMPOSITIONCHANGED, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_HELP, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCMBUTTONDBLCLK, WM_NCPAINT, WM_PAINT,
    WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_THEMECHANGED,
    WM_TIMER,
};

use super::input_keyboard::{
    apply_zoom_at, apply_zoom_centered, dispatch_footer_action, dispatch_header_action,
    dispatch_sub_action, handle_key_down, handle_wm_char, hit_test_footer_button,
    insert_into_inline_translated_edit, is_vk_down, reset_window_to_centered_default,
};
use super::{
    FooterButton, MIN_WINDOW_H_DIP, MIN_WINDOW_W_DIP, OcrResultWindow, PressedTarget,
    TIMER_COPY_FEEDBACK_ID, TIMER_DEEP_OCR_POLL_ID, TIMER_LOADING_ANIM_ID, WM_APP_OCR_DROP_DONE,
    WM_APP_OCR_MODEL_STATUS, WM_APP_OCR_NOTICE, WM_APP_OCR_REPAINT, WM_APP_OCR_ROI_DONE,
    WM_APP_OCR_TEXT_TRANSLATE_DONE, WM_APP_OCR_TRANSLATE_DONE, WM_APP_OCR_VLM_DONE, canvas_view,
    extras, global_ocr_result_window, render, rpc_actions, workbench_pane,
};
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::native_win::{compute_effective_ui_scale, now_epoch_ms};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::annotator_overlay::input::{
    sync_text_ime_candidate_pos, sync_window_ime_enabled,
};
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::{
    DwmBackdropCache, apply_overlay_rounded_corners, handle_overlay_nc_message,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

static PENDING_OCR_CLOSE: AtomicBool = AtomicBool::new(false);
static PENDING_OCR_REPAINT: AtomicBool = AtomicBool::new(false);

thread_local! {
    static TRACKING_MOUSE_LEAVE: RefCell<bool> = const { RefCell::new(false) };
    static MULTI_CLICK: RefCell<workbench_pane::MultiClickTracker> =
        RefCell::new(workbench_pane::MultiClickTracker::default());
}

#[inline]
fn signed_x_lparam(lparam: LPARAM) -> i32 {
    (lparam.0 as u32 & 0xFFFF) as i16 as i32
}

#[inline]
fn signed_y_lparam(lparam: LPARAM) -> i32 {
    ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32
}

/// 同步 IME 门控与候选框跟随（优先定位译图内联改字框 -> 查找替换框 -> 正文光标）。
fn sync_ocr_ime_state(hwnd: HWND, win: &OcrResultWindow) {
    if cfg!(test) || hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    let editing = win.is_text_input_active();
    sync_window_ime_enabled(hwnd, editing);
    if !editing {
        return;
    }
    if win.editing_translated_block.is_some() {
        let rc = win.cached_inline_edit_rect;
        if rc.is_valid() {
            sync_text_ime_candidate_pos(
                hwnd,
                (rc.left + 10.0) as i32,
                (rc.top + 6.0) as i32,
                (26.0 * win.dpi_scale.max(1.0)) as i32,
            );
        }
    } else if win.show_find_bar && win.find_focus_field <= 1 {
        let rc = if win.find_focus_field == 0 {
            win.cached_find_rect
        } else {
            win.cached_replace_rect
        };
        if rc.is_valid() {
            sync_text_ime_candidate_pos(
                hwnd,
                (rc.left + 8.0) as i32,
                rc.top as i32,
                rc.height().max(18.0) as i32,
            );
        }
    } else if win.has_caret {
        let wp = workbench_pane::workbench_pane_rect(win);
        if let Some((ix, iy, lh)) = workbench_pane::active_caret_client_pos(win, wp) {
            sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        }
    }
}

fn clear_all_interaction_states(win: &mut OcrResultWindow) {
    win.is_selecting_text = false;
    win.is_selecting_rows = false;
    win.is_marquee_selecting = false;
    win.is_panning_canvas = false;
    win.is_char_selecting_canvas = false;
    win.dragging_scrollbar = false;
    win.pressed_target = PressedTarget::None;
    win.middle_down_pt = None;
}

pub unsafe extern "system" fn ocr_result_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg != WM_DESTROY
        && msg != WM_CLOSE
        && PENDING_OCR_CLOSE.load(Ordering::Acquire)
        && let Ok(mut win) = global_ocr_result_window().try_lock()
        && PENDING_OCR_CLOSE.swap(false, Ordering::AcqRel)
    {
        win.close();
        return LRESULT(0);
    }
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                if unsafe { IsZoomed(hwnd).as_bool() } {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
                        params.rgrc[0] = mi.rcWork;
                    }
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_NCACTIVATE | WM_NCPAINT | WM_DWMCOMPOSITIONCHANGED => {
            if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
                return res;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_GETMINMAXINFO => {
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let s = compute_effective_ui_scale(Some(hwnd));
            mmi.ptMinTrackSize.x = (MIN_WINDOW_W_DIP as f32 * s).round() as i32;
            mmi.ptMinTrackSize.y = (MIN_WINDOW_H_DIP as f32 * s).round() as i32;
            let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: signed_x_lparam(lparam),
                y: signed_y_lparam(lparam),
            };
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let code = if let Ok(win) = global_ocr_result_window().try_lock() {
                classify_nchittest(
                    &win,
                    pt.x as f32,
                    pt.y as f32,
                    (cr.right - cr.left).max(1) as f32,
                    (cr.bottom - cr.top).max(1) as f32,
                    zoomed,
                )
            } else {
                HTCLIENT
            };
            LRESULT(code as isize)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u16 as u32 == HTCLIENT {
                let mut cur_id = IDC_ARROW;
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                    && let Ok(win) = global_ocr_result_window().try_lock()
                {
                    cur_id = classify_ocr_cursor(&win, pt.x as f32, pt.y as f32);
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
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_SIZE => {
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let mut wr = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            let cw = (cr.right - cr.left).max(1);
            let ch = (cr.bottom - cr.top).max(1);

            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.maximized = zoomed;
                win.window_rect = t3k_ocr::types::PixelRect::new(wr.left, wr.top, cw, ch);
                let radius = if zoomed {
                    0
                } else {
                    (10.0 * win.dpi_scale.max(1.0)).round() as i32
                };
                let _ = apply_overlay_rounded_corners(hwnd, cw, ch, radius);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.dpi_scale = compute_effective_ui_scale(Some(hwnd));
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_THEMECHANGED | WM_SETTINGCHANGE => {
            if let Ok(mut win) = global_ocr_result_window().try_lock()
                && win.visible
            {
                let _ = win.render_workbench_window();
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                PENDING_OCR_REPAINT.store(false, Ordering::Release);
                if win.visible
                    && let Err(err) = render::render_live_window_to_dc(&mut win, hdc)
                {
                    t3k_logging::t3k_warn!("OCR 工作台 WM_PAINT 渲染失败: {err}");
                    let _ = render::blit_cached_backbuffer_to_dc(hwnd, hdc);
                }
            } else {
                let _ = render::blit_cached_backbuffer_to_dc(hwnd, hdc);
                if !PENDING_OCR_REPAINT.swap(true, Ordering::AcqRel) {
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_APP_OCR_REPAINT, WPARAM(0), LPARAM(0));
                    }
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_APP_OCR_REPAINT => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                PENDING_OCR_REPAINT.store(false, Ordering::Release);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            } else if PENDING_OCR_REPAINT.load(Ordering::Acquire) {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_APP_OCR_REPAINT, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let need_render = win.peeking_original || win.space_pan_key_held;
                win.space_pan_key_held = false;
                win.peeking_original = false;
                win.pressed_target = PressedTarget::None;
                if need_render && win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if msg == WM_CAPTURECHANGED && (lparam.0 as usize) == (hwnd.0 as usize) {
                return LRESULT(0);
            }
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let had_drag = win.is_panning_canvas
                    || win.is_marquee_selecting
                    || win.is_char_selecting_canvas
                    || win.is_selecting_text
                    || win.is_selecting_rows
                    || win.dragging_scrollbar
                    || win.pressed_target != PressedTarget::None;
                clear_all_interaction_states(&mut win);
                if had_drag && win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let tid = wparam.0;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                match tid {
                    TIMER_COPY_FEEDBACK_ID => {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_COPY_FEEDBACK_ID);
                        }
                        let now = now_epoch_ms();
                        if now >= win.copied_feedback_until_ms {
                            win.copied_feedback_until_ms = 0;
                            win.copied_line_index = None;
                            win.copied_selection_flag = false;
                            win.copied_word_flag = false;
                        }
                        if now >= win.transient_notice_until_ms {
                            win.transient_notice.clear();
                            win.transient_notice_until_ms = 0;
                        }
                        if win.visible {
                            let _ = win.render_workbench_window();
                        }
                    }
                    TIMER_LOADING_ANIM_ID => {
                        let active = win.is_loading_state
                            || win.translate_in_flight
                            || win.vlm_in_flight
                            || win.roi_in_flight
                            || win.drop_in_flight
                            || win.deep_ocr_rerunning;
                        if active && win.visible {
                            win.loading_spin_angle += 0.24;
                            if win.loading_spin_angle > std::f32::consts::TAU {
                                win.loading_spin_angle -= std::f32::consts::TAU;
                            }
                            let _ = win.render_workbench_window();
                        } else {
                            unsafe {
                                let _ = KillTimer(Some(hwnd), TIMER_LOADING_ANIM_ID);
                            }
                        }
                    }
                    TIMER_DEEP_OCR_POLL_ID => {
                        if win.deep_ocr_downloading {
                            rpc_actions::poll_deep_ocr_download_async(&mut win);
                        } else {
                            unsafe {
                                let _ = KillTimer(Some(hwnd), TIMER_DEEP_OCR_POLL_ID);
                            }
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            let is_dbl = msg == WM_LBUTTONDBLCLK;
            let click_count = MULTI_CLICK.with(|mc| {
                let c = mc
                    .borrow_mut()
                    .register_click(x.round() as i32, y.round() as i32);
                if is_dbl && c < 2 { 2 } else { c }
            });
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                handle_left_button_down(hwnd, &mut win, x, y, click_count);
                sync_ocr_ime_state(hwnd, &win);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (_latest_w, latest_l) = crate::render::frame_pacer::coalesce_pending_mouse_moves(
                hwnd,
                wparam,
                lparam,
                crate::render::frame_pacer::DEFAULT_MAX_MOUSEMOVE_COALESCE,
            );
            TRACKING_MOUSE_LEAVE.with(|t| {
                if !*t.borrow() {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if unsafe { TrackMouseEvent(&mut tme).is_ok() } {
                        *t.borrow_mut() = true;
                    }
                }
            });
            let x = signed_x_lparam(latest_l) as f32;
            let y = signed_y_lparam(latest_l) as f32;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                handle_mouse_move(&mut win, x, y);
            }
            LRESULT(0)
        }
        WM_NCLBUTTONDBLCLK => {
            if wparam.0 as u32 == HTCAPTION && is_vk_down(VK_CONTROL) {
                if let Ok(mut win) = global_ocr_result_window().try_lock() {
                    reset_window_to_centered_default(hwnd, &mut win);
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCMBUTTONDBLCLK => {
            if wparam.0 as u32 == HTCAPTION {
                if let Ok(mut win) = global_ocr_result_window().try_lock() {
                    reset_window_to_centered_default(hwnd, &mut win);
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ENTERSIZEMOVE => {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() }
                && let Ok(mut win) = global_ocr_result_window().try_lock()
            {
                win.resize_move_start_rect = t3k_ocr::types::PixelRect::new(
                    wr.left,
                    wr.top,
                    (wr.right - wr.left).max(MIN_WINDOW_W_DIP),
                    (wr.bottom - wr.top).max(MIN_WINDOW_H_DIP),
                );
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() }
                && let Ok(mut win) = global_ocr_result_window().try_lock()
                && !win.maximized
            {
                win.window_rect = t3k_ocr::types::PixelRect::new(
                    wr.left,
                    wr.top,
                    (wr.right - wr.left).max(MIN_WINDOW_W_DIP),
                    (wr.bottom - wr.top).max(MIN_WINDOW_H_DIP),
                );
                win.restore_rect = win.window_rect;
                extras::persist_window_geometry(&win);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                extras::handle_drop_files(&mut win, wparam.0);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            TRACKING_MOUSE_LEAVE.with(|t| *t.borrow_mut() = false);
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let changed = win.hover_header_action.is_some()
                    || win.hover_zoom_btn != OcrZoomBarButton::None
                    || win.hover_sub_action.is_some()
                    || win.hover_canvas_line.is_some()
                    || win.hover_translated_block.is_some()
                    || win.hover_line_index.is_some()
                    || win.hover_line_copy_btn.is_some()
                    || win.hover_gutter_row.is_some()
                    || win.hover_scrollbar
                    || win.hover_status_badge
                    || win.hover_canvas_bar.is_some()
                    || win.hover_qr_index.is_some()
                    || win.hover_footer_btn != FooterButton::None;
                win.hover_header_action = None;
                win.hover_zoom_btn = OcrZoomBarButton::None;
                win.hover_sub_action = None;
                win.hover_canvas_line = None;
                win.hover_translated_block = None;
                win.hover_line_index = None;
                win.hover_line_copy_btn = None;
                win.hover_gutter_row = None;
                win.hover_scrollbar = false;
                win.hover_status_badge = false;
                win.hover_canvas_bar = None;
                win.hover_qr_index = None;
                win.hover_footer_btn = FooterButton::None;
                if changed && win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                handle_left_button_up(hwnd, &mut win, x, y);
                sync_ocr_ime_state(hwnd, &win);
            }
            unsafe {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let cp = canvas_view::canvas_pane_rect(&win);
                let img_vp = canvas_view::canvas_image_viewport_for_pane(&win, cp);
                if img_vp.contains_point(x, y) {
                    win.is_panning_canvas = true;
                    win.pan_start_pt = (x, y);
                    win.pan_start_offset = (win.pan_x, win.pan_y);
                    win.middle_down_pt = Some((x, y));
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.is_panning_canvas = false;
                if let Some((dx0, dy0)) = win.middle_down_pt.take()
                    && (x - dx0).hypot(y - dy0) < 4.0
                {
                    win.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
                    win.pan_x = 0.0;
                    win.pan_y = 0.0;
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
            }
            unsafe {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as i32;
            let mut pt = POINT {
                x: signed_x_lparam(lparam),
                y: signed_y_lparam(lparam),
            };
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let x = pt.x as f32;
                let y = pt.y as f32;
                let cp = canvas_view::canvas_pane_rect(&win);
                let wp = workbench_pane::workbench_pane_rect(&win);
                if cp.contains_point(x, y) {
                    win.zoom_at_cursor(x, y, delta);
                } else if wp.contains_point(x, y) && win.text_max_scroll > 0.0 {
                    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
                    let step = -((delta as f32) / 120.0) * (54.0 * s);
                    win.text_scroll_y = (win.text_scroll_y + step).clamp(0.0, win.text_max_scroll);
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            if msg == WM_SYSKEYDOWN && vk != VK_RETURN {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                handle_key_down(&mut win, vk);
                sync_ocr_ime_state(hwnd, &win);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            if vk == VK_SPACE
                && let Ok(mut win) = global_ocr_result_window().try_lock()
            {
                let was_peek = win.peeking_original;
                win.space_pan_key_held = false;
                win.peeking_original = false;
                if was_peek && win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let code_unit = (wparam.0 & 0xFFFF) as u16;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                handle_wm_char(&mut win, code_unit);
            }
            LRESULT(0)
        }
        WM_IME_STARTCOMPOSITION => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.ime_composing = true;
                win.ime_comp_str.clear();
                win.ime_comp_cursor_chars = 0;
                sync_ocr_ime_state(hwnd, &win);
            }
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            let flags = lparam.0 as u32;
            let himc = unsafe { ImmGetContext(hwnd) };
            if !himc.is_invalid() {
                let comp = if (flags & GCS_COMPSTR.0) != 0 {
                    unsafe { read_imm_string(himc, GCS_COMPSTR) }
                } else {
                    None
                };
                let res = if (flags & GCS_RESULTSTR.0) != 0 {
                    unsafe { read_imm_string(himc, GCS_RESULTSTR) }
                } else {
                    None
                };
                let cursor_pos = if (flags & GCS_CURSORPOS.0) != 0 {
                    unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0) }.max(0)
                        as usize
                } else {
                    0
                };
                unsafe {
                    let _ = ImmReleaseContext(hwnd, himc);
                }
                if let Ok(mut win) = global_ocr_result_window().try_lock() {
                    if let Some(committed) = res {
                        win.ime_composing = false;
                        win.ime_comp_str.clear();
                        win.ime_comp_cursor_chars = 0;
                        if win.editing_translated_block.is_some() {
                            insert_into_inline_translated_edit(&mut win, &committed);
                        } else {
                            workbench_pane::handle_text_char(&mut win, &committed);
                        }
                    }
                    if let Some(cstr) = comp {
                        win.ime_composing = true;
                        win.ime_comp_cursor_chars = cursor_pos.min(cstr.chars().count());
                        win.ime_comp_str = cstr;
                    }
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_ENDCOMPOSITION => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.ime_composing = false;
                win.ime_comp_str.clear();
                win.ime_comp_cursor_chars = 0;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            LRESULT(0)
        }
        WM_APP_OCR_TRANSLATE_DONE => {
            let req_id = wparam.0 as u64;
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.consume_pending_translate_result_with_token(req_id, Some(posted_token));
            }
            LRESULT(0)
        }
        WM_APP_OCR_TEXT_TRANSLATE_DONE => {
            let req_id = wparam.0 as u64;
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                extras::consume_pending_text_translate_result(&mut win, req_id, posted_token);
            }
            LRESULT(0)
        }
        WM_APP_OCR_ROI_DONE => {
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                extras::consume_pending_roi_result(&mut win, posted_token);
            }
            LRESULT(0)
        }
        WM_APP_OCR_VLM_DONE => {
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                rpc_actions::consume_pending_vlm_result(&mut win, posted_token);
            }
            LRESULT(0)
        }
        WM_APP_OCR_DROP_DONE => {
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                rpc_actions::consume_pending_drop_result(&mut win, posted_token);
            }
            LRESULT(0)
        }
        WM_APP_OCR_MODEL_STATUS => {
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                rpc_actions::consume_pending_model_status(&mut win, posted_token);
            }
            LRESULT(0)
        }
        WM_APP_OCR_NOTICE => {
            let posted_token = lparam.0 as u64;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                rpc_actions::consume_pending_async_notice(&mut win, posted_token);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                PENDING_OCR_CLOSE.store(false, Ordering::Release);
                win.close();
            } else {
                PENDING_OCR_CLOSE.store(true, Ordering::Release);
                if !hwnd.is_invalid() && !hwnd.0.is_null() {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    mark_window_hidden("ocr_result_window", hwnd, now_epoch_ms());
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_COPY_FEEDBACK_ID);
                let _ = KillTimer(Some(hwnd), TIMER_LOADING_ANIM_ID);
                let _ = KillTimer(Some(hwnd), TIMER_DEEP_OCR_POLL_ID);
            }
            render::release_surface_for_hwnd(hwnd);
            DwmBackdropCache::global().forget_window(hwnd);
            if let Ok(mut win) = global_ocr_result_window().try_lock()
                && win.hwnd_raw == hwnd.0 as usize
            {
                win.hwnd_raw = 0;
                win.visible = false;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn handle_left_button_down(
    hwnd: HWND,
    win: &mut OcrResultWindow,
    x: f32,
    y: f32,
    click_count: u8,
) {
    let i18n = OverlayI18n::global();
    win.pressed_target = PressedTarget::None;

    if let Some(act) = win
        .cached_header_items
        .iter()
        .find(|item| item.enabled && item.rect.contains_point(x, y))
        .map(|item| item.action)
    {
        win.pressed_target = PressedTarget::Header(act);
        unsafe {
            let _ = SetCapture(hwnd);
        }
        return;
    }

    let fb = hit_test_footer_button(win, x, y);
    if fb != FooterButton::None {
        win.pressed_target = PressedTarget::Footer(fb);
        unsafe {
            let _ = SetCapture(hwnd);
        }
        return;
    }

    let cp = canvas_view::canvas_pane_rect(win);
    if cp.contains_point(x, y) {
        if win.editing_translated_block.is_some() {
            if win.cached_inline_edit_rect.is_valid()
                && win.cached_inline_edit_rect.contains_point(x, y)
            {
                let s = OcrResultViewMath::safe_scale(win.dpi_scale);
                let text_x = win.cached_inline_edit_rect.left + 12.0 * s;
                let approx_cw = 7.4 * s;
                let char_cnt = win.editing_translated_text.chars().count();
                let est = (((x - text_x).max(0.0) / approx_cw).round() as usize).min(char_cnt);
                win.inline_edit_select_all = false;
                win.inline_edit_caret = est;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            extras::commit_inline_translated_block_edit(win, true);
        }
        win.find_focus_field = 255;

        if let Some(act) = win
            .cached_canvas_bar_items
            .iter()
            .find(|i| i.enabled && i.rect.contains_point(x, y))
            .map(|i| i.action)
        {
            win.pressed_target = PressedTarget::CanvasBar(act);
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        let zbar = canvas_view::zoom_bar_layout_for_pane(win, cp);
        let zhit = zbar.hit_test(x, y);
        if zhit != OcrZoomBarButton::None {
            let clamped = OcrResultViewMath::clamp_zoom(win.zoom);
            let z_enabled = match zhit {
                OcrZoomBarButton::ZoomOut => clamped > OcrResultViewMath::MIN_CANVAS_ZOOM + 0.005,
                OcrZoomBarButton::ZoomIn => clamped < OcrResultViewMath::MAX_CANVAS_ZOOM - 0.005,
                OcrZoomBarButton::Reset | OcrZoomBarButton::Fit => true,
                OcrZoomBarButton::None => false,
            };
            if z_enabled {
                win.pressed_target = PressedTarget::ZoomBar(zhit);
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            return;
        }

        if let Some(qr_idx) = canvas_view::hit_test_qr_code(win, cp, x, y)
            && let Some(qr) = win.qr_codes.get(qr_idx).cloned()
        {
            if !qr.text.is_empty() && write_unicode_text_to_clipboard(&qr.text) {
                win.set_transient_notice(i18n.tr("已复制二维码内容", "QR content copied"), 1800);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            return;
        }

        if win.roi_selecting {
            win.is_marquee_selecting = true;
            win.marquee_start = (x, y);
            win.marquee_curr = (x, y);
            unsafe {
                let _ = SetCapture(hwnd);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }

        let metrics = canvas_view::current_canvas_metrics_for_pane(win, cp);
        let can_pan = metrics.valid && metrics.pan_bounds.can_pan();

        if win.showing_translated && !win.peeking_original {
            let hit_tr = canvas_view::hit_test_translated_block(win, cp, x, y);
            if click_count == 2
                && let Some(line_idx) = hit_tr
            {
                let cur_tr = win
                    .translate_state
                    .translated_lines
                    .get(line_idx)
                    .cloned()
                    .unwrap_or_default();
                win.editing_translated_block = Some(line_idx);
                win.editing_translated_text = cur_tr;
                win.inline_edit_caret = win.editing_translated_text.chars().count();
                win.inline_edit_select_all = true;
                win.has_caret = false;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            if click_count == 2 && hit_tr.is_none() {
                let target = OcrResultViewMath::compute_double_click_zoom_target(win.zoom);
                apply_zoom_at(win, cp, x, y, target);
                return;
            }
            if can_pan {
                win.is_panning_canvas = true;
                win.pan_start_pt = (x, y);
                win.pan_start_offset = (win.pan_x, win.pan_y);
                win.has_caret = false;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            return;
        }

        let hit_line = canvas_view::hit_test_canvas_line(win, cp, x, y);

        if click_count == 2 && hit_line.is_none() {
            let target = OcrResultViewMath::compute_double_click_zoom_target(win.zoom);
            apply_zoom_at(win, cp, x, y, target);
            return;
        }

        if ((win.space_pan_key_held || is_vk_down(VK_SPACE)) && can_pan)
            || (can_pan && hit_line.is_none())
        {
            win.is_panning_canvas = true;
            win.pan_start_pt = (x, y);
            win.pan_start_offset = (win.pan_x, win.pan_y);
            win.has_caret = false;
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        if let Some(line_idx) = hit_line {
            win.has_caret = false;
            if click_count == 1 && is_vk_down(VK_CONTROL) {
                win.canvas_sel_anchor = None;
                win.canvas_sel_caret = None;
                if let Some(pos) = win
                    .selected_canvas_lines
                    .iter()
                    .position(|&idx| idx == line_idx)
                {
                    win.selected_canvas_lines.remove(pos);
                } else {
                    win.selected_canvas_lines.push(line_idx);
                    win.selected_canvas_lines.sort_unstable();
                }
            } else if click_count >= 3 {
                win.selected_canvas_lines = vec![line_idx];
                let len = win
                    .ocr_line_boxes
                    .get(line_idx)
                    .map_or(0, |b| b.text.chars().count());
                win.canvas_sel_anchor = Some((line_idx, 0));
                win.canvas_sel_caret = Some((line_idx, len));
                win.is_char_selecting_canvas = false;
            } else if click_count == 2 {
                let _ = canvas_view::select_and_copy_canvas_word_at(win, cp, x, y);
                win.is_char_selecting_canvas = false;
            } else {
                win.selected_canvas_lines = vec![line_idx];
                if let Some((li, ci)) = canvas_view::hit_test_canvas_char(win, cp, x, y) {
                    win.canvas_sel_anchor = Some((li, ci));
                    win.canvas_sel_caret = Some((li, ci));
                    win.is_char_selecting_canvas = true;
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                }
            }

            let linked_rows = win.document.text_rows_for_ocr_line(line_idx as i32);
            if let Some(&first_r) = linked_rows.first() {
                workbench_pane::scroll_row_into_view(win, first_r);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }

        win.selected_canvas_lines.clear();
        win.canvas_sel_anchor = None;
        win.canvas_sel_caret = None;
        win.has_caret = false;
        win.is_marquee_selecting = true;
        win.marquee_start = (x, y);
        win.marquee_curr = (x, y);
        unsafe {
            let _ = SetCapture(hwnd);
        }
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if win.editing_translated_block.is_some() {
        extras::commit_inline_translated_block_edit(win, true);
    }
    let wp = workbench_pane::workbench_pane_rect(win);
    if !wp.contains_point(x, y) {
        return;
    }

    if let Some(act) = win
        .cached_sub_items
        .iter()
        .find(|item| item.enabled && item.rect.contains_point(x, y))
        .map(|item| item.action)
    {
        win.pressed_target = PressedTarget::SubBar(act);
        unsafe {
            let _ = SetCapture(hwnd);
        }
        return;
    }

    if win.show_find_bar {
        if win.cached_find_rect.contains_point(x, y) {
            win.find_focus_field = 0;
            win.find_select_all = false;
            win.find_cursor_char = win.search_query.chars().count();
            win.has_caret = false;
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }
        if win.cached_replace_rect.contains_point(x, y) {
            win.find_focus_field = 1;
            win.replace_select_all = false;
            win.replace_cursor_char = win.replace_pattern.chars().count();
            win.has_caret = false;
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }
    }
    win.find_focus_field = 255;

    if let Some((row_idx, _)) = win
        .cached_block_copy_rects
        .iter()
        .find(|(_, r)| r.contains_point(x, y))
        .copied()
    {
        win.pressed_target = PressedTarget::LineCopy(row_idx);
        unsafe {
            let _ = SetCapture(hwnd);
        }
        return;
    }

    if win.cached_scrollbar_track.is_valid() && win.cached_scrollbar_track.contains_point(x, y) {
        if win.cached_scrollbar_thumb.contains_point(x, y) {
            win.dragging_scrollbar = true;
            win.scrollbar_drag_offset = y - win.cached_scrollbar_thumb.top;
        } else {
            let track_h = win.cached_scrollbar_track.height().max(1.0);
            let ratio = ((y - win.cached_scrollbar_track.top) / track_h).clamp(0.0, 1.0);
            win.text_scroll_y = ratio * win.text_max_scroll;
        }
        unsafe {
            let _ = SetCapture(hwnd);
        }
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let gutter = workbench_pane::gutter_rect_for_pane(win, wp);
    if gutter.is_valid() && gutter.contains_point(x, y) {
        if let Some((row_idx, _)) = win
            .cached_row_rects
            .iter()
            .find(|(_, r)| y >= r.top && y <= r.bottom)
            .copied()
        {
            if click_count >= 2 {
                let txt = workbench_pane::block_text_for_row(win, row_idx);
                if !txt.is_empty() && write_unicode_text_to_clipboard(&txt) {
                    win.copied_succeeded = true;
                    win.copied_line_index = Some(row_idx);
                    win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1400);
                    win.set_transient_notice(i18n.tr("已复制该行", "Line copied"), 1400);
                }
            } else if is_vk_down(VK_SHIFT) && win.selected_row_anchor >= 0 {
                win.selected_row_end = row_idx as i32;
            } else {
                win.selected_row_anchor = row_idx as i32;
                win.selected_row_end = row_idx as i32;
                win.is_selecting_rows = true;
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            win.has_caret = false;
            win.text_anchor = DocumentTextPos::default();
            win.text_caret = DocumentTextPos::default();
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    let vp = workbench_pane::text_content_viewport_rect(win, wp);
    if vp.contains_point(x, y) && !win.table_preview_mode {
        let pos = workbench_pane::hit_test_text_pos(win, wp, x, y);
        if click_count >= 3 && pos.is_valid() {
            workbench_pane::select_line_at(win, pos.line as usize);
        } else if click_count == 2 && pos.is_valid() {
            workbench_pane::select_word_at(win, pos);
        } else {
            let extend = is_vk_down(VK_SHIFT) && win.has_caret;
            win.text_caret = pos;
            if !extend {
                win.text_anchor = pos;
            }
            win.has_caret = pos.is_valid();
            win.selected_row_anchor = -1;
            win.selected_row_end = -1;
            win.is_selecting_text = true;
            unsafe {
                let _ = SetCapture(hwnd);
            }
        }
        if win.visible {
            let _ = win.render_workbench_window();
        }
    }
}

fn handle_left_button_up(hwnd: HWND, win: &mut OcrResultWindow, x: f32, y: f32) {
    let i18n = OverlayI18n::global();

    let pressed = std::mem::take(&mut win.pressed_target);
    match pressed {
        PressedTarget::Header(act) => {
            let still_inside = win
                .cached_header_items
                .iter()
                .any(|i| i.action == act && i.enabled && i.rect.contains_point(x, y));
            if still_inside {
                dispatch_header_action(hwnd, win, act);
            }
            return;
        }
        PressedTarget::CanvasBar(act) => {
            let still_inside = win
                .cached_canvas_bar_items
                .iter()
                .any(|i| i.action == act && i.enabled && i.rect.contains_point(x, y));
            if still_inside {
                extras::dispatch_canvas_bar_action(win, act);
            }
            return;
        }
        PressedTarget::ZoomBar(zbtn) => {
            let cp = canvas_view::canvas_pane_rect(win);
            let zbar = canvas_view::zoom_bar_layout_for_pane(win, cp);
            if zbar.hit_test(x, y) == zbtn {
                match zbtn {
                    OcrZoomBarButton::ZoomOut => {
                        let target = OcrResultViewMath::step_zoom_out(win.zoom);
                        apply_zoom_centered(win, cp, target);
                    }
                    OcrZoomBarButton::ZoomIn => {
                        let target = OcrResultViewMath::step_zoom_in(win.zoom);
                        apply_zoom_centered(win, cp, target);
                    }
                    OcrZoomBarButton::Reset | OcrZoomBarButton::Fit => {
                        win.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
                        win.pan_x = 0.0;
                        win.pan_y = 0.0;
                        if win.visible {
                            let _ = win.render_workbench_window();
                        }
                    }
                    OcrZoomBarButton::None => {}
                }
            }
            return;
        }
        PressedTarget::SubBar(act) => {
            let still_inside = win
                .cached_sub_items
                .iter()
                .any(|i| i.action == act && i.enabled && i.rect.contains_point(x, y));
            if still_inside {
                dispatch_sub_action(win, act);
            }
            return;
        }
        PressedTarget::Footer(fb) => {
            if hit_test_footer_button(win, x, y) == fb {
                dispatch_footer_action(win, fb);
            }
            return;
        }
        PressedTarget::LineCopy(row_idx) => {
            let still_inside = win
                .cached_block_copy_rects
                .iter()
                .any(|&(idx, r)| idx == row_idx && r.contains_point(x, y));
            if still_inside {
                let txt = workbench_pane::block_text_for_row(win, row_idx);
                if !txt.is_empty() && write_unicode_text_to_clipboard(&txt) {
                    win.copied_succeeded = true;
                    win.copied_line_index = Some(row_idx);
                    win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1400);
                    win.set_transient_notice(i18n.tr("已复制到剪贴板", "Copied"), 1400);
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
            }
            return;
        }
        PressedTarget::None => {}
    }

    let was_roi = win.roi_selecting && win.is_marquee_selecting;
    let roi_rect = if was_roi {
        let cp = canvas_view::canvas_pane_rect(win);
        canvas_view::screen_marquee_to_image_rect(
            win,
            cp,
            win.marquee_start.0,
            win.marquee_start.1,
            win.marquee_curr.0,
            win.marquee_curr.1,
        )
    } else {
        None
    };
    let need_render = win.is_marquee_selecting
        || win.dragging_scrollbar
        || win.is_panning_canvas
        || win.is_char_selecting_canvas;
    win.is_selecting_text = false;
    win.is_selecting_rows = false;
    win.is_marquee_selecting = false;
    win.is_panning_canvas = false;
    win.is_char_selecting_canvas = false;
    win.dragging_scrollbar = false;

    if let Some(rr) = roi_rect {
        extras::trigger_roi_re_recognize(win, rr);
    } else if need_render && win.visible {
        let _ = win.render_workbench_window();
    }
}

fn handle_mouse_move(win: &mut OcrResultWindow, x: f32, y: f32) {
    if win.is_panning_canvas {
        let dx = x - win.pan_start_pt.0;
        let dy = y - win.pan_start_pt.1;
        let cp = canvas_view::canvas_pane_rect(win);
        if win.image.is_some() {
            let s = OcrResultViewMath::safe_scale(win.dpi_scale);
            let img_vp = canvas_view::canvas_image_viewport_for_pane(win, cp);
            let m = canvas_view::current_canvas_metrics_for_pane(win, cp);
            let clamped = OcrResultViewMath::clamp_pan(
                win.pan_start_offset.0 + dx,
                win.pan_start_offset.1 + dy,
                img_vp,
                m.draw_width,
                m.draw_height,
                s,
                canvas_view::canvas_bottom_clearance(s),
            );
            win.pan_x = clamped.x;
            win.pan_y = clamped.y;
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    if win.is_char_selecting_canvas {
        let cp = canvas_view::canvas_pane_rect(win);
        if let Some((li, ci)) = canvas_view::hit_test_canvas_char(win, cp, x, y) {
            win.canvas_sel_caret = Some((li, ci));
            if let Some((la, _)) = win.canvas_sel_anchor {
                let lo = la.min(li);
                let hi = la.max(li);
                win.selected_canvas_lines = (lo..=hi).collect();
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    if win.is_marquee_selecting {
        win.marquee_curr = (x, y);
        if !win.roi_selecting {
            let cp = canvas_view::canvas_pane_rect(win);
            let dist = ((x - win.marquee_start.0).powi(2) + (y - win.marquee_start.1).powi(2)).sqrt();
            if dist > 4.0 {
                canvas_view::select_canvas_lines_in_marquee(
                    win,
                    cp,
                    win.marquee_start.0,
                    win.marquee_start.1,
                    x,
                    y,
                );
            }
        }
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if win.dragging_scrollbar && win.cached_scrollbar_track.is_valid() {
        let track_h =
            (win.cached_scrollbar_track.height() - win.cached_scrollbar_thumb.height()).max(1.0);
        let top = (y - win.scrollbar_drag_offset - win.cached_scrollbar_track.top).clamp(0.0, track_h);
        win.text_scroll_y = (top / track_h) * win.text_max_scroll;
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if win.is_selecting_rows {
        let wp = workbench_pane::workbench_pane_rect(win);
        let vp = workbench_pane::text_content_viewport_rect(win, wp);
        let mut scrolled = false;
        if win.text_max_scroll > 0.5 {
            if y < vp.top {
                win.text_scroll_y =
                    (win.text_scroll_y - (vp.top - y) * 0.35).clamp(0.0, win.text_max_scroll);
                scrolled = true;
            } else if y > vp.bottom {
                win.text_scroll_y =
                    (win.text_scroll_y + (y - vp.bottom) * 0.35).clamp(0.0, win.text_max_scroll);
                scrolled = true;
            }
        }
        let rows_len = win.document.rows().len();
        if rows_len > 0 {
            let rel_y = y - vp.top + win.text_scroll_y;
            let hit_row = if let Some(&(_, first_ty, _)) = win.cached_row_metrics.first()
                && rel_y <= first_ty
            {
                0
            } else if let Some(&(last_i, last_ty, last_h)) = win.cached_row_metrics.last()
                && rel_y >= last_ty + last_h
            {
                last_i
            } else {
                win.cached_row_metrics
                    .iter()
                    .find(|&&(_, ty, h)| rel_y < ty + h)
                    .map(|&(i, _, _)| i)
                    .unwrap_or(rows_len - 1)
            };
            if win.selected_row_end != hit_row as i32 || scrolled {
                win.selected_row_end = hit_row as i32;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        return;
    }

    if win.is_selecting_text {
        let wp = workbench_pane::workbench_pane_rect(win);
        let vp = workbench_pane::text_content_viewport_rect(win, wp);
        let mut scrolled = false;
        if win.text_max_scroll > 0.5 {
            if y < vp.top {
                win.text_scroll_y =
                    (win.text_scroll_y - (vp.top - y) * 0.35).clamp(0.0, win.text_max_scroll);
                scrolled = true;
            } else if y > vp.bottom {
                win.text_scroll_y =
                    (win.text_scroll_y + (y - vp.bottom) * 0.35).clamp(0.0, win.text_max_scroll);
                scrolled = true;
            }
        }
        let pos = workbench_pane::hit_test_text_pos(win, wp, x, y);
        if pos != win.text_caret || scrolled {
            win.text_caret = pos;
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    let next_header = win
        .cached_header_items
        .iter()
        .find(|i| i.rect.contains_point(x, y))
        .map(|i| i.action);
    let next_status_badge = !win.is_loading_state
        && !win.status_detail.trim().is_empty()
        && win.cached_status_badge_rect.is_valid()
        && win.cached_status_badge_rect.contains_point(x, y);

    let cp = canvas_view::canvas_pane_rect(win);
    let img_vp = canvas_view::canvas_image_viewport_for_pane(win, cp);
    let next_zoom = if img_vp.contains_point(x, y) {
        canvas_view::zoom_bar_layout_for_pane(win, cp).hit_test(x, y)
    } else {
        OcrZoomBarButton::None
    };
    let next_canvas_bar = win
        .cached_canvas_bar_items
        .iter()
        .find(|i| i.rect.contains_point(x, y))
        .map(|i| i.action);
    let next_qr = if next_zoom == OcrZoomBarButton::None
        && next_canvas_bar.is_none()
        && img_vp.contains_point(x, y)
    {
        canvas_view::hit_test_qr_code(win, cp, x, y)
    } else {
        None
    };
    let next_canvas_line = if next_zoom == OcrZoomBarButton::None
        && next_canvas_bar.is_none()
        && next_qr.is_none()
        && img_vp.contains_point(x, y)
    {
        canvas_view::hit_test_canvas_line(win, cp, x, y)
    } else {
        None
    };
    let next_tr_block = if next_zoom == OcrZoomBarButton::None
        && next_canvas_bar.is_none()
        && img_vp.contains_point(x, y)
    {
        canvas_view::hit_test_translated_block(win, cp, x, y)
    } else {
        None
    };

    let next_footer_btn = hit_test_footer_button(win, x, y);
    let next_sub = win
        .cached_sub_items
        .iter()
        .find(|i| i.rect.contains_point(x, y))
        .map(|i| i.action);

    let wp = workbench_pane::workbench_pane_rect(win);
    let gutter = workbench_pane::gutter_rect_for_pane(win, wp);
    let next_row = win
        .cached_row_rects
        .iter()
        .find(|(_, r)| r.contains_point(x, y))
        .map(|(idx, _)| *idx);
    let next_gutter_row = if gutter.is_valid() && gutter.contains_point(x, y) {
        win.cached_row_rects
            .iter()
            .find(|(_, r)| y >= r.top && y <= r.bottom)
            .map(|(idx, _)| *idx)
    } else {
        None
    };
    let next_copy_btn = win
        .cached_block_copy_rects
        .iter()
        .find(|(_, r)| r.contains_point(x, y))
        .map(|(idx, _)| *idx);
    let next_scrollbar = win.cached_scrollbar_track.is_valid()
        && win.cached_scrollbar_track.contains_point(x, y);

    let changed = next_header != win.hover_header_action
        || next_status_badge != win.hover_status_badge
        || next_zoom != win.hover_zoom_btn
        || next_canvas_bar != win.hover_canvas_bar
        || next_qr != win.hover_qr_index
        || next_canvas_line != win.hover_canvas_line
        || next_tr_block != win.hover_translated_block
        || next_footer_btn != win.hover_footer_btn
        || next_sub != win.hover_sub_action
        || next_row != win.hover_line_index
        || next_gutter_row != win.hover_gutter_row
        || next_copy_btn != win.hover_line_copy_btn
        || next_scrollbar != win.hover_scrollbar;

    if changed {
        win.hover_header_action = next_header;
        win.hover_status_badge = next_status_badge;
        win.hover_zoom_btn = next_zoom;
        win.hover_canvas_bar = next_canvas_bar;
        win.hover_qr_index = next_qr;
        win.hover_canvas_line = next_canvas_line;
        win.hover_translated_block = next_tr_block;
        win.hover_footer_btn = next_footer_btn;
        win.hover_sub_action = next_sub;
        win.hover_line_index = next_row;
        win.hover_gutter_row = next_gutter_row;
        win.hover_line_copy_btn = next_copy_btn;
        win.hover_scrollbar = next_scrollbar;
        if win.visible {
            let _ = win.render_workbench_window();
        }
    }
}

unsafe fn read_imm_string(himc: HIMC, gcs: IME_COMPOSITION_STRING) -> Option<String> {
    let byte_len = unsafe { ImmGetCompositionStringW(himc, gcs, None, 0) };
    if byte_len <= 0 {
        return None;
    }
    let u16_len = (byte_len as usize) / 2;
    let mut buf = vec![0u16; u16_len];
    let copied = unsafe {
        ImmGetCompositionStringW(
            himc,
            gcs,
            Some(buf.as_mut_ptr() as *mut c_void),
            (buf.len() * 2) as u32,
        )
    };
    if copied <= 0 {
        return None;
    }
    let actual = ((copied as usize) / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..actual]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_F11;

    #[test]
    fn ocr_syscommand_blocks_contexthelp_and_f11_toggles_maximize() {
        let res = unsafe {
            ocr_result_wnd_proc(
                HWND::default(),
                WM_SYSCOMMAND,
                WPARAM(SC_CONTEXTHELP as usize),
                LPARAM(0),
            )
        };
        assert_eq!(res, LRESULT(0));

        let mut win = OcrResultWindow::default();
        win.visible = false;
        assert!(!win.maximized);
        handle_key_down(&mut win, VK_F11);
        assert!(win.maximized);
        handle_key_down(&mut win, VK_F11);
        assert!(!win.maximized);
    }

    #[test]
    fn ocr_wm_close_never_drops_under_lock_contention() {
        let _ui_guard = crate::native_win::lock_test_ui();
        {
            let mut win = global_ocr_result_window().lock().unwrap();
            win.visible = true;
            PENDING_OCR_CLOSE.store(false, Ordering::Release);

            let _ = unsafe { ocr_result_wnd_proc(HWND::default(), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            assert!(PENDING_OCR_CLOSE.load(Ordering::Acquire));
        }

        let _ = unsafe { ocr_result_wnd_proc(HWND::default(), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        assert!(!PENDING_OCR_CLOSE.load(Ordering::Acquire));
        assert!(!global_ocr_result_window().lock().unwrap().visible);
    }
}

//! OCR 结果工作台 Win32 原生消息分发与键鼠 / IME 交互管线：
//! - `WM_NCCALCSIZE`（`IsZoomed` 下先裁剪 `rcWork` 再返回 `0`）、`WM_GETMINMAXINFO` (`560x360` DIP 最小尺寸)、`WM_NCHITTEST` 8 向缩放与标题栏拖拽；
//! - `WM_SYSCOMMAND` / `WM_MENUCHAR` / `WM_HELP` 键盘抢焦屏蔽；
//! - 鼠标单双三击选词选行、画布光标中心缩放/平移/框选、右侧滚轮与滚动条拖拽；
//! - `WM_CHAR` UTF-16 代理对、`WM_IME_*` 输入法组合串、快捷键 (`Ctrl+F/H/C/A/V/Z/Y`, `F3`, `Esc`, `Tab`, `Space`)；
//! - `WM_APP_OCR_TRANSLATE_DONE` 原位翻译结果令牌校验消费。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{OcrInPlaceStyle, OcrResultViewMath, OcrViewMode, OcrZoomBarButton};
use t3k_ocr::ui::workbench_doc::DocumentTextPos;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PAINTSTRUCT,
    ScreenToClient,
};
use windows::Win32::UI::Input::Ime::{
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC, IME_COMPOSITION_STRING, ImmGetCompositionStringW,
    ImmGetContext, ImmReleaseContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VIRTUAL_KEY, VK_ADD, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F3,
    VK_F11, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_NUMPAD0, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_CROSS, IDC_HAND,
    IDC_IBEAM, IDC_SIZEALL, IsZoomed, LoadCursorW, MINMAXINFO, MNC_CLOSE, NCCALCSIZE_PARAMS,
    PostMessageW, SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor,
    SetWindowPos, ShowWindow, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES,
    WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_HELP,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MENUCHAR,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_NCMBUTTONDBLCLK, WM_NCPAINT, WM_PAINT, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_THEMECHANGED,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

use super::{
    FooterButton, HEADER_HEIGHT_BASE, HeaderAction, MIN_WINDOW_H_DIP, MIN_WINDOW_W_DIP,
    OcrResultWindow, SubBarAction, WM_APP_OCR_REPAINT, WM_APP_OCR_ROI_DONE,
    WM_APP_OCR_TEXT_TRANSLATE_DONE, WM_APP_OCR_TRANSLATE_DONE, canvas_view, extras,
    global_ocr_result_window, render, workbench_pane,
};
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{compute_effective_ui_scale, now_epoch_ms, query_primary_work_area};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::annotator_overlay::input::{
    sync_text_ime_candidate_pos, sync_window_ime_enabled,
};
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::{
    DwmBackdropCache, apply_overlay_rounded_corners, handle_overlay_nc_message,
};

static PENDING_OCR_CLOSE: AtomicBool = AtomicBool::new(false);
static PENDING_OCR_REPAINT: AtomicBool = AtomicBool::new(false);

thread_local! {
    static TRACKING_MOUSE_LEAVE: RefCell<bool> = const { RefCell::new(false) };
    static MULTI_CLICK: RefCell<workbench_pane::MultiClickTracker> = RefCell::new(workbench_pane::MultiClickTracker::default());
}

#[inline]
fn signed_x_lparam(lparam: LPARAM) -> i32 {
    (lparam.0 as u32 & 0xFFFF) as i16 as i32
}

#[inline]
fn signed_y_lparam(lparam: LPARAM) -> i32 {
    ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32
}

#[inline]
fn is_vk_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetKeyState(vk.0 as i32) & 0x8000u16 as i16) != 0 }
}

/// 纯策略：计算 `WM_NCHITTEST` 返回值（缩放边角 `10..=17`、顶栏交互控件 `HTCLIENT(1)`、顶栏空白 `HTCAPTION(2)`）。
pub fn classify_nchittest(
    win: &OcrResultWindow,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    zoomed: bool,
) -> u32 {
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    if !zoomed {
        let edge = (6.0 * s).max(5.0);
        let left = cx < edge;
        let right = cx >= (w - edge);
        let top = cy < edge;
        let bottom = cy >= (h - edge);
        match (left, top, right, bottom) {
            (true, true, _, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, _, true, true) => return HTBOTTOMRIGHT,
            (true, _, _, _) => return HTLEFT,
            (_, _, true, _) => return HTRIGHT,
            (_, true, _, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => {}
        }
    }

    let header_h = HEADER_HEIGHT_BASE * s;
    if cy >= 0.0 && cy < header_h {
        for item in &win.cached_header_items {
            if item.rect.contains_point(cx, cy) {
                return HTCLIENT;
            }
        }
        return HTCAPTION;
    }
    HTCLIENT
}

/// 纯策略：求解 OCR 结果工作台客户区鼠标光标（覆盖底栏按钮、滚动条、行号槽、画布上下文条、二维码与放大可平移画布）。
pub fn classify_ocr_cursor(win: &OcrResultWindow, cx: f32, cy: f32) -> windows::core::PCWSTR {
    if win.is_panning_canvas {
        return IDC_SIZEALL;
    }
    if win.is_marquee_selecting || win.roi_selecting {
        return IDC_CROSS;
    }
    if win.hover_header_action.is_some()
        || win.hover_zoom_btn != OcrZoomBarButton::None
        || win.hover_sub_action.is_some()
        || win.hover_line_copy_btn.is_some()
        || win.hover_canvas_bar.is_some()
        || win.hover_qr_index.is_some()
        || win.hover_footer_btn != FooterButton::None
        || (win.cached_scrollbar_track.is_valid() && win.cached_scrollbar_track.contains_point(cx, cy))
    {
        return IDC_HAND;
    }
    let wp = workbench_pane::workbench_pane_rect(win);
    if wp.is_valid() {
        let gutter = workbench_pane::gutter_rect_for_pane(win, wp);
        if gutter.is_valid() && gutter.contains_point(cx, cy) {
            return IDC_HAND;
        }
    }
    if win.hover_canvas_line.is_some() || win.hover_line_index.is_some() {
        return IDC_IBEAM;
    }
    let cp = canvas_view::canvas_pane_rect(win);
    if cp.is_valid() && cp.contains_point(cx, cy) && win.zoom > 1.01 {
        return IDC_SIZEALL;
    }
    if wp.contains_point(cx, cy) {
        return IDC_IBEAM;
    }
    IDC_ARROW
}

/// 恢复工作台自适应默认尺寸并居中显示（`Ctrl+双击顶栏` / `中键双击顶栏`）。
fn reset_window_to_centered_default(hwnd: HWND, win: &mut OcrResultWindow) {
    let work = monitor_work_area_for_hwnd(hwnd);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let def_w = ((1040.0 * s).round() as i32).min(work.width.max(MIN_WINDOW_W_DIP));
    let def_h = ((680.0 * s).round() as i32).min(work.height.max(MIN_WINDOW_H_DIP));
    let nx = work.x + (work.width - def_w) / 2;
    let ny = work.y + (work.height - def_h) / 2;
    win.maximized = false;
    win.window_rect = t3k_ocr::types::PixelRect::new(nx, ny, def_w, def_h);
    win.restore_rect = win.window_rect;
    if !cfg!(test) && !hwnd.is_invalid() && !hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_RESTORE);
            let _ = SetWindowPos(hwnd, None, nx, ny, def_w, def_h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let radius = (10.0 * s).round() as i32;
        let _ = apply_overlay_rounded_corners(hwnd, def_w, def_h, radius);
    }
    extras::persist_window_geometry(win);
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

/// 根据当前焦点同步 IME 门控与候选框跟随（非编辑态彻底屏蔽 IME，编辑态精准跟随光标）。
fn sync_ocr_ime_state(hwnd: HWND, win: &OcrResultWindow) {
    if cfg!(test) || hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    let editing = win.has_caret
        || (win.show_find_bar && win.find_focus_field <= 1)
        || win.editing_translated_block.is_some();
    sync_window_ime_enabled(hwnd, editing);
    if !editing {
        return;
    }
    if win.show_find_bar && win.find_focus_field <= 1 {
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

fn monitor_work_area_for_hwnd(hwnd: HWND) -> t3k_ocr::types::PixelRect {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if windows::Win32::Graphics::Gdi::GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let r = mi.rcWork;
            return t3k_ocr::types::PixelRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }
    let r = query_primary_work_area();
    t3k_ocr::types::PixelRect::new(r.left, r.top, r.width(), r.height())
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
                    if unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(hmon, &mut mi).as_bool() } {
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
            if unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(hmon, &mut mi).as_bool() } {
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
                if unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).is_ok()
                        && ScreenToClient(hwnd, &mut pt).as_bool()
                } && let Ok(win) = global_ocr_result_window().try_lock()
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
            let _new_dpi = (wparam.0 & 0xFFFF) as u32;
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
                // 互斥锁瞬态竞争时绝不白板：立即将最近完成的双缓冲 DIB 贴出并异步补绘最新帧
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
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            let is_dbl = msg == WM_LBUTTONDBLCLK;
            let click_count = MULTI_CLICK.with(|mc| {
                let c = mc.borrow_mut().register_click(x.round() as i32, y.round() as i32);
                if is_dbl && c < 2 { 2 } else { c }
            });
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                handle_left_button_down(hwnd, &mut win, x, y, click_count);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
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
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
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
                    || win.hover_line_index.is_some()
                    || win.hover_line_copy_btn.is_some()
                    || win.hover_canvas_bar.is_some()
                    || win.hover_qr_index.is_some()
                    || win.hover_footer_btn != FooterButton::None;
                win.hover_header_action = None;
                win.hover_zoom_btn = OcrZoomBarButton::None;
                win.hover_sub_action = None;
                win.hover_canvas_line = None;
                win.hover_line_index = None;
                win.hover_line_copy_btn = None;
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
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let was_roi = win.roi_selecting && win.is_marquee_selecting;
                let roi_rect = if was_roi {
                    let cp = canvas_view::canvas_pane_rect(&win);
                    canvas_view::screen_marquee_to_image_rect(
                        &win,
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
                    extras::trigger_roi_re_recognize(&mut win, rr);
                } else if need_render && win.visible {
                    let _ = win.render_workbench_window();
                }
                sync_ocr_ime_state(hwnd, &win);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                let cp = canvas_view::canvas_pane_rect(&win);
                if cp.contains_point(x, y) {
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
            unsafe {
                let _ = ReleaseCapture();
            }
            let x = signed_x_lparam(lparam) as f32;
            let y = signed_y_lparam(lparam) as f32;
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                win.is_panning_canvas = false;
                // 1:1 轻击中键（移动 < 4px）一键复位缩放至 1:1 / 适应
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
                && win.peeking_original
            {
                win.peeking_original = false;
                if win.visible {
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
                    unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0) }.max(0) as usize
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
                        workbench_pane::handle_text_char(&mut win, &committed);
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
        WM_CLOSE => {
            if let Ok(mut win) = global_ocr_result_window().try_lock() {
                PENDING_OCR_CLOSE.store(false, Ordering::Release);
                win.close();
            } else {
                // 锁被后台渲染/翻译暂时占用时绝不静默丢弃：立即隐藏并标记延迟关闭后重投 WM_CLOSE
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

    // 1. 顶栏动作区（确保所有顶栏按钮点击响应一致）
    let header_hit = win
        .cached_header_items
        .iter()
        .find(|item| item.enabled && item.rect.contains_point(x, y))
        .map(|item| item.action);
    if let Some(act) = header_hit {
        dispatch_header_action(hwnd, win, act);
        return;
    }

    // 2. 底部快捷按钮与高精度离线 OCR 引导胶囊
    if win.cached_footer_guide_rect.is_valid() && win.cached_footer_guide_rect.contains_point(x, y) {
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host(
                "settings.openPage",
                serde_json::json!({ "page": "ocr" }),
            );
        }
        win.set_transient_notice(i18n.tr("已跳转 OCR 离线模型设置", "Opening OCR model settings"), 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    if win.cached_footer_copy_rect.contains_point(x, y) {
        let _ = win.copy_all_or_selection();
        return;
    }
    if win.cached_footer_md_rect.contains_point(x, y) {
        win.export_markdown_via_worker();
        return;
    }
    if win.cached_footer_close_rect.contains_point(x, y) {
        win.close();
        return;
    }

    // 3. 左画布区（30px 上下文条 -> 二维码绿框 -> 缩放条 -> 译图双击改字 -> ROI 拖框 -> 字符划选/平移）
    let cp = canvas_view::canvas_pane_rect(win);
    if cp.contains_point(x, y) {
        if win.editing_translated_block.is_some() {
            extras::commit_inline_translated_block_edit(win, true);
        }
        win.find_focus_field = 255;

        // 3.1 顶部 30px 画布上下文工具条
        if let Some(act) = win
            .cached_canvas_bar_items
            .iter()
            .find(|i| i.enabled && i.rect.contains_point(x, y))
            .map(|i| i.action)
        {
            extras::dispatch_canvas_bar_action(win, act);
            return;
        }

        // 3.2 缩放胶囊
        let zbar = canvas_view::zoom_bar_layout_for_pane(win, cp);
        match zbar.hit_test(x, y) {
            OcrZoomBarButton::ZoomOut => {
                let target = OcrResultViewMath::step_zoom_out(win.zoom);
                apply_zoom_centered(win, cp, target);
                return;
            }
            OcrZoomBarButton::ZoomIn => {
                let target = OcrResultViewMath::step_zoom_in(win.zoom);
                apply_zoom_centered(win, cp, target);
                return;
            }
            OcrZoomBarButton::Reset | OcrZoomBarButton::Fit => {
                win.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
                win.pan_x = 0.0;
                win.pan_y = 0.0;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            OcrZoomBarButton::None => {}
        }

        // 3.3 二维码绿框单击即复制
        if let Some(qr_idx) = canvas_view::hit_test_qr_code(win, cp, x, y)
            && let Some(qr) = win.qr_codes.get(qr_idx).cloned()
        {
            if !qr.text.is_empty() && write_unicode_text_to_clipboard(&qr.text) {
                win.set_transient_notice(i18n.tr("二维码内容已复制", "QR code copied"), 1800);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            return;
        }

        // 3.4 ROI 局部重识框选态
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

        let hit_line = canvas_view::hit_test_canvas_line(win, cp, x, y);

        // 3.5 译图模式下双击译文块启动内联改字
        if click_count == 2
            && win.showing_translated
            && !win.peeking_original
            && let Some(line_idx) = hit_line
        {
            let cur_tr = win
                .translate_state
                .translated_lines
                .get(line_idx)
                .cloned()
                .unwrap_or_default();
            win.editing_translated_block = Some(line_idx);
            win.editing_translated_text = cur_tr;
            sync_ocr_ime_state(hwnd, win);
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }

        // 3.6 空白区双击快速 1x <-> 2x 缩放
        if click_count == 2 && hit_line.is_none() {
            let target = OcrResultViewMath::compute_double_click_zoom_target(win.zoom);
            apply_zoom_at(win, cp, x, y, target);
            return;
        }

        // 3.7 按住 Space 或放大态点空白区 -> 拖拽平移画布
        if is_vk_down(VK_SPACE) || (win.zoom > 1.01 && hit_line.is_none()) {
            win.is_panning_canvas = true;
            win.pan_start_pt = (x, y);
            win.pan_start_offset = (win.pan_x, win.pan_y);
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        // 3.8 命中字符盒 -> 精确字符级划选（双击选词 / 三击选整行 / 拖动跨行字符划选）
        if let Some(line_idx) = hit_line {
            win.selected_canvas_lines = vec![line_idx];
            if let Some((li, ci)) = canvas_view::hit_test_canvas_char(win, cp, x, y) {
                if click_count >= 3 {
                    let len = win
                        .ocr_line_boxes
                        .get(li)
                        .map_or(0, |b| b.text.chars().count());
                    win.canvas_sel_anchor = Some((li, 0));
                    win.canvas_sel_caret = Some((li, len));
                    win.is_char_selecting_canvas = false;
                } else if click_count == 2 {
                    let text = win.ocr_line_boxes.get(li).map_or("", |b| b.text.as_str());
                    let chars: Vec<char> = text.chars().collect();
                    if !chars.is_empty() {
                        let idx = ci.min(chars.len() - 1);
                        let is_w = |c: char| c.is_alphanumeric() || c == '_';
                        let kind = is_w(chars[idx]);
                        let mut lo = idx;
                        while lo > 0 && is_w(chars[lo - 1]) == kind && chars[lo - 1] != ' ' {
                            lo -= 1;
                        }
                        let mut hi = idx + 1;
                        while hi < chars.len() && is_w(chars[hi]) == kind && chars[hi] != ' ' {
                            hi += 1;
                        }
                        win.canvas_sel_anchor = Some((li, lo));
                        win.canvas_sel_caret = Some((li, hi));
                    }
                    win.is_char_selecting_canvas = false;
                } else {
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
                win.selected_row_anchor = first_r as i32;
                win.selected_row_end = *linked_rows.last().unwrap_or(&first_r) as i32;
                win.text_caret = DocumentTextPos::new(first_r as i32, 0);
                win.text_anchor = win.text_caret;
                win.has_caret = true;
                workbench_pane::scroll_caret_into_view(win);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }

        // 未放大空白区：允许矩形框选多行
        win.selected_canvas_lines.clear();
        win.canvas_sel_anchor = None;
        win.canvas_sel_caret = None;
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

    // 4. 右工作台面板交互
    let wp = workbench_pane::workbench_pane_rect(win);
    if !wp.contains_point(x, y) {
        return;
    }

    // 子工具栏与查找替换按钮
    let sub_hit = win
        .cached_sub_items
        .iter()
        .find(|item| item.enabled && item.rect.contains_point(x, y))
        .map(|item| item.action);
    if let Some(act) = sub_hit {
        dispatch_sub_action(win, act);
        return;
    }

    if win.show_find_bar {
        if win.cached_find_rect.contains_point(x, y) {
            win.find_focus_field = 0;
            win.find_cursor_char = win.search_query.chars().count();
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }
        if win.cached_replace_rect.contains_point(x, y) {
            win.find_focus_field = 1;
            win.replace_cursor_char = win.replace_pattern.chars().count();
            if win.visible {
                let _ = win.render_workbench_window();
            }
            return;
        }
    }
    win.find_focus_field = 255;

    // 逐块复制微按钮
    if let Some((row_idx, _)) = win
        .cached_block_copy_rects
        .iter()
        .find(|(_, r)| r.contains_point(x, y))
        .copied()
    {
        let txt = workbench_pane::block_text_for_row(win, row_idx);
        if !txt.is_empty() && write_unicode_text_to_clipboard(&txt) {
            win.copied_line_index = Some(row_idx);
            win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1400);
            win.set_transient_notice(i18n.tr("已复制到剪贴板", "Copied"), 1400);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    // 滚动条拖拽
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

    // 30px 左侧行号槽整行点击选择（支持 Shift+点击连续多选 + 双击一键复制该行）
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
            win.text_caret = DocumentTextPos::new(row_idx as i32, 0);
            win.text_anchor = win.text_caret;
            win.has_caret = true;
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    // 正文字符点击 / 双击选词 / 三击选行
    let vp = workbench_pane::text_content_viewport_rect(win, wp);
    if vp.contains_point(x, y) {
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

fn handle_mouse_move(win: &mut OcrResultWindow, x: f32, y: f32) {
    if win.is_panning_canvas {
        let dx = x - win.pan_start_pt.0;
        let dy = y - win.pan_start_pt.1;
        let cp = canvas_view::canvas_pane_rect(win);
        if let Some(ref img) = win.image {
            let s = OcrResultViewMath::safe_scale(win.dpi_scale);
            let m = canvas_view::current_canvas_metrics_for_pane(win, cp);
            let clamped = OcrResultViewMath::clamp_pan(
                win.pan_start_offset.0 + dx,
                win.pan_start_offset.1 + dy,
                cp,
                m.draw_width,
                m.draw_height,
                s,
                (OcrResultViewMath::ZOOM_BAR_HEIGHT_BASE + 14.0) * s,
            );
            let _ = img;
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
        let track_h = (win.cached_scrollbar_track.height() - win.cached_scrollbar_thumb.height()).max(1.0);
        let top = (y - win.scrollbar_drag_offset - win.cached_scrollbar_track.top).clamp(0.0, track_h);
        win.text_scroll_y = (top / track_h) * win.text_max_scroll;
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if win.is_selecting_rows {
        if let Some((row_idx, _)) = win
            .cached_row_rects
            .iter()
            .find(|(_, r)| y >= r.top && y <= r.bottom)
            .copied()
        {
            if win.selected_row_end != row_idx as i32 {
                win.selected_row_end = row_idx as i32;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        return;
    }

    if win.is_selecting_text {
        let wp = workbench_pane::workbench_pane_rect(win);
        let pos = workbench_pane::hit_test_text_pos(win, wp, x, y);
        if pos != win.text_caret {
            win.text_caret = pos;
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        return;
    }

    // 非拖拽态仅在悬停命中对象变化时重绘
    let next_header = win
        .cached_header_items
        .iter()
        .find(|i| i.rect.contains_point(x, y))
        .map(|i| i.action);
    let cp = canvas_view::canvas_pane_rect(win);
    let next_zoom = if cp.contains_point(x, y) {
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
        && cp.contains_point(x, y)
    {
        canvas_view::hit_test_qr_code(win, cp, x, y)
    } else {
        None
    };
    let next_canvas_line = if next_zoom == OcrZoomBarButton::None
        && next_canvas_bar.is_none()
        && next_qr.is_none()
        && cp.contains_point(x, y)
    {
        canvas_view::hit_test_canvas_line(win, cp, x, y)
    } else {
        None
    };
    let next_footer_btn = if win.cached_footer_guide_rect.is_valid()
        && win.cached_footer_guide_rect.contains_point(x, y)
    {
        FooterButton::OfflineGuide
    } else if win.cached_footer_copy_rect.contains_point(x, y) {
        FooterButton::CopyAll
    } else if win.cached_footer_md_rect.contains_point(x, y) {
        FooterButton::ExportMd
    } else if win.cached_footer_close_rect.contains_point(x, y) {
        FooterButton::Close
    } else {
        FooterButton::None
    };
    let next_sub = win
        .cached_sub_items
        .iter()
        .find(|i| i.rect.contains_point(x, y))
        .map(|i| i.action);
    let next_row = win
        .cached_row_rects
        .iter()
        .find(|(_, r)| r.contains_point(x, y))
        .map(|(idx, _)| *idx);
    let next_copy_btn = win
        .cached_block_copy_rects
        .iter()
        .find(|(_, r)| r.contains_point(x, y))
        .map(|(idx, _)| *idx);

    let changed = next_header != win.hover_header_action
        || next_zoom != win.hover_zoom_btn
        || next_canvas_bar != win.hover_canvas_bar
        || next_qr != win.hover_qr_index
        || next_canvas_line != win.hover_canvas_line
        || next_footer_btn != win.hover_footer_btn
        || next_sub != win.hover_sub_action
        || next_row != win.hover_line_index
        || next_copy_btn != win.hover_line_copy_btn;

    if changed {
        win.hover_header_action = next_header;
        win.hover_zoom_btn = next_zoom;
        win.hover_canvas_bar = next_canvas_bar;
        win.hover_qr_index = next_qr;
        win.hover_canvas_line = next_canvas_line;
        win.hover_footer_btn = next_footer_btn;
        win.hover_sub_action = next_sub;
        win.hover_line_index = next_row;
        win.hover_line_copy_btn = next_copy_btn;
        if win.visible {
            let _ = win.render_workbench_window();
        }
    }
}

fn dispatch_header_action(hwnd: HWND, win: &mut OcrResultWindow, act: HeaderAction) {
    match act {
        HeaderAction::HistoryMenu => {
            if let Some(item) = win
                .cached_header_items
                .iter()
                .find(|i| i.action == HeaderAction::HistoryMenu)
                .cloned()
            {
                extras::show_history_popup_menu(
                    hwnd,
                    win,
                    item.rect.left.round() as i32,
                    item.rect.bottom.round() as i32,
                );
            }
        }
        HeaderAction::ViewInPlace => win.set_view_mode(OcrViewMode::InPlace),
        HeaderAction::ViewSplit => win.set_view_mode(OcrViewMode::Split),
        HeaderAction::ViewText => win.set_view_mode(OcrViewMode::Text),
        HeaderAction::ToggleInPlaceStyle => {
            let next = match win.inplace_style {
                OcrInPlaceStyle::Overlay => OcrInPlaceStyle::CleanLayout,
                OcrInPlaceStyle::CleanLayout => OcrInPlaceStyle::Overlay,
            };
            win.set_inplace_style(next);
        }
        HeaderAction::CopyAll => {
            let _ = win.copy_all_or_selection();
        }
        HeaderAction::ExportMd => win.export_markdown_via_worker(),
        HeaderAction::ToggleTable => win.toggle_table_preview(),
        HeaderAction::ExportCsv => win.export_csv_via_worker(),
        HeaderAction::Pin => {
            let _ = win.promote_to_pin();
        }
        HeaderAction::MergeLines => win.toggle_merge_paragraphs(),
        HeaderAction::Translate => win.trigger_top_bar_translate(),
        HeaderAction::ToggleFindReplace => {
            win.show_find_bar = !win.show_find_bar;
            if win.show_find_bar {
                win.find_focus_field = 0;
                workbench_pane::recompute_find_matches(win);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        HeaderAction::PinTop => win.toggle_always_on_top(),
        HeaderAction::Minimize => win.minimize_window(),
        HeaderAction::MaximizeRestore => {
            let work = monitor_work_area_for_hwnd(hwnd);
            win.toggle_maximize_restore(work);
        }
        HeaderAction::Close => win.close(),
    }
}

fn dispatch_sub_action(win: &mut OcrResultWindow, act: SubBarAction) {
    let i18n = OverlayI18n::global();
    match act {
        SubBarAction::Undo => {
            if win.document.undo() {
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::Redo => {
            if win.document.redo() {
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::RestoreOriginal => {
            if win.document.restore_original() {
                win.text_scroll_y = 0.0;
                win.has_caret = false;
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::StripBlanks => {
            if win.document.strip_blank_lines() {
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::CollapseSpaces => {
            if win.document.collapse_extra_spaces() {
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::ConvertChineseScript => {
            let _ = extras::run_convert_chinese_script(win);
            return;
        }
        SubBarAction::CleanCopy => {
            let _ = extras::run_clean_copy(win);
            return;
        }
        SubBarAction::ToggleTextTranslation => {
            extras::toggle_text_pane_translation(win);
            return;
        }
        SubBarAction::SpeakTts => {
            extras::dispatch_canvas_bar_action(win, super::CanvasBarAction::SpeakTts);
            return;
        }
        SubBarAction::LookupSearch => {
            extras::dispatch_canvas_bar_action(win, super::CanvasBarAction::LookupSearch);
            return;
        }
        SubBarAction::ToggleRegexMode => {
            win.regex_mode = !win.regex_mode;
            workbench_pane::recompute_find_matches(win);
        }
        SubBarAction::ToggleTable => {
            win.toggle_table_preview();
            return;
        }
        SubBarAction::CopyTableTsv => {
            let tsv = win.document.effective_table().to_tsv("\n");
            if !tsv.is_empty() && write_unicode_text_to_clipboard(&tsv) {
                win.set_transient_notice(i18n.tr("表格已复制 (TSV)", "Copied table (TSV)"), 1800);
            }
        }
        SubBarAction::CopyTableMd => {
            let md = win.document.effective_table().to_markdown();
            if !md.is_empty() && write_unicode_text_to_clipboard(&md) {
                win.set_transient_notice(i18n.tr("Markdown 表格已复制", "Markdown table copied"), 1800);
            }
        }
        SubBarAction::ExportCsv => {
            win.export_csv_via_worker();
            return;
        }
        SubBarAction::ToggleFindReplace => {
            win.show_find_bar = !win.show_find_bar;
            if win.show_find_bar {
                win.find_focus_field = 0;
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::FindPrev => workbench_pane::jump_find_match(win, false),
        SubBarAction::FindNext => workbench_pane::jump_find_match(win, true),
        SubBarAction::ReplaceOne => {
            let _ = workbench_pane::replace_current_match(win);
        }
        SubBarAction::ReplaceAll => {
            let n = workbench_pane::replace_all_matches(win);
            if n == 0 {
                win.set_transient_notice(i18n.tr("未找到匹配项", "No match found"), 1600);
            }
        }
        SubBarAction::CloseFind => {
            win.show_find_bar = false;
            win.find_focus_field = 255;
        }
        SubBarAction::CopyBlock(_) => {}
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

fn apply_zoom_centered(win: &mut OcrResultWindow, cp: FloatRect, target_zoom: f32) {
    let cx = (cp.left + cp.right) * 0.5;
    let cy = (cp.top + cp.bottom) * 0.5;
    apply_zoom_at(win, cp, cx, cy, target_zoom);
}

fn apply_zoom_at(win: &mut OcrResultWindow, cp: FloatRect, ax: f32, ay: f32, target_zoom: f32) {
    let Some(ref img) = win.image else {
        return;
    };
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let bottom_clear = (OcrResultViewMath::ZOOM_BAR_HEIGHT_BASE + 14.0) * s;
    let new_pan = OcrResultViewMath::compute_centered_zoom_pan(
        cp,
        img.width as i32,
        img.height as i32,
        win.zoom,
        target_zoom,
        win.pan_x,
        win.pan_y,
        ax,
        ay,
        s,
        bottom_clear,
    );
    win.zoom = OcrResultViewMath::clamp_zoom(target_zoom);
    win.pan_x = new_pan.x;
    win.pan_y = new_pan.y;
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

fn handle_key_down(win: &mut OcrResultWindow, vk: VIRTUAL_KEY) {
    let ctrl = is_vk_down(VK_CONTROL);
    let shift = is_vk_down(VK_SHIFT);
    let alt = is_vk_down(VK_MENU);

    // 译图块双击内联改字快捷键拦截
    if win.editing_translated_block.is_some() {
        match vk {
            VK_RETURN => extras::commit_inline_translated_block_edit(win, true),
            VK_ESCAPE => extras::commit_inline_translated_block_edit(win, false),
            VK_BACK => {
                win.editing_translated_text.pop();
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            _ => {}
        }
        return;
    }

    // Alt+Enter 最大化/还原切换
    if alt && vk == VK_RETURN {
        let hw = HWND(win.hwnd_raw as *mut c_void);
        let work = if !hw.is_invalid() && !hw.0.is_null() {
            monitor_work_area_for_hwnd(hw)
        } else {
            let r = query_primary_work_area();
            t3k_ocr::types::PixelRect::new(r.left, r.top, r.width(), r.height())
        };
        win.toggle_maximize_restore(work);
        return;
    }

    if ctrl {
        match vk.0 {
            0x4D => {
                // Ctrl+M -> 合并段落切换
                win.toggle_merge_paragraphs();
                return;
            }
            0x4B if shift => {
                // Ctrl+Shift+K -> 删除当前或选中行（入撤销栈）
                let (lo, hi) = if win.selected_row_anchor >= 0 && win.selected_row_end >= 0 {
                    (win.selected_row_anchor, win.selected_row_end)
                } else if win.has_caret && win.text_caret.line >= 0 {
                    (win.text_caret.line, win.text_caret.line)
                } else {
                    (-1, -1)
                };
                if lo >= 0 {
                    let out = win.document.delete_row_range(lo, hi);
                    if out.changed {
                        win.text_anchor = out.new_anchor;
                        win.text_caret = out.new_caret;
                        win.has_caret = out.new_caret.is_valid();
                        win.selected_row_anchor = -1;
                        win.selected_row_end = -1;
                        workbench_pane::recompute_find_matches(win);
                        if win.visible {
                            let _ = win.render_workbench_window();
                        }
                    }
                }
                return;
            }
            0x46 => {
                // Ctrl+F
                win.show_find_bar = true;
                win.find_focus_field = 0;
                let sel = workbench_pane::selected_text_or_rows_utf8(win);
                if !sel.is_empty() && !sel.contains('\n') {
                    win.search_query = sel;
                }
                win.find_cursor_char = win.search_query.chars().count();
                workbench_pane::recompute_find_matches(win);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x48 => {
                // Ctrl+H
                win.show_find_bar = true;
                win.find_focus_field = 1;
                win.replace_cursor_char = win.replace_pattern.chars().count();
                workbench_pane::recompute_find_matches(win);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x43 => {
                // Ctrl+C
                let _ = win.copy_all_or_selection();
                return;
            }
            0x58 => {
                // Ctrl+X
                let _ = win.copy_all_or_selection();
                if workbench_pane::handle_text_delete(win) || workbench_pane::handle_text_backspace(win) {
                    workbench_pane::recompute_find_matches(win);
                }
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x57 => {
                // Ctrl+W -> 关闭结果工作台
                win.close();
                return;
            }
            0x41 => {
                // Ctrl+A
                let rows = win.document.rows();
                if !rows.is_empty() {
                    let last = rows.len() - 1;
                    win.text_anchor = DocumentTextPos::new(0, 0);
                    win.text_caret = DocumentTextPos::new(last as i32, rows[last].text.chars().count());
                    win.has_caret = true;
                    win.selected_row_anchor = 0;
                    win.selected_row_end = last as i32;
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
                return;
            }
            0x56 => {
                // Ctrl+V
                if workbench_pane::paste_clipboard_into_workbench(win) && win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x5A => {
                // Ctrl+Z / Ctrl+Shift+Z
                let changed = if shift {
                    win.document.redo()
                } else {
                    win.document.undo()
                };
                if changed {
                    workbench_pane::recompute_find_matches(win);
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
                return;
            }
            0x59 => {
                // Ctrl+Y
                if win.document.redo() {
                    workbench_pane::recompute_find_matches(win);
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
                return;
            }
            _ => {}
        }
        if win.image.is_some() && !matches!(win.view_mode, OcrViewMode::Text) {
            if vk == VK_OEM_PLUS || vk == VK_ADD {
                let cp = canvas_view::canvas_pane_rect(win);
                let target = OcrResultViewMath::step_zoom_in(win.zoom);
                apply_zoom_centered(win, cp, target);
                return;
            }
            if vk == VK_OEM_MINUS || vk == VK_SUBTRACT {
                let cp = canvas_view::canvas_pane_rect(win);
                let target = OcrResultViewMath::step_zoom_out(win.zoom);
                apply_zoom_centered(win, cp, target);
                return;
            }
            if vk.0 == 0x30 || vk == VK_NUMPAD0 {
                win.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
                win.pan_x = 0.0;
                win.pan_y = 0.0;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
        }
    }

    match vk {
        VK_F11 => {
            let hw = HWND(win.hwnd_raw as *mut c_void);
            let work = if !hw.is_invalid() && !hw.0.is_null() {
                monitor_work_area_for_hwnd(hw)
            } else {
                let r = query_primary_work_area();
                t3k_ocr::types::PixelRect::new(r.left, r.top, r.width(), r.height())
            };
            win.toggle_maximize_restore(work);
        }
        VK_PRIOR => {
            // PageUp 正文向上翻页
            let wp = workbench_pane::workbench_pane_rect(win);
            let page_h = workbench_pane::text_content_viewport_rect(win, wp).height().max(120.0) * 0.85;
            win.text_scroll_y = (win.text_scroll_y - page_h).clamp(0.0, win.text_max_scroll);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_NEXT => {
            // PageDown 正文向下翻页
            let wp = workbench_pane::workbench_pane_rect(win);
            let page_h = workbench_pane::text_content_viewport_rect(win, wp).height().max(120.0) * 0.85;
            win.text_scroll_y = (win.text_scroll_y + page_h).clamp(0.0, win.text_max_scroll);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_ESCAPE => {
            if win.roi_selecting {
                win.roi_selecting = false;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            } else if win.show_find_bar {
                win.show_find_bar = false;
                win.find_focus_field = 255;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            } else if win.is_marquee_selecting {
                win.is_marquee_selecting = false;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            } else {
                win.close();
            }
        }
        VK_F3 => {
            workbench_pane::jump_find_match(win, !shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_TAB => {
            if win.show_find_bar {
                win.find_focus_field = if win.find_focus_field == 0 { 1 } else { 0 };
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            } else if !win.translate_state.translated_lines.is_empty() {
                win.trigger_translate();
            }
        }
        VK_SPACE if win.showing_translated && !win.has_caret && win.find_focus_field > 1 => {
            if !win.peeking_original {
                win.peeking_original = true;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        VK_LEFT => {
            workbench_pane::move_caret_h(win, -1, shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_RIGHT => {
            workbench_pane::move_caret_h(win, 1, shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_UP => {
            workbench_pane::move_caret_v(win, -1, shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_DOWN => {
            workbench_pane::move_caret_v(win, 1, shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_HOME => {
            workbench_pane::move_caret_home_end(win, false, shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_END => {
            workbench_pane::move_caret_home_end(win, true, shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_BACK => {
            if workbench_pane::handle_text_backspace(win) && win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_DELETE => {
            if workbench_pane::handle_text_delete(win) && win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_RETURN => {
            if win.show_find_bar && win.find_focus_field == 0 {
                workbench_pane::jump_find_match(win, !shift);
            } else if win.show_find_bar && win.find_focus_field == 1 {
                let _ = workbench_pane::replace_current_match(win);
            } else if win.has_caret {
                let _ = workbench_pane::handle_text_char(win, "\n");
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        _ => {}
    }
}

fn handle_wm_char(win: &mut OcrResultWindow, code_unit: u16) {
    if (0xD800..=0xDBFF).contains(&code_unit) {
        win.pending_high_surrogate = Some(code_unit);
        return;
    }
    let ch = if (0xDC00..=0xDFFF).contains(&code_unit) {
        let Some(hi) = win.pending_high_surrogate.take() else {
            return;
        };
        let mut iter = std::char::decode_utf16([hi, code_unit]);
        match iter.next() {
            Some(Ok(c)) => c,
            _ => return,
        }
    } else {
        win.pending_high_surrogate = None;
        match char::from_u32(code_unit as u32) {
            Some(c) => c,
            None => return,
        }
    };

    if ch.is_control() {
        return;
    }
    if win.editing_translated_block.is_some() {
        win.editing_translated_text.push(ch);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    if workbench_pane::handle_text_char(win, s) && win.visible {
        let _ = win.render_workbench_window();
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
    use super::super::HeaderHitItem;

    #[test]
    fn nchittest_separates_resize_borders_header_buttons_and_caption() {
        let mut win = OcrResultWindow::default();
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::Close,
            rect: FloatRect::new(990.0, 4.0, 1036.0, 40.0),
            label: String::new(),
            active: false,
            enabled: true,
        });

        assert_eq!(classify_nchittest(&win, 2.0, 2.0, 1040.0, 680.0, false), HTTOPLEFT);
        assert_eq!(classify_nchittest(&win, 1038.0, 678.0, 1040.0, 680.0, false), HTBOTTOMRIGHT);
        assert_eq!(classify_nchittest(&win, 500.0, 20.0, 1040.0, 680.0, false), HTCAPTION);
        assert_eq!(classify_nchittest(&win, 1010.0, 20.0, 1040.0, 680.0, false), HTCLIENT);
        assert_eq!(classify_nchittest(&win, 2.0, 2.0, 1040.0, 680.0, true), HTCAPTION);
    }

    #[test]
    fn ocr_cursor_policy_prioritizes_buttons_pan_and_text_ibeam() {
        let mut win = OcrResultWindow::default();
        assert_eq!(classify_ocr_cursor(&win, 10.0, 10.0), IDC_ARROW);
        win.hover_header_action = Some(HeaderAction::Close);
        assert_eq!(classify_ocr_cursor(&win, 10.0, 10.0), IDC_HAND);
        win.is_panning_canvas = true;
        assert_eq!(classify_ocr_cursor(&win, 10.0, 10.0), IDC_SIZEALL);
    }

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

            // 持锁模拟锁竞争期间收到 WM_CLOSE：必须置 PENDING_OCR_CLOSE 而非静默丢弃
            let _ = unsafe { ocr_result_wnd_proc(HWND::default(), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            assert!(PENDING_OCR_CLOSE.load(Ordering::Acquire));
        }

        // 释放锁后重投 WM_CLOSE：必须消费 PENDING_OCR_CLOSE 并关闭窗口
        let _ = unsafe { ocr_result_wnd_proc(HWND::default(), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        assert!(!PENDING_OCR_CLOSE.load(Ordering::Acquire));
        assert!(!global_ocr_result_window().lock().unwrap().visible);
    }
}

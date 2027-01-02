//! `CollageEditorWindow` — 原生无边框窗口消息协议、8 向缩放与全交互输入处理 (`input.rs`)。

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;

use t3k_capture_scroll::{
    COLLAGE_CORNER_RADIUS_PRESETS, COLLAGE_GAP_PRESETS, COLLAGE_PADDING_PRESETS,
    CollageLayoutEngine, CollageLayoutMode, collage::MAX_COLLAGE_TILES, cycle_collage_preset,
};
use t3k_graphics::{RectF, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromRect, MonitorFromWindow, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IDC_SIZEALL,
    IDC_SIZENWSE, IsZoomed, KillTimer, LoadCursorW, MINMAXINFO, MNC_CLOSE, NCCALCSIZE_PARAMS,
    SC_CONTEXTHELP, SC_KEYMENU, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES,
    WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_HELP, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_NCPAINT, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_THEMECHANGED, WM_TIMER,
};

use crate::capture::live_window::show_capture_overlay_live;
use crate::overlay_i18n::OverlayI18n;
use crate::render::frame_pacer::{
    DEFAULT_MAX_MOUSEMOVE_COALESCE, InteractiveFramePacer, coalesce_pending_mouse_moves,
};
use crate::theme_sync::{
    DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners, handle_overlay_nc_message,
};

use super::render::{CollageBtnId, bg_style_by_index, compute_canvas_transform};
use super::{
    CollageEditorWindow, CollagePendingWinClose, decode_image_file_wic,
    finalize_close_window_unlocked, finalize_copy_and_close_unlocked, render_window_surface,
};

pub const MIN_WIN_DIP_W: i32 = 680;
pub const MIN_WIN_DIP_H: i32 = 480;
pub const TIMER_ADD_CAPTURE_START: usize = 1001;
pub const TIMER_ADD_CAPTURE_WATCH: usize = 1002;
pub const TIMER_PACING_TAIL: usize = 1003;

thread_local! {
    static COLLAGE_PACER: RefCell<InteractiveFramePacer> = RefCell::new(InteractiveFramePacer::new());
}

fn invalidate_paced(hwnd: HWND) {
    COLLAGE_PACER.with(|p| p.borrow_mut().request_invalidate(hwnd, TIMER_PACING_TAIL, false));
}

fn pt_in(r: RectF, x: f32, y: f32) -> bool {
    r.width() > 0.0 && r.height() > 0.0 && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

/// 以鼠标光标为锚点执行滚轮缩放，同步补偿 `view_pan_x/y` 确保光标下画布逻辑点绝对不动（1:1 对齐 `main`）。
pub fn apply_cursor_anchored_wheel_zoom(
    editor: &mut CollageEditorWindow,
    stage_rect: RectF,
    cursor_x: f32,
    cursor_y: f32,
    wheel_delta: f32,
) -> bool {
    if wheel_delta == 0.0 || stage_rect.width() <= 1.0 || stage_rect.height() <= 1.0 {
        return false;
    }
    let factor = if wheel_delta > 0.0 { 1.12 } else { 1.0 / 1.12 };
    let (scale_old, ox_old, oy_old) = compute_canvas_transform(editor, stage_rect, editor.dpi_scale);
    if scale_old <= 1e-6 {
        return false;
    }

    let (anchor_x, anchor_y) = if pt_in(stage_rect, cursor_x, cursor_y) {
        (cursor_x, cursor_y)
    } else {
        (
            (stage_rect.left + stage_rect.right) * 0.5,
            (stage_rect.top + stage_rect.bottom) * 0.5,
        )
    };
    let canvas_x = (anchor_x - ox_old) / scale_old;
    let canvas_y = (anchor_y - oy_old) / scale_old;

    let next_zoom = (editor.view_zoom * factor).clamp(0.04, 6.0);
    editor.view_zoom = next_zoom;

    // 临时清零平移求新缩放下的自然居中基准原点，反解出精确补偿量，保证零公式漂移
    editor.view_pan_x = 0.0;
    editor.view_pan_y = 0.0;
    let (scale_new, base_ox_new, base_oy_new) =
        compute_canvas_transform(editor, stage_rect, editor.dpi_scale);
    editor.view_pan_x = anchor_x - canvas_x * scale_new - base_ox_new;
    editor.view_pan_y = anchor_y - canvas_y * scale_new - base_oy_new;
    true
}

fn hit_test_tile(editor: &CollageEditorWindow, stage_rect: RectF, x: f32, y: f32) -> Option<usize> {
    if !pt_in(stage_rect, x, y) {
        return None;
    }
    let lay = editor.last_layout.as_ref()?;
    let (sc, ox, oy) = compute_canvas_transform(editor, stage_rect, editor.dpi_scale);
    let cx = (x - ox) / sc;
    let cy = (y - oy) / sc;
    for i in (0..lay.tile_rects.len()).rev() {
        let r = lay.tile_rects[i];
        if cx >= r.left as f32 && cx <= r.right as f32 && cy >= r.top as f32 && cy <= r.bottom as f32 {
            return Some(i);
        }
    }
    None
}

fn invalidate(hwnd: HWND) {
    if !hwnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// 纯逻辑光标求解（1:1 对齐 `main:CollageEditorWindow.cpp:1421`）。
pub(crate) fn resolve_collage_cursor_kind(editor: &CollageEditorWindow, fx: f32, fy: f32) -> windows::core::PCWSTR {
    if editor.resizing_tile.is_some()
        || (editor.options.mode == CollageLayoutMode::Freeform
            && editor.hover_action.tile_index.is_some()
            && pt_in(editor.hover_action.free_resize_rect, fx, fy))
    {
        return IDC_SIZENWSE;
    }
    if editor.hover_btn.is_some() {
        return IDC_HAND;
    }
    if editor.hover_action.tile_index.is_some()
        && (pt_in(editor.hover_action.rot_left_rect, fx, fy)
            || pt_in(editor.hover_action.rot_right_rect, fx, fy)
            || pt_in(editor.hover_action.remove_rect, fx, fy))
    {
        return IDC_HAND;
    }
    if editor.panning || editor.dragging_tile.is_some() || editor.hover_tile.is_some() {
        return IDC_SIZEALL;
    }
    IDC_ARROW
}

/// 脱锁后执行的 Win32 / 跨模块动作计划（严禁在持 `CollageEditorWindow::global()` 锁期间调任何同步派发 Win32 API）。
enum CollagePostLockAction {
    None,
    Invalidate,
    Minimize,
    ToggleMaximize,
    HideForAddCapture,
    Close(CollagePendingWinClose),
    EnterMarkup(
        CollagePendingWinClose,
        crate::capture::scroll_overlay::StandaloneEditLaunchRequest,
    ),
    PinToDesktop(CollagePendingWinClose, t3k_graphics::ImageBuf, RectI, String),
    CopyAndClose(
        CollagePendingWinClose,
        Option<t3k_graphics::ImageBuf>,
        RectI,
    ),
}

fn plan_button_click(editor: &mut CollageEditorWindow, id: CollageBtnId) -> CollagePostLockAction {
    match id {
        CollageBtnId::WinMin => CollagePostLockAction::Minimize,
        CollageBtnId::WinMax => CollagePostLockAction::ToggleMaximize,
        CollageBtnId::WinClose => CollagePostLockAction::Close(editor.prepare_close()),
        CollageBtnId::ModeVertical => {
            editor.set_mode_state(CollageLayoutMode::Vertical);
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ModeHorizontal => {
            editor.set_mode_state(CollageLayoutMode::Horizontal);
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ModeGrid2 => {
            editor.set_mode_state(CollageLayoutMode::Grid2);
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ModeGrid3 => {
            editor.set_mode_state(CollageLayoutMode::Grid3);
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ModeGrid4 => {
            editor.set_mode_state(CollageLayoutMode::Grid4);
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ModeFreeform => {
            editor.set_mode_state(CollageLayoutMode::Freeform);
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ToggleUniform => {
            editor.options.uniform_align = !editor.options.uniform_align;
            editor.recompute_layout();
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::CycleGap => {
            editor.options.gap_px = cycle_collage_preset(editor.options.gap_px, &COLLAGE_GAP_PRESETS);
            editor.recompute_layout();
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::CyclePad => {
            editor.options.padding_px =
                cycle_collage_preset(editor.options.padding_px, &COLLAGE_PADDING_PRESETS);
            editor.recompute_layout();
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::CycleRadius => {
            editor.options.corner_radius_px = cycle_collage_preset(
                editor.options.corner_radius_px,
                &COLLAGE_CORNER_RADIUS_PRESETS,
            );
            editor.recompute_layout();
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::ToggleShadow => {
            editor.options.drop_shadow = !editor.options.drop_shadow;
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::BgSwatch(idx) => {
            editor.set_background_state(bg_style_by_index(idx));
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::AddCapture => {
            if editor.tiles.len() >= MAX_COLLAGE_TILES {
                editor.show_limit_reached_toast();
                return CollagePostLockAction::Invalidate;
            }
            editor.waiting_capture_return = true;
            CollagePostLockAction::HideForAddCapture
        }
        CollageBtnId::PasteClip => {
            editor.action_paste_clipboard();
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::PickImages => {
            editor.action_pick_images();
            CollagePostLockAction::None
        }
        CollageBtnId::EnterMarkup => match editor.prepare_enter_markup() {
            Some((close_plan, req)) => CollagePostLockAction::EnterMarkup(close_plan, req),
            None => CollagePostLockAction::None,
        },
        CollageBtnId::Pin => match editor.prepare_pin_to_desktop() {
            Some((close_plan, img, rect, key)) => {
                CollagePostLockAction::PinToDesktop(close_plan, img, rect, key)
            }
            None => CollagePostLockAction::None,
        },
        CollageBtnId::SaveAs => {
            editor.action_save_as();
            CollagePostLockAction::Invalidate
        }
        CollageBtnId::CopyDone => {
            let (close_plan, img, anchor_rect) = editor.prepare_copy_and_close();
            CollagePostLockAction::CopyAndClose(close_plan, img, anchor_rect)
        }
    }
}

fn execute_post_lock_action(hwnd: HWND, action: CollagePostLockAction) {
    match action {
        CollagePostLockAction::None => {}
        CollagePostLockAction::Invalidate => invalidate(hwnd),
        CollagePostLockAction::Minimize => unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        },
        CollagePostLockAction::ToggleMaximize => {
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            unsafe {
                let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            }
            if let Ok(mut g) = CollageEditorWindow::global().try_lock() {
                g.maximized = !zoomed;
            }
            invalidate(hwnd);
        }
        CollagePostLockAction::HideForAddCapture => unsafe {
            let _ = ShowWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            // 延迟 90ms 再唤起截屏覆盖层，确保编辑器窗口从 DWM 合成帧完全退场，杜绝自拍自身
            let _ = SetTimer(Some(hwnd), TIMER_ADD_CAPTURE_START, 90, None);
        },
        CollagePostLockAction::Close(close_plan) => {
            finalize_close_window_unlocked(close_plan);
        }
        CollagePostLockAction::EnterMarkup(close_plan, req) => {
            finalize_close_window_unlocked(close_plan);
            let _ = crate::capture::scroll_overlay::launch_standalone_edit(req);
        }
        CollagePostLockAction::PinToDesktop(close_plan, img, rect, key) => {
            finalize_close_window_unlocked(close_plan);
            let _ = crate::capture::pin_windows::create_pin_from_image(
                None,
                img,
                rect,
                String::new(),
                key,
                true,
            );
        }
        CollagePostLockAction::CopyAndClose(close_plan, composed, anchor_rect) => {
            finalize_copy_and_close_unlocked(close_plan, composed, anchor_rect);
        }
    }
}

pub unsafe extern "system" fn collage_editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        // 必须在 handle_overlay_nc_message 之前先处理 WM_NCCALCSIZE，防止最大化溢出任务栏
        WM_NCCALCSIZE => {
            if wparam.0 != 0 && lparam.0 != 0 {
                unsafe {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    if IsZoomed(hwnd).as_bool() {
                        let mon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(mon, &mut mi).as_bool() {
                            params.rgrc[0] = mi.rcWork;
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let s = CollageEditorWindow::global()
                    .try_lock()
                    .map(|g| g.dpi_scale.max(1.0))
                    .unwrap_or(1.0);
                unsafe {
                    let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                    mmi.ptMinTrackSize.x = (MIN_WIN_DIP_W as f32 * s).round() as i32;
                    mmi.ptMinTrackSize.y = (MIN_WIN_DIP_H as f32 * s).round() as i32;
                    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                        mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                        mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                        mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
                    }
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let s = CollageEditorWindow::global()
                .try_lock()
                .map(|g| g.dpi_scale.max(1.0))
                .unwrap_or(1.0);

            if !zoomed {
                let edge_px = (6.0 * s).round() as i32;
                let corner_px = (10.0 * s).round() as i32;
                let on_l = sx - wr.left < edge_px;
                let on_r = wr.right - sx < edge_px;
                let on_t = sy - wr.top < edge_px;
                let on_b = wr.bottom - sy < edge_px;
                let near_l = sx - wr.left < corner_px;
                let near_r = wr.right - sx < corner_px;
                let near_t = sy - wr.top < corner_px;
                let near_b = wr.bottom - sy < corner_px;

                if near_t && near_l && (on_t || on_l) {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if near_t && near_r && (on_t || on_r) {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if near_b && near_l && (on_b || on_l) {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if near_b && near_r && (on_b || on_r) {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if on_l {
                    return LRESULT(HTLEFT as isize);
                }
                if on_r {
                    return LRESULT(HTRIGHT as isize);
                }
                if on_t {
                    return LRESULT(HTTOP as isize);
                }
                if on_b {
                    return LRESULT(HTBOTTOM as isize);
                }
            }

            let mut cpt = POINT { x: sx, y: sy };
            let _ = unsafe { ScreenToClient(hwnd, &mut cpt) };
            let fx = cpt.x as f32;
            let fy = cpt.y as f32;
            if let Ok(mut g) = CollageEditorWindow::global().try_lock() {
                let w = g.window_rect.width().max(320) as f32;
                let h = g.window_rect.height().max(240) as f32;
                let lay = g.stage_layout_cached(w, h);
                if pt_in(lay.header_rect, fx, fy) {
                    for b in &lay.buttons {
                        if pt_in(b.rect, fx, fy) {
                            return LRESULT(HTCLIENT as isize);
                        }
                    }
                    return LRESULT(HTCAPTION as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_NCACTIVATE | WM_NCPAINT | WM_DWMCOMPOSITIONCHANGED => {
            if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
                return res;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i16 as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let snap = OverlayThemeHub::global().snapshot();
            let s = CollageEditorWindow::global()
                .try_lock()
                .map(|mut g| {
                    g.maximized = zoomed;
                    if wr.right > wr.left && wr.bottom > wr.top {
                        g.window_rect = RectI::new(wr.left, wr.top, wr.right, wr.bottom);
                    }
                    g.dpi_scale.max(1.0)
                })
                .unwrap_or(1.0);
            let rad = if zoomed { 0 } else { (10.0 * s).round() as i32 };
            let _ = apply_overlay_rounded_corners(hwnd, w.max(1), h.max(1), rad);
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            super::resize_window_surface(hwnd, w.max(1) as u32, h.max(1) as u32, 96);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let new_s = if new_dpi > 0 {
                (new_dpi as f32 / 96.0).clamp(1.0, 4.0)
            } else {
                1.0
            };
            let suggested = if lparam.0 != 0 {
                Some(unsafe { *(lparam.0 as *const RECT) })
            } else {
                None
            };
            let (sw, sh) = if let Some(sr) = suggested {
                let req_w = (sr.right - sr.left).max(1);
                let req_h = (sr.bottom - sr.top).max(1);
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        sr.left,
                        sr.top,
                        req_w,
                        req_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                if let Ok(mut g) = CollageEditorWindow::global().try_lock() {
                    g.dpi_scale = new_s;
                    g.window_rect = RectI::new(sr.left, sr.top, sr.right, sr.bottom);
                }
                (req_w, req_h)
            } else {
                let mut wr = RECT::default();
                let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
                if let Ok(mut g) = CollageEditorWindow::global().try_lock() {
                    g.dpi_scale = new_s;
                }
                ((wr.right - wr.left).max(1), (wr.bottom - wr.top).max(1))
            };
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let rad = if zoomed { 0 } else { (10.0 * new_s).round() as i32 };
            let _ = apply_overlay_rounded_corners(hwnd, sw, sh, rad);
            super::resize_window_surface(hwnd, sw as u32, sh as u32, 96);
            let snap = OverlayThemeHub::global().refresh_local_environment();
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_THEMECHANGED | WM_SETTINGCHANGE => {
            let snap = OverlayThemeHub::global().refresh_local_environment();
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            COLLAGE_PACER.with(|p| p.borrow_mut().on_paint_started(hwnd, TIMER_PACING_TAIL));
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            render_window_surface(hwnd);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut c_void);
            let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
            let mut loaded = Vec::new();
            let mut skipped = 0usize;
            for i in 0..count.min(36) {
                let len = unsafe { DragQueryFileW(hdrop, i, None) };
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len as usize) + 1];
                let got = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
                if got > 0 {
                    let path = String::from_utf16_lossy(&buf[..got as usize]);
                    if let Some(img) = decode_image_file_wic(&path) {
                        loaded.push(img);
                    } else {
                        skipped += 1;
                    }
                }
            }
            unsafe { DragFinish(hdrop) };
            if let Ok(mut g) = CollageEditorWindow::global().lock() {
                let mut truncated = 0usize;
                if !loaded.is_empty() {
                    let (_added, tr) = g.append_tiles_with_report(loaded);
                    truncated = tr;
                }
                if truncated > 0 || count as usize > MAX_COLLAGE_TILES {
                    g.show_limit_reached_toast();
                } else if skipped > 0 {
                    let msg = OverlayI18n::global().tr_fmt(
                        "已跳过 {0} 个损坏或不支持的文件",
                        "Skipped {0} invalid image file(s)",
                        &[&skipped.to_string()],
                    );
                    g.show_toast(msg);
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut cpt = POINT { x: sx, y: sy };
            let _ = unsafe { ScreenToClient(hwnd, &mut cpt) };
            if let Ok(mut g) = CollageEditorWindow::global().lock() {
                let w = g.window_rect.width().max(320) as f32;
                let h = g.window_rect.height().max(240) as f32;
                let stage_rect = g.stage_layout_cached(w, h).stage_rect;
                if apply_cursor_anchored_wheel_zoom(
                    &mut g,
                    stage_rect,
                    cpt.x as f32,
                    cpt.y as f32,
                    delta,
                ) {
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let action = CollageEditorWindow::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let w = g.window_rect.width().max(320) as f32;
                    let h = g.window_rect.height().max(240) as f32;
                    let (in_stage, in_header_empty) = {
                        let lay = g.stage_layout_cached(w, h);
                        (
                            pt_in(lay.stage_rect, fx, fy),
                            pt_in(lay.header_rect, fx, fy)
                                && !lay.buttons.iter().any(|b| pt_in(b.rect, fx, fy)),
                        )
                    };
                    if in_stage {
                        g.view_zoom = 1.0;
                        g.view_pan_x = 0.0;
                        g.view_pan_y = 0.0;
                        CollagePostLockAction::Invalidate
                    } else if in_header_empty {
                        plan_button_click(&mut g, CollageBtnId::WinMax)
                    } else {
                        CollagePostLockAction::None
                    }
                })
                .unwrap_or(CollagePostLockAction::None);
            execute_post_lock_action(hwnd, action);
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let need_capture = CollageEditorWindow::global()
                .lock()
                .ok()
                .is_some_and(|mut g| {
                    let w = g.window_rect.width().max(320) as f32;
                    let h = g.window_rect.height().max(240) as f32;
                    let stage_rect = g.stage_layout_cached(w, h).stage_rect;
                    if pt_in(stage_rect, fx, fy) {
                        g.panning = true;
                        g.pan_start_x = fx;
                        g.pan_start_y = fy;
                        g.pan_orig_x = g.view_pan_x;
                        g.pan_orig_y = g.view_pan_y;
                        true
                    } else {
                        false
                    }
                });
            if need_capture {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP | WM_MBUTTONUP => {
            // 严禁持锁调用 ReleaseCapture()：Win32 会同步重入 WM_CAPTURECHANGED 造成同线程死锁！
            let was_panning = CollageEditorWindow::global()
                .lock()
                .ok()
                .is_some_and(|mut g| std::mem::take(&mut g.panning));
            if was_panning {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (need_capture, need_invalidate) = CollageEditorWindow::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let w = g.window_rect.width().max(320) as f32;
                    let h = g.window_rect.height().max(240) as f32;
                    let (hit_btn, stage_rect) = {
                        let lay = g.stage_layout_cached(w, h);
                        (
                            lay.buttons.iter().find(|b| pt_in(b.rect, fx, fy)).map(|b| b.id),
                            lay.stage_rect,
                        )
                    };
                    if let Some(bid) = hit_btn {
                        g.pressed_btn = Some(bid);
                        return (true, true);
                    }

                    if let Some(ti) = g.hover_action.tile_index
                        && ti < g.tiles.len()
                    {
                        if pt_in(g.hover_action.rot_left_rect, fx, fy) {
                            g.tiles[ti].rotation_quarter =
                                (g.tiles[ti].rotation_quarter + 3).rem_euclid(4);
                            g.recompute_layout();
                            return (false, true);
                        }
                        if pt_in(g.hover_action.rot_right_rect, fx, fy) {
                            g.tiles[ti].rotation_quarter =
                                (g.tiles[ti].rotation_quarter + 1).rem_euclid(4);
                            g.recompute_layout();
                            return (false, true);
                        }
                        if g.tiles.len() > 1 && pt_in(g.hover_action.remove_rect, fx, fy) {
                            let _ = g.remove_tile_at(ti);
                            return (false, true);
                        }
                        if g.options.mode == CollageLayoutMode::Freeform
                            && pt_in(g.hover_action.free_resize_rect, fx, fy)
                        {
                            g.resizing_tile = Some(ti);
                            g.selected_tile = Some(ti);
                            g.drag_orig_scale = g.tiles[ti].free_scale;
                            g.begin_locked_freeform_interaction(stage_rect, fx, fy);
                            return (true, false);
                        }
                    }

                    if let Some(hit_i) = hit_test_tile(&g, stage_rect, fx, fy) {
                        g.selected_tile = Some(hit_i);
                        g.dragging_tile = Some(hit_i);
                        g.drag_hover_tile = Some(hit_i);
                        g.drag_start_x = fx;
                        g.drag_start_y = fy;
                        if g.options.mode == CollageLayoutMode::Freeform {
                            g.ensure_freeform_positions_initialized();
                            g.drag_orig_free_x = g.tiles[hit_i].free_x;
                            g.drag_orig_free_y = g.tiles[hit_i].free_y;
                            g.begin_locked_freeform_interaction(stage_rect, fx, fy);
                        }
                        return (true, true);
                    }
                    (false, false)
                })
                .unwrap_or((false, false));
            if need_capture {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            if need_invalidate {
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u16 as u32 == HTCLIENT {
                let mut cur_id = IDC_ARROW;
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                    && let Ok(g) = CollageEditorWindow::global().try_lock()
                {
                    cur_id = resolve_collage_cursor_kind(&g, pt.x as f32, pt.y as f32);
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
        WM_MOUSEMOVE => {
            let (_latest_w, latest_l) =
                coalesce_pending_mouse_moves(hwnd, wparam, lparam, DEFAULT_MAX_MOUSEMOVE_COALESCE);
            let fx = (latest_l.0 & 0xFFFF) as i16 as f32;
            let fy = ((latest_l.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = CollageEditorWindow::global().lock() {
                if g.panning {
                    g.view_pan_x = g.pan_orig_x + (fx - g.pan_start_x);
                    g.view_pan_y = g.pan_orig_y + (fy - g.pan_start_y);
                    invalidate_paced(hwnd);
                    return LRESULT(0);
                }
                if let Some(ri) = g.resizing_tile
                    && ri < g.tiles.len()
                {
                    let eff_scale = (g.locked_scale * (g.locked_down_scale as f32)).max(0.05);
                    let dx_free = (fx - g.drag_start_x) / eff_scale;
                    let (base_w, base_h) = CollageLayoutEngine::rotated_size(&g.tiles[ri]);
                    let delta_scale = dx_free / (base_w.max(32) as f32);
                    let new_scale = (g.drag_orig_scale + delta_scale).clamp(0.15, 3.0);
                    g.tiles[ri].free_scale = new_scale;
                    // 缩放期间锁定画布坐标基准，仅原地更新目标瓦片尺寸，绝不重算整体包络防抖动
                    let ds = g.locked_down_scale as f32;
                    if let Some(ref mut lay) = g.last_layout
                        && let Some(rc) = lay.tile_rects.get_mut(ri)
                    {
                        let new_w = ((base_w as f32) * new_scale * ds).round().max(16.0) as i32;
                        let new_h = ((base_h as f32) * new_scale * ds).round().max(16.0) as i32;
                        *rc = RectI::from_xywh(rc.left, rc.top, new_w, new_h);
                    }
                    invalidate_paced(hwnd);
                    return LRESULT(0);
                }
                if let Some(di) = g.dragging_tile
                    && di < g.tiles.len()
                {
                    if g.options.mode == CollageLayoutMode::Freeform {
                        let eff_scale = (g.locked_scale * (g.locked_down_scale as f32)).max(0.05);
                        let raw_x = g.drag_orig_free_x + (fx - g.drag_start_x) / eff_scale;
                        let raw_y = g.drag_orig_free_y + (fy - g.drag_start_y) / eff_scale;
                        let alt_held = unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
                        let (next_x, next_y) = if alt_held {
                            g.snap_guides.clear();
                            (raw_x, raw_y)
                        } else if let Some(ref lay) = g.last_layout {
                            let (rw, rh) = CollageLayoutEngine::rotated_size(&g.tiles[di]);
                            let tw = (rw as f32) * g.tiles[di].free_scale.clamp(0.15, 3.0);
                            let th = (rh as f32) * g.tiles[di].free_scale.clamp(0.15, 3.0);
                            let outcome = CollageLayoutEngine::snap_freeform_position(
                                raw_x,
                                raw_y,
                                tw,
                                th,
                                di,
                                &lay.tile_rects,
                                g.locked_free_shift_x,
                                g.locked_free_shift_y,
                                g.locked_down_scale,
                                g.options.gap_px,
                                (8.0 * g.dpi_scale.max(1.0)) / g.locked_scale.max(0.05),
                            );
                            g.snap_guides = outcome.guides;
                            (outcome.x, outcome.y)
                        } else {
                            (raw_x, raw_y)
                        };
                        g.tiles[di].free_x = next_x;
                        g.tiles[di].free_y = next_y;
                        // 拖拽期间锁定 free_shift/down_scale，仅原地更新当前瓦片画布坐标防整体抖动
                        let ds = g.locked_down_scale as f32;
                        let sx = g.locked_free_shift_x as f32;
                        let sy = g.locked_free_shift_y as f32;
                        if let Some(ref mut lay) = g.last_layout
                            && let Some(rc) = lay.tile_rects.get_mut(di)
                        {
                            let nx = ((next_x + sx) * ds).round() as i32;
                            let ny = ((next_y + sy) * ds).round() as i32;
                            *rc = RectI::from_xywh(nx, ny, rc.width(), rc.height());
                        }
                        invalidate_paced(hwnd);
                    } else {
                        let w = g.window_rect.width().max(320) as f32;
                        let h = g.window_rect.height().max(240) as f32;
                        let stage_rect = g.stage_layout_cached(w, h).stage_rect;
                        let nh = hit_test_tile(&g, stage_rect, fx, fy);
                        if nh != g.drag_hover_tile {
                            g.drag_hover_tile = nh;
                            invalidate_paced(hwnd);
                        }
                    }
                    return LRESULT(0);
                }

                let w = g.window_rect.width().max(320) as f32;
                let h = g.window_rect.height().max(240) as f32;
                let (next_btn, stage_rect) = {
                    let lay = g.stage_layout_cached(w, h);
                    (
                        lay.buttons.iter().find(|b| pt_in(b.rect, fx, fy)).map(|b| b.id),
                        lay.stage_rect,
                    )
                };
                let next_tile = if next_btn.is_some() {
                    None
                } else if g.hover_action.tile_index.is_some()
                    && (pt_in(g.hover_action.rot_left_rect, fx, fy)
                        || pt_in(g.hover_action.rot_right_rect, fx, fy)
                        || pt_in(g.hover_action.remove_rect, fx, fy)
                        || pt_in(g.hover_action.free_resize_rect, fx, fy))
                {
                    g.hover_action.tile_index
                } else {
                    hit_test_tile(&g, stage_rect, fx, fy)
                };
                if next_btn != g.hover_btn || next_tile != g.hover_tile {
                    g.hover_btn = next_btn;
                    g.hover_tile = next_tile;
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = CollageEditorWindow::global().lock()
                && (g.hover_btn.is_some() || g.hover_tile.is_some())
            {
                g.hover_btn = None;
                g.hover_tile = None;
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = CollageEditorWindow::global().try_lock() {
                let was_active = g.resizing_tile.is_some()
                    || g.dragging_tile.is_some()
                    || g.panning
                    || g.pressed_btn.is_some();
                g.resizing_tile = None;
                g.dragging_tile = None;
                g.drag_hover_tile = None;
                g.panning = false;
                g.pressed_btn = None;
                if g.free_drag_locked {
                    let is_free = g.options.mode == CollageLayoutMode::Freeform;
                    g.end_locked_freeform_interaction(is_free);
                } else {
                    g.snap_guides.clear();
                }
                if was_active {
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            // 严禁在取出 pressed_btn / dragging_tile / resizing_tile 前调 ReleaseCapture()：
            // Win32 ReleaseCapture() 会同步派发 WM_CAPTURECHANGED 抢先清空全部按压/拖拽态导致全站按钮点击失灵！
            let action = CollageEditorWindow::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let w = g.window_rect.width().max(320) as f32;
                    let h = g.window_rect.height().max(240) as f32;
                    let (released_btn, stage_rect) = {
                        let lay = g.stage_layout_cached(w, h);
                        (
                            lay.buttons.iter().find(|b| pt_in(b.rect, fx, fy)).map(|b| b.id),
                            lay.stage_rect,
                        )
                    };
                    if let Some(pressed) = g.pressed_btn.take() {
                        if released_btn == Some(pressed) {
                            return plan_button_click(&mut g, pressed);
                        }
                        return CollagePostLockAction::Invalidate;
                    }
                    if g.resizing_tile.take().is_some() {
                        g.end_locked_freeform_interaction(true);
                        return CollagePostLockAction::Invalidate;
                    }
                    if let Some(src) = g.dragging_tile.take() {
                        let hover_dst = g.drag_hover_tile.take();
                        if g.options.mode == CollageLayoutMode::Freeform {
                            g.end_locked_freeform_interaction(true);
                        } else {
                            let dst_opt =
                                hover_dst.or_else(|| hit_test_tile(&g, stage_rect, fx, fy));
                            if let Some(dst) = dst_opt {
                                let _ = g.reorder_tile_insert(src, dst);
                            }
                            g.recompute_layout();
                        }
                        return CollagePostLockAction::Invalidate;
                    }
                    CollagePostLockAction::None
                })
                .unwrap_or(CollagePostLockAction::None);
            unsafe {
                let _ = ReleaseCapture();
            }
            execute_post_lock_action(hwnd, action);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            let action = CollageEditorWindow::global()
                .lock()
                .ok()
                .map(|mut g| {
                    if vk == VK_ESCAPE.0 {
                        CollagePostLockAction::Close(g.prepare_close())
                    } else if ctrl && vk == b'V' as u16 {
                        g.action_paste_clipboard();
                        CollagePostLockAction::Invalidate
                    } else if ctrl && vk == b'C' as u16 {
                        let (close_plan, img, anchor_rect) = g.prepare_copy_and_close();
                        CollagePostLockAction::CopyAndClose(close_plan, img, anchor_rect)
                    } else if ctrl && vk == b'S' as u16 {
                        g.action_save_as();
                        CollagePostLockAction::Invalidate
                    } else if ctrl && vk == b'T' as u16 {
                        match g.prepare_pin_to_desktop() {
                            Some((close_plan, img, rect, key)) => {
                                CollagePostLockAction::PinToDesktop(close_plan, img, rect, key)
                            }
                            None => CollagePostLockAction::None,
                        }
                    } else if ctrl && vk == b'E' as u16 {
                        match g.prepare_enter_markup() {
                            Some((close_plan, req)) => {
                                CollagePostLockAction::EnterMarkup(close_plan, req)
                            }
                            None => CollagePostLockAction::None,
                        }
                    } else if vk == VK_RETURN.0 {
                        let (close_plan, img, anchor_rect) = g.prepare_copy_and_close();
                        CollagePostLockAction::CopyAndClose(close_plan, img, anchor_rect)
                    } else if (vk == VK_DELETE.0 || vk == VK_BACK.0)
                        && let Some(si) = g.selected_tile
                        && g.remove_tile_at(si)
                    {
                        CollagePostLockAction::Invalidate
                    } else {
                        CollagePostLockAction::None
                    }
                })
                .unwrap_or(CollagePostLockAction::None);
            execute_post_lock_action(hwnd, action);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_PACING_TAIL => {
            COLLAGE_PACER.with(|p| p.borrow_mut().on_tail_timer(hwnd, TIMER_PACING_TAIL));
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ADD_CAPTURE_START => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ADD_CAPTURE_START);
                let _ = SetTimer(Some(hwnd), TIMER_ADD_CAPTURE_WATCH, 120, None);
            }
            let _ = show_capture_overlay_live(false);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ADD_CAPTURE_WATCH => {
            let cap_active = crate::capture::capture_overlay::CaptureOverlayMultiMonitor::global()
                .try_lock()
                .map(|c| c.active)
                .unwrap_or(true);
            if !cap_active {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ADD_CAPTURE_WATCH);
                }
                let need_restore = CollageEditorWindow::global()
                    .lock()
                    .map(|mut g| {
                        let w = g.waiting_capture_return;
                        g.waiting_capture_return = false;
                        w
                    })
                    .unwrap_or(false);
                if need_restore {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                        let _ = SetForegroundWindow(hwnd);
                    }
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let close_plan = CollageEditorWindow::global()
                .lock()
                .ok()
                .map(|mut g| g.prepare_close())
                .unwrap_or_default();
            finalize_close_window_unlocked(close_plan);
            LRESULT(0)
        }
        WM_DESTROY => {
            COLLAGE_PACER.with(|p| p.borrow_mut().reset(hwnd, TIMER_PACING_TAIL));
            super::release_window_surface(hwnd);
            DwmBackdropCache::global().forget_window(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collage_cursor_policy_matches_main_precedence() {
        let mut ed = CollageEditorWindow::default();
        assert_eq!(resolve_collage_cursor_kind(&ed, 10.0, 10.0), IDC_ARROW);
        ed.hover_tile = Some(0);
        assert_eq!(resolve_collage_cursor_kind(&ed, 10.0, 10.0), IDC_SIZEALL);
        ed.hover_btn = Some(CollageBtnId::SaveAs);
        assert_eq!(resolve_collage_cursor_kind(&ed, 10.0, 10.0), IDC_HAND);
        ed.resizing_tile = Some(0);
        assert_eq!(resolve_collage_cursor_kind(&ed, 10.0, 10.0), IDC_SIZENWSE);
    }

    #[test]
    fn collage_cursor_anchored_wheel_zoom_preserves_canvas_point_under_cursor() {
        use t3k_graphics::{ImageBuf, PixelFormat};

        let mut ed = CollageEditorWindow::default();
        ed.open_with_tiles(
            vec![
                ImageBuf::filled_bgra(800, 600, PixelFormat::Bgra8Straight, [40, 80, 160, 255])
                    .unwrap(),
                ImageBuf::filled_bgra(800, 600, PixelFormat::Bgra8Straight, [160, 80, 40, 255])
                    .unwrap(),
            ],
            CollageLayoutMode::Horizontal,
        );
        let stage = RectF::new(0.0, 86.0, 1040.0, 666.0);
        let anchor_x = 760.0f32;
        let anchor_y = 220.0f32;

        let (sc0, ox0, oy0) = compute_canvas_transform(&ed, stage, ed.dpi_scale);
        let cx0 = (anchor_x - ox0) / sc0;
        let cy0 = (anchor_y - oy0) / sc0;

        // 连续放大 4 次再缩小 2 次，光标下画布逻辑点 (cx, cy) 必须严格保持不变！
        for step in [120.0f32, 120.0, 120.0, 120.0, -120.0, -120.0] {
            assert!(apply_cursor_anchored_wheel_zoom(&mut ed, stage, anchor_x, anchor_y, step));
            let (sc1, ox1, oy1) = compute_canvas_transform(&ed, stage, ed.dpi_scale);
            let mapped_x = ox1 + cx0 * sc1;
            let mapped_y = oy1 + cy0 * sc1;
            assert!(
                (mapped_x - anchor_x).abs() < 0.05 && (mapped_y - anchor_y).abs() < 0.05,
                "cursor anchor drifted: expected ({anchor_x}, {anchor_y}), got ({mapped_x}, {mapped_y})"
            );
        }
        assert!(
            ed.view_pan_x.abs() > 1.0 && ed.view_pan_y.abs() > 1.0,
            "off-center cursor zoom must compensate view_pan_x/y"
        );

        // 验证间距/边距/圆角循环档位包含 48px 边距且 1:1 对齐权威预设
        assert_eq!(cycle_collage_preset(0, &COLLAGE_GAP_PRESETS), 8);
        assert_eq!(cycle_collage_preset(8, &COLLAGE_GAP_PRESETS), 12);
        assert_eq!(cycle_collage_preset(12, &COLLAGE_GAP_PRESETS), 20);
        assert_eq!(cycle_collage_preset(20, &COLLAGE_GAP_PRESETS), 32);
        assert_eq!(cycle_collage_preset(32, &COLLAGE_GAP_PRESETS), 0);

        assert_eq!(cycle_collage_preset(36, &COLLAGE_PADDING_PRESETS), 48);
        assert_eq!(cycle_collage_preset(48, &COLLAGE_PADDING_PRESETS), 0);
        assert_eq!(cycle_collage_preset(12, &COLLAGE_CORNER_RADIUS_PRESETS), 20);
        assert_eq!(cycle_collage_preset(20, &COLLAGE_CORNER_RADIUS_PRESETS), 0);

        ed.close();
    }

    #[test]
    fn collage_wndproc_lbutton_click_rbutton_pan_and_close_never_deadlock_or_drop_clicks() {
        use t3k_graphics::{ImageBuf, PixelFormat};
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

        let _serial = super::super::test_collage_global_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let make_lparam = |x: f32, y: f32| -> LPARAM {
            let lx = (x.round() as i16) as u16 as usize;
            let ly = (y.round() as i16) as u16 as usize;
            LPARAM(((ly << 16) | lx) as isize)
        };

        // 1. 走全局脱锁入口创建真实 HWND（同步触发 WM_CREATE/WM_NCCALCSIZE/WM_SIZE/WM_GETMINMAXINFO 零死锁）
        super::super::open_collage_editor_unlocked(
            vec![
                ImageBuf::filled_bgra(300, 200, PixelFormat::Bgra8Straight, [40, 120, 220, 255])
                    .unwrap(),
                ImageBuf::filled_bgra(300, 200, PixelFormat::Bgra8Straight, [220, 120, 40, 255])
                    .unwrap(),
            ],
            CollageLayoutMode::Horizontal,
        );

        let (hwnd, grid2_center, stage_center, close_center) = {
            let g = CollageEditorWindow::global().lock().unwrap();
            assert!(g.visible && g.hwnd_raw != 0);
            let h = HWND(g.hwnd_raw as *mut c_void);
            let lay = super::super::render::compute_stage_layout(
                g.window_rect.width().max(320) as f32,
                g.window_rect.height().max(240) as f32,
                g.dpi_scale,
                &g,
            );
            let grid2_btn = lay
                .buttons
                .iter()
                .find(|b| b.id == CollageBtnId::ModeGrid2)
                .expect("Grid2 button");
            let close_btn = lay
                .buttons
                .iter()
                .find(|b| b.id == CollageBtnId::WinClose)
                .expect("WinClose button");
            (
                h,
                (
                    (grid2_btn.rect.left + grid2_btn.rect.right) * 0.5,
                    (grid2_btn.rect.top + grid2_btn.rect.bottom) * 0.5,
                ),
                (
                    (lay.stage_rect.left + lay.stage_rect.right) * 0.5,
                    (lay.stage_rect.top + lay.stage_rect.bottom) * 0.5,
                ),
                (
                    (close_btn.rect.left + close_btn.rect.right) * 0.5,
                    (close_btn.rect.top + close_btn.rect.bottom) * 0.5,
                ),
            )
        };

        // 2. 真实派发 WM_LBUTTONDOWN + WM_LBUTTONUP 点击 Grid2 按钮：
        // 若 ReleaseCapture() 在 .take() 前触发 WM_CAPTURECHANGED，pressed_btn 会被偷清导致模式停在 Horizontal！
        let lp_grid = make_lparam(grid2_center.0, grid2_center.1);
        unsafe {
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(lp_grid));
            let _ = SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(lp_grid));
        }
        {
            let g = CollageEditorWindow::global().lock().unwrap();
            assert_eq!(
                g.options.mode,
                CollageLayoutMode::Grid2,
                "WM_LBUTTONUP must execute clicked button before ReleaseCapture() fires WM_CAPTURECHANGED"
            );
        }

        // 3. 真实派发右键拖拽松手（WM_RBUTTONDOWN + WM_RBUTTONUP）：绝不触发 WM_CAPTURECHANGED 同线程死锁！
        let lp_stage = make_lparam(stage_center.0, stage_center.1);
        unsafe {
            let _ = SendMessageW(hwnd, WM_RBUTTONDOWN, Some(WPARAM(2)), Some(lp_stage));
            let _ = SendMessageW(hwnd, WM_RBUTTONUP, Some(WPARAM(0)), Some(lp_stage));
        }
        assert!(
            !CollageEditorWindow::global().lock().unwrap().panning,
            "panning flag must clear cleanly after WM_RBUTTONUP"
        );

        // 4. 真实派发 WM_PAINT（零死锁）
        unsafe {
            let _ = SendMessageW(hwnd, WM_PAINT, Some(WPARAM(0)), Some(LPARAM(0)));
        }

        // 5. 真实点击右上角关闭按钮：锁外 DestroyWindow 零死锁并彻底清理窗口
        let lp_close = make_lparam(close_center.0, close_center.1);
        unsafe {
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(lp_close));
            let _ = SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(lp_close));
        }
        {
            let g = CollageEditorWindow::global().lock().unwrap();
            assert!(!g.visible && g.hwnd_raw == 0);
        }
    }
}

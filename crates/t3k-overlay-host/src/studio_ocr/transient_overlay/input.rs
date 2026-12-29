//! 原地无痕结果浮层 Win32 输入路由、命中判定与光标策略 (`transient_overlay/input.rs`)。

use t3k_graphics::{RectF, RectI};
use t3k_ocr::policy::geometry::{VK_MBUTTON_CODE, VK_XBUTTON1_CODE, VK_XBUTTON2_CODE};
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::transient_overlay::{
    OverlayInputAction, WINDOW_EDGE_DRAG_BAND_DIP, WindowDragQuery, should_start_window_drag_at,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetCursorPos, GetWindowRect, HTCLIENT, IDC_ARROW, IDC_HAND,
    IDC_IBEAM, IDC_SIZEALL, KillTimer, LoadCursorW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetCursor, SetWindowPos, WM_CAPTURECHANGED, WM_CLOSE,
    WM_HELP, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER, WM_XBUTTONUP,
};
use windows::core::PCWSTR;

use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::overlay_i18n::OverlayI18n;

use super::render::TransientActionId;
use super::{
    TIMER_ID_NOTICE, TIMER_ID_SPIN, TransientResultOverlay, WM_APP_TRANSIENT_TRANSLATE_DONE,
    hwnd_to_transient_id, transient_ui_states,
};

#[inline]
pub(super) fn pt_in_rect_f(r: RectF, x: f32, y: f32) -> bool {
    r.right > r.left && r.bottom > r.top && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[inline]
fn rect_intersects_f(a: RectF, b: RectF) -> bool {
    a.left <= b.right && a.right >= b.left && a.top <= b.bottom && a.bottom >= b.top
}

#[inline]
fn to_float_rect(r: RectF) -> FloatRect {
    FloatRect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn live_mods() -> (bool, bool, bool) {
    unsafe {
        let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
        let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
        let alt = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
        (ctrl, shift, alt)
    }
}

impl TransientResultOverlay {
    pub(super) fn hit_test_bar_button(&self, id: u64, x: f32, y: f32) -> Option<usize> {
        let map = transient_ui_states().lock().ok()?;
        let ui = map.get(&id)?;
        ui.bar_buttons
            .iter()
            .position(|b| pt_in_rect_f(b.rect, x, y))
    }

    pub(super) fn hit_test_ocr_line(&self, id: u64, x: f32, y: f32) -> Option<usize> {
        let arc = self.coordinator.get(id)?;
        let (showing_tr, src_w, src_h, lines) = {
            let inst = arc.lock().ok()?;
            if inst.is_showing_translation() || inst.ocr_lines.is_empty() {
                return None;
            }
            (
                inst.is_showing_translation(),
                inst.source_image.width.max(1) as f32,
                inst.source_image.height.max(1) as f32,
                inst.ocr_lines.clone(),
            )
        };
        if showing_tr {
            return None;
        }
        let (img_rc, s, busy) = {
            let map = transient_ui_states().lock().ok()?;
            let ui = map.get(&id)?;
            (ui.image_rect, ui.dpi_scale, ui.busy)
        };
        if busy || !pt_in_rect_f(img_rc, x, y) {
            return None;
        }
        let sx = img_rc.width() / src_w;
        let sy = img_rc.height() / src_h;
        let pad = 3.0 * s;
        for (i, line) in lines.iter().enumerate() {
            let b = line.box_rect;
            if b.width <= 0 || b.height <= 0 {
                continue;
            }
            let rc = RectF::new(
                img_rc.left + b.x as f32 * sx - pad,
                img_rc.top + b.y as f32 * sy - pad,
                img_rc.left + (b.x + b.width) as f32 * sx + pad,
                img_rc.top + (b.y + b.height) as f32 * sy + pad,
            );
            if pt_in_rect_f(rc, x, y) {
                return Some(i);
            }
        }
        None
    }

    pub(super) fn hit_test_qr_code(&self, id: u64, x: f32, y: f32) -> Option<usize> {
        let arc = self.coordinator.get(id)?;
        let (src_w, src_h, qrs) = {
            let inst = arc.lock().ok()?;
            if inst.is_showing_translation() || inst.qr_codes.is_empty() {
                return None;
            }
            (
                inst.source_image.width.max(1) as f32,
                inst.source_image.height.max(1) as f32,
                inst.qr_codes.clone(),
            )
        };
        let img_rc = transient_ui_states().lock().ok()?.get(&id)?.image_rect;
        if !pt_in_rect_f(img_rc, x, y) {
            return None;
        }
        let sx = img_rc.width() / src_w;
        let sy = img_rc.height() / src_h;
        for (i, qr) in qrs.iter().enumerate() {
            let b = qr.bounding_box;
            if b.width <= 0 || b.height <= 0 {
                continue;
            }
            let rc = RectF::new(
                img_rc.left + b.x as f32 * sx,
                img_rc.top + b.y as f32 * sy,
                img_rc.left + (b.x + b.width) as f32 * sx,
                img_rc.top + (b.y + b.height) as f32 * sy,
            );
            if pt_in_rect_f(rc, x, y) {
                return Some(i);
            }
        }
        None
    }

    pub(super) fn is_in_priority_drag_zone(
        &self,
        id: u64,
        x: f32,
        y: f32,
        cw: f32,
        ch: f32,
    ) -> bool {
        let Some((bar_rc, img_rc, s)) = transient_ui_states()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).map(|u| (u.bar_rect, u.image_rect, u.dpi_scale)))
        else {
            return false;
        };
        should_start_window_drag_at(&WindowDragQuery {
            client_x: x,
            client_y: y,
            bar_rect: to_float_rect(bar_rc),
            hit_any_bar_button: false,
            hit_any_text_box: true,
            client_w: cw,
            client_h: ch,
            edge_band_px: WINDOW_EDGE_DRAG_BAND_DIP * s.max(1.0),
            image_rect: Some(to_float_rect(img_rc)),
        })
    }

    pub(super) fn resolve_cursor_at(&self, id: u64, x: f32, y: f32, cw: f32, ch: f32) -> PCWSTR {
        let (dragging, img_rc) = transient_ui_states()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).map(|u| (u.dragging_window, u.image_rect)))
            .unwrap_or((false, RectF::default()));
        if dragging {
            return IDC_SIZEALL;
        }
        if self.hit_test_bar_button(id, x, y).is_some() {
            return IDC_HAND;
        }
        if self.is_in_priority_drag_zone(id, x, y, cw, ch) {
            return IDC_SIZEALL;
        }
        if self.hit_test_qr_code(id, x, y).is_some() {
            return IDC_HAND;
        }
        if self.hit_test_ocr_line(id, x, y).is_some() {
            return IDC_IBEAM;
        }
        if pt_in_rect_f(img_rc, x, y) {
            return IDC_SIZEALL;
        }
        IDC_ARROW
    }

    pub(super) fn update_marquee_selection(&self, id: u64) {
        let Some(arc) = self.coordinator.get(id) else {
            return;
        };
        let (src_w, src_h, lines) = {
            let Ok(inst) = arc.lock() else {
                return;
            };
            (
                inst.source_image.width.max(1) as f32,
                inst.source_image.height.max(1) as f32,
                inst.ocr_lines.clone(),
            )
        };
        if let Ok(mut map) = transient_ui_states().lock()
            && let Some(ui) = map.get_mut(&id)
        {
            ui.selected_lines.clear();
            let sx = ui.image_rect.width() / src_w;
            let sy = ui.image_rect.height() / src_h;
            let marq = RectF::new(
                ui.marquee_start.0.min(ui.marquee_cur.0),
                ui.marquee_start.1.min(ui.marquee_cur.1),
                ui.marquee_start.0.max(ui.marquee_cur.0),
                ui.marquee_start.1.max(ui.marquee_cur.1),
            );
            for (i, line) in lines.iter().enumerate() {
                let b = line.box_rect;
                if b.width <= 0 || b.height <= 0 {
                    continue;
                }
                let rc = RectF::new(
                    ui.image_rect.left + b.x as f32 * sx,
                    ui.image_rect.top + b.y as f32 * sy,
                    ui.image_rect.left + (b.x + b.width) as f32 * sx,
                    ui.image_rect.top + (b.y + b.height) as f32 * sy,
                );
                if rect_intersects_f(marq, rc) {
                    ui.selected_lines.push(i);
                }
            }
        }
    }
}

pub(super) unsafe extern "system" fn transient_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let lookup = || {
        hwnd_to_transient_id()
            .lock()
            .ok()
            .and_then(|m| m.get(&(hwnd.0 as isize)).copied())
    };
    let host = TransientResultOverlay::global();

    match msg {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u16 as u32 == HTCLIENT {
                let mut cur_id = IDC_ARROW;
                let mut pt = POINT::default();
                let mut rc = RECT::default();
                if let Some(id) = lookup()
                    && unsafe {
                        GetCursorPos(&mut pt).is_ok()
                            && ScreenToClient(hwnd, &mut pt).as_bool()
                            && GetClientRect(hwnd, &mut rc).is_ok()
                    }
                {
                    cur_id = host.resolve_cursor_at(
                        id,
                        pt.x as f32,
                        pt.y as f32,
                        (rc.right - rc.left).max(1) as f32,
                        (rc.bottom - rc.top).max(1) as f32,
                    );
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
        WM_LBUTTONDOWN => {
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            let Some(id) = lookup() else {
                return LRESULT(0);
            };
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;

            if let Some(hit_btn) = host.hit_test_bar_button(id, px, py) {
                let is_peek = transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|mut m| {
                        let ui = m.get_mut(&id)?;
                        ui.pressed_bar_index = Some(hit_btn);
                        let peek = ui
                            .bar_buttons
                            .get(hit_btn)
                            .is_some_and(|b| b.id == TransientActionId::PeekOriginal);
                        if peek {
                            ui.holding_peek_btn = true;
                        }
                        Some(peek)
                    })
                    .unwrap_or(false);
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                if is_peek {
                    host.set_peek_original(id, true);
                }
                return LRESULT(0);
            }

            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let cw = (rc.right - rc.left).max(1) as f32;
            let ch = (rc.bottom - rc.top).max(1) as f32;

            if !host.is_in_priority_drag_zone(id, px, py, cw, ch) {
                if let Some(qr_idx) = host.hit_test_qr_code(id, px, py) {
                    let qr_txt = host.coordinator.get(id).and_then(|a| {
                        a.lock()
                            .ok()
                            .and_then(|g| g.qr_codes.get(qr_idx).map(|q| q.text.clone()))
                    });
                    if let Some(txt) = qr_txt {
                        let _ = write_unicode_text_to_clipboard(&txt);
                        host.show_notice(
                            id,
                            OverlayI18n::global().tr("已复制二维码内容", "QR content copied"),
                            1800,
                        );
                    }
                    return LRESULT(0);
                }
                if let Some(hit_line) = host.hit_test_ocr_line(id, px, py) {
                    let ctrl = (wparam.0 & 0x0008) != 0;
                    if let Ok(mut map) = transient_ui_states().lock()
                        && let Some(ui) = map.get_mut(&id)
                    {
                        if ctrl {
                            if !ui.selected_lines.contains(&hit_line) {
                                ui.selected_lines.push(hit_line);
                            }
                        } else {
                            ui.selected_lines = vec![hit_line];
                        }
                        ui.is_marquee_selecting = true;
                        ui.marquee_start = (px, py);
                        ui.marquee_cur = (px, py);
                    }
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    host.render_instance(id);
                    return LRESULT(0);
                }
            }

            let mut cur = POINT::default();
            let mut wr = RECT::default();
            let _ = unsafe { GetCursorPos(&mut cur) };
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            if let Ok(mut map) = transient_ui_states().lock()
                && let Some(ui) = map.get_mut(&id)
            {
                ui.dragging_window = true;
                ui.drag_start_screen = (cur.x, cur.y);
                ui.window_start_pos = (wr.left, wr.top);
            }
            unsafe {
                let _ = SetCapture(hwnd);
                if let Ok(c) = LoadCursorW(None, IDC_SIZEALL) {
                    let _ = SetCursor(Some(c));
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let Some(id) = lookup() else {
                return LRESULT(0);
            };
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;

            let (tracking, dragging, drag_start, win_start, marquee, marquee_start) =
                transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|mut m| {
                        let ui = m.get_mut(&id)?;
                        let tr = ui.tracking_mouse;
                        ui.tracking_mouse = true;
                        Some((
                            tr,
                            ui.dragging_window,
                            ui.drag_start_screen,
                            ui.window_start_pos,
                            ui.is_marquee_selecting,
                            ui.marquee_start,
                        ))
                    })
                    .unwrap_or((true, false, (0, 0), (0, 0), false, (0.0, 0.0)));

            if !tracking {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }

            if dragging {
                let mut cur = POINT::default();
                let _ = unsafe { GetCursorPos(&mut cur) };
                let nx = win_start.0 + (cur.x - drag_start.0);
                let ny = win_start.1 + (cur.y - drag_start.1);
                if let Ok(mut map) = transient_ui_states().lock()
                    && let Some(ui) = map.get_mut(&id)
                {
                    let w = ui.window_rect.width();
                    let h = ui.window_rect.height();
                    ui.window_rect = RectI::from_xywh(nx, ny, w, h);
                }
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                return LRESULT(0);
            }

            if marquee {
                if let Ok(mut map) = transient_ui_states().lock()
                    && let Some(ui) = map.get_mut(&id)
                {
                    ui.marquee_cur = (px, py);
                }
                if (px - marquee_start.0).abs() >= 4.0 || (py - marquee_start.1).abs() >= 4.0 {
                    host.update_marquee_selection(id);
                }
                host.render_instance(id);
                return LRESULT(0);
            }

            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let cw = (rc.right - rc.left).max(1) as f32;
            let ch = (rc.bottom - rc.top).max(1) as f32;
            let hov_btn = host.hit_test_bar_button(id, px, py);
            let in_drag = hov_btn.is_none() && host.is_in_priority_drag_zone(id, px, py, cw, ch);
            let hov_qr = if hov_btn.is_none() && !in_drag {
                host.hit_test_qr_code(id, px, py)
            } else {
                None
            };
            let hov_line = if hov_btn.is_none() && !in_drag && hov_qr.is_none() {
                host.hit_test_ocr_line(id, px, py)
            } else {
                None
            };
            let cur_id = host.resolve_cursor_at(id, px, py, cw, ch);
            if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                unsafe {
                    let _ = SetCursor(Some(cur));
                }
            }
            let changed = transient_ui_states()
                .lock()
                .ok()
                .and_then(|mut m| {
                    let ui = m.get_mut(&id)?;
                    let chg = ui.hover_bar_index != hov_btn
                        || ui.hover_line != hov_line
                        || ui.hover_qr != hov_qr;
                    ui.hover_bar_index = hov_btn;
                    ui.hover_line = hov_line;
                    ui.hover_qr = hov_qr;
                    Some(chg)
                })
                .unwrap_or(false);
            if changed {
                host.render_instance(id);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(id) = lookup() {
                if let Ok(mut map) = transient_ui_states().lock()
                    && let Some(ui) = map.get_mut(&id)
                {
                    ui.tracking_mouse = false;
                    ui.hover_bar_index = None;
                    ui.hover_line = None;
                    ui.hover_qr = None;
                }
                host.render_instance(id);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let Some(id) = lookup() else {
                return LRESULT(0);
            };
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (pressed_btn, was_drag, was_marq, was_peek, space_peek) = transient_ui_states()
                .lock()
                .ok()
                .and_then(|mut m| {
                    let ui = m.get_mut(&id)?;
                    let res = (
                        ui.pressed_bar_index.take(),
                        ui.dragging_window,
                        ui.is_marquee_selecting,
                        ui.holding_peek_btn,
                        ui.holding_space_peek,
                    );
                    ui.dragging_window = false;
                    ui.is_marquee_selecting = false;
                    ui.holding_peek_btn = false;
                    Some(res)
                })
                .unwrap_or((None, false, false, false, false));
            unsafe {
                let _ = ReleaseCapture();
            }
            if was_peek {
                if !space_peek {
                    host.set_peek_original(id, false);
                }
                return LRESULT(0);
            }
            if was_drag || was_marq {
                host.render_instance(id);
                return LRESULT(0);
            }
            if let Some(btn_idx) = pressed_btn {
                let clicked = transient_ui_states().lock().ok().and_then(|m| {
                    let ui = m.get(&id)?;
                    let b = ui.bar_buttons.get(btn_idx)?;
                    pt_in_rect_f(b.rect, px, py).then_some((b.id, b.rect))
                });
                if let Some((action, brc)) = clicked {
                    match action {
                        TransientActionId::ToggleOrigTrans => host.toggle_translation_view(id),
                        TransientActionId::PeekOriginal => {}
                        TransientActionId::TargetLang => {
                            host.show_language_menu(id, hwnd, (brc.left, brc.bottom));
                        }
                        TransientActionId::Copy => {
                            let _ = host.copy_active_text(id);
                        }
                        TransientActionId::CopyTranslatedImg => {
                            let _ = host.copy_translated_image(id);
                        }
                        TransientActionId::SaveTranslatedImg => {
                            let _ = host.save_translated_image(id);
                        }
                        TransientActionId::TranslateNow => host.trigger_translate(id, None),
                        TransientActionId::OpenWorkbench => {
                            let _ = host.open_in_workbench(id);
                        }
                        TransientActionId::PinToDesktop => {
                            let _ = host.promote_to_pin(id);
                        }
                        TransientActionId::Close => {
                            let _ = host.close(id);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Some(id) = lookup() {
                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (hit_bar, hit_img) = transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|m| {
                        let ui = m.get(&id)?;
                        Some((
                            pt_in_rect_f(ui.bar_rect, px, py),
                            pt_in_rect_f(ui.image_rect, px, py),
                        ))
                    })
                    .unwrap_or((false, true));
                let hit_line = host.hit_test_ocr_line(id, px, py);
                match host.on_double_click(id, hit_bar, hit_img, hit_line.is_some()) {
                    OverlayInputAction::CloseOverlay => {
                        let _ = host.close(id);
                    }
                    OverlayInputAction::CopyOcrLine => {
                        if let Some(li) = hit_line {
                            if let Ok(mut map) = transient_ui_states().lock()
                                && let Some(ui) = map.get_mut(&id)
                            {
                                ui.selected_lines = vec![li];
                            }
                            let _ = host.copy_active_text(id);
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => LRESULT(0),
        WM_MBUTTONUP => {
            if let Some(id) = lookup() {
                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit_bar = transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&id).map(|u| pt_in_rect_f(u.bar_rect, px, py)))
                    .unwrap_or(false);
                let (ctrl, shift, alt) = live_mods();
                if !hit_bar && host.matches_pin_mouse(id, VK_MBUTTON_CODE, ctrl, shift, alt) {
                    let _ = host.promote_to_pin(id);
                    return LRESULT(0);
                }
                match host.on_middle_click(id, hit_bar) {
                    OverlayInputAction::CloseOverlay => {
                        let _ = host.close(id);
                    }
                    OverlayInputAction::ResetZoom => host.reset_zoom(id),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_XBUTTONUP => {
            if let Some(id) = lookup() {
                let xbtn = ((wparam.0 >> 16) & 0xFFFF) as u16;
                let vk = match xbtn {
                    1 => VK_XBUTTON1_CODE,
                    2 => VK_XBUTTON2_CODE,
                    _ => 0,
                };
                if vk != 0 {
                    let (ctrl, shift, alt) = live_mods();
                    if host.matches_pin_mouse(id, vk, ctrl, shift, alt) {
                        let _ = host.promote_to_pin(id);
                        return LRESULT(1);
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_RBUTTONUP => {
            if let Some(id) = lookup() {
                let px = (lparam.0 & 0xFFFF) as i16 as f32;
                let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit_bar = transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&id).map(|u| pt_in_rect_f(u.bar_rect, px, py)))
                    .unwrap_or(false);
                if matches!(host.on_right_click(id, hit_bar), OverlayInputAction::CloseOverlay) {
                    let _ = host.close(id);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Some(id) = lookup() {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let factor = if delta > 0 { 1.1 } else { 1.0 / 1.1 };
                host.set_zoom(id, factor);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            let (ctrl, shift, alt_live) = live_mods();
            let alt = msg == WM_SYSKEYDOWN || alt_live;
            let is_repeat = (lparam.0 & 0x4000_0000) != 0;
            if let Some(id) = lookup() {
                if vk == VK_ESCAPE.0 {
                    let had_sel = transient_ui_states()
                        .lock()
                        .ok()
                        .and_then(|mut m| {
                            let ui = m.get_mut(&id)?;
                            let had = !ui.selected_lines.is_empty();
                            ui.selected_lines.clear();
                            Some(had)
                        })
                        .unwrap_or(false);
                    if had_sel {
                        host.render_instance(id);
                    } else {
                        let _ = host.close(id);
                    }
                } else if host.matches_pin_shortcut(id, vk, ctrl, shift, alt, is_repeat)
                    || (!ctrl && !shift && !alt && vk == b'P' as u16)
                {
                    let _ = host.promote_to_pin(id);
                } else if msg == WM_KEYDOWN {
                    if vk == VK_TAB.0 {
                        host.toggle_translation_view(id);
                    } else if vk == VK_SPACE.0 && !is_repeat {
                        if let Ok(mut map) = transient_ui_states().lock()
                            && let Some(ui) = map.get_mut(&id)
                        {
                            ui.holding_space_peek = true;
                        }
                        host.set_peek_original(id, true);
                    } else if ctrl && !shift && !alt && vk == b'C' as u16 {
                        let _ = host.copy_active_text(id);
                    } else if ctrl && !shift && !alt && vk == b'A' as u16 {
                        if let Some(arc) = host.coordinator.get(id)
                            && let Ok(inst) = arc.lock()
                            && !inst.is_showing_translation()
                        {
                            let cnt = inst.ocr_lines.len();
                            if let Ok(mut map) = transient_ui_states().lock()
                                && let Some(ui) = map.get_mut(&id)
                            {
                                ui.selected_lines = (0..cnt).collect();
                            }
                            host.render_instance(id);
                        }
                    } else if !ctrl && !shift && !alt && vk == b'W' as u16 {
                        let _ = host.open_in_workbench(id);
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            if wparam.0 as u16 == VK_SPACE.0
                && let Some(id) = lookup()
            {
                let hold_btn = transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|mut m| {
                        let ui = m.get_mut(&id)?;
                        ui.holding_space_peek = false;
                        Some(ui.holding_peek_btn)
                    })
                    .unwrap_or(false);
                if !hold_btn {
                    host.set_peek_original(id, false);
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Some(id) = lookup() {
                if let Ok(mut map) = transient_ui_states().lock()
                    && let Some(ui) = map.get_mut(&id)
                {
                    ui.holding_space_peek = false;
                    ui.holding_peek_btn = false;
                }
                host.set_peek_original(id, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(id) = lookup() {
                if wparam.0 == TIMER_ID_SPIN {
                    let busy = transient_ui_states()
                        .lock()
                        .ok()
                        .and_then(|mut m| {
                            let ui = m.get_mut(&id)?;
                            if ui.busy {
                                ui.spin_angle = (ui.spin_angle + 0.24) % std::f32::consts::TAU;
                            }
                            Some(ui.busy)
                        })
                        .unwrap_or(false);
                    if busy {
                        host.render_instance(id);
                    } else {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_ID_SPIN);
                        }
                    }
                } else if wparam.0 == TIMER_ID_NOTICE {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_ID_NOTICE);
                    }
                    if let Ok(mut map) = transient_ui_states().lock()
                        && let Some(ui) = map.get_mut(&id)
                    {
                        ui.notice_text.clear();
                    }
                    host.render_instance(id);
                }
            }
            LRESULT(0)
        }
        WM_APP_TRANSIENT_TRANSLATE_DONE => {
            let task_gen = wparam.0 as u64;
            let id = lparam.0 as u64;
            host.apply_pending_translation(id, task_gen);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Some(id) = lookup() {
                let (was_peek, space_peek) = transient_ui_states()
                    .lock()
                    .ok()
                    .and_then(|mut m| {
                        let ui = m.get_mut(&id)?;
                        let res = (ui.holding_peek_btn, ui.holding_space_peek);
                        ui.pressed_bar_index = None;
                        ui.dragging_window = false;
                        ui.is_marquee_selecting = false;
                        ui.holding_peek_btn = false;
                        Some(res)
                    })
                    .unwrap_or((false, false));
                if was_peek && !space_peek {
                    host.set_peek_original(id, false);
                }
            }
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_CLOSE => {
            if let Some(id) = lookup() {
                let _ = host.close(id);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

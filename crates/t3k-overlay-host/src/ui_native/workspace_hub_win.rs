// ─────────────────────────────────────────────────────────────────────────────
// ui_native/workspace_hub_win.rs — Workspaces 原生快捷启动与目录直达面板
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{HwndRenderSurface, SharedGraphics, TextWeight, create_bitmap_from_rgba8};
use crate::render::svg_path::IconCache;
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::ui_native::chrome::{
    FramelessChromeSpec, NativeCursorKind, apply_frameless_chrome, apply_native_cursor,
    begin_native_window_move, create_frameless_popup_window, forget_frameless_chrome,
    handle_frameless_chrome_message, position_frameless_window, set_hwnd_topmost, window_dpi,
};
use crate::ui_native::text_input::{CARET_BLINK_MS, NativeTextInput};
use crate::ui_native::theme::{ThemeFonts, ThemePalette};
use crate::ui_native::widgets::{RectF, ScrollState, measure_ui_text_width, rtl_rect};
use crate::ui_native::workspace_hub_paint::{
    WsHubPaintContext, compute_ws_hub_layout, paint_workspace_hub_frame,
};
use crate::ui_native::{SlintUiEvent, WorkspaceHubViewState, push_ui_event};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use t3k_window_manager::core::constants::WORKSPACE_HUB_WINDOW_CLASS;
use t3k_window_manager::core::geometry::{RectI, clamp_finite_f32};
use t3k_window_manager::core::i18n::{UiKey, WindowKitLanguage};
use t3k_window_manager::core::ui_scale::{
    MAX_EFFECTIVE_UI_SCALE, MIN_USER_UI_SCALE, clamp_user_ui_scale,
};
use t3k_window_manager::core::win_utils::force_foreground_window_ex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowRect, HTCLIENT, IsWindow,
    IsZoomed, KillTimer, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOW, SetTimer, ShowWindow,
    WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_EXITSIZEMOVE, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETFOCUS,
    WM_SIZE, WM_TIMER,
};

const TIMER_WSHUB_CARET: usize = 401;
const TITLE_DRAG_THRESHOLD_DIP: f32 = 4.0;

#[inline]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WsHubHit {
    None,
    TitleDrag,
    TitlePin,
    TitleMax,
    TitleClose,
    SearchBox,
    ClearSearchBtn,
    CaptureBtn,
    ManageBtn,
    Tab(usize),
    LaunchAllBtn,
    EmptyCaptureBtn,
    EmptyManageBtn,
    Row(usize),
    RowOpen(usize),
    RowTerminal(usize),
    RowCopy(usize),
    Scrollbar,
    DragBackground,
}

#[derive(Default, Clone)]
pub(crate) struct RowButtonsLayout {
    pub open: RectF,
    pub terminal: RectF,
    pub copy: RectF,
}

#[derive(Default, Clone)]
pub(crate) struct WsHubLayout {
    pub title_bar: RectF,
    pub btn_pin: RectF,
    pub btn_max: RectF,
    pub btn_close: RectF,
    pub dialog_banner: RectF,
    pub search_bar: RectF,
    pub search_box: RectF,
    pub search_text: RectF,
    pub clear_btn: RectF,
    pub capture_btn: RectF,
    pub manage_btn: RectF,
    pub tabs_bar: RectF,
    pub tabs_vp: RectF,
    pub tab_rects: Vec<RectF>,
    pub launch_all_btn: RectF,
    pub body_area: RectF,
    pub list_vp: RectF,
    pub row_h: f32,
    pub row_stride: f32,
    pub empty_cap_btn: RectF,
    pub empty_mng_btn: RectF,
    pub footer_bar: RectF,
}

pub(crate) fn compute_row_buttons_layout(
    gfx: &SharedGraphics,
    row_r: RectF,
    has_directory: bool,
    is_dialog: bool,
    ui_scale: f32,
    lang: WindowKitLanguage,
) -> RowButtonsLayout {
    let fonts = ThemeFonts::from_ui_scale(ui_scale);
    let s = fonts.ui_scale;
    let is_rtl = lang.is_rtl();
    let bh = 28.0 * s;
    let by = row_r.y + (row_r.h - bh) * 0.5;

    let copy_ltr = RectF::new(row_r.right() - 10.0 - bh, by, bh, bh);
    let mut cursor_r = copy_ltr.x - 5.0;
    let term_ltr = if has_directory {
        let r = RectF::new(cursor_r - bh, by, bh, bh);
        cursor_r = r.x - 5.0;
        r
    } else {
        RectF::default()
    };
    let open_lbl = if is_dialog && has_directory {
        lang.text(UiKey::WsHubJumpItem)
    } else {
        lang.text(UiKey::WsHubOpenItem)
    };
    let open_w = (measure_ui_text_width(gfx, open_lbl, lang, fonts.caption, TextWeight::SemiBold)
        + 12.5 * s
        + 22.0)
        .max(60.0);
    let open_ltr = RectF::new(cursor_r - open_w, by, open_w, bh);

    RowButtonsLayout {
        open: rtl_rect(row_r, open_ltr, is_rtl),
        terminal: if has_directory {
            rtl_rect(row_r, term_ltr, is_rtl)
        } else {
            RectF::default()
        },
        copy: rtl_rect(row_r, copy_ltr, is_rtl),
    }
}

pub struct WorkspaceHubNativeWindow {
    hwnd: HWND,
    surface: HwndRenderSurface,
    visible: bool,
    state: Option<WorkspaceHubViewState>,
    list_scroll: ScrollState,
    tabs_scroll: ScrollState,
    input: NativeTextInput,
    hover: WsHubHit,
    mouse_tracked: bool,
    title_press_pos: Option<(f32, f32)>,
    title_drag_fired: bool,
    layout: WsHubLayout,
    bitmap_epoch: u64,
    row_bitmaps: Vec<Option<ID2D1Bitmap>>,
    suppress_next_char: Option<u16>,
}

impl WorkspaceHubNativeWindow {
    pub fn show_or_update(
        slot: &mut Option<Self>,
        state: WorkspaceHubViewState,
    ) -> Result<(), String> {
        let r = state.window_rect;
        let w = r.width().max(560);
        let h = r.height().max(400);
        let rect = RectI::from_xywh(r.left, r.top, w, h);

        let mut newly_created = false;
        if slot.is_none() {
            let hwnd = create_frameless_popup_window(
                WORKSPACE_HUB_WINDOW_CLASS,
                "Tools3000_WindowKit_WorkspaceHub",
                rect,
                true,
                true,
                true,
                false,
                Some(ws_hub_wnd_proc),
            )?;
            let dpi = window_dpi(hwnd);
            *slot = Some(Self {
                hwnd,
                surface: HwndRenderSurface::new(hwnd, w as u32, h as u32, dpi),
                visible: false,
                state: None,
                list_scroll: ScrollState::default(),
                tabs_scroll: ScrollState::default(),
                input: NativeTextInput::new(96),
                hover: WsHubHit::None,
                mouse_tracked: false,
                title_press_pos: None,
                title_drag_fired: false,
                layout: WsHubLayout::default(),
                bitmap_epoch: 0,
                row_bitmaps: Vec::new(),
                suppress_next_char: None,
            });
            newly_created = true;
        }

        let Some(win) = slot.as_mut() else {
            return Ok(());
        };
        let dark = state.theme.dark;
        let reposition = state.reposition_window;
        let maximized = state.maximized;
        let rebuild = newly_created || state.items_changed;

        let prev_state = win.state.take();
        let mut merged_state = state;
        if !rebuild
            && merged_state.items.is_empty()
            && let Some(old) = prev_state
            && !old.items.is_empty()
        {
            merged_state.items = old.items;
        }
        win.input.set_text_external(&merged_state.filter_text);
        if rebuild {
            win.row_bitmaps.clear();
        }
        win.state = Some(merged_state);
        let hwnd = win.hwnd;

        if reposition {
            win.visible = true;
            let dpi = window_dpi(hwnd);
            win.surface.resize(w as u32, h as u32, dpi);
            if maximized {
                apply_frameless_chrome(hwnd, dark, w, h, true, 10);
                unsafe {
                    let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                }
            } else {
                position_frameless_window(hwnd, rect, true, false);
                apply_frameless_chrome(hwnd, dark, w, h, false, 10);
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
            }
            mark_window_visible("workspace_hub", hwnd, w, h, 10, now_ms());
            set_hwnd_topmost(hwnd, true);
            let _ = force_foreground_window_ex(hwnd, true);
            win.focus_search();
        } else {
            set_hwnd_topmost(hwnd, true);
            let is_max = unsafe { IsZoomed(hwnd).as_bool() };
            let mut rc = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut rc).is_ok() } {
                apply_frameless_chrome(
                    hwnd,
                    dark,
                    (rc.right - rc.left).max(1),
                    (rc.bottom - rc.top).max(1),
                    is_max,
                    10,
                );
            }
        }

        win.ensure_selected_visible();
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(())
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    fn focus_search(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetFocus(Some(self.hwnd));
                let _ = SetTimer(Some(self.hwnd), TIMER_WSHUB_CARET, CARET_BLINK_MS, None);
            }
            self.input.set_focused(true);
        }
    }

    pub fn keep_on_top(&mut self, reclaim_focus_if_cursor_inside: bool) {
        if !self.visible || self.hwnd.0.is_null() {
            return;
        }
        set_hwnd_topmost(self.hwnd, true);
        if reclaim_focus_if_cursor_inside {
            let mut pt = POINT::default();
            let mut rc = RECT::default();
            let inside = unsafe {
                GetCursorPos(&mut pt).is_ok()
                    && GetWindowRect(self.hwnd, &mut rc).is_ok()
                    && pt.x >= rc.left
                    && pt.x <= rc.right
                    && pt.y >= rc.top
                    && pt.y <= rc.bottom
            };
            if inside {
                let _ = force_foreground_window_ex(self.hwnd, false);
                self.focus_search();
            }
        }
    }

    pub fn hide_and_clear(&mut self) {
        self.visible = false;
        self.row_bitmaps.clear();
        self.hover = WsHubHit::None;
        self.title_press_pos = None;
        self.title_drag_fired = false;
        self.input.set_focused(false);
        self.input.set_text_external("");
        if let Some(st) = self.state.as_mut() {
            st.items.clear();
            st.tabs.clear();
            st.filter_text.clear();
        }
        mark_window_hidden("workspace_hub", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_WSHUB_CARET);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn destroy(&mut self) {
        self.hide_and_clear();
        self.surface.release();
        forget_frameless_chrome(self.hwnd);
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
        let is_max = unsafe { IsZoomed(self.hwnd).as_bool() };
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc).is_ok() } {
            apply_frameless_chrome(
                self.hwnd,
                dark,
                (rc.right - rc.left).max(1),
                (rc.bottom - rc.top).max(1),
                is_max,
                10,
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
            radius_dip: 10,
            resizable: true,
            no_activate: false,
            min_width_dip: 560,
            min_height_dip: 400,
        }
    }

    fn report_bounds(&self) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut rc).is_ok() } {
            let r = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
            if r.width() >= 360 && r.height() >= 260 {
                let maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
                let user_scale = clamp_user_ui_scale(state.theme.ui_scale);
                let eff = clamp_finite_f32(
                    self.surface.dpi_scale() * user_scale,
                    MIN_USER_UI_SCALE,
                    MAX_EFFECTIVE_UI_SCALE,
                );
                apply_frameless_chrome(
                    self.hwnd,
                    state.theme.dark,
                    r.width(),
                    r.height(),
                    maximized,
                    10,
                );
                push_ui_event(SlintUiEvent::WsHubBoundsChanged {
                    rect: r,
                    scale: eff,
                    maximized,
                });
            }
        }
    }

    fn ensure_selected_visible(&mut self) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        if state.items.is_empty() {
            self.list_scroll.offset = 0.0;
            return;
        }
        let s = ThemeFonts::from_ui_scale(state.theme.ui_scale).ui_scale;
        let row_h = 58.0 * s;
        let stride = 64.0 * s;
        let idx = state.selected_index.max(0) as f32;
        self.list_scroll.ensure_visible(idx * stride, row_h);
    }

    fn compute_layout(&mut self, gfx: &SharedGraphics) -> WsHubLayout {
        let Some(state) = self.state.as_ref() else {
            return WsHubLayout::default();
        };
        let (w, h) = self.surface.logical_size();
        compute_ws_hub_layout(gfx, state, w, h, &mut self.tabs_scroll, &mut self.list_scroll)
    }

    fn hit_test(&self, gfx: &SharedGraphics, x: f32, y: f32) -> WsHubHit {
        let Some(state) = self.state.as_ref() else {
            return WsHubHit::None;
        };
        let lo = &self.layout;
        let is_rtl = state.theme.lang.is_rtl();

        if lo.title_bar.contains(x, y) {
            if lo.btn_close.contains(x, y) {
                return WsHubHit::TitleClose;
            }
            if lo.btn_max.contains(x, y) {
                return WsHubHit::TitleMax;
            }
            if lo.btn_pin.contains(x, y) {
                return WsHubHit::TitlePin;
            }
            return WsHubHit::TitleDrag;
        }
        if !state.filter_text.is_empty() && lo.clear_btn.contains(x, y) {
            return WsHubHit::ClearSearchBtn;
        }
        if lo.search_box.contains(x, y) {
            return WsHubHit::SearchBox;
        }
        if lo.capture_btn.contains(x, y) {
            return WsHubHit::CaptureBtn;
        }
        if lo.manage_btn.contains(x, y) {
            return WsHubHit::ManageBtn;
        }
        if state.has_any_workspaces {
            if !state.active_workspace_id.is_empty() && lo.launch_all_btn.contains(x, y) {
                return WsHubHit::LaunchAllBtn;
            }
            if lo.tabs_vp.contains(x, y) {
                for (i, tr) in lo.tab_rects.iter().enumerate() {
                    if tr.contains(x, y) {
                        return WsHubHit::Tab(i);
                    }
                }
            }
        } else {
            if lo.empty_cap_btn.contains(x, y) {
                return WsHubHit::EmptyCaptureBtn;
            }
            if lo.empty_mng_btn.contains(x, y) {
                return WsHubHit::EmptyManageBtn;
            }
            return WsHubHit::DragBackground;
        }

        if let Some(thumb) = self.list_scroll.v_thumb_rect(lo.list_vp, is_rtl)
            && thumb.inset(-3.0, -2.0).contains(x, y) {
                return WsHubHit::Scrollbar;
            }
        if lo.list_vp.contains(x, y) && !state.items.is_empty() {
            let rel_y = y - lo.list_vp.y + self.list_scroll.offset;
            if rel_y >= 0.0 && lo.row_stride > 1.0 {
                let idx = (rel_y / lo.row_stride).floor() as usize;
                let in_row = rel_y - (idx as f32) * lo.row_stride;
                if idx < state.items.len() && in_row <= lo.row_h {
                    let item = &state.items[idx];
                    let row_r = RectF::new(
                        lo.list_vp.x,
                        lo.list_vp.y + (idx as f32) * lo.row_stride - self.list_scroll.offset,
                        lo.list_vp.w,
                        lo.row_h,
                    );
                    let btns = compute_row_buttons_layout(
                        gfx,
                        row_r,
                        item.has_directory,
                        state.is_dialog_context,
                        state.theme.ui_scale,
                        state.theme.lang,
                    );
                    if btns.open.contains(x, y) {
                        return WsHubHit::RowOpen(idx);
                    }
                    if item.has_directory && btns.terminal.contains(x, y) {
                        return WsHubHit::RowTerminal(idx);
                    }
                    if btns.copy.contains(x, y) {
                        return WsHubHit::RowCopy(idx);
                    }
                    return WsHubHit::Row(idx);
                }
            }
        }
        WsHubHit::DragBackground
    }

    fn sync_bitmaps_for_epoch(&mut self, rt: &ID2D1RenderTarget, epoch: u64) {
        if self.bitmap_epoch != epoch {
            self.bitmap_epoch = epoch;
            self.row_bitmaps.clear();
        }
        let Some(state) = self.state.as_ref() else {
            return;
        };
        if self.row_bitmaps.len() != state.items.len() {
            self.row_bitmaps = state
                .items
                .iter()
                .map(|it| {
                    it.icon_rgba
                        .as_ref()
                        .and_then(|(w, h, bytes)| create_bitmap_from_rgba8(rt, *w, *h, bytes))
                })
                .collect();
        }
    }

    fn paint(&mut self, gfx: &SharedGraphics, icons: &IconCache) {
        let lo = self.compute_layout(gfx);
        self.layout = lo.clone();
        let Some(state) = self.state.clone() else {
            return;
        };
        let pal = ThemePalette::for_runtime(state.theme.dark, &state.theme.accent_hex);
        let fonts = ThemeFonts::from_ui_scale(state.theme.ui_scale);
        self.surface.set_translucent(pal.translucent_backdrop);
        let (w, h) = self.surface.logical_size();
        let eff_scale = self.surface.dpi_scale() * fonts.ui_scale;
        let is_max = unsafe { IsZoomed(self.hwnd).as_bool() } || state.maximized;

        if let Ok((rt_pre, _)) = self.surface.ensure_target(gfx) {
            let epoch = self.surface.bitmap_epoch();
            self.sync_bitmaps_for_epoch(&rt_pre, epoch);
        }

        let row_bitmaps = self.row_bitmaps.clone();
        let ctx = WsHubPaintContext {
            state: &state,
            lo: &lo,
            pal: &pal,
            fonts: &fonts,
            w,
            h,
            is_max,
            hover: self.hover,
            scroll: self.list_scroll,
            row_bitmaps: &row_bitmaps,
        };
        let mut input = std::mem::take(&mut self.input);
        let _ = self.surface.render(gfx, eff_scale, |rt, brush, _epoch| {
            paint_workspace_hub_frame(gfx, icons, rt, brush, &ctx, &mut input);
        });
        self.input = input;
    }

    fn handle_keydown(&mut self, vk: u16) -> bool {
        self.suppress_next_char = None;
        let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
        let alt = unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
        let filter_empty = self.input.text.is_empty();

        match vk {
            x if x == VK_ESCAPE.0 => {
                if !filter_empty {
                    push_ui_event(SlintUiEvent::WsHubClearFilter);
                } else {
                    push_ui_event(SlintUiEvent::WsHubDismissed);
                }
                return true;
            }
            x if x == VK_DOWN.0 => {
                push_ui_event(SlintUiEvent::WsHubKeyCommand { key: "down".into(), alt, ctrl, shift });
                return true;
            }
            x if x == VK_UP.0 => {
                push_ui_event(SlintUiEvent::WsHubKeyCommand { key: "up".into(), alt, ctrl, shift });
                return true;
            }
            x if x == VK_RETURN.0 => {
                push_ui_event(SlintUiEvent::WsHubKeyCommand { key: "enter".into(), alt, ctrl, shift });
                return true;
            }
            x if x == VK_TAB.0 => {
                push_ui_event(SlintUiEvent::WsHubKeyCommand { key: "tab".into(), alt, ctrl, shift });
                return true;
            }
            x if x == VK_LEFT.0 && filter_empty => {
                push_ui_event(SlintUiEvent::WsHubKeyCommand { key: "left".into(), alt, ctrl, shift });
                return true;
            }
            x if x == VK_RIGHT.0 && filter_empty => {
                push_ui_event(SlintUiEvent::WsHubKeyCommand { key: "right".into(), alt, ctrl, shift });
                return true;
            }
            _ => {}
        }

        if ctrl && !alt && !shift && vk == 0x50 {
            push_ui_event(SlintUiEvent::WsHubTogglePin);
            return true;
        }
        let digit = if (0x31..=0x39).contains(&vk) {
            Some((vk - 0x30) as u8)
        } else if (0x61..=0x69).contains(&vk) {
            Some((vk - 0x60) as u8)
        } else {
            None
        };
        if let Some(d) = digit
            && (filter_empty || ctrl || alt)
        {
            self.suppress_next_char = Some((b'0' + d) as u16);
            push_ui_event(SlintUiEvent::WsHubKeyCommand {
                key: format!("{d}"),
                alt,
                ctrl,
                shift,
            });
            return true;
        }

        let (handled, changed) = self.input.handle_wm_keydown(vk);
        if changed {
            push_ui_event(SlintUiEvent::WsHubFilterChanged(self.input.text.clone()));
        }
        handled
    }
}

thread_local! {
    pub(crate) static WS_HUB_SLOT: RefCell<Option<WorkspaceHubNativeWindow>> = const { RefCell::new(None) };
}

unsafe extern "system" fn ws_hub_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let spec = WS_HUB_SLOT.with(|c| {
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
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.surface.resize(w as u32, h as u32, dpi);
                                win.ensure_selected_visible();
                            }
                    });
                    apply_frameless_chrome(
                        hwnd,
                        spec.dark,
                        w,
                        h,
                        IsZoomed(hwnd).as_bool(),
                        spec.radius_dip,
                    );
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_EXITSIZEMOVE => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(opt) = c.try_borrow()
                            && let Some(win) = opt.as_ref()
                                && win.visible {
                                    win.report_bounds();
                                }
                    });
                    LRESULT(0)
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    crate::ui_native::with_shared_gfx(|gfx, icons| {
                        WS_HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.paint(gfx, icons);
                                }
                        });
                    });
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_ACTIVATE => {
                    let low = (wparam.0 & 0xFFFF) as u32;
                    if low == WA_INACTIVE {
                        let visible = WS_HUB_SLOT.with(|c| {
                            c.try_borrow()
                                .ok()
                                .and_then(|o| o.as_ref().map(|w| w.visible))
                                .unwrap_or(false)
                        });
                        if visible {
                            push_ui_event(SlintUiEvent::WsHubFocusLost);
                        }
                    }
                    LRESULT(0)
                }
                WM_SETFOCUS => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.input.set_focused(true);
                            }
                    });
                    let _ = SetTimer(Some(hwnd), TIMER_WSHUB_CARET, CARET_BLINK_MS, None);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_KILLFOCUS => {
                    let _ = KillTimer(Some(hwnd), TIMER_WSHUB_CARET);
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.input.set_focused(false);
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_TIMER => {
                    if wparam.0 == TIMER_WSHUB_CARET {
                        let changed = WS_HUB_SLOT.with(|c| {
                            c.try_borrow_mut()
                                .ok()
                                .and_then(|mut o| o.as_mut().map(|w| w.input.tick_caret_blink()))
                                .unwrap_or(false)
                        });
                        if changed {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wparam.0 >> 16) as i16) as f32;
                    let changed = WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                if matches!(win.hover, WsHubHit::Tab(_)) {
                                    return win.tabs_scroll.scroll_by(-(delta / 120.0) * 60.0);
                                }
                                return win
                                    .list_scroll
                                    .scroll_by(-(delta / 120.0) * win.layout.row_stride * 1.2);
                            }
                        false
                    });
                    if changed {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_MOUSEMOVE => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let mut need_track = false;
                    let mut repaint = false;
                    let mut trigger_title_drag = false;
                    let mut select_row: Option<i32> = None;

                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        WS_HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    if !win.mouse_tracked {
                                        win.mouse_tracked = true;
                                        need_track = true;
                                    }
                                    let sc = win.surface.dpi_scale();
                                    let x = px / sc;
                                    let y = py / sc;

                                    if let Some((dx0, dy0)) = win.title_press_pos
                                        && !win.title_drag_fired
                                            && ((x - dx0).abs() > TITLE_DRAG_THRESHOLD_DIP
                                                || (y - dy0).abs() > TITLE_DRAG_THRESHOLD_DIP)
                                        {
                                            win.title_drag_fired = true;
                                            win.title_press_pos = None;
                                            trigger_title_drag = true;
                                            return;
                                        }
                                    if win.list_scroll.dragging_thumb {
                                        win.list_scroll.update_drag_v(y, win.layout.list_vp.h);
                                        repaint = true;
                                        return;
                                    }
                                    if win.input.dragging_select {
                                        if let Some(st) = win.state.as_ref() {
                                            let s =
                                                ThemeFonts::from_ui_scale(st.theme.ui_scale)
                                                    .ui_scale;
                                            if win.input.handle_mouse_move(
                                                gfx,
                                                win.layout.search_text,
                                                x,
                                                st.theme.lang,
                                                (13.5 * s).max(12.0),
                                            ) {
                                                repaint = true;
                                            }
                                        }
                                        return;
                                    }

                                    let hit = win.hit_test(gfx, x, y);
                                    if hit != win.hover {
                                        win.hover = hit;
                                        repaint = true;
                                    }
                                    if let WsHubHit::Row(idx) = hit {
                                        let cur =
                                            win.state.as_ref().map(|s| s.selected_index).unwrap_or(-1);
                                        if idx as i32 != cur {
                                            select_row = Some(idx as i32);
                                        }
                                    }
                                }
                        });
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
                    if trigger_title_drag {
                        begin_native_window_move(hwnd);
                        return LRESULT(0);
                    }
                    if let Some(idx) = select_row {
                        push_ui_event(SlintUiEvent::WsHubSelectRow(idx));
                    }
                    if repaint {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_MOUSELEAVE => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.mouse_tracked = false;
                                win.hover = WsHubHit::None;
                                win.title_press_pos = None;
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_SETCURSOR => {
                    let hit_info = (lparam.0 & 0xFFFF) as u32;
                    if hit_info != HTCLIENT {
                        return DefWindowProcW(hwnd, msg, wparam, lparam);
                    }
                    let is_max = IsZoomed(hwnd).as_bool();
                    let kind = WS_HUB_SLOT.with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|o| {
                                o.as_ref().map(|w| match w.hover {
                                    WsHubHit::TitleDrag | WsHubHit::DragBackground => {
                                        if is_max {
                                            NativeCursorKind::Arrow
                                        } else if w.title_press_pos.is_some() {
                                            NativeCursorKind::Grabbing
                                        } else {
                                            NativeCursorKind::Grab
                                        }
                                    }
                                    WsHubHit::SearchBox => NativeCursorKind::IBeam,
                                    WsHubHit::None => NativeCursorKind::Arrow,
                                    _ => NativeCursorKind::Hand,
                                })
                            })
                            .unwrap_or(NativeCursorKind::Arrow)
                    });
                    apply_native_cursor(hwnd, kind);
                    LRESULT(1)
                }
                WM_LBUTTONDBLCLK => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let mut hit = WsHubHit::None;
                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        WS_HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    let sc = win.surface.dpi_scale();
                                    hit = win.hit_test(gfx, px / sc, py / sc);
                                    win.title_press_pos = None;
                                    win.title_drag_fired = true;
                                    if hit == WsHubHit::SearchBox {
                                        win.input.select_all();
                                    }
                                }
                        });
                    });
                    if hit == WsHubHit::TitleDrag {
                        let cmd = if IsZoomed(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        };
                        let _ = ShowWindow(hwnd, cmd);
                        WS_HUB_SLOT.with(|c| {
                            if let Ok(opt) = c.try_borrow()
                                && let Some(win) = opt.as_ref() {
                                    win.report_bounds();
                                }
                        });
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_LBUTTONDOWN => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    let mut drag_bg = false;
                    let mut toggle_max = false;
                    let mut need_capture = false;

                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        WS_HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    let sc = win.surface.dpi_scale();
                                    let x = px / sc;
                                    let y = py / sc;
                                    let hit = win.hit_test(gfx, x, y);
                                    match hit {
                                        WsHubHit::TitleDrag => {
                                            win.title_press_pos = Some((x, y));
                                            win.title_drag_fired = false;
                                        }
                                        WsHubHit::DragBackground => drag_bg = true,
                                        WsHubHit::TitlePin => {
                                            push_ui_event(SlintUiEvent::WsHubTogglePin)
                                        }
                                        WsHubHit::TitleMax => toggle_max = true,
                                        WsHubHit::TitleClose => {
                                            push_ui_event(SlintUiEvent::WsHubDismissed)
                                        }
                                        WsHubHit::SearchBox => {
                                            if let Some(st) = win.state.as_ref() {
                                                let s = ThemeFonts::from_ui_scale(
                                                    st.theme.ui_scale,
                                                )
                                                .ui_scale;
                                                win.input.handle_mouse_down(
                                                    gfx,
                                                    win.layout.search_text,
                                                    x,
                                                    st.theme.lang,
                                                    (13.5 * s).max(12.0),
                                                    shift,
                                                );
                                                need_capture = true;
                                            }
                                        }
                                        WsHubHit::ClearSearchBtn => {
                                            push_ui_event(SlintUiEvent::WsHubClearFilter)
                                        }
                                        WsHubHit::CaptureBtn | WsHubHit::EmptyCaptureBtn => {
                                            push_ui_event(SlintUiEvent::WsHubRequestCapture);
                                        }
                                        WsHubHit::ManageBtn | WsHubHit::EmptyManageBtn => {
                                            push_ui_event(SlintUiEvent::WsHubRequestManage);
                                        }
                                        WsHubHit::Tab(i) => {
                                            if let Some(t) =
                                                win.state.as_ref().and_then(|s| s.tabs.get(i))
                                            {
                                                push_ui_event(SlintUiEvent::WsHubSelectTab(
                                                    t.id.clone(),
                                                ));
                                            }
                                        }
                                        WsHubHit::LaunchAllBtn => {
                                            if let Some(id) = win
                                                .state
                                                .as_ref()
                                                .map(|s| s.active_workspace_id.clone())
                                            {
                                                push_ui_event(
                                                    SlintUiEvent::WsHubLaunchWorkspace(id),
                                                );
                                            }
                                        }
                                        WsHubHit::Row(i) | WsHubHit::RowOpen(i) => {
                                            push_ui_event(SlintUiEvent::WsHubActivateRow {
                                                index: i as i32,
                                                mode: "default".to_string(),
                                            });
                                        }
                                        WsHubHit::RowTerminal(i) => {
                                            push_ui_event(SlintUiEvent::WsHubActivateRow {
                                                index: i as i32,
                                                mode: "terminal".to_string(),
                                            });
                                        }
                                        WsHubHit::RowCopy(i) => {
                                            push_ui_event(SlintUiEvent::WsHubActivateRow {
                                                index: i as i32,
                                                mode: "copy".to_string(),
                                            });
                                        }
                                        WsHubHit::Scrollbar => {
                                            win.list_scroll.dragging_thumb = true;
                                            win.list_scroll.drag_start_mouse = y;
                                            win.list_scroll.drag_start_offset =
                                                win.list_scroll.offset;
                                            need_capture = true;
                                        }
                                        WsHubHit::None => {}
                                    }
                                }
                        });
                    });

                    if need_capture {
                        let _ = SetCapture(hwnd);
                    }
                    if toggle_max {
                        let cmd = if IsZoomed(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        };
                        let _ = ShowWindow(hwnd, cmd);
                        WS_HUB_SLOT.with(|c| {
                            if let Ok(opt) = c.try_borrow()
                                && let Some(win) = opt.as_ref() {
                                    win.report_bounds();
                                }
                        });
                    } else if drag_bg {
                        begin_native_window_move(hwnd);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.title_press_pos = None;
                                win.title_drag_fired = false;
                                win.list_scroll.dragging_thumb = false;
                                win.input.handle_mouse_up();
                            }
                    });
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_KEYDOWN => {
                    let vk = wparam.0 as u16;
                    let handled = WS_HUB_SLOT.with(|c| {
                        c.try_borrow_mut()
                            .ok()
                            .and_then(|mut o| o.as_mut().map(|w| w.handle_keydown(vk)))
                            .unwrap_or(false)
                    });
                    if handled {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_CHAR => {
                    let ch = wparam.0 as u16;
                    let changed = WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut()
                        {
                            if win.suppress_next_char.take() == Some(ch) {
                                return false;
                            }
                            if win.input.handle_wm_char(ch) {
                                push_ui_event(SlintUiEvent::WsHubFilterChanged(
                                    win.input.text.clone(),
                                ));
                                return true;
                            }
                        }
                        false
                    });
                    if changed {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_IME_STARTCOMPOSITION => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let s = win.surface.dpi_scale();
                                win.input.handle_ime_start_composition(hwnd, s);
                            }
                    });
                    LRESULT(0)
                }
                WM_IME_COMPOSITION => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let s = win.surface.dpi_scale();
                                if win.input.handle_ime_composition(hwnd, wparam, lparam, s) {
                                    push_ui_event(SlintUiEvent::WsHubFilterChanged(
                                        win.input.text.clone(),
                                    ));
                                }
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_IME_ENDCOMPOSITION => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.input.handle_ime_end_composition();
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_CLOSE => {
                    WS_HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.hide_and_clear();
                            }
                    });
                    push_ui_event(SlintUiEvent::WsHubDismissed);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }));
        res.unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
    }
}

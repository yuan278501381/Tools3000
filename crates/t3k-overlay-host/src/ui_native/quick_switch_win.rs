// ─────────────────────────────────────────────────────────────────────────────
// ui_native/quick_switch_win.rs — QuickSwitch v2 纯原生 Direct2D + DWM 实时预览窗口
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{HwndRenderSurface, SharedGraphics, create_bitmap_from_rgba8};
use crate::render::svg_path::IconCache;
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::ui_native::chrome::{
    FramelessChromeSpec, NativeCursorKind, apply_frameless_chrome, apply_native_cursor,
    begin_native_window_move, create_frameless_popup_window, forget_frameless_chrome,
    handle_frameless_chrome_message, position_frameless_window, set_hwnd_no_activate, window_dpi,
};
use crate::ui_native::quick_switch_paint::{
    QsPaintContext, compute_qs_layout, fit_thumbnail_centered, paint_quick_switch_frame,
};
use crate::ui_native::text_input::{CARET_BLINK_MS, NativeTextInput};
use crate::ui_native::theme::{ThemeFonts, ThemePalette};
use crate::ui_native::widgets::{RectF, ScrollState, rtl_rect};
use crate::ui_native::{
    QS_NO_ACTIVATE_HWND, QS_NO_ACTIVATE_MODE, QuickSwitchViewState, SlintUiEvent, push_ui_event,
    should_use_no_activate_for_quick_switch,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use t3k_window_manager::core::constants::QUICK_SWITCH_WINDOW_CLASS;
use t3k_window_manager::core::geometry::{RectI, clamp_finite_f32};
use t3k_window_manager::core::win_utils::force_foreground_window_ex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_MENU,
    VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, GetWindowRect, HTCLIENT, IsWindow, KillTimer,
    SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SetTimer, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_CHAR,
    WM_CLOSE, WM_EXITSIZEMOVE, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE, WM_TIMER,
};

const TIMER_QS_CARET: usize = 101;
const TIMER_QS_ANIM: usize = 102;
const QS_ANIM_TICK_MS: u32 = 8;
const QS_ANIM_TAU_MS: f32 = 42.0;
const DRAG_THRESHOLD_DIP: f32 = 4.0;
const DOCK_ACTIONS: [&str; 5] = ["pin", "minimize", "maximize", "tray", "close"];

/// 增量合并 QuickSwitch 视图状态：`items_changed == false` 且新列表为空时必须无损保留旧 `items`，
/// 彻底杜绝按 Tab / 上下键 / 悬停切行时清空左侧列表显示「没有匹配的窗口」。
pub(crate) fn merge_quick_switch_state(
    prev: Option<QuickSwitchViewState>,
    mut next: QuickSwitchViewState,
    rebuild_items: bool,
) -> QuickSwitchViewState {
    if !rebuild_items
        && next.items.is_empty()
        && let Some(old) = prev
        && !old.items.is_empty()
    {
        next.items = old.items;
    }
    next
}

#[inline]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QsHit {
    None,
    DragBackground,
    Row(usize),
    RowClose(usize),
    SearchBox,
    ClearSearchBtn,
    Splitter,
    PreviewPane,
    DockBtn(usize),
    Scrollbar,
}

#[derive(Default, Clone)]
pub(crate) struct QsLayout {
    pub list_w: f32,
    pub splitter_hit: RectF,
    pub list_viewport: RectF,
    pub row_h: f32,
    pub row_stride: f32,
    pub search_box: RectF,
    pub search_text: RectF,
    pub clear_btn: RectF,
    pub preview_pane: RectF,
    pub dock_bar: RectF,
    pub dock_btns: [RectF; 5],
}

pub struct QuickSwitchNativeWindow {
    hwnd: HWND,
    surface: HwndRenderSurface,
    visible: bool,
    no_activate: bool,
    state: Option<QuickSwitchViewState>,
    list_ratio: f32,
    scroll: ScrollState,
    input: NativeTextInput,
    hover: QsHit,
    hover_in_preview: bool,
    dragging_splitter: bool,
    drag_press_pos: Option<(f32, f32)>,
    drag_fired: bool,
    mouse_tracked: bool,
    layout: QsLayout,
    thumb_handle: isize,
    thumb_target: isize,
    preview_has_live_thumb: bool,
    bitmap_epoch: u64,
    row_bitmaps: Vec<Option<ID2D1Bitmap>>,
    selected_bitmap: Option<ID2D1Bitmap>,
    suppress_next_char: Option<u16>,
    /// 丝滑选中高亮条纵坐标（120/144Hz 指数阻尼缓动，静止即停表 0% CPU）
    anim_sel_y: Option<f32>,
    anim_last_ms: u64,
    anim_timer_active: bool,
}

impl QuickSwitchNativeWindow {
    pub fn show_or_update(
        slot: &mut Option<Self>,
        state: QuickSwitchViewState,
    ) -> Result<HWND, String> {
        let no_activate = should_use_no_activate_for_quick_switch(state.search_locked);
        let r = state.window_rect;
        let w = r.width().max(580);
        let h = r.height().max(340);
        let rect = RectI::from_xywh(r.left, r.top, w, h);

        let mut newly_created = false;
        if slot.is_none() {
            let hwnd = create_frameless_popup_window(
                QUICK_SWITCH_WINDOW_CLASS,
                "Tools3000_WindowKit_QuickSwitch",
                rect,
                true,
                true,
                true,
                no_activate,
                Some(qs_wnd_proc),
            )?;
            let dpi = window_dpi(hwnd);
            *slot = Some(Self {
                hwnd,
                surface: HwndRenderSurface::new(hwnd, w as u32, h as u32, dpi),
                visible: false,
                no_activate,
                state: None,
                list_ratio: clamp_finite_f32(state.list_width_ratio, 0.20, 0.52),
                scroll: ScrollState::default(),
                input: NativeTextInput::new(48),
                hover: QsHit::None,
                hover_in_preview: false,
                dragging_splitter: false,
                drag_press_pos: None,
                drag_fired: false,
                mouse_tracked: false,
                layout: QsLayout::default(),
                thumb_handle: 0,
                thumb_target: 0,
                preview_has_live_thumb: false,
                bitmap_epoch: 0,
                row_bitmaps: Vec::new(),
                selected_bitmap: None,
                suppress_next_char: None,
                anim_sel_y: None,
                anim_last_ms: 0,
                anim_timer_active: false,
            });
            newly_created = true;
        }

        let Some(win) = slot.as_mut() else {
            return Err("QuickSwitch slot unexpectedly empty".to_string());
        };
        let hwnd = win.hwnd;
        let dark = state.theme.dark;
        let reposition = state.reposition_window;
        let rebuild_items = newly_created || state.items_changed;

        let prev_sel_idx = win.state.as_ref().map(|s| s.selected_index);
        let prev_state = win.state.take();
        let merged_state = merge_quick_switch_state(prev_state, state, rebuild_items);

        win.list_ratio = clamp_finite_f32(merged_state.list_width_ratio, 0.20, 0.52);
        win.input.set_text_external(&merged_state.filter_text);
        if rebuild_items {
            win.row_bitmaps.clear();
            win.selected_bitmap = None;
        } else if prev_sel_idx != Some(merged_state.selected_index) {
            win.selected_bitmap = None;
        }

        let target_changed = win.thumb_target != merged_state.preview_target_hwnd;
        if target_changed {
            win.unregister_thumb();
            win.thumb_target = merged_state.preview_target_hwnd;
        }
        win.state = Some(merged_state);
        win.no_activate = no_activate;
        QS_NO_ACTIVATE_HWND.store(hwnd.0 as isize, Ordering::Release);
        QS_NO_ACTIVATE_MODE.store(no_activate, Ordering::Release);
        set_hwnd_no_activate(hwnd, no_activate);

        if reposition {
            win.visible = true;
            win.anim_sel_y = None;
            win.stop_anim_timer();
            let dpi = window_dpi(hwnd);
            win.surface.resize(w as u32, h as u32, dpi);
            position_frameless_window(hwnd, rect, true, no_activate);
            apply_frameless_chrome(hwnd, dark, w, h, false, 8);
            mark_window_visible("quick_switch", hwnd, w, h, 8, now_ms());
            unsafe {
                let _ = ShowWindow(hwnd, if no_activate { SW_SHOWNOACTIVATE } else { SW_SHOW });
            }
            if !no_activate {
                let _ = force_foreground_window_ex(hwnd, false);
                win.focus_search_input();
            }
        } else {
            apply_frameless_chrome(hwnd, dark, w, h, false, 8);
        }

        win.recompute_layout_and_scroll();
        win.ensure_selected_visible();
        win.sync_selection_animation(reposition || rebuild_items);
        win.update_thumbnail();
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(hwnd)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn upgrade_to_focused_search(&mut self) {
        self.no_activate = false;
        QS_NO_ACTIVATE_MODE.store(false, Ordering::Release);
        QS_NO_ACTIVATE_HWND.store(self.hwnd.0 as isize, Ordering::Release);
        set_hwnd_no_activate(self.hwnd, false);
        let _ = force_foreground_window_ex(self.hwnd, true);
        self.focus_search_input();
    }

    fn focus_search_input(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetFocus(Some(self.hwnd));
                let _ = SetTimer(Some(self.hwnd), TIMER_QS_CARET, CARET_BLINK_MS, None);
            }
            self.input.set_focused(true);
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub fn unregister_thumb(&mut self) {
        if self.thumb_handle != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(self.thumb_handle);
            }
            self.thumb_handle = 0;
            self.thumb_target = 0;
            self.preview_has_live_thumb = false;
        }
    }

    pub fn hide_and_clear_buffers(&mut self) {
        self.visible = false;
        self.stop_anim_timer();
        self.anim_sel_y = None;
        self.unregister_thumb();
        self.row_bitmaps.clear();
        self.selected_bitmap = None;
        self.hover = QsHit::None;
        self.hover_in_preview = false;
        self.dragging_splitter = false;
        self.input.set_focused(false);
        if let Some(st) = self.state.as_mut() {
            st.items.clear();
            st.selected_icon_rgba = None;
            st.selected_title.clear();
            st.selected_app_name.clear();
        }
        mark_window_hidden("quick_switch", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_QS_CARET);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn destroy(&mut self) {
        self.hide_and_clear_buffers();
        self.surface.release();
        forget_frameless_chrome(self.hwnd);
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        self.hwnd = HWND::default();
    }

    /// 响应全局 `theme:snapshotChanged` / `capabilities:changed` 实时热刷新材质、主题色与重绘。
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
            resizable: true,
            no_activate: self.no_activate,
            min_width_dip: 580,
            min_height_dip: 340,
        }
    }

    fn recompute_layout_and_scroll(&mut self) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let (w, h) = self.surface.logical_size();
        self.layout = compute_qs_layout(state, w, h, self.list_ratio, &mut self.scroll);
    }

    fn ensure_selected_visible(&mut self) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        if state.items.is_empty() {
            self.scroll.offset = 0.0;
            return;
        }
        let idx = state.selected_index.max(0) as f32;
        self.scroll
            .ensure_visible(idx * self.layout.row_stride, self.layout.row_h);
    }

    fn target_selected_content_y(&self) -> Option<f32> {
        let state = self.state.as_ref()?;
        if state.items.is_empty() || state.selected_index < 0 {
            return None;
        }
        let idx = (state.selected_index as usize).min(state.items.len() - 1);
        Some((idx as f32) * self.layout.row_stride)
    }

    fn stop_anim_timer(&mut self) {
        if self.anim_timer_active && !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_QS_ANIM);
            }
        }
        self.anim_timer_active = false;
    }

    fn sync_selection_animation(&mut self, snap_immediately: bool) {
        let Some(target) = self.target_selected_content_y() else {
            self.anim_sel_y = None;
            self.stop_anim_timer();
            return;
        };
        let reduced = t3k_system::RuntimeCapabilitiesHub::global()
            .snapshot()
            .reduced_motion;
        if snap_immediately || reduced || !self.visible {
            self.anim_sel_y = Some(target);
            self.stop_anim_timer();
            return;
        }
        match self.anim_sel_y {
            Some(cur) if (cur - target).abs() > 0.5 => {
                self.anim_last_ms = now_ms();
                if !self.anim_timer_active && !self.hwnd.0.is_null() {
                    unsafe {
                        let _ = SetTimer(Some(self.hwnd), TIMER_QS_ANIM, QS_ANIM_TICK_MS, None);
                    }
                    self.anim_timer_active = true;
                }
            }
            _ => {
                self.anim_sel_y = Some(target);
                self.stop_anim_timer();
            }
        }
    }

    fn tick_selection_animation(&mut self) -> bool {
        let Some(target) = self.target_selected_content_y() else {
            self.anim_sel_y = None;
            self.stop_anim_timer();
            return false;
        };
        let cur = self.anim_sel_y.unwrap_or(target);
        let now = now_ms();
        let dt = now.saturating_sub(self.anim_last_ms).clamp(1, 50) as f32;
        self.anim_last_ms = now;
        let alpha = 1.0 - (-dt / QS_ANIM_TAU_MS).exp();
        let next = cur + (target - cur) * alpha;
        if (next - target).abs() <= 0.5 {
            self.anim_sel_y = Some(target);
            self.stop_anim_timer();
        } else {
            self.anim_sel_y = Some(next);
        }
        true
    }

    pub fn update_thumbnail(&mut self) {
        let Some(state) = self.state.as_ref() else {
            self.unregister_thumb();
            return;
        };
        let target_raw = state.preview_target_hwnd;
        if !self.visible
            || !state.show_live_preview
            || state.preview_target_minimized
            || target_raw == 0
            || !unsafe { IsWindow(Some(HWND(target_raw as *mut c_void))).as_bool() }
        {
            self.unregister_thumb();
            return;
        }

        if self.thumb_handle == 0 {
            match unsafe { DwmRegisterThumbnail(self.hwnd, HWND(target_raw as *mut c_void)) } {
                Ok(h) if h != 0 => {
                    self.thumb_handle = h;
                    self.thumb_target = target_raw;
                }
                _ => {
                    self.preview_has_live_thumb = false;
                    return;
                }
            }
        }

        let scale = self.surface.dpi_scale();
        let pp = self.layout.preview_pane;
        let pad_x = 26.0 * scale;
        let pad_top = 24.0 * scale;
        let pad_bottom = 52.0 * scale;
        let slot_left = pp.x * scale + pad_x;
        let slot_top = pp.y * scale + pad_top;
        let slot_w = (pp.w * scale - pad_x * 2.0).max(40.0);
        let slot_h = (pp.h * scale - pad_top - pad_bottom).max(40.0);

        let dest_rect = if state.preview_in_desktop_position {
            if let Some((nx, ny, nw, nh)) = state.preview_target_norm_rect {
                let safe_nx = clamp_finite_f32(nx, 0.0, 0.92);
                let safe_ny = clamp_finite_f32(ny, 0.0, 0.92);
                let safe_nw = clamp_finite_f32(nw, 0.08, (1.0 - safe_nx).max(0.08));
                let safe_nh = clamp_finite_f32(nh, 0.08, (1.0 - safe_ny).max(0.08));
                let l = (slot_left + safe_nx * slot_w).round() as i32;
                let t = (slot_top + safe_ny * slot_h).round() as i32;
                let r = (l as f32 + safe_nw * slot_w).round() as i32;
                let b = (t as f32 + safe_nh * slot_h).round() as i32;
                RECT {
                    left: l,
                    top: t,
                    right: r.max(l + 32),
                    bottom: b.max(t + 24),
                }
            } else {
                fit_thumbnail_centered(self.thumb_handle, slot_left, slot_top, slot_w, slot_h)
            }
        } else {
            fit_thumbnail_centered(self.thumb_handle, slot_left, slot_top, slot_w, slot_h)
        };

        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: dest_rect,
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        self.preview_has_live_thumb =
            unsafe { DwmUpdateThumbnailProperties(self.thumb_handle, &props).is_ok() };
    }

    fn row_close_rect(&self, row_rect: RectF, s: f32, is_rtl: bool) -> RectF {
        let sz = 26.0 * s;
        let r_ltr = RectF::new(
            row_rect.right() - 8.0 - sz,
            row_rect.y + (row_rect.h - sz) * 0.5,
            sz,
            sz,
        );
        rtl_rect(row_rect, r_ltr, is_rtl)
    }

    fn hit_test(&self, x: f32, y: f32) -> QsHit {
        let Some(state) = self.state.as_ref() else {
            return QsHit::None;
        };
        let s = ThemeFonts::from_ui_scale(state.theme.ui_scale).ui_scale;
        let is_rtl = state.theme.lang.is_rtl();

        if self.layout.splitter_hit.contains(x, y) {
            return QsHit::Splitter;
        }
        if !state.filter_text.is_empty() && self.layout.clear_btn.contains(x, y) {
            return QsHit::ClearSearchBtn;
        }
        if self.layout.search_box.contains(x, y) {
            return QsHit::SearchBox;
        }
        if let Some(thumb) = self.scroll.v_thumb_rect(self.layout.list_viewport, is_rtl)
            && thumb.inset(-3.0, -2.0).contains(x, y) {
                return QsHit::Scrollbar;
            }
        if self.layout.list_viewport.contains(x, y) {
            let rel_y = y - self.layout.list_viewport.y + self.scroll.offset;
            if rel_y >= 0.0 && self.layout.row_stride > 1.0 {
                let idx = (rel_y / self.layout.row_stride).floor() as usize;
                let in_row_y = rel_y - (idx as f32) * self.layout.row_stride;
                if idx < state.items.len() && in_row_y <= self.layout.row_h {
                    let row_rect = RectF::new(
                        self.layout.list_viewport.x,
                        self.layout.list_viewport.y + (idx as f32) * self.layout.row_stride
                            - self.scroll.offset,
                        self.layout.list_viewport.w,
                        self.layout.row_h,
                    );
                    if !state.items[idx].is_tray
                        && self.row_close_rect(row_rect, s, is_rtl).contains(x, y)
                    {
                        return QsHit::RowClose(idx);
                    }
                    return QsHit::Row(idx);
                }
            }
            return QsHit::DragBackground;
        }
        if !state.items.is_empty() && self.hover_in_preview {
            for (i, btn) in self.layout.dock_btns.iter().enumerate() {
                if btn.contains(x, y) {
                    return QsHit::DockBtn(i);
                }
            }
        }
        if self.layout.preview_pane.contains(x, y) {
            return QsHit::PreviewPane;
        }
        QsHit::DragBackground
    }

    fn report_bounds(&self) {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut rc).is_ok() } {
            let r = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
            if r.width() >= 320 && r.height() >= 240 {
                push_ui_event(SlintUiEvent::QsBoundsChanged {
                    rect: r,
                    list_width_ratio: self.list_ratio,
                });
            }
        }
    }

    fn sync_bitmaps_for_epoch(&mut self, rt: &ID2D1RenderTarget, epoch: u64) {
        if self.bitmap_epoch != epoch {
            self.bitmap_epoch = epoch;
            self.row_bitmaps.clear();
            self.selected_bitmap = None;
        }
        let Some(state) = self.state.as_ref() else {
            return;
        };
        if self.row_bitmaps.len() != state.items.len() {
            self.row_bitmaps = state
                .items
                .iter()
                .map(|item| {
                    item.icon_rgba
                        .as_ref()
                        .and_then(|(w, h, bytes)| create_bitmap_from_rgba8(rt, *w, *h, bytes))
                })
                .collect();
        }
        if self.selected_bitmap.is_none() {
            self.selected_bitmap = state
                .selected_icon_rgba
                .as_ref()
                .and_then(|(w, h, bytes)| create_bitmap_from_rgba8(rt, *w, *h, bytes));
        }
    }

    fn paint(&mut self, gfx: &SharedGraphics, icons: &IconCache) {
        self.recompute_layout_and_scroll();
        let Some(state) = self.state.clone() else {
            return;
        };
        let pal = ThemePalette::for_runtime(state.theme.dark, &state.theme.accent_hex);
        let fonts = ThemeFonts::from_ui_scale(state.theme.ui_scale);
        self.surface.set_translucent(pal.translucent_backdrop);
        let (w, h) = self.surface.logical_size();
        let eff_scale = self.surface.dpi_scale() * fonts.ui_scale;

        if let Ok((rt_pre, _)) = self.surface.ensure_target(gfx) {
            let epoch = self.surface.bitmap_epoch();
            self.sync_bitmaps_for_epoch(&rt_pre, epoch);
        }

        let row_bitmaps = self.row_bitmaps.clone();
        let selected_bitmap = self.selected_bitmap.clone();
        let layout = self.layout.clone();
        let ctx = QsPaintContext {
            state: &state,
            layout: &layout,
            pal: &pal,
            fonts: &fonts,
            w,
            h,
            hover: self.hover,
            hover_in_preview: self.hover_in_preview,
            dragging_splitter: self.dragging_splitter,
            has_live_thumb: self.preview_has_live_thumb,
            scroll: self.scroll,
            anim_sel_y: self.anim_sel_y,
            row_bitmaps: &row_bitmaps,
            selected_bitmap: &selected_bitmap,
        };
        let mut input = std::mem::take(&mut self.input);
        let _ = self.surface.render(gfx, eff_scale, |rt, brush, _epoch| {
            paint_quick_switch_frame(gfx, icons, rt, brush, &ctx, &mut input);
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
            x if x == VK_UP.0 => {
                push_ui_event(SlintUiEvent::QsKeyCommand { key: "up".into(), shift });
                return true;
            }
            x if x == VK_DOWN.0 => {
                push_ui_event(SlintUiEvent::QsKeyCommand { key: "down".into(), shift });
                return true;
            }
            x if x == VK_TAB.0 => {
                push_ui_event(SlintUiEvent::QsKeyCommand { key: "tab".into(), shift });
                return true;
            }
            x if x == VK_RETURN.0 => {
                push_ui_event(SlintUiEvent::QsKeyCommand { key: "enter".into(), shift });
                return true;
            }
            x if x == VK_SPACE.0 && (filter_empty || alt) => {
                self.suppress_next_char = Some(b' ' as u16);
                push_ui_event(SlintUiEvent::QsKeyCommand { key: "space".into(), shift });
                return true;
            }
            x if x == VK_ESCAPE.0 => {
                push_ui_event(SlintUiEvent::QsKeyCommand { key: "escape".into(), shift });
                return true;
            }
            x if x == VK_F4.0 => {
                push_ui_event(SlintUiEvent::QsAction("close".into()));
                return true;
            }
            x if x == VK_F5.0 => {
                push_ui_event(SlintUiEvent::QsAction("minimize".into()));
                return true;
            }
            x if x == VK_F6.0 => {
                push_ui_event(SlintUiEvent::QsAction("maximize".into()));
                return true;
            }
            x if x == VK_F7.0 => {
                push_ui_event(SlintUiEvent::QsAction("restore".into()));
                return true;
            }
            x if x == VK_F8.0 => {
                push_ui_event(SlintUiEvent::QsAction("kill".into()));
                return true;
            }
            x if x == VK_F9.0 => {
                push_ui_event(SlintUiEvent::QsAction("new".into()));
                return true;
            }
            x if x == VK_DELETE.0 && filter_empty => {
                push_ui_event(SlintUiEvent::QsAction("close".into()));
                return true;
            }
            _ => {}
        }

        if ctrl && !alt {
            match vk {
                0x50 => {
                    push_ui_event(SlintUiEvent::QsAction("pin".into()));
                    return true;
                }
                0x5A => {
                    push_ui_event(SlintUiEvent::QsAction("zone".into()));
                    return true;
                }
                0x54 => {
                    push_ui_event(SlintUiEvent::QsAction("tray".into()));
                    return true;
                }
                0x44 => {
                    push_ui_event(SlintUiEvent::QsAction("toggle_desktop_preview".into()));
                    return true;
                }
                0x57 => {
                    push_ui_event(SlintUiEvent::QsAction("close".into()));
                    return true;
                }
                _ => {}
            }
        }

        let digit = if (0x31..=0x39).contains(&vk) {
            Some((vk - 0x30) as u8)
        } else if (0x61..=0x69).contains(&vk) {
            Some((vk - 0x60) as u8)
        } else {
            None
        };
        if let Some(d) = digit
            && (filter_empty || alt || ctrl)
        {
            self.suppress_next_char = Some((b'0' + d) as u16);
            push_ui_event(SlintUiEvent::QsKeyCommand {
                key: format!("digit_{d}"),
                shift,
            });
            return true;
        }

        let (handled, changed) = self.input.handle_wm_keydown(vk);
        if changed {
            push_ui_event(SlintUiEvent::QsFilterChanged(self.input.text.clone()));
        }
        handled
    }
}

thread_local! {
    pub(crate) static QS_SLOT: RefCell<Option<QuickSwitchNativeWindow>> = const { RefCell::new(None) };
}

unsafe extern "system" fn qs_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let spec = QS_SLOT.with(|c| {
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
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.surface.resize(w as u32, h as u32, dpi);
                                win.recompute_layout_and_scroll();
                                win.ensure_selected_visible();
                                win.update_thumbnail();
                            }
                    });
                    apply_frameless_chrome(hwnd, spec.dark, w, h, false, spec.radius_dip);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_EXITSIZEMOVE => {
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.recompute_layout_and_scroll();
                                win.update_thumbnail();
                                win.report_bounds();
                            }
                    });
                    LRESULT(0)
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    crate::ui_native::with_shared_gfx(|gfx, icons| {
                        QS_SLOT.with(|c| {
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
                        let visible = QS_SLOT.with(|c| {
                            c.try_borrow()
                                .ok()
                                .and_then(|o| o.as_ref().map(|w| w.visible))
                                .unwrap_or(false)
                        });
                        if visible {
                            push_ui_event(SlintUiEvent::QsDismissed);
                        }
                    }
                    LRESULT(0)
                }
                WM_SETFOCUS => {
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.input.set_focused(true);
                            }
                    });
                    let _ = SetTimer(Some(hwnd), TIMER_QS_CARET, CARET_BLINK_MS, None);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_KILLFOCUS => {
                    let _ = KillTimer(Some(hwnd), TIMER_QS_CARET);
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.input.set_focused(false);
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_TIMER => {
                    if wparam.0 == TIMER_QS_CARET {
                        let changed = QS_SLOT.with(|c| {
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
                    if wparam.0 == TIMER_QS_ANIM {
                        let changed = QS_SLOT.with(|c| {
                            c.try_borrow_mut()
                                .ok()
                                .and_then(|mut o| {
                                    o.as_mut().map(|w| w.tick_selection_animation())
                                })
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
                    let changed = QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let step = -(delta / 120.0) * win.layout.row_stride * 1.5;
                                return win.scroll.scroll_by(step);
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
                    let mut trigger_window_drag = false;
                    let mut select_row: Option<i32> = None;

                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        QS_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    if !win.mouse_tracked {
                                        win.mouse_tracked = true;
                                        need_track = true;
                                    }
                                    let scale = win.surface.dpi_scale();
                                    let x = px / scale;
                                    let y = py / scale;

                                    if let Some((dx0, dy0)) = win.drag_press_pos
                                        && !win.drag_fired
                                        && ((x - dx0).abs() > DRAG_THRESHOLD_DIP
                                            || (y - dy0).abs() > DRAG_THRESHOLD_DIP)
                                    {
                                        win.drag_fired = true;
                                        win.drag_press_pos = None;
                                        trigger_window_drag = true;
                                        return;
                                    }

                                    if win.dragging_splitter {
                                        let (lw, _) = win.surface.logical_size();
                                        let is_rtl = win
                                            .state
                                            .as_ref()
                                            .map(|s| s.theme.lang.is_rtl())
                                            .unwrap_or(false);
                                        if lw > 400.0 {
                                            let ratio_raw =
                                                if is_rtl { (lw - x) / lw } else { x / lw };
                                            win.list_ratio =
                                                clamp_finite_f32(ratio_raw, 0.20, 0.52);
                                            win.recompute_layout_and_scroll();
                                            win.update_thumbnail();
                                            repaint = true;
                                        }
                                        return;
                                    }
                                    if win.scroll.dragging_thumb {
                                        win.scroll.update_drag_v(y, win.layout.list_viewport.h);
                                        repaint = true;
                                        return;
                                    }
                                    if win.input.dragging_select {
                                        if let Some(st) = win.state.as_ref() {
                                            let s = ThemeFonts::from_ui_scale(st.theme.ui_scale)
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

                                    let in_prev = win.layout.preview_pane.contains(x, y);
                                    if in_prev != win.hover_in_preview {
                                        win.hover_in_preview = in_prev;
                                        repaint = true;
                                    }
                                    let hit = win.hit_test(x, y);
                                    if hit != win.hover {
                                        win.hover = hit;
                                        repaint = true;
                                    }
                                    if let QsHit::Row(idx) = hit {
                                        let cur_sel = win
                                            .state
                                            .as_ref()
                                            .map(|s| s.selected_index)
                                            .unwrap_or(-1);
                                        if idx as i32 != cur_sel {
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
                    if trigger_window_drag {
                        begin_native_window_move(hwnd);
                        return LRESULT(0);
                    }
                    if let Some(idx) = select_row {
                        push_ui_event(SlintUiEvent::QsSelectRow(idx));
                    }
                    if repaint {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_MOUSELEAVE => {
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.mouse_tracked = false;
                                win.hover = QsHit::None;
                                win.hover_in_preview = false;
                                win.drag_press_pos = None;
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
                    let kind = QS_SLOT.with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|o| {
                                o.as_ref().map(|w| {
                                    if w.dragging_splitter {
                                        NativeCursorKind::ColResize
                                    } else {
                                        match w.hover {
                                            QsHit::Splitter => NativeCursorKind::ColResize,
                                            QsHit::SearchBox => NativeCursorKind::IBeam,
                                            QsHit::DockBtn(0)
                                                if !w
                                                    .state
                                                    .as_ref()
                                                    .map(|s| s.allow_pin_action)
                                                    .unwrap_or(false) =>
                                            {
                                                NativeCursorKind::Arrow
                                            }
                                            QsHit::Row(_)
                                            | QsHit::RowClose(_)
                                            | QsHit::ClearSearchBtn
                                            | QsHit::DockBtn(_)
                                            | QsHit::Scrollbar => NativeCursorKind::Hand,
                                            QsHit::PreviewPane | QsHit::DragBackground => {
                                                NativeCursorKind::Grab
                                            }
                                            QsHit::None => NativeCursorKind::Arrow,
                                        }
                                    }
                                })
                            })
                            .unwrap_or(NativeCursorKind::Arrow)
                    });
                    apply_native_cursor(hwnd, kind);
                    LRESULT(1)
                }
                WM_LBUTTONDOWN => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    let mut need_capture = false;
                    let mut upgrade_focus = false;

                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        QS_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    let scale = win.surface.dpi_scale();
                                    let x = px / scale;
                                    let y = py / scale;
                                    let hit = win.hit_test(x, y);
                                    match hit {
                                        QsHit::Splitter => {
                                            win.dragging_splitter = true;
                                            need_capture = true;
                                            upgrade_focus = true;
                                        }
                                        QsHit::Scrollbar => {
                                            win.scroll.dragging_thumb = true;
                                            win.scroll.drag_start_mouse = y;
                                            win.scroll.drag_start_offset = win.scroll.offset;
                                            need_capture = true;
                                        }
                                        QsHit::SearchBox => {
                                            upgrade_focus = true;
                                            if let Some(st) = win.state.as_ref() {
                                                let s = ThemeFonts::from_ui_scale(st.theme.ui_scale)
                                                    .ui_scale;
                                                win.input.handle_mouse_down(
                                                    gfx,
                                                    win.layout.search_text,
                                                    x,
                                                    st.theme.lang,
                                                    (13.5 * s).max(12.0),
                                                    shift,
                                                );
                                            }
                                            need_capture = true;
                                            push_ui_event(SlintUiEvent::QsSearchEngaged);
                                        }
                                        QsHit::ClearSearchBtn => {
                                            push_ui_event(SlintUiEvent::QsClearFilter);
                                        }
                                        QsHit::Row(idx) => {
                                            push_ui_event(SlintUiEvent::QsActivateRow(idx as i32));
                                        }
                                        QsHit::RowClose(idx) => {
                                            push_ui_event(SlintUiEvent::QsCloseRow(idx as i32));
                                        }
                                        QsHit::DockBtn(i) => {
                                            let allow_click = i != 0
                                                || win
                                                    .state
                                                    .as_ref()
                                                    .map(|s| s.allow_pin_action)
                                                    .unwrap_or(false);
                                            if allow_click
                                                && let Some(&act) = DOCK_ACTIONS.get(i)
                                            {
                                                push_ui_event(SlintUiEvent::QsAction(
                                                    act.to_string(),
                                                ));
                                            }
                                        }
                                        QsHit::PreviewPane | QsHit::DragBackground => {
                                            upgrade_focus = true;
                                            win.drag_press_pos = Some((x, y));
                                            win.drag_fired = false;
                                        }
                                        QsHit::None => {}
                                    }
                                }
                        });
                    });

                    if upgrade_focus {
                        QS_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.no_activate = false;
                                }
                        });
                        QS_NO_ACTIVATE_MODE.store(false, Ordering::Release);
                        set_hwnd_no_activate(hwnd, false);
                    }
                    if need_capture {
                        let _ = SetCapture(hwnd);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_LBUTTONDBLCLK => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.drag_press_pos = None;
                                win.drag_fired = true;
                                let scale = win.surface.dpi_scale();
                                let hit = win.hit_test(px / scale, py / scale);
                                if hit == QsHit::PreviewPane {
                                    if let Some(st) = win.state.as_ref() {
                                        push_ui_event(SlintUiEvent::QsActivateRow(
                                            st.selected_index,
                                        ));
                                    }
                                } else if hit == QsHit::SearchBox {
                                    win.input.select_all();
                                }
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    let mut report = false;
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                if win.dragging_splitter {
                                    win.dragging_splitter = false;
                                    report = true;
                                }
                                win.drag_press_pos = None;
                                win.drag_fired = false;
                                win.scroll.dragging_thumb = false;
                                win.input.handle_mouse_up();
                            }
                    });
                    let _ = ReleaseCapture();
                    if report {
                        QS_SLOT.with(|c| {
                            if let Ok(opt) = c.try_borrow()
                                && let Some(win) = opt.as_ref() {
                                    win.report_bounds();
                                }
                        });
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_KEYDOWN => {
                    let vk = wparam.0 as u16;
                    let handled = QS_SLOT.with(|c| {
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
                    let changed = QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                if win.suppress_next_char.take() == Some(ch) {
                                    return false;
                                }
                                if ch == b' ' as u16 && win.input.text.is_empty() {
                                    return false;
                                }
                                if win.input.handle_wm_char(ch) {
                                    push_ui_event(SlintUiEvent::QsFilterChanged(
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
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let s = win.surface.dpi_scale();
                                win.input.handle_ime_start_composition(hwnd, s);
                            }
                    });
                    LRESULT(0)
                }
                WM_IME_COMPOSITION => {
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let s = win.surface.dpi_scale();
                                if win.input.handle_ime_composition(hwnd, wparam, lparam, s) {
                                    push_ui_event(SlintUiEvent::QsFilterChanged(
                                        win.input.text.clone(),
                                    ));
                                }
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_IME_ENDCOMPOSITION => {
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.input.handle_ime_end_composition();
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_CLOSE => {
                    QS_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.hide_and_clear_buffers();
                            }
                    });
                    push_ui_event(SlintUiEvent::QsDismissed);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }));
        res.unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
    }
}

#[cfg(test)]
mod tests {
    use super::merge_quick_switch_state;
    use t3k_window_manager::core::geometry::RectI;
    use t3k_window_manager::core::i18n::WindowKitLanguage;
    use t3k_window_manager::pal::{QuickSwitchRowData, QuickSwitchViewState, SlintThemeSpec};

    fn sample_state(item_count: usize, selected_index: i32) -> QuickSwitchViewState {
        let items = (0..item_count)
            .map(|i| QuickSwitchRowData {
                index: i as i32,
                title: format!("Window {i}"),
                app_name: format!("app{i}.exe"),
                icon_rgba: None,
                number_label: format!("{}", i + 1),
                is_minimized: false,
                is_pinned: false,
                is_tray: false,
                state_badge: String::new(),
            })
            .collect();
        QuickSwitchViewState {
            session_gen: 1,
            theme: SlintThemeSpec {
                dark: true,
                accent_hex: "#3b82f6".to_string(),
                lang: WindowKitLanguage::ZhCN,
                ui_scale: 1.0,
            },
            window_rect: RectI::new(0, 0, 860, 520),
            items,
            items_changed: item_count > 0,
            selected_index,
            selected_title: format!("Window {selected_index}"),
            selected_app_name: format!("app{selected_index}.exe"),
            selected_icon_rgba: None,
            selected_is_pinned: false,
            allow_pin_action: true,
            filter_text: String::new(),
            search_visible: true,
            search_locked: false,
            show_numbers: true,
            show_app_names: true,
            compact_list: false,
            same_app_mode: false,
            scope_title: String::new(),
            list_width_ratio: 0.45,
            show_live_preview: true,
            preview_in_desktop_position: false,
            preview_target_hwnd: 100 + selected_index as isize,
            preview_target_minimized: false,
            preview_target_norm_rect: None,
            reposition_window: false,
        }
    }

    #[test]
    fn merge_quick_switch_state_preserves_existing_items_when_rebuild_is_false() {
        let prev = sample_state(4, 0);
        let mut next = sample_state(0, 2);
        next.items_changed = false;
        let merged = merge_quick_switch_state(Some(prev), next, false);
        assert_eq!(merged.items.len(), 4);
        assert_eq!(merged.selected_index, 2);
        assert_eq!(merged.items[2].title, "Window 2");
    }

    #[test]
    fn merge_quick_switch_state_allows_empty_list_when_rebuild_is_true() {
        let prev = sample_state(4, 0);
        let mut next = sample_state(0, 0);
        next.items_changed = true;
        let merged = merge_quick_switch_state(Some(prev), next, true);
        assert!(merged.items.is_empty());
    }
}

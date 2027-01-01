// ─────────────────────────────────────────────────────────────────────────────
// ui_native/layout_hub_win.rs — SnapZones v2 双层共视布局管理器纯原生 Direct2D 窗口
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::{HwndRenderSurface, SharedGraphics};
use crate::render::svg_path::IconCache;
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::ui_native::chrome::{
    FramelessChromeSpec, NativeCursorKind, apply_frameless_chrome, apply_native_cursor,
    begin_native_window_move, create_frameless_popup_window, forget_frameless_chrome,
    handle_frameless_chrome_message, position_frameless_window, set_hwnd_topmost, window_dpi,
};
use crate::ui_native::layout_hub_paint::{
    HubPaintContext, compute_hub_layout, paint_layout_hub_frame,
};
use crate::ui_native::text_input::{CARET_BLINK_MS, NativeTextInput};
use crate::ui_native::theme::{ThemeFonts, ThemePalette};
use crate::ui_native::widgets::{RectF, ScrollState, slider_value_from_x_rtl};
use crate::ui_native::{LayoutHubViewState, SlintUiEvent, push_ui_event};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use t3k_window_manager::core::geometry::{RectI, clamp_i32_safe};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, HTCLIENT, IsWindow, IsZoomed, KillTimer,
    SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SetForegroundWindow, SetTimer,
    ShowWindow, WM_CHAR, WM_CLOSE, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE,
    WM_TIMER,
};

const LAYOUT_HUB_CLASS: &str = "Tools3000_WindowKit_LayoutHub";
const TIMER_HUB_CARET: usize = 201;
const TITLE_DRAG_THRESHOLD_DIP: f32 = 4.0;

#[inline]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HubSliderKind {
    ZoneCount,
    Spacing,
    HighlightDist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HubHit {
    None,
    TitleDrag,
    TitleMin,
    TitleMax,
    TitleClose,
    MonitorCard(usize),
    DesktopPill(usize),
    TemplateCard(usize),
    TemplateEdit(usize),
    CustomCard(usize),
    CustomEdit(usize),
    NewLayoutFab,
    Scrollbar,
    CtxScrim,
    CtxItem(usize),
    ModalScrim,
    ModalBody,
    ModalDup,
    ModalDel,
    ModalNameInput,
    ModalHotkeyCombo,
    ModalHotkeyOption(usize),
    ModalOpenZonesFab,
    ModalSlider(HubSliderKind),
    ModalSpacingSwitch,
    ModalDefaultHoriz,
    ModalDefaultVert,
    ModalCreateGrid,
    ModalCreateCanvas,
    ModalSaveBtn,
    ModalCancelBtn,
}

#[derive(Default, Clone)]
pub(crate) struct HubLayout {
    pub title_bar: RectF,
    pub btn_min: RectF,
    pub btn_max: RectF,
    pub btn_close: RectF,
    pub header_band: RectF,
    pub monitor_rects: Vec<RectF>,
    pub desktop_rects: Vec<RectF>,
    pub body_vp: RectF,
    pub tpl_card_rects: Vec<(RectF, RectF)>,
    pub cust_card_rects: Vec<(RectF, RectF)>,
    pub new_fab: RectF,
    pub ctx_panel: RectF,
    pub ctx_items: [RectF; 4],
    pub modal_card: RectF,
    pub modal_dup: RectF,
    pub modal_del: RectF,
    pub modal_name_box: RectF,
    pub modal_name_text: RectF,
    pub modal_combo_box: RectF,
    pub modal_combo_popup: RectF,
    pub modal_combo_opts: Vec<RectF>,
    pub modal_zones_fab: RectF,
    pub modal_slider_zones: RectF,
    pub modal_slider_spacing: RectF,
    pub modal_switch_spacing: RectF,
    pub modal_slider_dist: RectF,
    pub modal_star_horiz: RectF,
    pub modal_star_vert: RectF,
    pub modal_grid_card: RectF,
    pub modal_canvas_card: RectF,
    pub modal_save_btn: RectF,
    pub modal_cancel_btn: RectF,
}

pub struct LayoutHubNativeWindow {
    hwnd: HWND,
    surface: HwndRenderSurface,
    visible: bool,
    state: Option<LayoutHubViewState>,
    scroll: ScrollState,
    hover: HubHit,
    pressed: HubHit,
    dragging_slider: Option<HubSliderKind>,
    title_press_pos: Option<(f32, f32)>,
    title_drag_fired: bool,
    mouse_tracked: bool,
    ctx_open: bool,
    ctx_layout_id: String,
    ctx_card_index: usize,
    combo_open: bool,
    name_input: NativeTextInput,
    draft_zone_count: i32,
    draft_show_spacing: bool,
    draft_spacing: i32,
    draft_highlight_distance: i32,
    draft_hotkey_index: i32,
    draft_default_horizontal: bool,
    draft_default_vertical: bool,
    draft_create_canvas: bool,
    layout: HubLayout,
}

impl LayoutHubNativeWindow {
    pub fn show_or_update(slot: &mut Option<Self>, state: LayoutHubViewState) -> Result<(), String> {
        let r = state.window_rect;
        let w = r.width().max(760);
        let h = r.height().max(480);
        let rect = RectI::from_xywh(r.left, r.top, w, h);

        if slot.is_none() {
            let hwnd = create_frameless_popup_window(
                LAYOUT_HUB_CLASS,
                "Tools3000_WindowKit_LayoutHub",
                rect,
                true,
                false,
                true,
                false,
                Some(hub_wnd_proc),
            )?;
            let dpi = window_dpi(hwnd);
            *slot = Some(Self {
                hwnd,
                surface: HwndRenderSurface::new(hwnd, w as u32, h as u32, dpi),
                visible: false,
                state: None,
                scroll: ScrollState::default(),
                hover: HubHit::None,
                pressed: HubHit::None,
                dragging_slider: None,
                title_press_pos: None,
                title_drag_fired: false,
                mouse_tracked: false,
                ctx_open: false,
                ctx_layout_id: String::new(),
                ctx_card_index: 0,
                combo_open: false,
                name_input: NativeTextInput::new(64),
                draft_zone_count: 3,
                draft_show_spacing: true,
                draft_spacing: 16,
                draft_highlight_distance: 20,
                draft_hotkey_index: 0,
                draft_default_horizontal: false,
                draft_default_vertical: false,
                draft_create_canvas: false,
                layout: HubLayout::default(),
            });
        }

        let Some(win) = slot.as_mut() else {
            return Ok(());
        };
        let prev_modal = win.state.as_ref().map(|s| s.modal_mode).unwrap_or(0);
        let prev_draft_id = win
            .state
            .as_ref()
            .map(|s| s.draft_layout_id.clone())
            .unwrap_or_default();

        let modal_switched =
            state.modal_mode != prev_modal || state.draft_layout_id != prev_draft_id;
        if modal_switched {
            win.combo_open = false;
            win.ctx_open = false;
            win.draft_zone_count = clamp_i32_safe(state.draft_zone_count, 1, 12);
            win.draft_show_spacing = state.draft_show_spacing;
            win.draft_spacing = clamp_i32_safe(state.draft_spacing, 0, 64);
            win.draft_highlight_distance = clamp_i32_safe(state.draft_highlight_distance, 0, 80);
            win.draft_hotkey_index = clamp_i32_safe(state.draft_hotkey_index, 0, 10);
            win.draft_default_horizontal = state.draft_default_horizontal;
            win.draft_default_vertical = state.draft_default_vertical;
            win.draft_create_canvas = state.draft_create_canvas;
            win.name_input.set_text_external(&state.draft_name);
            if matches!(state.modal_mode, 2 | 3) {
                win.name_input.set_focused(true);
                unsafe {
                    let _ = SetTimer(Some(win.hwnd), TIMER_HUB_CARET, CARET_BLINK_MS, None);
                }
            } else {
                win.name_input.set_focused(false);
                unsafe {
                    let _ = KillTimer(Some(win.hwnd), TIMER_HUB_CARET);
                }
            }
        }

        let dark = state.theme.dark;
        let reposition = state.reposition_window;
        win.state = Some(state);
        let hwnd = win.hwnd;

        if reposition {
            win.visible = true;
            let dpi = window_dpi(hwnd);
            win.surface.resize(w as u32, h as u32, dpi);
            let is_max = unsafe { IsZoomed(hwnd).as_bool() };
            if !is_max {
                position_frameless_window(hwnd, rect, true, false);
            }
            apply_frameless_chrome(hwnd, dark, w, h, is_max, 8);
            mark_window_visible("layout_hub", hwnd, w, h, 8, now_ms());
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
            }
        } else {
            let is_max = unsafe { IsZoomed(hwnd).as_bool() };
            let mut rc = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut rc).is_ok() } {
                apply_frameless_chrome(
                    hwnd,
                    dark,
                    (rc.right - rc.left).max(1),
                    (rc.bottom - rc.top).max(1),
                    is_max,
                    8,
                );
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.ctx_open = false;
        self.combo_open = false;
        self.dragging_slider = None;
        self.title_press_pos = None;
        self.title_drag_fired = false;
        self.hover = HubHit::None;
        self.pressed = HubHit::None;
        self.name_input.set_focused(false);
        if let Some(st) = self.state.as_mut() {
            st.modal_mode = 0;
            st.template_layouts.clear();
            st.custom_layouts.clear();
            st.monitors.clear();
            st.desktops.clear();
            st.draft_thumbs.clear();
        }
        mark_window_hidden("layout_hub", self.hwnd, now_ms());
        if !self.hwnd.0.is_null() && unsafe { IsWindow(Some(self.hwnd)).as_bool() } {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_HUB_CARET);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn raise_above_preview(&self) {
        if self.visible {
            set_hwnd_topmost(self.hwnd, true);
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn destroy(&mut self) {
        self.hide();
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
            no_activate: false,
            min_width_dip: 760,
            min_height_dip: 480,
        }
    }

    fn compute_layout(&mut self, gfx: &SharedGraphics) -> HubLayout {
        let Some(state) = self.state.as_ref() else {
            return HubLayout::default();
        };
        let (w, h) = self.surface.logical_size();
        compute_hub_layout(
            gfx,
            state,
            w,
            h,
            self.ctx_open,
            self.ctx_card_index,
            self.combo_open,
            &mut self.scroll,
        )
    }

    fn hit_test(&self, x: f32, y: f32) -> HubHit {
        let Some(state) = self.state.as_ref() else {
            return HubHit::None;
        };
        let lo = &self.layout;
        let is_rtl = state.theme.lang.is_rtl();

        if state.modal_mode != 0 {
            if self.combo_open && state.modal_mode == 2 {
                for (i, r) in lo.modal_combo_opts.iter().enumerate() {
                    if r.contains(x, y) {
                        return HubHit::ModalHotkeyOption(i);
                    }
                }
            }
            if !lo.modal_card.contains(x, y) {
                return HubHit::ModalScrim;
            }
            if lo.modal_save_btn.contains(x, y) {
                return HubHit::ModalSaveBtn;
            }
            if lo.modal_cancel_btn.contains(x, y) {
                return HubHit::ModalCancelBtn;
            }
            if matches!(state.modal_mode, 1 | 2) && lo.modal_dup.contains(x, y) {
                return HubHit::ModalDup;
            }
            if state.modal_mode == 2 && lo.modal_del.contains(x, y) {
                return HubHit::ModalDel;
            }
            match state.modal_mode {
                1 => {
                    if lo.modal_slider_zones.contains(x, y) {
                        return HubHit::ModalSlider(HubSliderKind::ZoneCount);
                    }
                    if lo.modal_switch_spacing.contains(x, y) {
                        return HubHit::ModalSpacingSwitch;
                    }
                    if self.draft_show_spacing && lo.modal_slider_spacing.contains(x, y) {
                        return HubHit::ModalSlider(HubSliderKind::Spacing);
                    }
                    if lo.modal_slider_dist.contains(x, y) {
                        return HubHit::ModalSlider(HubSliderKind::HighlightDist);
                    }
                    if lo.modal_star_horiz.contains(x, y) {
                        return HubHit::ModalDefaultHoriz;
                    }
                    if lo.modal_star_vert.contains(x, y) {
                        return HubHit::ModalDefaultVert;
                    }
                }
                2 => {
                    if lo.modal_name_box.contains(x, y) {
                        return HubHit::ModalNameInput;
                    }
                    if lo.modal_combo_box.contains(x, y) {
                        return HubHit::ModalHotkeyCombo;
                    }
                    if lo.modal_zones_fab.contains(x, y) {
                        return HubHit::ModalOpenZonesFab;
                    }
                    if lo.modal_slider_dist.contains(x, y) {
                        return HubHit::ModalSlider(HubSliderKind::HighlightDist);
                    }
                    if lo.modal_star_horiz.contains(x, y) {
                        return HubHit::ModalDefaultHoriz;
                    }
                    if lo.modal_star_vert.contains(x, y) {
                        return HubHit::ModalDefaultVert;
                    }
                }
                3 => {
                    if lo.modal_name_box.contains(x, y) {
                        return HubHit::ModalNameInput;
                    }
                    if lo.modal_grid_card.contains(x, y) {
                        return HubHit::ModalCreateGrid;
                    }
                    if lo.modal_canvas_card.contains(x, y) {
                        return HubHit::ModalCreateCanvas;
                    }
                }
                _ => {}
            }
            return HubHit::ModalBody;
        }

        if self.ctx_open {
            for (i, r) in lo.ctx_items.iter().enumerate() {
                if r.contains(x, y) {
                    return HubHit::CtxItem(i);
                }
            }
            return HubHit::CtxScrim;
        }

        if lo.title_bar.contains(x, y) {
            if lo.btn_close.contains(x, y) {
                return HubHit::TitleClose;
            }
            if lo.btn_max.contains(x, y) {
                return HubHit::TitleMax;
            }
            if lo.btn_min.contains(x, y) {
                return HubHit::TitleMin;
            }
            return HubHit::TitleDrag;
        }

        for (i, r) in lo.monitor_rects.iter().enumerate() {
            if r.contains(x, y) {
                return HubHit::MonitorCard(i);
            }
        }
        for (i, r) in lo.desktop_rects.iter().enumerate() {
            if r.contains(x, y) {
                return HubHit::DesktopPill(i);
            }
        }

        if lo.new_fab.contains(x, y) {
            return HubHit::NewLayoutFab;
        }

        if let Some(thumb) = self.scroll.v_thumb_rect(lo.body_vp, is_rtl)
            && thumb.inset(-3.0, -2.0).contains(x, y) {
                return HubHit::Scrollbar;
            }
        if lo.body_vp.contains(x, y) {
            for (i, (card_r, edit_r)) in lo.tpl_card_rects.iter().enumerate() {
                if let Some(card) = state.template_layouts.get(i) {
                    if !card.is_no_layout && edit_r.contains(x, y) {
                        return HubHit::TemplateEdit(i);
                    }
                    if card_r.contains(x, y) {
                        return HubHit::TemplateCard(i);
                    }
                }
            }
            for (i, (card_r, edit_r)) in lo.cust_card_rects.iter().enumerate() {
                if edit_r.contains(x, y) {
                    return HubHit::CustomEdit(i);
                }
                if card_r.contains(x, y) {
                    return HubHit::CustomCard(i);
                }
            }
        }

        HubHit::None
    }

    fn update_slider_from_x(&mut self, kind: HubSliderKind, mouse_x: f32) -> bool {
        let is_rtl = self
            .state
            .as_ref()
            .map(|s| s.theme.lang.is_rtl())
            .unwrap_or(false);
        let mut changed = false;
        match kind {
            HubSliderKind::ZoneCount => {
                let next =
                    slider_value_from_x_rtl(self.layout.modal_slider_zones, mouse_x, 1, 12, 1, is_rtl);
                if next != self.draft_zone_count {
                    self.draft_zone_count = next;
                    changed = true;
                }
            }
            HubSliderKind::Spacing => {
                let next = slider_value_from_x_rtl(
                    self.layout.modal_slider_spacing,
                    mouse_x,
                    0,
                    64,
                    2,
                    is_rtl,
                );
                if next != self.draft_spacing {
                    self.draft_spacing = next;
                    changed = true;
                }
            }
            HubSliderKind::HighlightDist => {
                let next = slider_value_from_x_rtl(
                    self.layout.modal_slider_dist,
                    mouse_x,
                    0,
                    80,
                    2,
                    is_rtl,
                );
                if next != self.draft_highlight_distance {
                    self.draft_highlight_distance = next;
                    changed = true;
                }
            }
        }
        if changed && self.state.as_ref().map(|s| s.modal_mode) == Some(1) {
            push_ui_event(SlintUiEvent::HubDraftPreviewChanged {
                zone_count: self.draft_zone_count,
                show_spacing: self.draft_show_spacing,
                spacing: self.draft_spacing,
                highlight_distance: self.draft_highlight_distance,
            });
        }
        changed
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
        let is_max = unsafe { IsZoomed(self.hwnd).as_bool() };
        let ctx = HubPaintContext {
            state: &state,
            lo: &lo,
            pal: &pal,
            fonts: &fonts,
            w,
            h,
            is_max,
            hover: self.hover,
            pressed: self.pressed,
            dragging_slider: self.dragging_slider,
            ctx_open: self.ctx_open,
            combo_open: self.combo_open,
            scroll: self.scroll,
            draft_zc: self.draft_zone_count,
            draft_ss: self.draft_show_spacing,
            draft_sp: self.draft_spacing,
            draft_hd: self.draft_highlight_distance,
            draft_hk: self.draft_hotkey_index,
            draft_dh: self.draft_default_horizontal,
            draft_dv: self.draft_default_vertical,
            draft_cc: self.draft_create_canvas,
        };
        let mut name_input = std::mem::take(&mut self.name_input);
        let _ = self.surface.render(gfx, eff_scale, |rt, brush, _epoch| {
            paint_layout_hub_frame(gfx, icons, rt, brush, &ctx, &mut name_input);
        });
        self.name_input = name_input;
    }
}

thread_local! {
    pub(crate) static HUB_SLOT: RefCell<Option<LayoutHubNativeWindow>> = const { RefCell::new(None) };
}

unsafe extern "system" fn hub_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let spec = HUB_SLOT.with(|c| {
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
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.surface.resize(w as u32, h as u32, dpi);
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
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    crate::ui_native::with_shared_gfx(|gfx, icons| {
                        HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.paint(gfx, icons);
                                }
                        });
                    });
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_TIMER => {
                    if wparam.0 == TIMER_HUB_CARET {
                        let changed = HUB_SLOT.with(|c| {
                            c.try_borrow_mut()
                                .ok()
                                .and_then(|mut o| o.as_mut().map(|w| w.name_input.tick_caret_blink()))
                                .unwrap_or(false)
                        });
                        if changed {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_SETFOCUS => {
                    let modal = HUB_SLOT.with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|o| o.as_ref().and_then(|w| w.state.as_ref()).map(|s| s.modal_mode))
                            .unwrap_or(0)
                    });
                    if matches!(modal, 2 | 3) {
                        let _ = SetTimer(Some(hwnd), TIMER_HUB_CARET, CARET_BLINK_MS, None);
                    }
                    LRESULT(0)
                }
                WM_KILLFOCUS => {
                    let _ = KillTimer(Some(hwnd), TIMER_HUB_CARET);
                    LRESULT(0)
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wparam.0 >> 16) as i16) as f32;
                    let changed = HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut()
                                && win.state.as_ref().map(|s| s.modal_mode).unwrap_or(0) == 0 {
                                    return win.scroll.scroll_by(-(delta / 120.0) * 64.0);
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
                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    if !win.mouse_tracked {
                                        win.mouse_tracked = true;
                                        need_track = true;
                                    }
                                    let scale = win.surface.dpi_scale();
                                    let x = px / scale;
                                    let y = py / scale;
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
                                    if let Some(sk) = win.dragging_slider {
                                        if win.update_slider_from_x(sk, x) {
                                            repaint = true;
                                        }
                                        return;
                                    }
                                    if win.scroll.dragging_thumb {
                                        win.scroll.update_drag_v(y, win.layout.body_vp.h);
                                        repaint = true;
                                        return;
                                    }
                                    if win.name_input.dragging_select {
                                        if let Some(st) = win.state.as_ref()
                                            && win.name_input.handle_mouse_move(
                                                gfx,
                                                win.layout.modal_name_text,
                                                x,
                                                st.theme.lang,
                                                14.0,
                                            ) {
                                                repaint = true;
                                            }
                                        return;
                                    }
                                    let hit = win.hit_test(x, y);
                                    if hit != win.hover {
                                        win.hover = hit;
                                        repaint = true;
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
                    if repaint {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_MOUSELEAVE => {
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.mouse_tracked = false;
                                win.hover = HubHit::None;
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
                    let kind = HUB_SLOT.with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|o| {
                                o.as_ref().map(|w| match w.hover {
                                    HubHit::TitleDrag => NativeCursorKind::Grab,
                                    HubHit::ModalNameInput => NativeCursorKind::IBeam,
                                    HubHit::None
                                    | HubHit::ModalBody
                                    | HubHit::ModalScrim
                                    | HubHit::CtxScrim => NativeCursorKind::Arrow,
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
                    let hit = HUB_SLOT.with(|c| {
                        c.try_borrow_mut()
                            .ok()
                            .and_then(|mut o| {
                                o.as_mut().map(|w| {
                                    w.title_press_pos = None;
                                    w.title_drag_fired = true;
                                    let sc = w.surface.dpi_scale();
                                    w.hit_test(px / sc, py / sc)
                                })
                            })
                            .unwrap_or(HubHit::None)
                    });
                    if hit == HubHit::TitleDrag {
                        let cmd = if IsZoomed(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        };
                        let _ = ShowWindow(hwnd, cmd);
                    } else if hit == HubHit::ModalNameInput {
                        HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.name_input.select_all();
                                }
                        });
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONDOWN => {
                    let px = (lparam.0 & 0xFFFF) as i16 as f32;
                    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    let mut need_capture = false;
                    let mut win_cmd: Option<i32> = None;

                    crate::ui_native::with_shared_gfx(|gfx, _| {
                        HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    let sc = win.surface.dpi_scale();
                                    let x = px / sc;
                                    let y = py / sc;
                                    let hit = win.hit_test(x, y);
                                    win.pressed = hit;

                                    match hit {
                                        HubHit::TitleDrag => {
                                            win.title_press_pos = Some((x, y));
                                            win.title_drag_fired = false;
                                        }
                                        HubHit::TitleMin => win_cmd = Some(1),
                                        HubHit::TitleMax => win_cmd = Some(2),
                                        HubHit::TitleClose => win_cmd = Some(3),
                                        HubHit::MonitorCard(i) => {
                                            if let Some(mon) =
                                                win.state.as_ref().and_then(|s| s.monitors.get(i))
                                            {
                                                push_ui_event(SlintUiEvent::HubSelectMonitor(
                                                    mon.index,
                                                ));
                                            }
                                        }
                                        HubHit::DesktopPill(i) => {
                                            if let Some(vd) =
                                                win.state.as_ref().and_then(|s| s.desktops.get(i))
                                            {
                                                push_ui_event(SlintUiEvent::HubSelectDesktop(
                                                    vd.id.clone(),
                                                ));
                                            }
                                        }
                                        HubHit::TemplateCard(i) => {
                                            if let Some(c) = win
                                                .state
                                                .as_ref()
                                                .and_then(|s| s.template_layouts.get(i))
                                            {
                                                win.ctx_open = false;
                                                push_ui_event(SlintUiEvent::HubSelectLayout(
                                                    c.id.clone(),
                                                ));
                                            }
                                        }
                                        HubHit::TemplateEdit(i) => {
                                            if let Some(c) = win
                                                .state
                                                .as_ref()
                                                .and_then(|s| s.template_layouts.get(i))
                                            {
                                                win.ctx_open = false;
                                                push_ui_event(
                                                    SlintUiEvent::HubOpenTemplateEditor(
                                                        c.id.clone(),
                                                    ),
                                                );
                                            }
                                        }
                                        HubHit::CustomCard(i) => {
                                            if let Some(c) = win
                                                .state
                                                .as_ref()
                                                .and_then(|s| s.custom_layouts.get(i))
                                            {
                                                win.ctx_open = false;
                                                push_ui_event(SlintUiEvent::HubSelectLayout(
                                                    c.id.clone(),
                                                ));
                                            }
                                        }
                                        HubHit::CustomEdit(i) => {
                                            if let Some(c) = win
                                                .state
                                                .as_ref()
                                                .and_then(|s| s.custom_layouts.get(i))
                                            {
                                                win.ctx_layout_id = c.id.clone();
                                                win.ctx_card_index = i;
                                                win.ctx_open = true;
                                            }
                                        }
                                        HubHit::NewLayoutFab => {
                                            win.ctx_open = false;
                                            push_ui_event(SlintUiEvent::HubOpenCreateModal);
                                        }
                                        HubHit::Scrollbar => {
                                            win.scroll.dragging_thumb = true;
                                            win.scroll.drag_start_mouse = y;
                                            win.scroll.drag_start_offset = win.scroll.offset;
                                            need_capture = true;
                                        }
                                        HubHit::CtxScrim => win.ctx_open = false,
                                        HubHit::CtxItem(idx) => {
                                            win.ctx_open = false;
                                            let act = match idx {
                                                0 => "edit",
                                                1 => "zones",
                                                2 => "duplicate",
                                                _ => "delete",
                                            };
                                            push_ui_event(SlintUiEvent::HubCustomMenuAction {
                                                action: act.to_string(),
                                                layout_id: win.ctx_layout_id.clone(),
                                            });
                                        }
                                        HubHit::ModalScrim => {
                                            win.combo_open = false;
                                            push_ui_event(SlintUiEvent::HubModalCancel);
                                        }
                                        HubHit::ModalBody => {
                                            win.combo_open = false;
                                            win.name_input.set_focused(false);
                                        }
                                        HubHit::ModalDup => {
                                            push_ui_event(SlintUiEvent::HubModalDuplicate)
                                        }
                                        HubHit::ModalDel => {
                                            push_ui_event(SlintUiEvent::HubModalDelete)
                                        }
                                        HubHit::ModalNameInput => {
                                            win.combo_open = false;
                                            if let Some(st) = win.state.as_ref() {
                                                win.name_input.handle_mouse_down(
                                                    gfx,
                                                    win.layout.modal_name_text,
                                                    x,
                                                    st.theme.lang,
                                                    14.0,
                                                    shift,
                                                );
                                                need_capture = true;
                                            }
                                        }
                                        HubHit::ModalHotkeyCombo => {
                                            win.combo_open = !win.combo_open;
                                            win.name_input.set_focused(false);
                                        }
                                        HubHit::ModalHotkeyOption(idx) => {
                                            win.draft_hotkey_index = idx as i32;
                                            win.combo_open = false;
                                        }
                                        HubHit::ModalOpenZonesFab => {
                                            push_ui_event(
                                                SlintUiEvent::HubModalOpenFullscreenZones,
                                            );
                                        }
                                        HubHit::ModalSlider(sk) => {
                                            win.combo_open = false;
                                            win.dragging_slider = Some(sk);
                                            win.update_slider_from_x(sk, x);
                                            need_capture = true;
                                        }
                                        HubHit::ModalSpacingSwitch => {
                                            win.draft_show_spacing = !win.draft_show_spacing;
                                            push_ui_event(SlintUiEvent::HubDraftPreviewChanged {
                                                zone_count: win.draft_zone_count,
                                                show_spacing: win.draft_show_spacing,
                                                spacing: win.draft_spacing,
                                                highlight_distance: win.draft_highlight_distance,
                                            });
                                        }
                                        HubHit::ModalDefaultHoriz => {
                                            win.draft_default_horizontal =
                                                !win.draft_default_horizontal;
                                        }
                                        HubHit::ModalDefaultVert => {
                                            win.draft_default_vertical =
                                                !win.draft_default_vertical;
                                        }
                                        HubHit::ModalCreateGrid => win.draft_create_canvas = false,
                                        HubHit::ModalCreateCanvas => win.draft_create_canvas = true,
                                        HubHit::ModalSaveBtn => {
                                            let mode =
                                                win.state.as_ref().map(|s| s.modal_mode).unwrap_or(0);
                                            if mode == 3 {
                                                push_ui_event(SlintUiEvent::HubCreateConfirm {
                                                    name: win.name_input.text.clone(),
                                                    is_canvas: win.draft_create_canvas,
                                                });
                                            } else {
                                                push_ui_event(SlintUiEvent::HubModalSave {
                                                    name: win.name_input.text.clone(),
                                                    zone_count: win.draft_zone_count,
                                                    show_spacing: win.draft_show_spacing,
                                                    spacing: win.draft_spacing,
                                                    highlight_distance: win
                                                        .draft_highlight_distance,
                                                    hotkey_index: win.draft_hotkey_index,
                                                    default_horizontal: win
                                                        .draft_default_horizontal,
                                                    default_vertical: win.draft_default_vertical,
                                                });
                                            }
                                        }
                                        HubHit::ModalCancelBtn => {
                                            win.combo_open = false;
                                            push_ui_event(SlintUiEvent::HubModalCancel);
                                        }
                                        HubHit::None => {}
                                    }
                                }
                        });
                    });

                    if need_capture {
                        let _ = SetCapture(hwnd);
                    }
                    match win_cmd {
                        Some(1) => {
                            let _ = ShowWindow(hwnd, SW_MINIMIZE);
                        }
                        Some(2) => {
                            let cmd = if IsZoomed(hwnd).as_bool() {
                                SW_RESTORE
                            } else {
                                SW_MAXIMIZE
                            };
                            let _ = ShowWindow(hwnd, cmd);
                        }
                        Some(3) => {
                            HUB_SLOT.with(|c| {
                                if let Ok(mut opt) = c.try_borrow_mut()
                                    && let Some(win) = opt.as_mut() {
                                        win.hide();
                                    }
                            });
                            push_ui_event(SlintUiEvent::HubClosed);
                        }
                        _ => {}
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.pressed = HubHit::None;
                                win.dragging_slider = None;
                                win.title_press_pos = None;
                                win.title_drag_fired = false;
                                win.scroll.dragging_thumb = false;
                                win.name_input.handle_mouse_up();
                            }
                    });
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_KEYDOWN => {
                    let vk = wparam.0 as u16;
                    let mut close_win = false;
                    let handled = HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                if vk == VK_ESCAPE.0 {
                                    if win.combo_open {
                                        win.combo_open = false;
                                    } else if win.state.as_ref().map(|s| s.modal_mode).unwrap_or(0)
                                        != 0
                                    {
                                        push_ui_event(SlintUiEvent::HubModalCancel);
                                    } else if win.ctx_open {
                                        win.ctx_open = false;
                                    } else {
                                        close_win = true;
                                    }
                                    return true;
                                }
                                if vk == VK_RETURN.0 && win.name_input.focused {
                                    let mode =
                                        win.state.as_ref().map(|s| s.modal_mode).unwrap_or(0);
                                    if mode == 3 {
                                        push_ui_event(SlintUiEvent::HubCreateConfirm {
                                            name: win.name_input.text.clone(),
                                            is_canvas: win.draft_create_canvas,
                                        });
                                        return true;
                                    }
                                    if mode == 2 {
                                        push_ui_event(SlintUiEvent::HubModalSave {
                                            name: win.name_input.text.clone(),
                                            zone_count: win.draft_zone_count,
                                            show_spacing: win.draft_show_spacing,
                                            spacing: win.draft_spacing,
                                            highlight_distance: win.draft_highlight_distance,
                                            hotkey_index: win.draft_hotkey_index,
                                            default_horizontal: win.draft_default_horizontal,
                                            default_vertical: win.draft_default_vertical,
                                        });
                                        return true;
                                    }
                                }
                                if win.name_input.focused {
                                    let (h, _) = win.name_input.handle_wm_keydown(vk);
                                    return h;
                                }
                            }
                        false
                    });
                    if close_win {
                        HUB_SLOT.with(|c| {
                            if let Ok(mut opt) = c.try_borrow_mut()
                                && let Some(win) = opt.as_mut() {
                                    win.hide();
                                }
                        });
                        push_ui_event(SlintUiEvent::HubClosed);
                        return LRESULT(0);
                    }
                    if handled {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        return LRESULT(0);
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_CHAR => {
                    let ch = wparam.0 as u16;
                    let changed = HUB_SLOT.with(|c| {
                        c.try_borrow_mut()
                            .ok()
                            .and_then(|mut o| o.as_mut().map(|w| w.name_input.handle_wm_char(ch)))
                            .unwrap_or(false)
                    });
                    if changed {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    LRESULT(0)
                }
                WM_IME_STARTCOMPOSITION => {
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let s = win.surface.dpi_scale();
                                win.name_input.handle_ime_start_composition(hwnd, s);
                            }
                    });
                    LRESULT(0)
                }
                WM_IME_COMPOSITION => {
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                let s = win.surface.dpi_scale();
                                let _ = win.name_input.handle_ime_composition(hwnd, wparam, lparam, s);
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_IME_ENDCOMPOSITION => {
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.name_input.handle_ime_end_composition();
                            }
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                }
                WM_CLOSE => {
                    HUB_SLOT.with(|c| {
                        if let Ok(mut opt) = c.try_borrow_mut()
                            && let Some(win) = opt.as_mut() {
                                win.hide();
                            }
                    });
                    push_ui_event(SlintUiEvent::HubClosed);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }));
        res.unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
    }
}

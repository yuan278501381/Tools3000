//! P3 实时 Win32 原生多屏取景覆盖层与 HUD 协调总控 (`capture/live_window/mod.rs`)。

pub mod collage_capture;
pub mod cursor_policy;
pub mod hover_menu;
pub mod hud_renderer;
pub mod input_commands;
pub mod input_handler;
pub mod live_preview;
pub mod popover_customizer;
pub mod popover_dropdown;
pub mod popover_style;
pub mod popover_types;
pub mod popover_widgets;
pub mod popovers;
pub mod screen_grab;
pub mod secondary_bar;
pub mod shortcut_hint;
pub mod toolbar_dispatch;
pub mod toolbar_layout;
pub mod toolbar_render;

pub use self::toolbar_dispatch::handle_toolbar_invoke;

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicIsize, AtomicU64, Ordering};

use serde_json::json;
use t3k_capture_grab::{CaptureViewportDirtyPlan, OverlayModeKind};
use t3k_capture_markup::expand_canvas::{
    ModelessOverlayLayoutSnapshot, collect_modeless_interactive_rects, compose_expanded_output,
};
use t3k_capture_markup::{
    ActiveCapturePopup, BeautyShell, ExportWatermarkArtifact, MarkupTool, PointI, WatermarkRenderer,
};
use t3k_capture_record::RecordState;
use t3k_graphics::{ImageBuf, PixelFormat, PointF, RectF, RectI};
use t3k_screen_selector::SelectorClientRole;
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MAPVK_VSC_TO_VK, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CONTROL, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_MENU, VK_PROCESSKEY, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::capture::pin_windows::finish_modeless_pin_edit_with_rect;
use crate::dcomp_presenter::DCompPresenter;
use crate::ipc_client::OverlayIpcClient;
use crate::layered_presenter::LayeredPresenter;
use crate::native_win::{
    apply_display_affinity, crop_image_buf, now_epoch_ms, query_virtual_screen_avoidance_rect,
    to_wide_null, with_overlay_gfx,
};
use crate::surface_host::{
    SurfacePresenterKind, UnifiedSurfacePresenter, mark_window_hidden, mark_window_visible,
};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

use self::cursor_policy::apply_capture_cursor;
use self::hover_menu::{HOVER_MENU_TIMER_ID, HoverMenuDecision};
use self::hud_renderer::{
    CaptureSceneRenderInput, SizeHudLayout, draw_capture_backdrop_and_selection, draw_loupe_hud,
    draw_size_hud_with_inline_edit,
};
use self::input_handler::{
    CaptureInteractionState, DoubleClickOutcome, KeyOutcome, MouseDownOutcome, RightClickOutcome,
    ToolbarExecResult, apply_toolbar_command_with_anchor, current_selection_rect,
    handle_char_input, handle_key_down, handle_left_button_double_click, handle_left_button_down,
    handle_left_button_up, handle_middle_button_up, handle_mouse_move,
    handle_mouse_wheel_with_mods, handle_right_button_up, is_vk_down, open_hover_menu_target,
};
use self::live_preview::{
    build_live_preview_element, is_modal_system_dialog_active, open_native_color_dialog,
};
use self::popover_style::{apply_color_to_style_channel, style_popover_active_color};
use self::popovers::{draw_active_popup_d2d, layout_active_popup_full};
use self::screen_grab::{
    capture_frozen_virtual_desktop, enumerate_monitor_topology, resolve_monitor_work_for_point,
    resolve_monitor_work_for_rect,
};
use self::shortcut_hint::{
    ShortcutAvoidPriority, ShortcutHintContext, ShortcutObstacle, hide_shortcut_hint_window,
    show_shortcut_hint_context, toggle_shortcut_hint_expanded, update_shortcut_hint_cursor_fade,
};
use self::toolbar_layout::{
    RecordToolbarExtras, ToolbarExtraContext, ToolbarLayoutInput, draw_dual_toolbar_ex_d2d,
    load_toolbar_custom_config, solve_toolbar_layout_full,
};

pub const CLASS_CAPTURE_OVERLAY: &str = "Tools3000_CaptureOverlay";
#[allow(dead_code)]
pub const CLASS_SHORTCUT_HINT_OVERLAY: &str = self::shortcut_hint::CLASS_SHORTCUT_HINT_OVERLAY;
pub const WM_ACCESSIBILITY_INVOKE_TOOLBAR: u32 = 0x804A;
pub(super) const WM_APP_TRANSLATE_READY: u32 = 0x8000 + 88;

pub(super) static CAPTURE_HWND: AtomicIsize = AtomicIsize::new(0);
static CAPTURE_EX_NOREDIR: AtomicBool = AtomicBool::new(false);
pub(super) static RECORDING_MODE_FLAG: AtomicBool = AtomicBool::new(false);
pub(super) static MODELESS_PIN_ID: AtomicU64 = AtomicU64::new(0);
static CLASSES_REGISTERED: AtomicBool = AtomicBool::new(false);
static REENTRANCY_GUARD: AtomicBool = AtomicBool::new(false);
static CAPTURE_OPEN_NOTIFIED: AtomicBool = AtomicBool::new(false);
/// `-1`: 未同步；`0`: 非文本态（IME 上下文解绑）；`1`: 文本编辑态（IME 上下文启用）。
static IME_SYNC_STATE: AtomicI8 = AtomicI8::new(-1);

#[inline]
fn try_claim_capture_opened_notify() -> bool {
    !CAPTURE_OPEN_NOTIFIED.swap(true, Ordering::AcqRel)
}

#[inline]
fn try_claim_capture_closed_notify() -> bool {
    CAPTURE_OPEN_NOTIFIED.swap(false, Ordering::AcqRel)
}

#[inline]
fn normalize_modifier_vk(vk: u16) -> u16 {
    if vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0 {
        VK_SHIFT.0
    } else if vk == VK_LCONTROL.0 || vk == VK_RCONTROL.0 {
        VK_CONTROL.0
    } else if vk == VK_LMENU.0 || vk == VK_RMENU.0 {
        VK_MENU.0
    } else {
        vk
    }
}

fn cancel_active_composition_if_any(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return;
    }
    let himc = unsafe { ImmGetContext(hwnd) };
    if !himc.is_invalid() {
        unsafe {
            let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }
}

fn is_text_input_active(ov: &CaptureOverlayMultiMonitor) -> bool {
        ov.inline_text_edit.is_some()
            || ov.size_inline_edit.active
            || ov
                .text_replace_session
                .as_ref()
                .is_some_and(|s| s.active_index.is_some())
}

fn current_allow_text_input() -> bool {
    CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .is_some_and(|g| is_text_input_active(&g))
}

/// 三层 IME 防线第 1 层：非文本编辑态解绑窗口 IME 上下文（`ImmAssociateContextEx(..., 0)`），进入编辑态恢复 `IACE_DEFAULT`。
fn sync_capture_ime_state(hwnd: HWND, allow_text_input: bool, force: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        IME_SYNC_STATE.store(-1, Ordering::Release);
        return;
    }
    let target: i8 = if allow_text_input { 1 } else { 0 };
    if !force && IME_SYNC_STATE.load(Ordering::Acquire) == target {
        return;
    }
    if !allow_text_input {
        cancel_active_composition_if_any(hwnd);
        unsafe {
            let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
        }
    } else {
        unsafe {
            let _ = ImmAssociateContextEx(hwnd, HIMC::default(), IACE_DEFAULT);
        }
    }
    IME_SYNC_STATE.store(target, Ordering::Release);
}

/// 三层 IME 防线第 3 层：当非文本态收到 `VK_PROCESSKEY (0xE5)` 时，先看 `imm_vk` 再回退扫描码解析真实虚拟键。
pub fn resolve_capture_shortcut_vk_from_process_key(
    raw_vk: u16,
    lparam: isize,
    imm_vk: u32,
    allow_text_input: bool,
) -> u16 {
    if allow_text_input || raw_vk != VK_PROCESSKEY.0 {
        return raw_vk;
    }
    if imm_vk != 0 && imm_vk != VK_PROCESSKEY.0 as u32 {
        return normalize_modifier_vk(imm_vk as u16);
    }
    let scan_code = ((lparam as usize) >> 16) & 0xFF;
    if scan_code == 0 {
        return raw_vk;
    }
    let is_extended = ((lparam as usize) & (1usize << 24)) != 0;
    let mut mapped = if is_extended {
        unsafe { MapVirtualKeyW((0xE000 | scan_code) as u32, MAPVK_VSC_TO_VK_EX) }
    } else {
        0
    };
    if mapped == 0 {
        mapped = unsafe { MapVirtualKeyW(scan_code as u32, MAPVK_VSC_TO_VK_EX) };
    }
    if mapped == 0 {
        mapped = unsafe { MapVirtualKeyW(scan_code as u32, MAPVK_VSC_TO_VK) };
    }
    if mapped != 0 && mapped != VK_PROCESSKEY.0 as u32 {
        return normalize_modifier_vk(mapped as u16);
    }
    raw_vk
}

fn resolve_capture_shortcut_vk(
    hwnd: HWND,
    raw_vk: u16,
    lparam: isize,
    allow_text_input: bool,
) -> u16 {
    if allow_text_input || raw_vk != VK_PROCESSKEY.0 {
        return raw_vk;
    }
    let imm_vk = if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        unsafe { ImmGetVirtualKey(hwnd) }
    } else {
        0
    };
    resolve_capture_shortcut_vk_from_process_key(raw_vk, lparam, imm_vk, allow_text_input)
}

thread_local! {
    static CAPTURE_PRESENTER: RefCell<Option<UnifiedSurfacePresenter>> = const { RefCell::new(None) };
    static INTERACTION_STATE: RefCell<CaptureInteractionState> = RefCell::new(CaptureInteractionState::default());
    static TOOLBAR_INVOKE_IN_FLIGHT: Cell<bool> = const { Cell::new(false) };
}

#[inline]
fn is_capture_overlay_active() -> bool {
    CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .is_some_and(|g| g.active)
}

#[inline]
fn dispatch_capture_keydown_for_state(ov: &mut CaptureOverlayMultiMonitor, vk: u16) -> KeyOutcome {
    if !ov.active {
        return KeyOutcome::Ignored;
    }
    handle_key_down(ov, vk)
}

#[inline]
fn dispatch_capture_char_for_state(ov: &mut CaptureOverlayMultiMonitor, ch_u32: u32) -> bool {
    if !ov.active {
        return false;
    }
    handle_char_input(ov, ch_u32)
}

#[inline]
fn can_dispatch_toolbar_invoke(hwnd: HWND) -> bool {
    !hwnd.0.is_null()
        && unsafe { IsWindow(Some(hwnd)) }.as_bool()
        && CAPTURE_HWND.load(Ordering::Acquire) == hwnd.0 as isize
        && is_capture_overlay_active()
}

struct ReentrancyGuard;
impl ReentrancyGuard {
    fn try_enter() -> Option<Self> {
        if REENTRANCY_GUARD
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            Some(Self)
        } else {
            None
        }
    }
}
impl Drop for ReentrancyGuard {
    fn drop(&mut self) {
        REENTRANCY_GUARD.store(false, Ordering::Release);
    }
}

fn ensure_capture_class_registered() -> Result<windows::Win32::Foundation::HINSTANCE, String> {
    let hmod = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
    if CLASSES_REGISTERED.swap(true, Ordering::AcqRel) {
        return Ok(hinst);
    }

    let cap_cls = to_wide_null(CLASS_CAPTURE_OVERLAY);
    let cap_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(capture_overlay_wnd_proc),
        hInstance: hinst,
        hCursor: unsafe { LoadCursorW(None, IDC_CROSS) }.unwrap_or_default(),
        lpszClassName: PCWSTR(cap_cls.as_ptr()),
        ..Default::default()
    };
    let _ = unsafe { RegisterClassExW(&cap_wc) };
    Ok(hinst)
}

fn create_or_recreate_capture_hwnd(
    hinst: windows::Win32::Foundation::HINSTANCE,
    bounds: RectI,
    prefer_dcomp: bool,
) -> Result<HWND, String> {
    let cur_raw = CAPTURE_HWND.load(Ordering::Acquire);
    let prev_noredir = CAPTURE_EX_NOREDIR.load(Ordering::Acquire);
    if cur_raw != 0 && prev_noredir != prefer_dcomp {
        CAPTURE_PRESENTER.with(|c| *c.borrow_mut() = None);
        let old = HWND(cur_raw as *mut _);
        CAPTURE_HWND.store(0, Ordering::Release);
        unsafe {
            let _ = DestroyWindow(old);
        }
    }

    let existing = CAPTURE_HWND.load(Ordering::Acquire);
    if existing != 0 {
        let h = HWND(existing as *mut _);
        let _ = unsafe {
            SetWindowPos(
                h,
                None,
                bounds.left,
                bounds.top,
                bounds.width(),
                bounds.height(),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        return Ok(h);
    }

    let ex_style: WINDOW_EX_STYLE = if prefer_dcomp {
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP
    } else {
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED
    };
    let cls = to_wide_null(CLASS_CAPTURE_OVERLAY);
    let title = to_wide_null("Tools3000 Capture Overlay");
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            bounds.left,
            bounds.top,
            bounds.width().max(1),
            bounds.height().max(1),
            None,
            None,
            Some(hinst),
            Some(null_mut()),
        )
    }
    .map_err(|e| format!("CreateWindowExW(CaptureOverlay) failed: {e}"))?;

    CAPTURE_HWND.store(hwnd.0 as isize, Ordering::Release);
    CAPTURE_EX_NOREDIR.store(prefer_dcomp, Ordering::Release);
    apply_display_affinity(hwnd, false);
    Ok(hwnd)
}

fn ensure_presenter_for_capture(hwnd: HWND, bounds: RectI) {
    CAPTURE_PRESENTER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(pres) = slot.as_mut() {
            if let UnifiedSurfacePresenter::DComp(dc) = pres {
                let _ = dc.resize(bounds.width().max(1) as u32, bounds.height().max(1) as u32, 96);
            }
            return;
        }
        let negotiated = UnifiedSurfacePresenter::negotiate_for_hwnd(
            hwnd,
            bounds.width().max(1) as u32,
            bounds.height().max(1) as u32,
            96,
            true,
        );
        *slot = Some(negotiated);
    });
}

/// 冻屏前临时隐藏 Keycast 按键回显浮窗，退出取景或切换录屏时恢复。
#[inline]
fn sync_keycast_frozen_visibility(hidden: bool) {
    crate::overlays::keycast_overlay::set_capture_frozen_hidden(hidden);
}

/// 在主消息泵线程上显示截屏或录屏取景覆盖层 + 联动 HUD 快捷键提示卡（保留 Fix 6 原子防重入）。
pub fn show_capture_overlay_live(is_recording: bool) -> Result<(), String> {
    show_capture_overlay_live_for_role(is_recording, false)
}

/// 在主消息泵线程上按显式角色（截屏 / 录屏 / 独立 OCR）显示取景覆盖层。
pub fn show_capture_overlay_live_for_role(is_recording: bool, is_ocr: bool) -> Result<(), String> {
    let Some(_guard) = ReentrancyGuard::try_enter() else {
        return Ok(());
    };
    let hinst = ensure_capture_class_registered()?;
    RECORDING_MODE_FLAG.store(is_recording, Ordering::Release);
    MODELESS_PIN_ID.store(0, Ordering::Release);
    let bounds = query_virtual_screen_avoidance_rect();
    let topology = enumerate_monitor_topology(bounds);

    // 冻屏前确保旧的覆盖窗先处于隐藏态并刷新 DWM 合成帧，彻底杜绝自拍白窗或残影
    let prev_hwnd_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if prev_hwnd_raw != 0 {
        unsafe {
            let _ = ShowWindow(HWND(prev_hwnd_raw as *mut _), SW_HIDE);
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
    }

    // 1. 截屏态先隐藏按键回显浮窗再执行 Per-Monitor HDR / GDI 切片冻屏；录屏态采用 LivePassthrough
    let freeze_out = if !is_recording {
        sync_keycast_frozen_visibility(true);
        capture_frozen_virtual_desktop(bounds, &topology)
    } else {
        sync_keycast_frozen_visibility(false);
        screen_grab::ScreenFreezeOutput {
            canvas: None,
            hdr_displays: Vec::new(),
            used_hdr_tone_map: false,
        }
    };

    let already_layered = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
    });
    let prefer_dcomp = DCompPresenter::should_prefer_dcomp() && !already_layered;
    let mut cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, prefer_dcomp)?;
    ensure_presenter_for_capture(cap_hwnd, bounds);

    let fell_back_to_layered = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
    });
    if prefer_dcomp && fell_back_to_layered {
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
        CAPTURE_PRESENTER.with(|c| {
            *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(
                cap_hwnd,
            )));
        });
    }

    let (tb_order, tb_hidden) = load_toolbar_custom_config();
    let mut cur_pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut cur_pt) };

    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.hwnd_raw = cap_hwnd.0 as usize;
        let role = if is_recording {
            SelectorClientRole::Recording
        } else if is_ocr {
            SelectorClientRole::Ocr
        } else {
            SelectorClientRole::Screenshot
        };
        guard.begin_session(
            role,
            bounds,
            &topology.monitor_rects,
            &topology.effective_scales,
            freeze_out.canvas,
        );
        guard.monitor_works = topology.monitor_works.clone();
        guard.hdr_displays = freeze_out.hdr_displays;
        guard.toolbar_order = tb_order;
        guard.toolbar_hidden = tb_hidden;
        guard.cursor_pos = (cur_pt.x, cur_pt.y);
        guard.scene.current_cursor = (cur_pt.x, cur_pt.y);
        guard.scene.mode = if is_recording {
            OverlayModeKind::RecordRegion
        } else {
            OverlayModeKind::Screenshot
        };
        guard.scene.drag_start = (0, 0);
        guard.scene.drag_end = (0, 0);
        guard.scene.primary_toolbar_rect = RectF::default();
        guard.scene.secondary_toolbar_rect = RectF::default();
    }

    INTERACTION_STATE.with(|s| {
        *s.borrow_mut() = CaptureInteractionState::default();
    });

    render_capture_overlay_frame();
    let downgraded_during_first_frame = prefer_dcomp
        && CAPTURE_PRESENTER.with(|c| {
            c.borrow()
                .as_ref()
                .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
        });
    if downgraded_during_first_frame {
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
        CAPTURE_PRESENTER.with(|c| {
            *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(
                cap_hwnd,
            )));
        });
        if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
            guard.hwnd_raw = cap_hwnd.0 as usize;
        }
        render_capture_overlay_frame();
    }
    sync_capture_ime_state(cap_hwnd, false, true);

    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
        sp.sync_capture_modal_visible(true);
    }

    let ts = now_epoch_ms();
    mark_window_visible(
        "capture_overlay",
        cap_hwnd,
        bounds.width(),
        bounds.height(),
        0,
        ts,
    );
    if OverlayIpcClient::global().has_pipe_session() && try_claim_capture_opened_notify() {
        let _ = OverlayIpcClient::global().notify_host(
            "capture.opened",
            json!({ "recording": is_recording }),
        );
    }
    let fg_claimed = crate::native_win::claim_modal_overlay_foreground(cap_hwnd);
    if !fg_claimed {
        t3k_logging::t3k_warn!(
            "CaptureOverlay 强夺前台焦点未命中 hwnd={:?}",
            cap_hwnd.0
        );
    }
    sync_shortcut_hint_for_current_state();
    Ok(())
}

/// `#464` 进入非模态贴图二次标注（复用完整 F1 工具栏与透明外区 `HTTRANSPARENT` 穿透）。
pub fn begin_modeless_pin_edit_live(
    pin_id: u64,
    pin_rect: RectI,
    pin_image: ImageBuf,
) -> Result<(), String> {
    let Some(_guard) = ReentrancyGuard::try_enter() else {
        return Ok(());
    };
    let hinst = ensure_capture_class_registered()?;
    RECORDING_MODE_FLAG.store(false, Ordering::Release);
    MODELESS_PIN_ID.store(pin_id, Ordering::Release);
    let bounds = query_virtual_screen_avoidance_rect();
    let topology = enumerate_monitor_topology(bounds);

    let cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
    CAPTURE_PRESENTER.with(|c| {
        *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(
            cap_hwnd,
        )));
    });

    let (tb_order, tb_hidden) = load_toolbar_custom_config();
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.hwnd_raw = cap_hwnd.0 as usize;
        guard.virtual_bounds = bounds;
        guard.monitor_works = topology.monitor_works;
        guard.toolbar_order = tb_order;
        guard.toolbar_hidden = tb_hidden;
        guard.begin_modeless_pin_edit(pin_id, pin_rect, pin_image);
    }

    INTERACTION_STATE.with(|s| {
        *s.borrow_mut() = CaptureInteractionState::default();
    });

    render_capture_overlay_frame();
    sync_shortcut_hint_for_current_state();
    sync_capture_ime_state(cap_hwnd, false, true);

    unsafe {
        let _ = ShowWindow(cap_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(cap_hwnd);
    }
    Ok(())
}

/// 原子隐藏截屏/录屏取景覆盖层与联动 HUD 卡片（Fix 6 零死锁退出 + 通知 P1 `capture.closed`）。
pub fn hide_capture_overlay_live() {
    close_capture_overlay_with_reason("cancel");
}

pub fn close_capture_overlay_with_reason(reason: &str) {
    sync_keycast_frozen_visibility(false);
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.close();
    }
    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
        sp.sync_capture_modal_visible(false);
    }
    MODELESS_PIN_ID.store(0, Ordering::Release);
    if try_claim_capture_closed_notify() && OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "capture.closed",
            json!({ "reason": reason }),
        );
    }
    hide_shortcut_hint_window();
    popover_widgets::clear_capture_frosted_backdrop();
    // 立即释放整屏 DComp 双缓冲 SwapChain / D2D DeviceContext（约 90~120MB），杜绝关窗滞留 130MB
    CAPTURE_PRESENTER.with(|c| {
        *c.borrow_mut() = None;
    });
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw != 0 {
        let h = HWND(cap_raw as *mut _);
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        mark_window_hidden("capture_overlay", h, now_epoch_ms());
    }
    if crate::surface_host::visible_window_count() == 0
        && crate::capture::pin_windows::live_pin_count() == 0
    {
        crate::surface_host::on_all_windows_closed_cold_path();
    }
}

/// 软联动切换截屏取景态为录屏 LivePassthrough 透明取景框。
pub fn switch_capture_to_recording_live() -> Result<(), String> {
    sync_keycast_frozen_visibility(false);
    RECORDING_MODE_FLAG.store(true, Ordering::Release);
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.switch_to_recording_live_passthrough()?;
        guard.scene.mode = OverlayModeKind::RecordRegion;
    }
    render_capture_overlay_frame();
    sync_shortcut_hint_for_current_state();
    Ok(())
}

/// 进程退场清理全部实时原生句柄。
pub fn destroy_live_capture_windows() {
    CAPTURE_PRESENTER.with(|c| *c.borrow_mut() = None);
    self::shortcut_hint::destroy_shortcut_hint_window();
    let cap_raw = CAPTURE_HWND.swap(0, Ordering::AcqRel);
    if cap_raw != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(cap_raw as *mut _));
        }
    }
}

pub(super) fn sync_shortcut_hint_for_current_state() {
    let snapshot = {
        let Ok(guard) = CaptureOverlayMultiMonitor::global().lock() else {
            return;
        };
        if !guard.active {
            return;
        }
        let sel = current_selection_rect(&guard);
        let is_rec = RECORDING_MODE_FLAG.load(Ordering::Acquire);
        let ctx = if guard.inline_text_edit.is_some() {
            ShortcutHintContext::CaptureEditingText
        } else if is_rec {
            ShortcutHintContext::RecordSelecting
        } else if guard.scene.dragging {
            ShortcutHintContext::CaptureDragging
        } else if guard.active_tool == Some(MarkupTool::Number) {
            ShortcutHintContext::CaptureMarkingNumber
        } else if guard.active_tool.is_some() {
            ShortcutHintContext::CaptureMarking
        } else if sel.is_some() {
            ShortcutHintContext::CaptureSelected
        } else {
            ShortcutHintContext::CaptureSelecting
        };
        let mon = resolve_monitor_work_for_point(
            guard.cursor_pos,
            &guard.monitor_works,
            guard.virtual_bounds,
        );
        let work_i = RectI::new(
            mon.bounds.left as i32,
            mon.bounds.top as i32,
            mon.bounds.right as i32,
            mon.bounds.bottom as i32,
        );
        let mut obstacles = Vec::new();
        if let Some(s) = sel {
            obstacles.push(ShortcutObstacle {
                rect: s.to_rect_f(),
                priority: ShortcutAvoidPriority::Soft,
            });
        }
        if guard.scene.primary_toolbar_rect.is_valid() {
            obstacles.push(ShortcutObstacle {
                rect: guard.scene.primary_toolbar_rect,
                priority: ShortcutAvoidPriority::Hard,
            });
        }
        if guard.scene.secondary_toolbar_rect.is_valid() {
            obstacles.push(ShortcutObstacle {
                rect: guard.scene.secondary_toolbar_rect,
                priority: ShortcutAvoidPriority::Hard,
            });
        }
        (ctx, work_i, mon.dpi_scale, obstacles)
    };
    show_shortcut_hint_context(snapshot.0, snapshot.1, snapshot.2, &snapshot.3);
}

pub(super) fn render_capture_overlay_frame() {
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw == 0 {
        return;
    }

    let snap_hub = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let fstyle = OverlayThemeHub::global().current_floating_style();
    let material = to_graphics_material(snap_hub.surface_material);
    let caps = RuntimeCapabilitiesHub::global().snapshot();

    let (
        bounds,
        sel,
        snap_rect,
        hovered_handle,
        corner_radius,
        beauty_shell,
        wm_enabled,
        wm_config,
        wm_ctx,
        frozen,
        elements,
        selected_id,
        inline_edit,
        translate_session,
        text_replace_session,
        cursor_pos,
        is_rec,
        modeless,
        modeless_base_rect,
        dragging_sel,
        active_tool,
        aspect_ratio,
        size_unit_dp,
        show_pos,
        show_unit,
        loupe_fmt,
        loupe_toast_text,
        loupe_toast_until_ms,
        cursor_mon,
        sel_mon,
        toolbar_layout,
        popup_anchor,
        prefs,
    ) = {
        let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() else {
            return;
        };
        if !guard.active {
            return;
        }
        let bounds = guard.virtual_bounds;
        let sel = current_selection_rect(&guard);
        let cursor_mon = resolve_monitor_work_for_point(
            guard.cursor_pos,
            &guard.monitor_works,
            bounds,
        );
        let sel_mon = if let Some(s) = sel.or(guard.hovered_snap_rect) {
            resolve_monitor_work_for_rect(s.to_rect_f(), &guard.monitor_works, bounds)
        } else {
            cursor_mon
        };

        let toolbar_layout = if let Some(s) = sel {
            let layout = solve_toolbar_layout_full(
                &ToolbarLayoutInput {
                    selection: s,
                    mode: guard.scene.mode,
                    lifecycle: guard.scene.lifecycle,
                    active_tool: guard.active_tool,
                    prefs: &guard.preferences,
                    can_undo: guard.document.can_undo(),
                    can_redo: guard.document.can_redo(),
                    has_annotations: !guard.document.is_empty(),
                    beauty_enabled: guard.beauty_shell.enabled,
                    watermark_enabled: guard.watermark_enabled,
                    aspect_ratio: guard.aspect_ratio,
                    toolbar_order: &guard.toolbar_order,
                    toolbar_hidden: &guard.toolbar_hidden,
                    has_custom_origin: guard.scene.has_custom_toolbar_pos,
                    custom_origin: guard.scene.custom_toolbar_origin,
                    monitors: &guard.monitor_works,
                    is_customizer_open: guard.toolbar.is_customizer_open(),
                    record_format_idx: guard.record_format_idx,
                    record_fps: guard.record_fps,
                    record_bitrate_mbps: guard.record_bitrate_mbps,
                    record_studio_mode: guard.record_studio_mode,
                    record_mic: guard.record_mic,
                    record_sys: guard.record_sys,
                },
                RecordToolbarExtras {
                    scope_idx: guard.record_scope_idx,
                    show_click_effects: guard.record_show_click_effects,
                    zoom_effect_mode: guard.record_zoom_effect_mode,
                    include_keycast: guard.record_include_keycast,
                    beauty_shadow: guard.beauty_shell.minimal_frame_show_shadow,
                },
                guard.translate_session.as_ref().map(|t| t.mode),
                &ToolbarExtraContext {
                    beauty_options: Some(&guard.beauty_shell),
                    locked_anchor: guard.locked_toolbar_anchor,
                    selection_corner_radius: guard.scene.corner_radius,
                    has_saved_invert: guard.saved_selection_before_invert.is_some(),
                    is_modeless: MODELESS_PIN_ID.load(Ordering::Acquire) != 0,
                    record_mic_label: &guard.record_mic_device_label,
                },
            );
            guard.scene.primary_toolbar_rect = layout.primary_rect;
            guard.scene.secondary_toolbar_rect = layout.secondary_rect;
            if guard.locked_toolbar_anchor.is_none() && !guard.scene.has_custom_toolbar_pos {
                guard.locked_toolbar_anchor = layout.resolved_anchor;
            }
            layout
        } else {
            guard.scene.primary_toolbar_rect = RectF::default();
            guard.scene.secondary_toolbar_rect = RectF::default();
            guard.locked_toolbar_anchor = None;
            Default::default()
        };

        let popup_anchor = if guard.popup_anchor_rect.is_valid() {
            guard.popup_anchor_rect
        } else if matches!(
            guard.active_popup,
            ActiveCapturePopup::SizeMenuPopup(_) | ActiveCapturePopup::AspectRatioPopup(_)
        ) {
            guard.scene.size_hud_rect
        } else if toolbar_layout.secondary_rect.is_valid() {
            toolbar_layout.secondary_rect
        } else {
            toolbar_layout.primary_rect
        };

        // 实时合成正在拖拽绘制或多点折线中的草稿预览图元（彻底消除“画图看不到任何预览”的灾难！）
        let mut live_elements = guard.document.elements().to_vec();
        let shift_down = is_vk_down(VK_SHIFT.0);
        INTERACTION_STATE.with(|s| {
            let st = s.borrow();
            if let Some(draft) = build_live_preview_element(&guard, &st, shift_down) {
                live_elements.push(draft);
            }
        });

        (
            bounds,
            sel,
            guard.hovered_snap_rect,
            guard.hovered_handle,
            guard.scene.corner_radius,
            guard.beauty_shell.clone(),
            guard.watermark_enabled,
            guard.watermark_config.clone(),
            guard.watermark_context.clone(),
            guard.frozen_canvas.clone(),
            live_elements,
            guard.selected_element_id,
            guard.inline_text_edit.clone(),
            guard.translate_session.clone(),
            guard.text_replace_session.clone(),
            guard.cursor_pos,
            RECORDING_MODE_FLAG.load(Ordering::Acquire),
            MODELESS_PIN_ID.load(Ordering::Acquire) != 0,
            guard.modeless_base_rect,
            guard.scene.dragging,
            guard.active_tool,
            guard.aspect_ratio,
            guard.size_unit_dp,
            guard.show_pos_in_hud,
            guard.show_unit_in_hud,
            guard.loupe_color_format,
            guard.loupe_toast_text.clone(),
            guard.loupe_toast_until_ms,
            cursor_mon,
            sel_mon,
            toolbar_layout,
            popup_anchor,
            guard.preferences.clone(),
        )
    };

    let allow_text = inline_edit.is_some()
        || text_replace_session
            .as_ref()
            .is_some_and(|s| s.active_index.is_some());
    sync_capture_ime_state(HWND(cap_raw as *mut _), allow_text, false);

    let mut out_size_hud = SizeHudLayout::default();
    let mut out_loupe_rc = RectF::default();
    let mut out_popup_rc = RectF::default();

    let dirty_plan = CaptureViewportDirtyPlan {
        dirty: true,
        full_viewport: true,
        present_dirty_rects: vec![bounds],
    };

    let mut draw_all = |gfx: &crate::render::d2d::SharedGraphics, rt: &ID2D1RenderTarget| {
        let origin_offset = (-(bounds.left as f32), -(bounds.top as f32));
        // 多区拼图捕获活跃态（1:1 对照 main:CaptureCollageRenderer::drawCollage）
        let collage_active = CaptureOverlayMultiMonitor::global()
            .lock()
            .ok()
            .is_some_and(|g| g.collage.active());
        if collage_active {
            let backdrop_ctx = popover_widgets::acquire_capture_frosted_backdrop(
                rt,
                frozen.as_deref(),
                bounds,
                palette.is_dark,
                caps.is_software_adapter,
            );
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                let anchor = g.scene.primary_toolbar_rect;
                collage_capture::draw_collage_capture_d2d(
                    gfx,
                    rt,
                    origin_offset,
                    bounds,
                    frozen.as_deref(),
                    &mut g.collage,
                    anchor,
                    sel_mon,
                    &palette,
                    fstyle,
                    material,
                    backdrop_ctx.as_ref(),
                    &caps,
                );
            }
            return;
        }
        let scene_in = CaptureSceneRenderInput {
            bounds,
            sel,
            snap_rect,
            hovered_handle,
            corner_radius,
            beauty_shell: &beauty_shell,
            watermark_enabled: wm_enabled,
            watermark_config: &wm_config,
            watermark_context: &wm_ctx,
            frozen: frozen.as_deref(),
            elements: &elements,
            selected_element_id: selected_id,
            inline_text_edit: inline_edit.as_ref(),
            translate_session: translate_session.as_ref(),
            text_replace_session: text_replace_session.as_ref(),
            cursor_pos,
            is_rec,
            modeless,
            modeless_base_rect,
            dragging_sel,
            is_markup_active: active_tool.is_some(),
            aspect_ratio,
            size_unit_dp,
            show_pos_in_hud: show_pos,
            show_unit_in_hud: show_unit,
            loupe_color_format: loupe_fmt,
            loupe_toast_text: &loupe_toast_text,
            loupe_toast_until_ms,
            primary_toolbar_rect: toolbar_layout.primary_rect,
            secondary_toolbar_rect: toolbar_layout.secondary_rect,
            cursor_monitor: cursor_mon,
            sel_monitor: sel_mon,
        };

        draw_capture_backdrop_and_selection(gfx, rt, &scene_in, &palette);
        let size_inline_snap = CaptureOverlayMultiMonitor::global()
            .lock()
            .ok()
            .map(|g| g.size_inline_edit.clone());
        out_size_hud = draw_size_hud_with_inline_edit(
            gfx,
            rt,
            &scene_in,
            &palette,
            size_inline_snap.as_ref(),
        );

        let draw_toolbar = sel.is_some() && !dragging_sel;
        let popup_open = CaptureOverlayMultiMonitor::global()
            .lock()
            .ok()
            .is_some_and(|g| g.active_popup.is_open());
        // 仅当工具栏或弹出层可见时才按需构建 1 次高斯模糊背板（未选区与拖拽选区期间 0 模糊计算）
        let backdrop_ctx = if draw_toolbar || popup_open {
            popover_widgets::acquire_capture_frosted_backdrop(
                rt,
                frozen.as_deref(),
                bounds,
                palette.is_dark,
                caps.is_software_adapter,
            )
        } else {
            None
        };
        if draw_toolbar {
            let pressed_cmd =
                INTERACTION_STATE.with(|s| s.borrow().pressed_toolbar_cmd.map(|(c, _, _)| c));
            draw_dual_toolbar_ex_d2d(
                gfx,
                rt,
                origin_offset,
                &toolbar_layout,
                cursor_pos,
                &palette,
                fstyle,
                material,
                backdrop_ctx.as_ref(),
                &caps,
                &prefs,
                pressed_cmd,
                popup_open,
                popup_open,
            );
        }

        if popup_open
            && let Ok(guard) = CaptureOverlayMultiMonitor::global().lock()
            && guard.active_popup.is_open()
        {
            let anchor = if popup_anchor.is_valid() {
                popup_anchor
            } else {
                out_size_hud.outer_rect
            };
            out_popup_rc = draw_active_popup_d2d(
                gfx,
                rt,
                origin_offset,
                &guard,
                anchor,
                sel_mon,
                cursor_pos,
                &palette,
                fstyle,
                material,
                backdrop_ctx.as_ref(),
                &caps,
            );
        }

        if !modeless && !is_rec && (sel.is_none() || dragging_sel) {
            out_loupe_rc = draw_loupe_hud(gfx, rt, &scene_in);
        }
    };

    let mut need_recreate_layered = false;
    CAPTURE_PRESENTER.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(presenter) = slot.as_mut() else {
            return;
        };
        match presenter {
            UnifiedSurfacePresenter::DComp(dcomp) => {
                let res = dcomp.render_and_present(&dirty_plan, |dc: &ID2D1DeviceContext| {
                    if let Ok(rt) = dc.cast::<ID2D1RenderTarget>() {
                        let _ = with_overlay_gfx(|gfx| draw_all(gfx, &rt));
                    }
                });
                if let Err(err) = res {
                    t3k_logging::t3k_warn!(
                        "CaptureOverlay DComp render_and_present failed ({err}), recreating WS_EX_LAYERED fallback"
                    );
                    presenter.downgrade_to_layered(bounds, true);
                    need_recreate_layered = true;
                } else {
                    dcomp.commit_dcomp_tree();
                }
            }
            UnifiedSurfacePresenter::Layered(layered) => {
                let _ = with_overlay_gfx(|gfx| {
                    if let Err(err) = layered.present_rect(gfx, bounds, 255, None, None, |rt, _| {
                        draw_all(gfx, rt);
                    }) {
                        t3k_logging::t3k_warn!("CaptureOverlay LayeredPresenter failed: {err}");
                    }
                });
            }
        }
    });

    if need_recreate_layered
        && let Ok(hinst) = ensure_capture_class_registered()
        && let Ok(new_hwnd) = create_or_recreate_capture_hwnd(hinst, bounds, false)
    {
        if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
            guard.hwnd_raw = new_hwnd.0 as usize;
        }
        CAPTURE_PRESENTER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let mut layered = LayeredPresenter::new(new_hwnd);
            let _ = with_overlay_gfx(|gfx| {
                let _ = layered.present_rect(gfx, bounds, 255, None, None, |rt, _| {
                    draw_all(gfx, rt);
                });
            });
            *slot = Some(UnifiedSurfacePresenter::Layered(layered));
        });
        unsafe {
            let _ = ShowWindow(new_hwnd, SW_SHOW);
        }
    }

    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.scene.size_hud_rect = out_size_hud.outer_rect;
        guard.scene.loupe_hud_rect = out_loupe_rc;
        if out_popup_rc.is_valid() {
            match &mut guard.active_popup {
                ActiveCapturePopup::ToolbarCustomizer(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::StylePopover(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::DropdownMenu(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::SliderPopup(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::SubmenuPopup(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::SizeMenuPopup(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::AspectRatioPopup(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::QrResultPopup(s) => s.rect = out_popup_rc.into(),
                ActiveCapturePopup::None => {}
            }
            guard.sync_active_popups_dirty_ssot();
        }
    }
    INTERACTION_STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.last_size_hud = out_size_hud;
        st.last_toolbar_layout = toolbar_layout;
    });
}

fn apply_capture_export_post_effects(
    ov: &CaptureOverlayMultiMonitor,
    mut cropped: ImageBuf,
) -> ImageBuf {
    // 1. 活跃原位翻译图层（Translated / Bilingual）
    if let Some(ref tr_state) = ov.translate_session {
        let overlay_img = match tr_state.mode {
            InPlaceTranslateMode::Source => None,
            InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
            InPlaceTranslateMode::Bilingual => tr_state
                .rendered_bilingual
                .as_ref()
                .or(tr_state.rendered_translated.as_ref()),
        };
        if let Some(ov_img) = overlay_img
            && ov_img.width() == cropped.width()
            && ov_img.height() == cropped.height()
        {
            cropped = ov_img.convert_to(PixelFormat::Bgra8Straight);
        }
    }

    // 2. 美壳外壳（Canvas / macOS / MinimalFrame / TornEdge）
    if ov.beauty_shell.enabled
        && let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell)
    {
        cropped = beautified;
    }

    // 3. 单源导出水印（apply_once_for_export 幂等守卫，绝不重复叠加）
    if ov.watermark_enabled || ov.watermark_config.policy_forced {
        let mut cfg = ov.watermark_config.clone();
        cfg.enabled = true;
        let mut art = ExportWatermarkArtifact::unwatermarked(cropped);
        let _ = WatermarkRenderer::apply_once_for_export(&mut art, &cfg, &ov.watermark_context, None);
        cropped = art.image;
    }

    cropped
}

pub(crate) fn compose_capture_export_image(
    ov: &CaptureOverlayMultiMonitor,
    sel: RectI,
    mut cropped: ImageBuf,
) -> ImageBuf {
    // 1. 活跃原位翻译图层（先于矢量标注或独立于底图替换）
    if let Some(ref tr_state) = ov.translate_session {
        let overlay_img = match tr_state.mode {
            InPlaceTranslateMode::Source => None,
            InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
            InPlaceTranslateMode::Bilingual => tr_state
                .rendered_bilingual
                .as_ref()
                .or(tr_state.rendered_translated.as_ref()),
        };
        if let Some(ov_img) = overlay_img
            && ov_img.width() == cropped.width()
            && ov_img.height() == cropped.height()
        {
            cropped = ov_img.convert_to(PixelFormat::Bgra8Straight);
        }
    }

    // 2. 矢量标注图元（先平移至选区本地坐标）
    ov.rasterize_annotations_into_origin((sel.left, sel.top), &mut cropped);

    // 3. 美壳外壳与水印（共享单源后处理）
    if ov.beauty_shell.enabled
        && let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell)
    {
        cropped = beautified;
    }
    if ov.watermark_enabled || ov.watermark_config.policy_forced {
        let mut cfg = ov.watermark_config.clone();
        cfg.enabled = true;
        let mut art = ExportWatermarkArtifact::unwatermarked(cropped);
        let _ = WatermarkRenderer::apply_once_for_export(&mut art, &cfg, &ov.watermark_context, None);
        cropped = art.image;
    }

    cropped
}

pub(crate) fn compose_modeless_pin_commit_image(
    ov: &CaptureOverlayMultiMonitor,
    sel: RectI,
) -> Option<ImageBuf> {
    let base = ov.frozen_canvas.as_deref()?;
    let brc = ov.modeless_base_rect.unwrap_or(sel);
    let local_target = RectI::new(0, 0, sel.width(), sel.height());
    let base_origin = PointI::new(brc.left - sel.left, brc.top - sel.top);
    let mut shifted = ov.document.elements().to_vec();
    for el in &mut shifted {
        el.translate(-sel.left, -sel.top);
    }
    compose_expanded_output(base, base_origin, local_target, &shifted)
        .map(|comp| apply_capture_export_post_effects(ov, comp.composited))
}

pub(crate) fn extract_selected_capture_image_from_state(
    ov: &CaptureOverlayMultiMonitor,
) -> Option<(RectI, ImageBuf)> {
    if !ov.active {
        return None;
    }
    let sel = current_selection_rect(ov)?;
    // 非模态贴图二次标注（按 E）或外部图像精修：frozen_canvas 仅为贴图本地缓冲，必须走外扩画布合成，严禁用屏幕坐标裁切冻屏！
    if ov.scene.modeless_pin_edit {
        let img = compose_modeless_pin_commit_image(ov, sel)?;
        return Some((sel, img));
    }
    let rel = RectI::new(
        sel.left - ov.virtual_bounds.left,
        sel.top - ov.virtual_bounds.top,
        sel.right - ov.virtual_bounds.left,
        sel.bottom - ov.virtual_bounds.top,
    );
    let cropped = ov
        .frozen_canvas
        .as_deref()
        .and_then(|fc| crop_image_buf(fc, rel))
        .or_else(|| {
            ImageBuf::new_zeroed(
                sel.width().max(32) as u32,
                sel.height().max(32) as u32,
                PixelFormat::Bgra8Straight,
            )
        })?;
    Some((sel, compose_capture_export_image(ov, sel, cropped)))
}

pub(super) fn extract_selected_capture_image() -> Option<(RectI, ImageBuf)> {
    CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .and_then(|g| extract_selected_capture_image_from_state(&g))
}

/// 判定非模态贴图二次标注点是否处于交互区（否则 `HTTRANSPARENT` 原生穿透至背后桌面窗）。
pub fn is_modeless_point_interactive(
    ov: &CaptureOverlayMultiMonitor,
    size_hud_rect: RectF,
    pt: (i32, i32),
) -> bool {
    let mut rects = collect_modeless_interactive_rects(&ModelessOverlayLayoutSnapshot {
        surface_width: ov.virtual_bounds.width(),
        surface_height: ov.virtual_bounds.height(),
        dpi_scale: ov.scene.dpi_scale.max(1.0),
        selection_rect: current_selection_rect(ov).unwrap_or_default(),
        primary_toolbar_rect: ov.scene.primary_toolbar_rect,
        secondary_toolbar_rect: Some(ov.scene.secondary_toolbar_rect),
        size_hud_rect: Some(size_hud_rect),
        ..Default::default()
    });
    ov.active_popup.for_each_active_popup_rect(|pr| {
        rects.push(RectI::new(
            pr.left.floor() as i32,
            pr.top.floor() as i32,
            pr.right.ceil() as i32,
            pr.bottom.ceil() as i32,
        ));
    });
    rects
        .into_iter()
        .any(|r| pt.0 >= r.left && pt.0 <= r.right && pt.1 >= r.top && pt.1 <= r.bottom)
}

#[inline]
fn update_capture_cursor_for_point(pt: (i32, i32)) {
    INTERACTION_STATE.with(|s| {
        let st = s.borrow();
        if let Ok(g) = CaptureOverlayMultiMonitor::global().lock() {
            apply_capture_cursor(&g, &st, pt);
        }
    });
}

#[inline]
fn update_capture_cursor_now() {
    let mut cursor_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor_pt);
    }
    update_capture_cursor_for_point((cursor_pt.x, cursor_pt.y));
}

#[inline]
fn client_lparam_to_screen(hwnd: HWND, lparam: LPARAM) -> POINT {
    let mut pt = POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
    }
    pt
}

fn dispatch_mouse_action_outcome(hwnd: HWND, outcome: MouseDownOutcome, pt: (i32, i32)) {
    match outcome {
        MouseDownOutcome::InvokeCommand(cmd) => {
            dispatch_mouse_action_outcome(
                hwnd,
                MouseDownOutcome::InvokeCommandWithAnchor {
                    cmd,
                    anchor: RectF::default(),
                    from_primary: false,
                },
                pt,
            );
        }
        MouseDownOutcome::InvokeCommandWithAnchor {
            cmd,
            anchor,
            from_primary,
        } => {
            let exec = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| apply_toolbar_command_with_anchor(&mut g, cmd, anchor, from_primary))
                .unwrap_or(ToolbarExecResult::Done);
            match exec {
                ToolbarExecResult::InvokeId(id) => {
                    handle_toolbar_invoke(id);
                }
                ToolbarExecResult::OpenCustomColor(kind) => {
                    open_custom_color_for_channel(hwnd, kind);
                }
                ToolbarExecResult::Done => {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_for_point(pt);
                }
            }
        }
        MouseDownOutcome::OpenCustomColor(kind) => {
            open_custom_color_for_channel(hwnd, kind);
        }
        MouseDownOutcome::CloseWithCommit => {
            close_capture_overlay_with_reason("commit");
        }
        MouseDownOutcome::CloseWithCancel => {
            handle_toolbar_invoke(23);
        }
        MouseDownOutcome::Handled => {
            render_capture_overlay_frame();
            sync_shortcut_hint_for_current_state();
            update_capture_cursor_for_point(pt);
        }
    }
}

fn open_custom_color_for_channel(hwnd: HWND, kind: t3k_capture_markup::StylePopoverType) {
    let init_col = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .map(|g| {
            if kind == t3k_capture_markup::StylePopoverType::None {
                g.preferences.current_color
            } else {
                style_popover_active_color(&g, kind)
            }
        })
        .unwrap_or(t3k_capture_markup::MarkupColor::RED);
    if let Some(chosen) = open_native_color_dialog(hwnd, init_col)
        && let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
    {
        g.preferences.has_custom_color = true;
        g.preferences.custom_color = chosen;
        if kind == t3k_capture_markup::StylePopoverType::None {
            if g.active_tool == Some(MarkupTool::Magnifier) {
                g.preferences.current_magnifier_color = chosen;
            }
            g.preferences.current_color = chosen;
            g.preferences.commit_active_to_slots();
            self::input_handler::sync_selected_element_from_preferences(&mut g);
        } else {
            apply_color_to_style_channel(&mut g, kind, chosen, true);
        }
    }
    render_capture_overlay_frame();
    update_capture_cursor_now();
}

unsafe extern "system" fn capture_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if is_capture_overlay_active() {
        let pt_opt = matches!(
            msg,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP
        )
        .then(|| {
            let p = client_lparam_to_screen(hwnd, lparam);
            (p.x, p.y)
        });
        if let Some(collage_out) =
            collage_capture::try_handle_collage_window_msg(hwnd, msg, wparam, lparam, pt_opt)
        {
            collage_capture::execute_collage_outcome(hwnd, collage_out);
            if let Some(pt) = pt_opt {
                update_capture_cursor_for_point(pt);
            }
            return LRESULT(0);
        }
    }
    match msg {
        WM_APP_TRANSLATE_READY => {
            render_capture_overlay_frame();
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let modeless = MODELESS_PIN_ID.load(Ordering::Acquire) != 0;
            let size_hud_rect = INTERACTION_STATE.with(|s| s.borrow().last_size_hud.outer_rect);
            if modeless {
                let inside = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .is_some_and(|g| is_modeless_point_interactive(&g, size_hud_rect, (x, y)));
                if !inside {
                    return LRESULT(HTTRANSPARENT as isize);
                }
            } else if let Ok(g) = CaptureOverlayMultiMonitor::global().lock()
                && g.is_live_passthrough()
                && let Some(sel) = current_selection_rect(&g)
            {
                let pt_f = PointF::new(x as f32, y as f32);
                let side_rc = INTERACTION_STATE.with(|s| s.borrow().last_toolbar_layout.side_bar_rect);
                let in_chrome = g.scene.primary_toolbar_rect.contains_point(pt_f)
                    || g.scene.secondary_toolbar_rect.contains_point(pt_f)
                    || side_rc.contains_point(pt_f)
                    || g.active_popup.is_point_blocked(pt_f.x, pt_f.y)
                    || size_hud_rect.contains_point(pt_f);
                let inset = 10;
                if sel.width() > inset * 2
                    && sel.height() > inset * 2
                    && x > sel.left + inset
                    && x < sel.right - inset
                    && y > sel.top + inset
                    && y < sel.bottom - inset
                    && !in_chrome
                {
                    return LRESULT(HTTRANSPARENT as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ACCESSIBILITY_INVOKE_TOOLBAR => {
            let entered = TOOLBAR_INVOKE_IN_FLIGHT.with(|flag| {
                if flag.get() {
                    false
                } else {
                    flag.set(true);
                    true
                }
            });
            if !entered {
                return LRESULT(0);
            }
            struct ToolbarInvokeReentrancyReset;
            impl Drop for ToolbarInvokeReentrancyReset {
                fn drop(&mut self) {
                    TOOLBAR_INVOKE_IN_FLIGHT.with(|flag| flag.set(false));
                }
            }
            let _reentrancy_guard = ToolbarInvokeReentrancyReset;

            // 同步 SendMessageW 会抢先于已 PostMessageW 入队的鼠标事件执行；先排空待处理鼠标消息（<= 256 条）。
            const WM_MOUSE_FIRST: u32 = 0x0200;
            const WM_MOUSE_LAST: u32 = 0x020E;
            const MAX_DRAINED_MOUSE_MSGS: usize = 256;
            let mut pending = MSG::default();
            for _ in 0..MAX_DRAINED_MOUSE_MSGS {
                if !can_dispatch_toolbar_invoke(hwnd) {
                    return LRESULT(0);
                }
                if !unsafe {
                    PeekMessageW(
                        &mut pending,
                        Some(hwnd),
                        WM_MOUSE_FIRST,
                        WM_MOUSE_LAST,
                        PM_REMOVE,
                    )
                }
                .as_bool()
                {
                    break;
                }
                if !can_dispatch_toolbar_invoke(hwnd) {
                    return LRESULT(0);
                }
                unsafe {
                    let _ = TranslateMessage(&pending);
                    DispatchMessageW(&pending);
                }
            }
            if !can_dispatch_toolbar_invoke(hwnd) {
                return LRESULT(0);
            }
            handle_toolbar_invoke(wparam.0);
            LRESULT(0)
        }
        WM_IME_SETCONTEXT => {
            let mut next_lparam = lparam.0;
            if !current_allow_text_input() {
                next_lparam &= !((ISC_SHOWUICOMPOSITIONWINDOW | ISC_SHOWUIALLCANDIDATEWINDOW) as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(next_lparam)) }
        }
        WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION => {
            if !current_allow_text_input() {
                cancel_active_composition_if_any(hwnd);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_ENDCOMPOSITION | WM_IME_CHAR => {
            if !current_allow_text_input() {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let allow_text = current_allow_text_input();
            sync_capture_ime_state(hwnd, allow_text, false);
            let vk = resolve_capture_shortcut_vk(hwnd, wparam.0 as u16, lparam.0, allow_text);
            let outcome = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| dispatch_capture_keydown_for_state(&mut g, vk))
                .unwrap_or(KeyOutcome::Ignored);
            match outcome {
                KeyOutcome::CloseOverlay => {
                    let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
                    close_capture_overlay_with_reason("esc");
                    if modeless_pin != 0 {
                        finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
                    }
                }
                KeyOutcome::InvokeCommand(cmd_id) => handle_toolbar_invoke(cmd_id),
                KeyOutcome::ToggleHintExpand => {
                    toggle_shortcut_hint_expanded();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_now();
                }
                KeyOutcome::Redraw => {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_now();
                }
                KeyOutcome::Ignored => {}
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            if wparam.0 == VK_ESCAPE.0 as usize {
                let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
                close_capture_overlay_with_reason("esc");
                if modeless_pin != 0 {
                    finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
                }
                return LRESULT(0);
            }
            let handled = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .is_some_and(|mut g| dispatch_capture_char_for_state(&mut g, wparam.0 as u32));
            if handled {
                render_capture_overlay_frame();
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let mut cursor_pt = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut cursor_pt);
                }
                update_capture_cursor_for_point((cursor_pt.x, cursor_pt.y));
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ACTIVATE => {
            // 修复 @verifier #18 #6：模态截屏失活时安全自愈重夺焦点（系统取色框/另存为对话框激活时放行）
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE && is_capture_overlay_active() && !is_modal_system_dialog_active()
            {
                let other_hwnd = HWND(lparam.0 as *mut _);
                let owned = !other_hwnd.0.is_null()
                    && (other_hwnd == hwnd
                        || unsafe { GetWindow(other_hwnd, GW_OWNER) }.ok() == Some(hwnd));
                let should_reclaim = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .is_some_and(|g| g.should_reclaim_focus(owned, false));
                if should_reclaim {
                    let _ = crate::native_win::claim_modal_overlay_foreground(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == HOVER_MENU_TIMER_ID && is_capture_overlay_active() {
                let mut cur = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut cur);
                }
                let decision = INTERACTION_STATE.with(|s| {
                    let st = s.borrow();
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .map(|mut g| {
                            let mon = resolve_monitor_work_for_point(
                                (cur.x, cur.y),
                                &g.monitor_works,
                                g.virtual_bounds,
                            );
                            let (m, c) = if g.active_popup.is_open() {
                                let anc = if g.popup_anchor_rect.is_valid() {
                                    g.popup_anchor_rect
                                } else {
                                    st.last_toolbar_layout.secondary_rect
                                };
                                let (mr, cr, _) = layout_active_popup_full(&g, anc, mon);
                                (mr.into(), cr.map(Into::into))
                            } else {
                                (RectF::default(), None)
                            };
                            let popup_open = g.active_popup.is_open();
                            let dec = g.hover_menu.on_timer_tick(
                                PointF::new(cur.x as f32, cur.y as f32),
                                m,
                                c,
                                popup_open,
                                mon.dpi_scale,
                                now_epoch_ms(),
                            );
                            match dec {
                                HoverMenuDecision::OpenNow {
                                    target,
                                    anchor_rect,
                                    opened_by_hover,
                                } => {
                                    open_hover_menu_target(
                                        &mut g,
                                        target,
                                        anchor_rect,
                                        opened_by_hover,
                                    );
                                }
                                HoverMenuDecision::CloseNow => {
                                    g.close_all_popups(true);
                                }
                                _ => {}
                            }
                            dec
                        })
                        .unwrap_or(HoverMenuDecision::CancelTimer)
                });
                match decision {
                    HoverMenuDecision::ArmTimerMs(ms) => unsafe {
                        let _ = SetTimer(Some(hwnd), HOVER_MENU_TIMER_ID, ms.max(15), None);
                    },
                    HoverMenuDecision::CancelTimer
                    | HoverMenuDecision::OpenNow { .. }
                    | HoverMenuDecision::CloseNow => unsafe {
                        let _ = KillTimer(Some(hwnd), HOVER_MENU_TIMER_ID);
                    },
                    HoverMenuDecision::NoChange => {}
                }
                if matches!(
                    decision,
                    HoverMenuDecision::OpenNow { .. } | HoverMenuDecision::CloseNow
                ) {
                    render_capture_overlay_frame();
                    update_capture_cursor_now();
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_left_button_down(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(MouseDownOutcome::Handled)
            });
            dispatch_mouse_action_outcome(hwnd, outcome, (pt.x, pt.y));
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_left_button_double_click(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(DoubleClickOutcome::Ignored)
            });
            match outcome {
                DoubleClickOutcome::InvokeCommand(cmd_id) => handle_toolbar_invoke(cmd_id),
                DoubleClickOutcome::Redraw => {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_for_point((pt.x, pt.y));
                }
                DoubleClickOutcome::Ignored => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            update_shortcut_hint_cursor_fade((pt.x, pt.y));
            let hover_dec = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| {
                        let d = handle_mouse_move(&mut g, &mut st, (pt.x, pt.y));
                        let _ = g.on_pointer_move(pt.x, pt.y, now_epoch_ms() as f64);
                        d
                    })
                    .unwrap_or(HoverMenuDecision::NoChange)
            });
            match hover_dec {
                HoverMenuDecision::ArmTimerMs(ms) => unsafe {
                    let _ = SetTimer(Some(hwnd), HOVER_MENU_TIMER_ID, ms.max(15), None);
                },
                HoverMenuDecision::CancelTimer
                | HoverMenuDecision::OpenNow { .. }
                | HoverMenuDecision::CloseNow => unsafe {
                    let _ = KillTimer(Some(hwnd), HOVER_MENU_TIMER_ID);
                },
                HoverMenuDecision::NoChange => {}
            }
            let mut next_msg = MSG::default();
            let more_moves = unsafe {
                PeekMessageW(
                    &mut next_msg,
                    Some(hwnd),
                    WM_MOUSEMOVE,
                    WM_MOUSEMOVE,
                    PM_NOREMOVE,
                )
            }
            .as_bool();
            if !more_moves {
                render_capture_overlay_frame();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_left_button_up(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(MouseDownOutcome::Handled)
            });
            dispatch_mouse_action_outcome(hwnd, outcome, (pt.x, pt.y));
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_right_button_up(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(RightClickOutcome::CloseWithCancel)
            });
            match outcome {
                RightClickOutcome::Redraw => {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_for_point((pt.x, pt.y));
                }
                RightClickOutcome::InvokeCommand(cmd_id) => handle_toolbar_invoke(cmd_id),
                RightClickOutcome::CloseWithCancel => {
                    let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
                    close_capture_overlay_with_reason("cancel");
                    if modeless_pin != 0 {
                        finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let changed = INTERACTION_STATE.with(|s| {
                let st = s.borrow();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .is_some_and(|mut g| handle_middle_button_up(&mut g, &st, (pt.x, pt.y)))
            });
            if changed {
                render_capture_overlay_frame();
                update_capture_cursor_for_point((pt.x, pt.y));
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let delta = ((wparam.0 >> 16) as u16) as i16;
            let wx = (lparam.0 & 0xFFFF) as i16 as i32;
            let wy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let ctrl = (wparam.0 & 0x0008) != 0 || is_vk_down(VK_CONTROL.0);
            let shift = (wparam.0 & 0x0004) != 0 || is_vk_down(VK_SHIFT.0);
            INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    handle_mouse_wheel_with_mods(&mut g, &mut st, delta, (wx, wy), ctrl, shift);
                }
            });
            render_capture_overlay_frame();
            update_capture_cursor_now();
            LRESULT(0)
        }
        WM_CLOSE => {
            let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
            close_capture_overlay_with_reason("cancel");
            if modeless_pin != 0 {
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
            CAPTURE_PRESENTER.with(|c| *c.borrow_mut() = None);
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = unsafe { windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps) };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            }
            if is_capture_overlay_active() {
                render_capture_overlay_frame();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            CAPTURE_HWND.store(0, Ordering::Release);
            IME_SYNC_STATE.store(-1, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(super) fn sync_recording_shortcut_hint(rec_state: RecordState, sel_rect: RectI) {
    let ctx = match rec_state {
        RecordState::Paused => ShortcutHintContext::RecordingPaused,
        _ => ShortcutHintContext::Recording,
    };
    let mon = resolve_monitor_work_for_rect(sel_rect.to_rect_f(), &[], sel_rect);
    let work_i = RectI::new(
        mon.bounds.left as i32,
        mon.bounds.top as i32,
        mon.bounds.right as i32,
        mon.bounds.bottom as i32,
    );
    show_shortcut_hint_context(ctx, work_i, mon.dpi_scale, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_screen_selector::ScreenRect;

    #[test]
    fn modeless_httransparent_outside_and_interactive_inside() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        let _ = ov
            .selector
            .set_selection_clamped(ScreenRect::new(200, 200, 300, 200), 4);
        ov.scene.primary_toolbar_rect = RectF::new(200.0, 412.0, 620.0, 452.0);
        let size_hud = RectF::new(200.0, 160.0, 360.0, 194.0);

        assert!(is_modeless_point_interactive(&ov, size_hud, (300, 300)));
        assert!(is_modeless_point_interactive(&ov, size_hud, (300, 430)));
        assert!(is_modeless_point_interactive(&ov, size_hud, (250, 175)));
        assert!(!is_modeless_point_interactive(&ov, size_hud, (50, 50)));
        assert!(!is_modeless_point_interactive(&ov, size_hud, (1000, 800)));
    }

    #[test]
    fn export_image_pipeline_composes_translate_markup_beauty_and_watermark() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        let sel = RectI::new(100, 100, 300, 260);
        let base = ImageBuf::new_zeroed(200, 160, PixelFormat::Bgra8Straight).unwrap();
        let mut tr_img = ImageBuf::new_zeroed(200, 160, PixelFormat::Bgra8Straight).unwrap();
        tr_img.row_mut(10)[40..44].copy_from_slice(&[10, 200, 40, 255]);
        ov.translate_session = Some(crate::capture::inplace_translate_flow::TranslateSessionState {
            mode: InPlaceTranslateMode::Translated,
            rendered_translated: Some(tr_img),
            ..Default::default()
        });
        let mut rect_el = t3k_capture_markup::MarkupElement::new(0, MarkupTool::Rectangle);
        rect_el.start_pt = PointI::new(120, 120);
        rect_el.end_pt = PointI::new(180, 170);
        rect_el.color = t3k_capture_markup::MarkupColor::RED;
        ov.push_annotation(rect_el);
        ov.beauty_shell.enabled = true;
        ov.beauty_shell.padding = 16;
        ov.watermark_enabled = true;
        ov.watermark_config.text_template = "Tools3000".to_string();

        let exported = compose_capture_export_image(&ov, sel, base);
        // 美壳 padding=16 会将 200x160 扩大
        assert!(exported.width() > 200);
        assert!(exported.height() > 160);
    }

    #[test]
    fn modeless_pin_edit_expanded_canvas_composes_alpha_and_shifted_elements() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        let mut pin_img = ImageBuf::new_zeroed(100, 80, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..80 {
            let row = pin_img.row_mut(y);
            for x in 0..100 {
                let o = (x as usize) * 4;
                row[o..o + 4].copy_from_slice(&[30, 80, 220, 255]);
            }
        }
        let base_rc = RectI::new(200, 200, 300, 280);
        ov.begin_modeless_pin_edit(99, base_rc, pin_img);

        // 向外扩画布至 (160, 180) -> (340, 300) 即 180x120
        let expanded_sel = RectI::new(160, 180, 340, 300);
        let _ = ov
            .selector
            .set_selection_clamped(ScreenRect::new(160, 180, 180, 120), 4);
        let mut el = t3k_capture_markup::MarkupElement::new(0, MarkupTool::Rectangle);
        el.start_pt = PointI::new(170, 190);
        el.end_pt = PointI::new(220, 240);
        el.color = t3k_capture_markup::MarkupColor::GREEN;
        ov.push_annotation(el);

        let out = compose_modeless_pin_commit_image(&ov, expanded_sel).expect("expanded commit img");
        assert_eq!(out.width(), 180);
        assert_eq!(out.height(), 120);
        // 扩展外框角落未落图元像素为透明 alpha=0，原贴图中心保留 alpha=255
        assert_eq!(out.row(0)[3], 0);
        assert_eq!(out.row(60)[(90 * 4) + 3], 255);
    }

    #[test]
    fn capture_open_closed_notify_guard_is_strictly_paired_and_idempotent() {
        CAPTURE_OPEN_NOTIFIED.store(false, Ordering::Release);
        assert!(!try_claim_capture_closed_notify());
        for _ in 0..4 {
            assert!(try_claim_capture_opened_notify());
            assert!(!try_claim_capture_opened_notify());
            assert!(try_claim_capture_closed_notify());
            assert!(!try_claim_capture_closed_notify());
        }
    }

    #[test]
    fn inactive_overlay_ignores_escape_keydown_and_char_input() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        ov.active = false;
        assert_eq!(
            dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
            KeyOutcome::Ignored
        );
        assert!(!dispatch_capture_char_for_state(&mut ov, VK_ESCAPE.0 as u32));

        ov.active = true;
        assert_eq!(
            dispatch_capture_keydown_for_state(&mut ov, VK_ESCAPE.0),
            KeyOutcome::CloseOverlay
        );
    }

    #[test]
    fn resolve_capture_shortcut_vk_from_process_key_handles_imm_and_scancode() {
        // 1) 文本输入态透传 VK_PROCESSKEY，绝不篡改 IME 输入法键
        assert_eq!(
            resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0012_0001, b'E' as u32, true),
            VK_PROCESSKEY.0
        );
        // 2) 非文本态下优先采信 ImmGetVirtualKey 返回（含 L/R 修饰键归一化）
        assert_eq!(
            resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0, b'E' as u32, false),
            b'E' as u16
        );
        assert_eq!(
            resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0, VK_LSHIFT.0 as u32, false),
            VK_SHIFT.0
        );
        // 3) imm_vk 为 0 或 VK_PROCESSKEY 时回退 lParam 扫描码解析（scanCode 0x12 => 'E', 0x01 => Esc）
        assert_eq!(
            resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0012_0001, 0, false),
            b'E' as u16
        );
        assert_eq!(
            resolve_capture_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0001_0001, VK_PROCESSKEY.0 as u32, false),
            VK_ESCAPE.0
        );
        // 4) 非 VK_PROCESSKEY 直接透传原虚拟键
        assert_eq!(
            resolve_capture_shortcut_vk_from_process_key(b'R' as u16, 0, 0, false),
            b'R' as u16
        );
    }

    #[test]
    fn extract_selected_capture_image_returns_none_when_inactive_with_stale_selection() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        let _ = ov
            .selector
            .set_selection_clamped(ScreenRect::new(100, 100, 300, 200), 4);
        ov.frozen_canvas = None;
        ov.active = false;
        assert!(extract_selected_capture_image_from_state(&ov).is_none());

        ov.active = true;
        let (sel, img) = extract_selected_capture_image_from_state(&ov)
            .expect("active selection returns valid fallback buffer");
        assert_eq!(sel, RectI::new(100, 100, 400, 300));
        assert_eq!(img.width(), 300);
        assert_eq!(img.height(), 200);
    }
}

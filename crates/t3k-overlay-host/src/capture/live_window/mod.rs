//! P3 实时 Win32 原生多屏取景覆盖层与 HUD 协调总控 (`capture/live_window/mod.rs`)。

pub mod binding_popup;
pub mod clipboard_pack;
pub mod collage_capture;
pub mod cursor_policy;
pub mod drag_sprite;
pub mod gpu_freeze;
pub mod hover_menu;
pub mod hud_renderer;
pub mod hud_size;
pub mod hud_transient;
pub mod input_commands;
pub mod input_handler;
pub mod input_keyboard;
pub mod input_probe;
pub mod live_preview;
pub mod popover_customizer;
pub mod popover_dropdown;
pub mod popover_style;
pub mod popover_types;
pub mod popover_widgets;
pub mod popovers;
pub mod prefs_io;
pub mod record_dropdown_helpers;
pub mod scene_render;
pub mod screen_grab;
pub mod secondary_bar;
pub mod shortcut_hint;
pub mod standalone_session;
pub mod text_ime;
pub mod toolbar_dispatch;
pub mod toolbar_layout;
pub mod toolbar_render;
mod wndproc;

#[allow(unused_imports)]
pub use self::standalone_session::{
    begin_modeless_pin_edit_from_pin_id, begin_standalone_image_edit_live,
    begin_standalone_sidecar_edit_live, handle_ipc_edit_image_with_sidecar,
    handle_ipc_toolbar_config_changed,
};
#[allow(unused_imports)]
pub use self::toolbar_dispatch::handle_toolbar_invoke;
pub(crate) use self::toolbar_dispatch::{
    compose_capture_export_image, compose_modeless_pin_commit_image,
};
#[allow(unused_imports)]
pub use self::wndproc::{is_modeless_point_interactive, is_modeless_point_interactive_with_side};

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicIsize, AtomicU32, AtomicU64, Ordering};

use serde_json::json;
use t3k_capture_grab::history::CaptureRegionHistory;
use t3k_capture_grab::{OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{ActiveCapturePopup, MarkupTool};
use t3k_capture_record::RecordState;
use t3k_graphics::first_run_guide::{
    FirstRunGuideGateInput, FirstRunGuideTextWidths, compute_first_run_guide_layout,
    resolve_first_run_guide_labels, should_show_capture_first_run_guide,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI, should_use_frosted_backdrop};
use t3k_screen_selector::SelectorClientRole;
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::SetWindowRgn;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, MAPVK_VSC_TO_VK, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, ReleaseCapture, VK_CONTROL,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_PROCESSKEY, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
    VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::markup_d2d::clear_roi_bitmap_cache;
use crate::dcomp_presenter::{DCompPresenter, FlipModelDirtyTracker};
use crate::ipc_client::OverlayIpcClient;
use crate::layered_presenter::LayeredPresenter;
use crate::native_win::{
    apply_focus_assist_avoidance_rect, crop_image_buf, full_virtual_screen_rect, now_epoch_ms,
    to_wide_null, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::surface_host::{
    SurfacePresenterKind, UnifiedSurfacePresenter, mark_window_hidden, mark_window_visible,
};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

use self::hover_menu::HOVER_MENU_TIMER_ID;
use self::hud_renderer::{
    CaptureSceneRenderInput, clear_loupe_render_cache, compute_loupe_rect, draw_loupe_hud,
};
use self::hud_size::{SizeHudFullContext, SizeHudRenderContext, draw_size_hud_full_d2d};
use self::hud_transient::{
    CaptureTransientHudInput, CaptureTransientHudOutput, clear_transient_hud_cache,
    draw_capture_transient_huds_d2d,
};
use self::input_handler::{
    CaptureInteractionState, KeyOutcome, current_selection_rect, handle_char_input,
    handle_key_down_ex, is_vk_down, set_selection_rect,
};
use self::live_preview::build_live_preview_element;
use self::popovers::{draw_active_popup_d2d, layout_active_popup_full};
use self::prefs_io::{
    load_all_capture_prefs_into_overlay, save_all_capture_prefs_from_overlay,
};
use self::scene_render::{
    SceneRenderExtras, clear_toolbar_layout_cache, draw_capture_scene_full_d2d,
    solve_toolbar_layout_cached,
};
use self::screen_grab::{
    enumerate_monitor_topology, resolve_monitor_work_for_point, resolve_monitor_work_for_rect,
};
use self::shortcut_hint::{
    ShortcutAvoidPriority, ShortcutHintContext, ShortcutObstacle, current_shortcut_hint_rect,
    hide_shortcut_hint_window, show_shortcut_hint_context,
};
use self::toolbar_layout::{
    RecordToolbarExtras, ToolbarAvoidanceExtras, ToolbarExtraContext, ToolbarLayoutInput,
    load_toolbar_custom_config,
};
#[allow(unused_imports)]
use self::toolbar_layout::draw_dual_toolbar_ex_d2d as _;
use self::toolbar_render::{clear_toolbar_render_cache, draw_dual_toolbar_full_ex_d2d};
use self::wndproc::{
    apply_modeless_window_region, capture_overlay_wnd_proc, plan_modeless_window_region,
};

pub const CLASS_CAPTURE_OVERLAY: &str = "Tools3000_CaptureOverlay";
#[allow(dead_code)]
pub const CLASS_SHORTCUT_HINT_OVERLAY: &str = self::shortcut_hint::CLASS_SHORTCUT_HINT_OVERLAY;
pub const WM_ACCESSIBILITY_INVOKE_TOOLBAR: u32 = 0x804A;
pub(super) const WM_APP_TRANSLATE_READY: u32 = 0x8000 + 88;
pub(super) const MOUSE_KEY_LBUTTON: usize = 0x0001;

/// 16ms 常规动画定时器（Toast/徽章/弹簧/文本光标闪烁，空闲归零功耗，[1.3]）。
pub const RENDER_TIMER_ID: usize = 0x7301;
const RENDER_TIMER_INTERVAL_MS: u32 = 16;
/// 失焦自愈 20ms × 4 补偿定时器（[2.12]）。
pub(super) const FOCUS_RECLAIM_TIMER_ID: usize = 0x7302;
pub(super) const FOCUS_RECLAIM_INTERVAL_MS: u32 = 20;
pub(super) const FOCUS_RECLAIM_MAX_ATTEMPTS: u32 = 4;
/// QPC 自适应步调尾帧定时器（1~9ms 精准补绘停手尾帧，与 16ms 常规动画定时器物理隔离）。
pub(super) const PACING_TAIL_TIMER_ID: usize = 0x7303;
pub(super) static PACING_TAIL_TIMER_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(super) static CAPTURE_HWND: AtomicIsize = AtomicIsize::new(0);
/// Lock-free 覆盖层活跃镜像：用于 WndProc 同线程重入（如 Win32 `ImmSetCompositionWindow` / `SetWindowRgn` 同步派发消息）时避免 `Mutex::lock()` 自死锁。
pub(super) static CAPTURE_OVERLAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPTURE_EX_NOREDIR: AtomicBool = AtomicBool::new(false);
pub(super) static RECORDING_MODE_FLAG: AtomicBool = AtomicBool::new(false);
pub(super) static MODELESS_PIN_ID: AtomicU64 = AtomicU64::new(0);
static CLASSES_REGISTERED: AtomicBool = AtomicBool::new(false);
static REENTRANCY_GUARD: AtomicBool = AtomicBool::new(false);
static CAPTURE_OPEN_NOTIFIED: AtomicBool = AtomicBool::new(false);
pub(super) static RENDER_TIMER_ACTIVE: AtomicBool = AtomicBool::new(false);
/// `#110` 帧步调脏渲染需求标志 (`m_needsRender`)：允许高频鼠标/打字合批在 16ms 节拍统一冲刷。
pub(super) static NEEDS_RENDER: AtomicBool = AtomicBool::new(false);
pub(super) static FOCUS_RECLAIM_ATTEMPTS: AtomicU32 = AtomicU32::new(0);
/// `-1`: 未同步；`0`: 非文本态（IME 上下文解绑）；`1`: 文本编辑态（IME 上下文启用）。
pub(super) static IME_SYNC_STATE: AtomicI8 = AtomicI8::new(-1);

#[inline]
fn try_claim_capture_opened_notify() -> bool {
    !CAPTURE_OPEN_NOTIFIED.swap(true, Ordering::AcqRel)
}

#[inline]
fn try_claim_capture_closed_notify() -> bool {
    CAPTURE_OPEN_NOTIFIED.swap(false, Ordering::AcqRel)
}

#[inline]
pub(super) fn normalize_modifier_vk(vk: u16) -> u16 {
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

pub(super) fn cancel_active_composition_if_any(hwnd: HWND) {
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

pub(super) fn is_text_input_active(ov: &CaptureOverlayMultiMonitor) -> bool {
    ov.inline_text_edit.is_some()
        || ov.size_inline_edit.active
        || ov
            .text_replace_session
            .as_ref()
            .is_some_and(|s| s.active_index.is_some())
}

pub(super) fn current_allow_text_input() -> bool {
    CaptureOverlayMultiMonitor::global()
        .try_lock()
        .map(|g| is_text_input_active(&g))
        .unwrap_or_else(|_| IME_SYNC_STATE.load(Ordering::Acquire) == 1)
}

/// 三层 IME 防线第 1 层：非文本编辑态解绑窗口 IME 上下文，进入编辑态恢复 `IACE_DEFAULT`。
pub(super) fn sync_capture_ime_state(hwnd: HWND, allow_text_input: bool, force: bool) {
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

/// 纯函数：判定当前会话是否需要维持 16ms `RENDER_TIMER_ID`（[1.3] / #110 全部空闲立刻停表归零功耗）。
/// 包含悬停按钮等待渲染微晶 Tooltip / HoverMenu 倒计时态，确保悬停 Tooltip 准时显现且无多余空转。
pub fn should_run_render_timer(ov: &CaptureOverlayMultiMonitor, now_ms: u64) -> bool {
    if !ov.active {
        return false;
    }
    if NEEDS_RENDER.load(Ordering::Acquire) {
        return true;
    }
    let toast_active = !ov.loupe_toast_text.is_empty()
        && (ov.loupe_toast_until_ms == 0 || now_ms <= ov.loupe_toast_until_ms + 32);
    let badge_active = !ov.hierarchy_badge_text.is_empty()
        && (ov.hierarchy_badge_until_ms == 0 || now_ms <= ov.hierarchy_badge_until_ms + 360);
    let text_cursor_active = is_text_input_active(ov);
    let hover_menu_pending = ov.hover_menu.pending_open || ov.hover_menu.pending_close;
    let cursor_f = t3k_graphics::PointF::new(ov.cursor_pos.0 as f32, ov.cursor_pos.1 as f32);
    let cursor_on_toolbar = (ov.scene.primary_toolbar_rect.is_valid()
        && ov.scene.primary_toolbar_rect.contains_point(cursor_f))
        || (ov.scene.secondary_toolbar_rect.is_valid()
            && ov.scene.secondary_toolbar_rect.contains_point(cursor_f));
    let tooltip_pending = !ov.active_popup.is_open()
        && !ov.scene.dragging
        && !ov.is_adjusting_selection
        && cursor_on_toolbar
        && ov.scene.active_popups.last_tooltip_rect.is_none();
    toast_active
        || badge_active
        || ov.spring_animator.active
        || text_cursor_active
        || hover_menu_pending
        || tooltip_pending
        || ov.prefs_dirty
}

/// 按需启停 16ms `RENDER_TIMER_ID`。
pub(super) fn sync_render_timer(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        RENDER_TIMER_ACTIVE.store(false, Ordering::Release);
        return;
    }
    let now = now_epoch_ms();
    let want = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .is_some_and(|g| should_run_render_timer(&g, now));
    let running = RENDER_TIMER_ACTIVE.load(Ordering::Acquire);
    if want && !running {
        unsafe {
            let _ = SetTimer(Some(hwnd), RENDER_TIMER_ID, RENDER_TIMER_INTERVAL_MS, None);
        }
        RENDER_TIMER_ACTIVE.store(true, Ordering::Release);
    } else if !want && running {
        unsafe {
            let _ = KillTimer(Some(hwnd), RENDER_TIMER_ID);
        }
        RENDER_TIMER_ACTIVE.store(false, Ordering::Release);
    }
}

/// 三层 IME 防线第 3 层：非文本态收到 `VK_PROCESSKEY (0xE5)` 时还原真实虚拟键。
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

pub(super) fn resolve_capture_shortcut_vk(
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
    pub(super) static CAPTURE_PRESENTER: RefCell<Option<UnifiedSurfacePresenter>> = const { RefCell::new(None) };
    pub(super) static INTERACTION_STATE: RefCell<CaptureInteractionState> = RefCell::new(CaptureInteractionState::default());
    pub(super) static TOOLBAR_INVOKE_IN_FLIGHT: Cell<bool> = const { Cell::new(false) };
    pub(super) static LAST_SPRING_TICK_MS: Cell<u64> = const { Cell::new(0) };
    pub(super) static DCOMP_PRESENTED_ONCE: Cell<bool> = const { Cell::new(false) };
    pub(super) static LAYERED_PRESENTED_ONCE: Cell<bool> = const { Cell::new(false) };
    pub(super) static CAPTURE_FLIP_DIRTY_TRACKER: RefCell<FlipModelDirtyTracker> = const { RefCell::new(FlipModelDirtyTracker::new()) };
}

pub use self::drag_sprite::{
    build_capture_viewport_dirty_plan, compute_inline_text_dirty_rect,
    resolve_capture_transparent_per_pixel,
};
pub(crate) use self::drag_sprite::{PENDING_DIRTY_RECT, PENDING_FORCE_FULL_DIRTY};
use self::drag_sprite::rect_f_intersects_padded;

/// 合并并登记一次按需重绘（1:1 QPC 刷新率自适应步调 + 活跃拖拽零饿死直绘）。
pub(super) fn request_capture_redraw(hwnd: HWND, dirty_screen_rect: Option<RectI>) {
    drag_sprite::record_pending_capture_dirty(dirty_screen_rect);
    NEEDS_RENDER.store(true, Ordering::Release);
    let cursor_pt = CaptureOverlayMultiMonitor::global()
        .try_lock()
        .ok()
        .map(|g| g.cursor_pos);
    match drag_sprite::decide_capture_frame_pacing(hwnd, cursor_pt, false) {
        None => {
            if PACING_TAIL_TIMER_ACTIVE.swap(false, Ordering::AcqRel) && !hwnd.0.is_null() {
                unsafe {
                    let _ = KillTimer(Some(hwnd), PACING_TAIL_TIMER_ID);
                }
            }
            flush_pending_capture_render();
        }
        Some(delay_ms) => {
            if !PACING_TAIL_TIMER_ACTIVE.swap(true, Ordering::AcqRel) && !hwnd.0.is_null() {
                unsafe {
                    let _ = SetTimer(Some(hwnd), PACING_TAIL_TIMER_ID, delay_ms.max(1), None);
                }
            }
        }
    }
}

/// 冲刷已合批的 `NEEDS_RENDER` 与局部脏区，提交单帧呈现。
pub(super) fn flush_pending_capture_render() {
    if !NEEDS_RENDER.swap(false, Ordering::AcqRel) {
        return;
    }
    let effective = drag_sprite::take_pending_capture_dirty();
    render_capture_overlay_frame_with_dirty(effective);
}

#[inline]
pub(crate) fn is_capture_overlay_active() -> bool {
    CaptureOverlayMultiMonitor::global()
        .try_lock()
        .map(|g| g.active)
        .unwrap_or_else(|_| CAPTURE_OVERLAY_ACTIVE.load(Ordering::Acquire))
}

#[inline]
#[allow(dead_code)]
fn dispatch_capture_keydown_for_state(ov: &mut CaptureOverlayMultiMonitor, vk: u16) -> KeyOutcome {
    if !ov.active {
        return KeyOutcome::Ignored;
    }
    let mut dummy = CaptureInteractionState::default();
    handle_key_down_ex(
        ov,
        &mut dummy,
        vk,
        is_vk_down(VK_CONTROL.0),
        is_vk_down(VK_SHIFT.0),
        is_vk_down(VK_MENU.0),
        false,
        false,
    )
}

#[inline]
pub(super) fn dispatch_capture_char_for_state(ov: &mut CaptureOverlayMultiMonitor, ch_u32: u32) -> bool {
    if !ov.active {
        return false;
    }
    handle_char_input(ov, ch_u32)
}

#[inline]
pub(super) fn can_dispatch_toolbar_invoke(hwnd: HWND) -> bool {
    !hwnd.0.is_null()
        && unsafe { IsWindow(Some(hwnd)) }.as_bool()
        && CAPTURE_HWND.load(Ordering::Acquire) == hwnd.0 as isize
        && is_capture_overlay_active()
}

pub(super) struct ReentrancyGuard;
impl ReentrancyGuard {
    pub(super) fn try_enter() -> Option<Self> {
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

pub(super) fn ensure_capture_class_registered()
-> Result<windows::Win32::Foundation::HINSTANCE, String> {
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

pub(super) fn create_or_recreate_capture_hwnd(
    hinst: windows::Win32::Foundation::HINSTANCE,
    bounds: RectI,
    prefer_dcomp: bool,
) -> Result<HWND, String> {
    // 窗口物理尺寸应用防专注助手避让（单屏打破全屏独占判定），但冻屏画布与 virtual_bounds 保持完整物理屏！
    let win_rect = apply_focus_assist_avoidance_rect(bounds);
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
                win_rect.left,
                win_rect.top,
                win_rect.width(),
                win_rect.height(),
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
            win_rect.left,
            win_rect.top,
            win_rect.width().max(1),
            win_rect.height().max(1),
            None,
            None,
            Some(hinst),
            Some(null_mut()),
        )
    }
    .map_err(|e| format!("CreateWindowExW(CaptureOverlay) failed: {e}"))?;

    CAPTURE_HWND.store(hwnd.0 as isize, Ordering::Release);
    CAPTURE_EX_NOREDIR.store(prefer_dcomp, Ordering::Release);
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    Ok(hwnd)
}

pub(super) fn ensure_presenter_for_capture(hwnd: HWND, bounds: RectI, transparent_per_pixel: bool) {
    let win_rect = apply_focus_assist_avoidance_rect(bounds);
    CAPTURE_PRESENTER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(pres) = slot.as_mut() {
            match pres {
                UnifiedSurfacePresenter::DComp(dc)
                    if dc.is_transparent_per_pixel() == transparent_per_pixel =>
                {
                    let prev_sz = dc.size();
                    let next_w = win_rect.width().max(1) as u32;
                    let next_h = win_rect.height().max(1) as u32;
                    let _ = dc.resize(next_w, next_h, 96);
                    if prev_sz != (next_w, next_h) {
                        DCOMP_PRESENTED_ONCE.with(|c| c.set(false));
                        CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
                    }
                    return;
                }
                UnifiedSurfacePresenter::Layered(_) => return,
                UnifiedSurfacePresenter::DComp(_) => {
                    // 透明直通模式切换（冻屏 IGNORE <-> 录屏/非模态 PREMULTIPLIED）必须重建交换链
                    *slot = None;
                    DCOMP_PRESENTED_ONCE.with(|c| c.set(false));
                    CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
                }
            }
        }
        let negotiated = UnifiedSurfacePresenter::negotiate_for_hwnd(
            hwnd,
            win_rect.width().max(1) as u32,
            win_rect.height().max(1) as u32,
            96,
            transparent_per_pixel,
        );
        DCOMP_PRESENTED_ONCE.with(|c| c.set(false));
        CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
        *slot = Some(negotiated);
    });
}

use self::wndproc::{
    capture_safe_previous_foreground, is_foreground_fullscreen_app, restore_previous_foreground,
};

#[inline]
fn sync_keycast_frozen_visibility(hidden: bool) {
    crate::overlays::keycast_overlay::set_capture_frozen_hidden(hidden);
}

/// 在主消息泵线程上显示截屏或录屏取景覆盖层 + 联动 HUD 快捷键提示卡。
pub fn show_capture_overlay_live(is_recording: bool) -> Result<(), String> {
    show_capture_overlay_live_for_role(is_recording, false)
}

/// 在主消息泵线程上按显式角色（截屏 / 录屏 / 独立 OCR）显示取景覆盖层。
pub fn show_capture_overlay_live_for_role(is_recording: bool, is_ocr: bool) -> Result<(), String> {
    let Some(_guard) = ReentrancyGuard::try_enter() else {
        return Ok(());
    };
    let hinst = ensure_capture_class_registered()?;
    let prev_hwnd_raw = CAPTURE_HWND.load(Ordering::Acquire) as usize;
    let prev_fg = capture_safe_previous_foreground(prev_hwnd_raw);

    // 读取运行期配置，检查全屏免打扰 (`/capture/autoBypassFullscreen`, [2.12])
    let cfg_root = self::prefs_io::load_capture_config_root();
    let cfg_store = t3k_config::ConfigStore::from_value(cfg_root);
    let pre_prefs = self::prefs_io::load_runtime_prefs_from_config(&cfg_store);
    if pre_prefs.auto_bypass_fullscreen
        && prev_fg != 0
        && is_foreground_fullscreen_app(HWND(prev_fg as *mut _), HWND(prev_hwnd_raw as *mut _))
    {
        t3k_logging::t3k_info!("[Capture] autoBypassFullscreen 生效：前台全屏独占，跳过截屏唤醒");
        return Ok(());
    }

    RECORDING_MODE_FLAG.store(is_recording, Ordering::Release);
    MODELESS_PIN_ID.store(0, Ordering::Release);

    let startup_t0 = std::time::Instant::now();
    // 冻屏严格使用完整物理虚拟桌面（彻底消灭 HDR vw-1 静默丢帧与边缘 1px 假灰，[2.7] / [1.5]）
    let full_bounds = full_virtual_screen_rect();
    let topology = enumerate_monitor_topology(full_bounds);

    if prev_hwnd_raw != 0 {
        let prev_h = HWND(prev_hwnd_raw as *mut _);
        // 仅当旧覆盖层确实处于可见态时隐藏并同步 DWM；已隐藏态直接跳过，省去 16.7ms 冗余 VSync 等待！
        if unsafe { IsWindowVisible(prev_h).as_bool() } {
            unsafe {
                let _ = ShowWindow(prev_h, SW_HIDE);
                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
            }
        }
    }

    sync_keycast_frozen_visibility(!is_recording);
    let freeze_out = self::gpu_freeze::capture_frozen_for_session(is_recording, full_bounds, &topology);
    let has_frozen_source = freeze_out.canvas.is_some() || freeze_out.used_gpu_zero_copy;

    let presenter_t0 = std::time::Instant::now();
    let already_layered = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
    });
    let prefer_dcomp = DCompPresenter::should_prefer_dcomp() && !already_layered;
    let transparent_per_pixel =
        resolve_capture_transparent_per_pixel(is_recording, false) || !has_frozen_source;
    let mut cap_hwnd = create_or_recreate_capture_hwnd(hinst, full_bounds, prefer_dcomp)?;
    ensure_presenter_for_capture(cap_hwnd, full_bounds, transparent_per_pixel);

    let fell_back_to_layered = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
    });
    if prefer_dcomp && fell_back_to_layered {
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, full_bounds, false)?;
        CAPTURE_PRESENTER.with(|c| {
            *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(
                cap_hwnd,
            )));
        });
    }
    let effective_layered = !prefer_dcomp || fell_back_to_layered;
    let initial_canvas = if effective_layered && freeze_out.used_gpu_zero_copy {
        let cpu_img = self::gpu_freeze::materialize_active_gpu_to_image_buf();
        self::gpu_freeze::clear_active_gpu_frozen();
        cpu_img
    } else {
        freeze_out.canvas
    };

    let (tb_order, tb_hidden) = load_toolbar_custom_config();
    let mut cur_pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut cur_pt) };
    let cur_phys_dpi = topology.physical_dpi_scale_for_point((cur_pt.x, cur_pt.y));

    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.hwnd_raw = cap_hwnd.0 as usize;
        guard.prev_foreground_hwnd = prev_fg;
        let role = if is_recording {
            SelectorClientRole::Recording
        } else if is_ocr {
            SelectorClientRole::Ocr
        } else {
            SelectorClientRole::Screenshot
        };
        guard.begin_session(
            role,
            full_bounds,
            &topology.monitor_rects,
            &topology.effective_scales,
            initial_canvas,
        );
        guard.monitor_works = topology.monitor_works.clone();
        guard.monitor_topology = Some(topology.clone());
        guard.hdr_displays = freeze_out.hdr_displays;
        guard.toolbar_order = tb_order;
        guard.toolbar_hidden = tb_hidden;
        guard.cursor_pos = (cur_pt.x, cur_pt.y);
        guard.scene.current_cursor = (cur_pt.x, cur_pt.y);
        guard.scene.dpi_scale = cur_phys_dpi.clamp(1.0, 4.0);
        guard.scene.mode = if is_recording {
            OverlayModeKind::RecordRegion
        } else {
            OverlayModeKind::Screenshot
        };
        guard.scene.drag_start = (0, 0);
        guard.scene.drag_end = (0, 0);
        guard.scene.primary_toolbar_rect = RectF::default();
        guard.scene.secondary_toolbar_rect = RectF::default();

        // 全量加载标注/美壳/SizeHUD/十字线/自定义快捷键等全部配置（[3.3]）
        load_all_capture_prefs_into_overlay(&mut guard, true);

        // 启动 WindowElementDetector 真实 Z-Order 快照 + 后台 MTA 异步探测会话（[2.1]）
        let frozen_arc = guard.frozen_canvas.clone();
        guard.detector.begin_live_session(
            vec![cap_hwnd.0 as u64],
            (full_bounds.left, full_bounds.top),
            (full_bounds.width(), full_bounds.height()),
            frozen_arc,
        );

        // 首次引导胶囊门控（[3.11]）
        let show_guide = should_show_capture_first_run_guide(&FirstRunGuideGateInput {
            is_screenshot_mode: !is_recording,
            is_editing_pinned: false,
            is_long_image_mode: false,
            history_mode: false,
            modeless_pin_edit: false,
            has_image_callback: false,
            has_initial_region: false,
            auto_apply_last_region: guard.runtime_prefs.auto_apply_last_region,
            suppress_first_run_guide: false,
            micro_guide_should_show: !guard.runtime_prefs.first_run_guide_dismissed,
        });
        guard.first_run_guide.active_in_session = show_guide;

        // `/capture/autoApplyLastRegion`：若启用且存在历史选区，自动恢复最近一条（[2.6]）
        if !is_recording && guard.runtime_prefs.auto_apply_last_region {
            let primary = topology
                .monitors
                .iter()
                .find(|m| m.is_primary)
                .map(|m| m.monitor_rect);
            if let Ok(mut rh) = CaptureRegionHistory::global().lock() {
                rh.reset_cursor();
                if let Some((rc, _)) = rh.step_older(full_bounds, primary) {
                    set_selection_rect(&mut guard, rc);
                    guard.first_run_guide.active_in_session = false;
                }
            }
        }
    }
    CAPTURE_OVERLAY_ACTIVE.store(true, Ordering::Release);

    INTERACTION_STATE.with(|s| {
        *s.borrow_mut() = CaptureInteractionState::default();
    });
    LAST_SPRING_TICK_MS.with(|c| c.set(now_epoch_ms()));

    let presenter_ms = presenter_t0.elapsed().as_secs_f64() * 1000.0;
    let first_frame_t0 = std::time::Instant::now();
    render_capture_overlay_frame();
    let first_frame_ms = first_frame_t0.elapsed().as_secs_f64() * 1000.0;
    let downgraded_during_first_frame = prefer_dcomp
        && CAPTURE_PRESENTER.with(|c| {
            c.borrow()
                .as_ref()
                .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
        });
    if downgraded_during_first_frame {
        if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
            let _ = self::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut guard);
        }
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, full_bounds, false)?;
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
    sync_render_timer(cap_hwnd);
    if freeze_out.used_gpu_zero_copy && !effective_layered && !downgraded_during_first_frame {
        unsafe {
            let _ = SetTimer(
                Some(cap_hwnd),
                self::gpu_freeze::GPU_MATERIALIZE_TIMER_ID,
                self::gpu_freeze::GPU_MATERIALIZE_DELAY_MS,
                None,
            );
        }
    }
    t3k_logging::t3k_info!(
        "[PERF] CaptureOverlay startup: backend={} freeze={:.2}ms presenter={:.2}ms first_frame={:.2}ms total={:.2}ms",
        freeze_out.backend_label,
        freeze_out.freeze_ms,
        presenter_ms,
        first_frame_ms,
        startup_t0.elapsed().as_secs_f64() * 1000.0
    );

    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
        sp.sync_capture_modal_visible(true);
    }

    let ts = now_epoch_ms();
    mark_window_visible(
        "capture_overlay",
        cap_hwnd,
        full_bounds.width(),
        full_bounds.height(),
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

/// `#464` 进入非模态贴图二次标注（自动升级走 `prepare_pin_reedit_payload` 恢复干净底图与全部矢量）。
pub fn begin_modeless_pin_edit_live(
    pin_id: u64,
    pin_rect: RectI,
    pin_image: ImageBuf,
) -> Result<(), String> {
    begin_modeless_pin_edit_from_pin_id(pin_id, Some(pin_rect), Some(pin_image))
}

/// 原子隐藏截屏/录屏取景覆盖层与联动 HUD 卡片（清理全部定时器、GPU 缓存与安全还焦原前台）。
pub fn hide_capture_overlay_live() {
    close_capture_overlay_with_reason("cancel");
}

pub fn close_capture_overlay_with_reason(reason: &str) {
    sync_keycast_frozen_visibility(false);
    self::text_ime::reset_ime_transient_state();
    self::popover_customizer::cancel_customizer_drag();

    let (prev_fg, should_restore_fg) = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .map(|mut guard| {
            if guard.prefs_dirty {
                let _ = save_all_capture_prefs_from_overlay(&guard);
                guard.prefs_dirty = false;
            }
            let fg = guard.prev_foreground_hwnd;
            let was_modal = !guard.is_modeless_session();
            guard.prev_foreground_hwnd = 0;
            guard.close();
            (fg, was_modal)
        })
        .unwrap_or((0, false));
    CAPTURE_OVERLAY_ACTIVE.store(false, Ordering::Release);

    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
        sp.sync_capture_modal_visible(false);
    }
    if let Ok(mut toast) = crate::overlays::toast_and_queue::global_toast_overlay().try_lock() {
        toast.set_capture_active(false);
    }
    if let Ok(mut pq) = crate::overlays::toast_and_queue::global_paste_queue_overlay().try_lock() {
        pq.set_capture_active(false);
    }
    MODELESS_PIN_ID.store(0, Ordering::Release);
    RENDER_TIMER_ACTIVE.store(false, Ordering::Release);
    PACING_TAIL_TIMER_ACTIVE.store(false, Ordering::Release);
    NEEDS_RENDER.store(false, Ordering::Release);
    FOCUS_RECLAIM_ATTEMPTS.store(0, Ordering::Release);
    DCOMP_PRESENTED_ONCE.with(|c| c.set(false));
    LAYERED_PRESENTED_ONCE.with(|c| c.set(false));
    CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
    binding_popup::close_binding_popup();
    drag_sprite::reset_capture_drag_perf_state();
    clear_toolbar_render_cache();

    if try_claim_capture_closed_notify() && OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "capture.closed",
            json!({ "reason": reason }),
        );
    }
    hide_shortcut_hint_window();

    // 释放全部会话级 GPU/D2D/布局缓存（[1.5]）
    clear_loupe_render_cache();
    clear_transient_hud_cache();
    clear_roi_bitmap_cache();
    clear_toolbar_layout_cache();
    scene_render::clear_modeless_base_bitmap_cache();
    wndproc::reset_modeless_region_cache();
    popover_widgets::clear_capture_frosted_backdrop();
    crate::render::d2d::clear_render_caches();
    CAPTURE_PRESENTER.with(|c| {
        *c.borrow_mut() = None;
    });

    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    INTERACTION_STATE.with(|s| {
        *s.borrow_mut() = CaptureInteractionState::default();
    });
    if cap_raw != 0 {
        let h = HWND(cap_raw as *mut _);
        unsafe {
            let _ = KillTimer(Some(h), HOVER_MENU_TIMER_ID);
            let _ = KillTimer(Some(h), RENDER_TIMER_ID);
            let _ = KillTimer(Some(h), PACING_TAIL_TIMER_ID);
            let _ = KillTimer(Some(h), FOCUS_RECLAIM_TIMER_ID);
            let _ = KillTimer(Some(h), self::gpu_freeze::GPU_MATERIALIZE_TIMER_ID);
            let _ = SetWindowRgn(h, None, false);
        }
        if unsafe { GetCapture() } == h {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        mark_window_hidden("capture_overlay", h, now_epoch_ms());
    }

    if should_restore_fg && prev_fg != 0 {
        restore_previous_foreground(prev_fg);
    }

    // L1 轻冷回收：立刻归还大块单窗显存并 Trim，但保活 SharedGpuContext 设备壳，杜绝下次 F1 重建 GPU 设备！
    if crate::surface_host::visible_window_count() == 0
        && crate::capture::pin_windows::live_pin_count() == 0
    {
        crate::surface_host::on_window_hidden_l1_surface_trim();
    }
}

pub use self::toolbar_dispatch::show_recording_overlay_with_scope;

/// 软联动切换截屏取景态为录屏 LivePassthrough 透明取景框。
pub fn switch_capture_to_recording_live() -> Result<(), String> {
    sync_keycast_frozen_visibility(false);
    RECORDING_MODE_FLAG.store(true, Ordering::Release);
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.switch_to_recording_live_passthrough()?;
        guard.scene.mode = OverlayModeKind::RecordRegion;
        guard.active_tool = None;
        guard.selected_element_id = None;
        guard.first_run_guide.active_in_session = false;
        guard.hover_menu.reset();
        guard.close_all_popups(true);
        self::prefs_io::load_recording_setup_from_config(&mut guard);
    }
    INTERACTION_STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.pressed_toolbar_cmd = None;
    });
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw != 0 {
        let h = HWND(cap_raw as *mut _);
        unsafe {
            let _ = KillTimer(Some(h), HOVER_MENU_TIMER_ID);
        }
        // 从不透明冻屏截屏切至 LivePassthrough 录屏时，升级为 PREMULTIPLIED 透明合成链
        let bounds = CaptureOverlayMultiMonitor::global()
            .lock()
            .ok()
            .map(|g| g.virtual_bounds)
            .unwrap_or_else(full_virtual_screen_rect);
        ensure_presenter_for_capture(h, bounds, true);
    }
    clear_toolbar_layout_cache();
    render_capture_overlay_frame();
    sync_shortcut_hint_for_current_state();
    Ok(())
}

/// 进程退场清理全部实时原生句柄。
pub fn destroy_live_capture_windows() {
    binding_popup::close_binding_popup();
    drag_sprite::reset_capture_drag_perf_state();
    clear_toolbar_render_cache();
    clear_loupe_render_cache();
    clear_transient_hud_cache();
    clear_roi_bitmap_cache();
    clear_toolbar_layout_cache();
    scene_render::clear_modeless_base_bitmap_cache();
    wndproc::reset_modeless_region_cache();
    popover_widgets::clear_capture_frosted_backdrop();
    crate::render::d2d::clear_render_caches();
    CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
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
        let mon = if let Some(ref topo) = guard.monitor_topology {
            topo.resolve_work_area_for_point(guard.cursor_pos, guard.virtual_bounds)
        } else {
            resolve_monitor_work_for_point(guard.cursor_pos, &guard.monitor_works, guard.virtual_bounds)
        };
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
        if guard.scene.size_hud_rect.is_valid() {
            obstacles.push(ShortcutObstacle {
                rect: guard.scene.size_hud_rect,
                priority: ShortcutAvoidPriority::Hard,
            });
        }
        if guard.scene.loupe_hud_rect.is_valid() {
            obstacles.push(ShortcutObstacle {
                rect: guard.scene.loupe_hud_rect,
                priority: ShortcutAvoidPriority::Hard,
            });
        }
        INTERACTION_STATE.with(|s| {
            let side = s.borrow().last_toolbar_layout.side_bar_rect;
            if side.is_valid() {
                obstacles.push(ShortcutObstacle {
                    rect: side,
                    priority: ShortcutAvoidPriority::Hard,
                });
            }
        });
        guard.active_popup.for_each_active_popup_rect(|pr| {
            let rf: RectF = pr.into();
            if rf.is_valid() {
                obstacles.push(ShortcutObstacle {
                    rect: rf,
                    priority: ShortcutAvoidPriority::Hard,
                });
            }
        });
        (ctx, work_i, mon.dpi_scale, obstacles)
    };
    show_shortcut_hint_context(snapshot.0, snapshot.1, snapshot.2, &snapshot.3);
}

pub(super) fn render_capture_overlay_frame() {
    render_capture_overlay_frame_with_dirty(None);
}

pub(super) fn render_capture_overlay_frame_with_dirty(dirty_screen_rect: Option<RectI>) {
    // 严格在渲染开始前记录 QPC 帧时间戳，杜绝将单帧 GPU/D2D 渲染耗时串行叠加进下一帧冷却期！
    drag_sprite::mark_capture_frame_start();
    NEEDS_RENDER.store(false, Ordering::Release);
    drag_sprite::clear_pending_capture_dirty();
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw == 0 {
        return;
    }

    let snap_hub = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let fstyle = OverlayThemeHub::global().current_floating_style();
    let material = to_graphics_material(snap_hub.surface_material);
    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let shortcut_hint_rc = current_shortcut_hint_rect();
    let prev_size_hud_rc = INTERACTION_STATE.with(|s| s.borrow().last_size_hud.outer_rect);

    let (
        bounds,
        sel,
        snap_rect,
        smoothed_snap_rect,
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
        dragging_select_initial,
        is_adjusting_sel,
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
        physical_dpi_scale,
        toolbar_layout,
        popup_anchor,
        (prefs, next_number_value),
        active_popup_rects,
        is_long_canvas,
        long_canvas_scroll_y,
        long_canvas_zoom,
        history_recall_active,
        history_recall_index,
        history_total,
        first_run_guide_snap,
        runtime_granularity,
        runtime_after_action,
        lifecycle,
    ) = {
        let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() else {
            return;
        };
        if !guard.active {
            return;
        }
        let bounds = guard.virtual_bounds;
        let sel = current_selection_rect(&guard);
        let cursor_mon = if let Some(ref topo) = guard.monitor_topology {
            topo.resolve_work_area_for_point(guard.cursor_pos, bounds)
        } else {
            resolve_monitor_work_for_point(guard.cursor_pos, &guard.monitor_works, bounds)
        };
        let sel_mon = if let Some(s) = sel.or(guard.hovered_snap_rect) {
            if let Some(ref topo) = guard.monitor_topology {
                topo.resolve_work_area_for_rect(s.to_rect_f(), bounds)
            } else {
                resolve_monitor_work_for_rect(s.to_rect_f(), &guard.monitor_works, bounds)
            }
        } else {
            cursor_mon
        };
        let physical_dpi = if let Some(ref topo) = guard.monitor_topology {
            if let Some(s) = sel {
                topo.physical_dpi_scale_for_rect(s.to_rect_f())
            } else {
                topo.physical_dpi_scale_for_point(guard.cursor_pos)
            }
        } else {
            guard.scene.dpi_scale.clamp(1.0, 4.0)
        };
        guard.scene.dpi_scale = physical_dpi.clamp(1.0, 4.0);

        // 计算首次引导胶囊实时几何（Selecting 态顶部居中）
        if guard.first_run_guide.active_in_session
            && guard.scene.lifecycle == OverlayLifecycleState::Selecting
            && !guard.scene.dragging
        {
            let widths = FirstRunGuideTextWidths::scaled(cursor_mon.dpi_scale.clamp(1.0, 5.0));
            compute_first_run_guide_layout(
                cursor_mon.bounds,
                cursor_mon.dpi_scale.clamp(1.0, 5.0),
                &widths,
                &mut guard.first_run_guide,
            );
        }

        let is_modeless = guard.is_modeless_session();
        let ui_prefs = guard.effective_preferences_for_ui().into_owned();
        let next_number_value = guard
            .document
            .peek_next_number_for(ui_prefs.current_number_format);
        let toolbar_layout = if let Some(s) = sel
            && !guard.scene.dragging
        {
            let layout = solve_toolbar_layout_cached(
                &ToolbarLayoutInput {
                    selection: s,
                    mode: guard.scene.mode,
                    lifecycle: guard.scene.lifecycle,
                    active_tool: guard.active_tool,
                    prefs: &ui_prefs,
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
                    is_modeless,
                    record_mic_label: &guard.record_mic_device_label,
                },
                ToolbarAvoidanceExtras {
                    size_hud_rect: prev_size_hud_rc,
                    shortcut_hint_rect: shortcut_hint_rc.is_valid().then_some(shortcut_hint_rc),
                    show_shortcut_hints: shortcut_hint_rc.is_valid(),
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

        // [1.8] 在绘制 SizeHUD 前先预布局全部活跃弹层（含级联子菜单）矩形，供 SizeHUD 精准避让！
        let mut active_popup_rects: Vec<RectF> = Vec::new();
        if guard.active_popup.is_open() {
            let (main_pr, child_pr, _) = layout_active_popup_full(&guard, popup_anchor, sel_mon);
            let main_rf: RectF = main_pr.into();
            if main_rf.is_valid() {
                active_popup_rects.push(main_rf);
            }
            if let Some(cpr) = child_pr {
                let crf: RectF = cpr.into();
                if crf.is_valid() {
                    active_popup_rects.push(crf);
                }
            }
        }

        let mut live_elements = guard.document.elements().to_vec();
        let shift_down = is_vk_down(VK_SHIFT.0);
        INTERACTION_STATE.with(|s| {
            let st = s.borrow();
            if let Some(draft) = build_live_preview_element(&guard, &st, shift_down) {
                live_elements.push(draft);
            }
        });

        let smoothed_snap = guard
            .spring_animator
            .initialized
            .then_some(guard.spring_animator.current)
            .filter(|r| r.is_valid());

        (
            bounds,
            sel,
            guard.hovered_snap_rect,
            smoothed_snap,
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
            is_modeless,
            guard.modeless_base_rect,
            guard.scene.dragging,
            guard.is_adjusting_selection,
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
            physical_dpi,
            toolbar_layout,
            popup_anchor,
            (ui_prefs, next_number_value),
            active_popup_rects,
            guard.is_long_canvas_session,
            guard.long_canvas_scroll_y,
            guard.long_canvas_zoom,
            guard.history_recall_active,
            guard.history_recall_index,
            guard.history_total_count,
            guard.first_run_guide.clone(),
            guard.runtime_prefs.detect_granularity.clone(),
            guard.runtime_prefs.after_selection_action.clone(),
            guard.scene.lifecycle,
        )
    };

    // [1.4] 仅 Selecting 态（含初次拉框与录屏预选态，绝不包含选定态拖移/调手柄！）显示取色放大镜
    let show_loupe = !modeless && !is_adjusting_sel && (sel.is_none() || dragging_select_initial);
    // [1.4] / [1.8] 在绘制 SizeHUD 前先精确预计算当帧 Loupe 矩形（零一帧滞后碰撞！）
    let cur_frame_loupe_rc = if show_loupe {
        compute_loupe_rect(cursor_pos, cursor_mon)
    } else {
        RectF::default()
    };

    let mut out_size_hud = INTERACTION_STATE.with(|s| s.borrow().last_size_hud);
    let mut out_size_edge = INTERACTION_STATE.with(|s| s.borrow().last_size_hud_edge);
    let mut out_loupe_rc = cur_frame_loupe_rc;
    let mut out_popup_rc = active_popup_rects.first().copied().unwrap_or_default();
    let mut out_tooltip_rc: Option<RectF> = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .and_then(|g| g.scene.active_popups.last_tooltip_rect);
    let mut out_transient = CaptureTransientHudOutput::default();

    let (
        size_inline_snap,
        is_size_menu_open,
        is_aspect_popup_open,
        is_customizer_open,
        hierarchy_badge_text,
        hierarchy_badge_until_ms,
        qr_results,
        qr_active_idx,
        record_scope_idx,
        multi_monitor,
        allow_text,
    ) = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .map(|g| {
            (
                g.size_inline_edit.clone(),
                matches!(g.active_popup, ActiveCapturePopup::SizeMenuPopup(_)),
                matches!(g.active_popup, ActiveCapturePopup::AspectRatioPopup(_)),
                matches!(g.active_popup, ActiveCapturePopup::ToolbarCustomizer(_)),
                g.hierarchy_badge_text.clone(),
                g.hierarchy_badge_until_ms,
                g.qr_chip_results.clone(),
                g.qr_chip_active_idx,
                g.record_scope_idx,
                g.monitor_works.len() > 1,
                is_text_input_active(&g),
            )
        })
        .unwrap_or_default();
    sync_capture_ime_state(HWND(cap_raw as *mut _), allow_text, false);

    let (
        resizing_sel,
        suppress_tooltip_for_drag,
        is_marking_or_manip,
        is_drawing_markup,
        is_dragging_toolbar,
        drag_origin_pt,
        dragging_elem_id,
        dragging_elem_handle,
        corner_hovered,
        corner_dragging,
        alt_drag_snap,
        rotating_snap_pair,
    ) = INTERACTION_STATE.with(|s| {
        let st = s.borrow();
        let resizing = st.resizing_handle != t3k_capture_grab::HitArea::None;
        let manip = st.drawing_markup
            || st.dragging_element_id.is_some()
            || st.dragging_corner_radius.is_some();
        let drag_busy = dragging_select_initial
            || is_adjusting_sel
            || resizing
            || st.dragging_toolbar
            || manip
            || st.dragging_slider.is_some()
            || st.alt_inline_drag.active;
        (
            resizing,
            drag_busy,
            manip,
            st.drawing_markup,
            st.dragging_toolbar,
            st.drag_origin,
            st.dragging_element_id,
            st.dragging_element_handle,
            st.hovered_corner_radius,
            st.dragging_corner_radius.is_some(),
            st.alt_inline_drag.active.then(|| st.alt_inline_drag.clone()),
            st.dragging_element_id.zip(st.rotating_snap_result),
        )
    });
    if dragging_elem_id.is_none() {
        drag_sprite::clear_element_drag_sprite_cache();
    }
    let dragged_elem_bounds_screen = dragging_elem_id.and_then(|eid| {
        elements
            .iter()
            .find(|e| e.id == eid)
            .and_then(|e| drag_sprite::compute_element_screen_bounds(e, physical_dpi_scale))
    });
    let ctrl_held = is_vk_down(VK_CONTROL.0);
    let prefer_zh = matches!(
        OverlayI18n::global().current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    let guide_labels = resolve_first_run_guide_labels(prefer_zh);

    let present_bounds = apply_focus_assist_avoidance_rect(bounds);
    let is_dcomp_active = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == SurfacePresenterKind::DirectComposition)
    });
    let (dirty_plan, partial_clip_local) = if is_dcomp_active {
        CAPTURE_FLIP_DIRTY_TRACKER
            .with(|t| t.borrow_mut().plan_frame(present_bounds, dirty_screen_rect))
    } else {
        let p = build_capture_viewport_dirty_plan(bounds, dirty_screen_rect);
        let clip = (!p.full_viewport)
            .then(|| p.present_dirty_rects.first().copied())
            .flatten();
        (p, clip)
    };
    let active_clip_local_f = partial_clip_local
        .filter(|_| {
            if is_dcomp_active {
                DCOMP_PRESENTED_ONCE.with(|c| c.get())
            } else {
                LAYERED_PRESENTED_ONCE.with(|c| c.get())
            }
        })
        .map(|r| r.to_rect_f());
    let active_clip_screen_f = active_clip_local_f.map(|r| {
        RectF::new(
            r.left + bounds.left as f32,
            r.top + bounds.top as f32,
            r.right + bounds.left as f32,
            r.bottom + bounds.top as f32,
        )
    });

    let mut draw_all = |gfx: &crate::render::d2d::SharedGraphics, rt: &ID2D1RenderTarget| {
        let origin_offset = (-(bounds.left as f32), -(bounds.top as f32));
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

        // 1. GPU 元素平移精灵快路径：整体平移箭头/几何/文字/序号时剥离被拖图元单独贴精灵，0 重复几何测算
        let sel_local_for_sprite = sel.map(|s| {
            RectF::new(
                (s.left - bounds.left) as f32,
                (s.top - bounds.top) as f32,
                (s.right - bounds.left) as f32,
                (s.bottom - bounds.top) as f32,
            )
        });
        let drag_sprite_hit = dragging_elem_id.and_then(|eid| {
            let sl = sel_local_for_sprite?;
            let elem = elements.iter().find(|e| e.id == eid)?;
            if !drag_sprite::can_use_drag_sprite_fast_path(
                dragging_elem_id,
                dragging_elem_handle,
                inline_edit.as_ref().map(|ie| ie.element_id),
                beauty_shell.enabled,
                modeless && is_long_canvas,
                elem,
            ) {
                return None;
            }
            drag_sprite::try_acquire_drag_sprite_for_render(
                gfx,
                rt,
                elem,
                bounds,
                sl,
                corner_radius,
                physical_dpi_scale,
                frozen.as_deref(),
            )
            .map(|(bmp, dest)| (eid, bmp, dest))
        });
        let filtered_elements_buf: Vec<_>;
        let scene_elements: &[_] = if let Some((eid, _, _)) = &drag_sprite_hit {
            filtered_elements_buf = elements.iter().filter(|e| e.id != *eid).cloned().collect();
            &filtered_elements_buf
        } else {
            &elements
        };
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
            elements: scene_elements,
            selected_element_id: if drag_sprite_hit.is_some() { None } else { selected_id },
            inline_text_edit: inline_edit.as_ref(),
            translate_session: translate_session.as_ref(),
            text_replace_session: text_replace_session.as_ref(),
            cursor_pos,
            is_rec,
            modeless,
            modeless_base_rect,
            dragging_sel: dragging_select_initial,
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

        let draw_toolbar = sel.is_some() && !dragging_select_initial;
        let popup_open = !active_popup_rects.is_empty();
        // 仅当真正需要绘制微晶毛玻璃面板时才构建背板（首帧 Selecting 态绝不因 snap_rect 误触发模糊阻塞！）
        let has_glass_hud = draw_toolbar
            || popup_open
            || sel.is_some()
            || is_rec
            || first_run_guide_snap.active_in_session;
        let backdrop_ctx = if !modeless
            && has_glass_hud
            && should_use_frosted_backdrop(
                fstyle,
                material,
                palette.is_high_contrast,
                caps.transparency_enabled,
            ) {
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

        // 1. 主场景（GPU 预烘焙暗幕 + 纯 GPU 外扩美壳 + 选区裁剪标注 + 圆角几何缓存 + 弹簧吸附框）
        draw_capture_scene_full_d2d(
            gfx,
            rt,
            &scene_in,
            &SceneRenderExtras {
                smoothed_snap_rect,
                clip_rect_local: active_clip_local_f,
                is_long_canvas,
                long_canvas_scroll_y,
                long_canvas_zoom,
                history_recall_active,
                history_recall_index,
                history_total,
                corner_radius_hovered_idx: corner_hovered,
                corner_radius_dragging: corner_dragging,
                first_run_guide: first_run_guide_snap.active_in_session.then_some((
                    &first_run_guide_snap,
                    &guide_labels,
                    runtime_granularity.as_str(),
                    runtime_after_action.as_str(),
                )),
                floating_style: fstyle,
                material,
                backdrop: backdrop_ctx.as_ref(),
                caps: &caps,
                lifecycle,
                active_tool,
                prefs: &prefs,
                next_number_value,
                is_busy_interacting: suppress_tooltip_for_drag,
                has_open_popup: popup_open,
                rotating_snap: rotating_snap_pair,
            },
            &palette,
        );
        if let Some((_, ref sprite_bmp, dest_local)) = drag_sprite_hit {
            drag_sprite::draw_element_drag_sprite_d2d(rt, sprite_bmp, dest_local);
        }

        let clip_hits = |rc: RectF, pad: f32| -> bool {
            match active_clip_screen_f {
                None => true,
                Some(cs) => !rc.is_valid() || rect_f_intersects_padded(rc, cs, pad),
            }
        };

        // 2. [1.7] / [1.8] SizeHUD（局部打字帧若与脏区完全不相交则跳过重绘，保留缓存布局）
        if clip_hits(prev_size_hud_rc, 48.0 * sel_mon.dpi_scale.clamp(1.0, 5.0)) {
            let size_base_ctx = SizeHudRenderContext {
                floating_style: fstyle,
                material,
                backdrop: backdrop_ctx.as_ref(),
                caps: &caps,
                is_size_menu_open,
                is_aspect_popup_open,
                inline_edit: Some(&size_inline_snap),
                side_bar_rect: toolbar_layout.side_bar_rect,
                active_popup_rect: out_popup_rc,
                loupe_hud_rect: cur_frame_loupe_rc,
                shortcut_hint_rect: shortcut_hint_rc,
                last_edge: out_size_edge,
            };
            let (sz_layout, sz_edge) = draw_size_hud_full_d2d(
                gfx,
                rt,
                &scene_in,
                &palette,
                &SizeHudFullContext {
                    base: &size_base_ctx,
                    physical_dpi_scale,
                    active_popup_rects: &active_popup_rects,
                    is_interacting: dragging_select_initial || is_adjusting_sel || is_marking_or_manip,
                    active_tool,
                    dynamic_magnifier_radius: prefs.dynamic_magnifier_radius,
                    is_marking_or_manipulating: is_marking_or_manip,
                },
            );
            out_size_hud = sz_layout;
            out_size_edge = sz_edge;
        }

        // 3. [3.11] / [3.14] / [3.16] 双行工具栏（局部打字帧若与工具栏毛玻璃阴影区不相交则 0 绘制跳过！）
        let tb_pad = 48.0 * toolbar_layout.ui_scale.clamp(1.0, 5.0);
        let toolbar_hits_clip = match active_clip_screen_f {
            None => true,
            Some(cs) => {
                rect_f_intersects_padded(toolbar_layout.primary_rect, cs, tb_pad)
                    || rect_f_intersects_padded(toolbar_layout.secondary_rect, cs, tb_pad)
                    || rect_f_intersects_padded(toolbar_layout.side_bar_rect, cs, tb_pad)
            }
        };
        if draw_toolbar && toolbar_hits_clip {
            let pressed_cmd =
                INTERACTION_STATE.with(|s| s.borrow().pressed_toolbar_cmd.map(|(c, _, _)| c));
            // 1:1 对齐 `main:CaptureRendererToolbar.cpp:64-85`：仅当拖拽/绘制真实碰撞工具栏矩形时淡出，
            // 彻底根治选区中央拖箭头无条件 0.18 触发全屏 `CreateLayer`！
            let ghost_fade = drag_sprite::should_ghost_fade_toolbar(
                &drag_sprite::ToolbarFadeCollisionInput {
                    is_active_interaction: is_adjusting_sel || is_marking_or_manip,
                    is_drawing_markup,
                    drag_origin_screen: drag_origin_pt,
                    cursor_screen: cursor_pos,
                    dragged_element_bounds_screen: dragged_elem_bounds_screen,
                    primary_toolbar_rect: toolbar_layout.primary_rect,
                    secondary_toolbar_rect: toolbar_layout.secondary_rect,
                    side_bar_rect: toolbar_layout.side_bar_rect,
                    ui_scale: toolbar_layout.ui_scale,
                },
            );
            let _ = drag_sprite::track_toolbar_ghost_fade_transition(ghost_fade);
            let toolbar_alpha = if ghost_fade { 0.18 } else { 1.0 };
            let sel_local = sel_local_for_sprite.unwrap_or_default();
            draw_dual_toolbar_full_ex_d2d(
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
                is_customizer_open,
                true,
                toolbar_alpha,
                sel_local,
                alt_drag_snap.as_ref(),
                is_dragging_toolbar,
            );
        }

        // 4. 活跃 9 分支弹出层
        let popup_hits_clip = match active_clip_screen_f {
            None => true,
            Some(cs) => active_popup_rects
                .iter()
                .any(|r| rect_f_intersects_padded(*r, cs, 48.0 * sel_mon.dpi_scale.clamp(1.0, 5.0))),
        };
        if popup_open
            && popup_hits_clip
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

        // 5. 微晶 Tooltip（局部打字帧若与原 Tooltip 不相交则跳过）
        let tooltip_hits_clip = match (active_clip_screen_f, out_tooltip_rc) {
            (None, _) => true,
            (Some(cs), Some(tr)) => rect_f_intersects_padded(tr, cs, 24.0 * sel_mon.dpi_scale.clamp(1.0, 5.0)),
            (Some(_), None) => false,
        };
        if draw_toolbar && !suppress_tooltip_for_drag && tooltip_hits_clip {
            let anchor = if popup_anchor.is_valid() {
                popup_anchor
            } else {
                out_size_hud.outer_rect
            };
            let popup_guard = popup_open
                .then(|| CaptureOverlayMultiMonitor::global().lock().ok())
                .flatten();
            out_tooltip_rc = toolbar_render::draw_capture_overlay_tooltip_d2d(
                gfx,
                rt,
                origin_offset,
                bounds,
                sel,
                sel_mon,
                &toolbar_layout,
                popup_guard.as_deref(),
                anchor,
                cursor_pos,
                &palette,
                fstyle,
                material,
                backdrop_ctx.as_ref(),
                &caps,
            );
        }

        // 6. 瞬态 HUD（仅全帧或活跃瞬态叠层存在时绘制，避免打字局部帧白跑）
        let suppress_mag_reticle = self::gpu_freeze::resolve_suppress_dynamic_magnifier_reticle(
            active_tool,
            is_marking_or_manip,
            is_adjusting_sel,
            popup_open,
            hovered_handle,
            &elements,
            cursor_pos,
            sel_mon.dpi_scale,
            selected_id,
            bounds.height(),
        );
        let has_transient_items = !loupe_toast_text.is_empty()
            || !hierarchy_badge_text.is_empty()
            || !qr_results.is_empty()
            || is_rec
            || active_tool == Some(MarkupTool::Magnifier);
        if active_clip_screen_f.is_none() || has_transient_items {
            out_transient = draw_capture_transient_huds_d2d(
                gfx,
                rt,
                &CaptureTransientHudInput {
                    bounds,
                    sel,
                    snap_rect,
                    frozen: frozen.as_deref(),
                    cursor_pos,
                    is_rec,
                    modeless,
                    dragging_sel: dragging_select_initial,
                    resizing_sel,
                    suppress_magnifier_reticle: suppress_mag_reticle,
                    active_tool,
                    prefs: &prefs,
                    ctrl_held,
                    toast_text: &loupe_toast_text,
                    toast_until_ms: loupe_toast_until_ms,
                    hierarchy_badge_text: &hierarchy_badge_text,
                    hierarchy_badge_until_ms,
                    qr_results: &qr_results,
                    qr_active_idx,
                    record_scope_idx,
                    multi_monitor,
                    cursor_mon,
                    sel_mon,
                    size_hud_rect: out_size_hud.outer_rect,
                    primary_toolbar_rect: toolbar_layout.primary_rect,
                    secondary_toolbar_rect: toolbar_layout.secondary_rect,
                    side_bar_rect: toolbar_layout.side_bar_rect,
                    active_popup_rect: out_popup_rc,
                },
                &palette,
                fstyle,
                material,
                backdrop_ctx.as_ref(),
                &caps,
            );
        }

        // 7. 取色放大镜（仅 Selecting 态 / 录屏预选态 / 初次拉框显示）
        if show_loupe && clip_hits(cur_frame_loupe_rc, 24.0 * cursor_mon.dpi_scale.clamp(1.0, 5.0)) {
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
                let use_clip = partial_clip_local.filter(|_| DCOMP_PRESENTED_ONCE.with(|c| c.get()));
                let res = dcomp.render_and_present(&dirty_plan, |dc: &ID2D1DeviceContext| {
                    if let Ok(rt) = dc.cast::<ID2D1RenderTarget>() {
                        if let Some(clip_rc) = use_clip {
                            unsafe {
                                rt.PushAxisAlignedClip(
                                    &crate::native_win::rect_f_to_d2d(clip_rc.to_rect_f()),
                                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
                                );
                            }
                        }
                        let _ = with_overlay_gfx(|gfx| draw_all(gfx, &rt));
                        if use_clip.is_some() {
                            unsafe {
                                rt.PopAxisAlignedClip();
                            }
                        }
                    }
                });
                if let Err(err) = res {
                    t3k_logging::t3k_warn!(
                        "CaptureOverlay DComp render_and_present failed ({err}), recreating WS_EX_LAYERED fallback"
                    );
                    DCOMP_PRESENTED_ONCE.with(|c| c.set(false));
                    CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
                    presenter.downgrade_to_layered(present_bounds, true);
                    need_recreate_layered = true;
                } else {
                    DCOMP_PRESENTED_ONCE.with(|c| c.set(true));
                    dcomp.commit_dcomp_tree();
                }
            }
            UnifiedSurfacePresenter::Layered(layered) => {
                let layered_dirty =
                    partial_clip_local.filter(|_| LAYERED_PRESENTED_ONCE.with(|c| c.get()));
                let _ = with_overlay_gfx(|gfx| {
                    if let Err(err) =
                        layered.present_rect(gfx, present_bounds, 255, layered_dirty, None, |rt, _| {
                            if let Some(clip_rc) = layered_dirty {
                                unsafe {
                                    rt.PushAxisAlignedClip(
                                        &crate::native_win::rect_f_to_d2d(clip_rc.to_rect_f()),
                                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
                                    );
                                }
                            }
                            draw_all(gfx, rt);
                            if layered_dirty.is_some() {
                                unsafe {
                                    rt.PopAxisAlignedClip();
                                }
                            }
                        })
                    {
                        t3k_logging::t3k_warn!("CaptureOverlay LayeredPresenter failed: {err}");
                    } else {
                        LAYERED_PRESENTED_ONCE.with(|c| c.set(true));
                    }
                });
            }
        }
    });

    let mut effective_hwnd = HWND(cap_raw as *mut _);
    if need_recreate_layered
        && let Ok(hinst) = ensure_capture_class_registered()
        && let Ok(new_hwnd) = create_or_recreate_capture_hwnd(hinst, bounds, false)
    {
        effective_hwnd = new_hwnd;
        if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
            guard.hwnd_raw = new_hwnd.0 as usize;
            guard.presenter_kind = SurfacePresenterKind::LayeredFallback;
        }
        CAPTURE_PRESENTER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let mut layered = LayeredPresenter::new(new_hwnd);
            let _ = with_overlay_gfx(|gfx| {
                let _ = layered.present_rect(gfx, present_bounds, 255, None, None, |rt, _| {
                    draw_all(gfx, rt);
                });
            });
            *slot = Some(UnifiedSurfacePresenter::Layered(layered));
        });
        mark_window_visible(
            "capture_overlay",
            new_hwnd,
            bounds.width(),
            bounds.height(),
            0,
            now_epoch_ms(),
        );
        unsafe {
            let _ = ShowWindow(new_hwnd, SW_SHOW);
        }
        let _ = crate::native_win::claim_modal_overlay_foreground(new_hwnd);
        sync_capture_ime_state(new_hwnd, allow_text, true);
    }

    let mut region_plan = wndproc::ModelessRegionPlan::Skip;
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.scene.size_hud_rect = out_size_hud.outer_rect;
        guard.scene.loupe_hud_rect = out_loupe_rc;
        guard.scene.active_popups.last_tooltip_rect = out_tooltip_rc;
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
        INTERACTION_STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.last_size_hud = out_size_hud;
            st.last_size_hud_edge = out_size_edge;
            st.last_qr_chip = out_transient.qr_chip;
            st.last_record_mode_dock = out_transient.record_dock;
            st.last_toolbar_layout = toolbar_layout;
            region_plan = plan_modeless_window_region(&guard, &st, out_size_hud.outer_rect);
        });
    }
    // 严格在释放全局锁与 INTERACTION_STATE 借用后再调用 Win32 SetWindowRgn，
    // 彻底杜绝 SetWindowRgn 同步派发 WM_WINDOWPOSCHANGING/WM_NCCALCSIZE 重入导致同线程死锁！
    apply_modeless_window_region(effective_hwnd, region_plan);
    sync_render_timer(effective_hwnd);
}

pub(crate) fn extract_selected_capture_image_from_state(
    ov: &CaptureOverlayMultiMonitor,
) -> Option<(RectI, ImageBuf)> {
    if !ov.active {
        return None;
    }
    let sel = current_selection_rect(ov)?;
    if ov.is_modeless_session() {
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
        .and_then(|mut g| {
            let _ = self::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut g);
            extract_selected_capture_image_from_state(&g)
        })
}

/// 同步录屏快捷键提示条（[3.8] 传入真实物理显示器拓扑切片，彻底修复被钳死在录屏选区内！）。
pub(crate) fn sync_recording_shortcut_hint(rec_state: RecordState, sel_rect: RectI) {
    let ctx = match rec_state {
        RecordState::Paused => ShortcutHintContext::RecordingPaused,
        _ => ShortcutHintContext::Recording,
    };
    let full = full_virtual_screen_rect();
    let topo = enumerate_monitor_topology(full);
    let mon = topo.resolve_work_area_for_rect(sel_rect.to_rect_f(), full);
    let work_i = RectI::new(
        mon.bounds.left as i32,
        mon.bounds.top as i32,
        mon.bounds.right as i32,
        mon.bounds.bottom as i32,
    );
    let obstacles = [ShortcutObstacle {
        rect: sel_rect.to_rect_f(),
        priority: ShortcutAvoidPriority::Soft,
    }];
    show_shortcut_hint_context(ctx, work_i, mon.dpi_scale, &obstacles);
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod round2a_wiring_tests;

//! P3 实时 Win32 原生多屏取景覆盖层与 HUD 协调总控 (`capture/live_window/mod.rs`)。
//!
//! 职责拆分（1:1 对照原 `CaptureOverlay*.cpp`、`CaptureRenderer*.cpp`、`ShortcutHintOverlay.cpp`）：
//! - `screen_grab`: Per-Monitor 枚举、Mixed-DPI `effectiveUiScale` 与 DXGI `DuplicateOutput1` HDR 色调映射；
//! - `hud_renderer`: 暗色蒙层开孔、双层选区框与 8 向手柄、`27×13` 1:1 放大镜 HUD 与宽高尺寸徽章；
//! - `toolbar_layout`: 双行微晶工具栏布局、智能避让、`Alt` 栏内直拖自定义与 config 持久化；
//! - `popovers`: 9 分支强互斥 `ActiveCapturePopup`（含 `CaptureToolbarCustomizer` 与 11 项比例预设）；
//! - `shortcut_hint`: 10 上下文 `Tools3000_ShortcutHintOverlay` + 光标 `<24 DIP` 幽灵淡化 + 16 语种；
//! - `input_handler`: `WindowElementDetector` 吸附/滚轮穿透、键盘微调、图元选中/移动/缩放/撤销重做。

pub mod hud_renderer;
pub mod input_handler;
pub mod popover_widgets;
pub mod popovers;
pub mod screen_grab;
pub mod shortcut_hint;
pub mod toolbar_layout;

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicIsize, AtomicU64, Ordering};

use serde_json::json;
use t3k_capture_grab::{CaptureViewportDirtyPlan, OverlayModeKind};
use t3k_capture_markup::expand_canvas::{
    ModelessOverlayLayoutSnapshot, collect_modeless_interactive_rects, compose_expanded_output,
};
use t3k_capture_markup::{
    ActiveCapturePopup, BeautyShell, ExportWatermarkArtifact, MarkupTool, PointI, PopupRect,
    QrResultPopupState, ToolbarCustomizerPopupState, WatermarkRenderer,
};
use t3k_capture_record::{RecordScopeMode, RecordState};
use t3k_graphics::{ImageBuf, PixelFormat, PointF, RectF, RectI};
use t3k_ocr::{OcrImage, OcrPixelFormat, detect_barcodes};
use t3k_screen_selector::SelectorClientRole;
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::Ime::{
    CPS_CANCEL, HIMC, IACE_DEFAULT, ISC_SHOWUIALLCANDIDATEWINDOW, ISC_SHOWUICOMPOSITIONWINDOW,
    ImmAssociateContextEx, ImmGetContext, ImmGetVirtualKey, ImmNotifyIME, ImmReleaseContext,
    NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MAPVK_VSC_TO_VK, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CONTROL, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_MENU, VK_PROCESSKEY, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, HTCLIENT,
    HTTRANSPARENT, IDC_CROSS, IsWindow, LoadCursorW, MSG, PM_NOREMOVE, PM_REMOVE,
    PeekMessageW, RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WNDCLASSEXW, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_IME_CHAR,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT,
    WM_RBUTTONUP, WM_SYSKEYDOWN, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, TextReplaceSessionState, run_ocr_line_boxes, spawn_inplace_translate_async,
};
use crate::capture::pin_windows::{create_pin_from_image, finish_modeless_pin_edit_with_rect};
use crate::capture::scroll_overlay::{ScrollOverlayMode, start_scroll_capture_live};
use crate::dcomp_presenter::DCompPresenter;
use crate::ipc_client::OverlayIpcClient;
use crate::layered_presenter::LayeredPresenter;
use crate::native_win::{
    apply_display_affinity, crop_image_buf, now_epoch_ms, query_virtual_screen_avoidance_rect,
    resolve_capture_save_dir, resolve_recording_countdown_sec, resolve_recording_save_dir,
    to_wide_null, with_overlay_gfx, write_image_png_to_dir, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::studio_ocr::recording_indicator::start_or_update_recording_indicator;
use crate::surface_host::{
    SurfacePresenterKind, UnifiedSurfacePresenter, mark_window_hidden, mark_window_visible,
};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

use self::hud_renderer::{
    CaptureSceneRenderInput, SizeHudLayout, draw_capture_backdrop_and_selection, draw_loupe_hud,
    draw_size_hud,
};
use self::input_handler::{
    CaptureInteractionState, MouseDownOutcome, KeyOutcome, apply_toolbar_command,
    current_selection_rect, handle_char_input, handle_key_down, handle_left_button_down,
    handle_left_button_up, handle_mouse_move, handle_mouse_wheel,
};
use self::popovers::draw_active_popup_d2d;
use self::screen_grab::{
    capture_frozen_virtual_desktop, enumerate_monitor_topology, resolve_monitor_work_for_point,
    resolve_monitor_work_for_rect,
};
use self::shortcut_hint::{
    ShortcutAvoidPriority, ShortcutHintContext, ShortcutObstacle, hide_shortcut_hint_window,
    show_shortcut_hint_context, toggle_shortcut_hint_expanded, update_shortcut_hint_cursor_fade,
};
use self::toolbar_layout::{
    ToolbarLayoutInput, draw_dual_toolbar_d2d, load_toolbar_custom_config,
    solve_toolbar_layout_with_session,
};

pub const CLASS_CAPTURE_OVERLAY: &str = "Tools3000_CaptureOverlay";
#[allow(dead_code)]
pub const CLASS_SHORTCUT_HINT_OVERLAY: &str = self::shortcut_hint::CLASS_SHORTCUT_HINT_OVERLAY;
pub const WM_ACCESSIBILITY_INVOKE_TOOLBAR: u32 = 0x804A;
const WM_APP_TRANSLATE_READY: u32 = 0x8000 + 88;

static CAPTURE_HWND: AtomicIsize = AtomicIsize::new(0);
static CAPTURE_EX_NOREDIR: AtomicBool = AtomicBool::new(false);
static RECORDING_MODE_FLAG: AtomicBool = AtomicBool::new(false);
static MODELESS_PIN_ID: AtomicU64 = AtomicU64::new(0);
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
    apply_display_affinity(hwnd, true);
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

/// 在主消息泵线程上显示截屏或录屏取景覆盖层 + 联动 HUD 快捷键提示卡（保留 Fix 6 原子防重入）。
pub fn show_capture_overlay_live(is_recording: bool) -> Result<(), String> {
    let Some(_guard) = ReentrancyGuard::try_enter() else {
        return Ok(());
    };
    let hinst = ensure_capture_class_registered()?;
    RECORDING_MODE_FLAG.store(is_recording, Ordering::Release);
    MODELESS_PIN_ID.store(0, Ordering::Release);
    let bounds = query_virtual_screen_avoidance_rect();
    let topology = enumerate_monitor_topology(bounds);

    // 冻屏前确保旧的覆盖窗先处于隐藏态，彻底杜绝自拍白窗或残影
    let prev_hwnd_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if prev_hwnd_raw != 0 {
        unsafe {
            let _ = ShowWindow(HWND(prev_hwnd_raw as *mut _), SW_HIDE);
        }
    }

    // 1. 截屏态执行 Per-Monitor HDR / GDI 切片冻屏；录屏态采用 LivePassthrough
    let freeze_out = if !is_recording {
        capture_frozen_virtual_desktop(bounds, &topology)
    } else {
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
    CAPTURE_PRESENTER.with(|c| {
        if let Some(p) = c.borrow_mut().as_mut() {
            p.release_cold_resources();
        }
    });
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw != 0 {
        let h = HWND(cap_raw as *mut _);
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        mark_window_hidden("capture_overlay", h, now_epoch_ms());
    }
}

/// 软联动切换截屏取景态为录屏 LivePassthrough 透明取景框。
pub fn switch_capture_to_recording_live() -> Result<(), String> {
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

fn sync_shortcut_hint_for_current_state() {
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

fn render_capture_overlay_frame() {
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
            let layout = solve_toolbar_layout_with_session(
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
                guard.record_scope_idx,
                guard.translate_session.as_ref().map(|t| t.mode),
            );
            guard.scene.primary_toolbar_rect = layout.primary_rect;
            guard.scene.secondary_toolbar_rect = layout.secondary_rect;
            layout
        } else {
            guard.scene.primary_toolbar_rect = RectF::default();
            guard.scene.secondary_toolbar_rect = RectF::default();
            Default::default()
        };

        let popup_anchor = if matches!(
            guard.active_popup,
            ActiveCapturePopup::SizeMenuPopup(_) | ActiveCapturePopup::AspectRatioPopup(_)
        ) {
            guard.scene.size_hud_rect
        } else if toolbar_layout.secondary_rect.is_valid() {
            toolbar_layout.secondary_rect
        } else {
            toolbar_layout.primary_rect
        };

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
            guard.document.elements().to_vec(),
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
            frozen: frozen.as_ref(),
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
        out_size_hud = draw_size_hud(gfx, rt, &scene_in, &palette);

        let origin_offset = (-(bounds.left as f32), -(bounds.top as f32));
        let backdrop_ctx = popover_widgets::acquire_capture_frosted_backdrop(
            rt,
            frozen.as_ref(),
            bounds,
            palette.is_dark,
            caps.is_software_adapter,
        );
        if sel.is_some() && !dragging_sel {
            draw_dual_toolbar_d2d(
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
            );
        }

        if let Ok(guard) = CaptureOverlayMultiMonitor::global().lock()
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

pub(crate) fn compose_capture_export_image(
    ov: &CaptureOverlayMultiMonitor,
    sel: RectI,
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

    // 2. 矢量标注图元（先平移至选区本地坐标）
    ov.rasterize_annotations_into_origin((sel.left, sel.top), &mut cropped);

    // 3. 美壳外壳（Canvas / macOS / MinimalFrame / TornEdge）
    if ov.beauty_shell.enabled
        && let Some(beautified) = BeautyShell::apply(&cropped, &ov.beauty_shell)
    {
        cropped = beautified;
    }

    // 4. 单源导出水印（apply_once_for_export 幂等守卫，绝不重复叠加）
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
    let base = ov.frozen_canvas.as_ref()?;
    let brc = ov.modeless_base_rect.unwrap_or(sel);
    let local_target = RectI::new(0, 0, sel.width(), sel.height());
    let base_origin = PointI::new(brc.left - sel.left, brc.top - sel.top);
    let mut shifted = ov.document.elements().to_vec();
    for el in &mut shifted {
        el.translate(-sel.left, -sel.top);
    }
    compose_expanded_output(base, base_origin, local_target, &shifted)
        .map(|comp| comp.composited)
}

pub(crate) fn extract_selected_capture_image_from_state(
    ov: &CaptureOverlayMultiMonitor,
) -> Option<(RectI, ImageBuf)> {
    if !ov.active {
        return None;
    }
    let sel = current_selection_rect(ov)?;
    let rel = RectI::new(
        sel.left - ov.virtual_bounds.left,
        sel.top - ov.virtual_bounds.top,
        sel.right - ov.virtual_bounds.left,
        sel.bottom - ov.virtual_bounds.top,
    );
    let cropped = ov
        .frozen_canvas
        .as_ref()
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

fn extract_selected_capture_image() -> Option<(RectI, ImageBuf)> {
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

/// `WM_ACCESSIBILITY_INVOKE_TOOLBAR (0x804A)` 全量指令分发（兼容经典 `1..=13, 21` 及扩展 `14..=30`）。
pub fn handle_toolbar_invoke(id: usize) {
    let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
    let is_rec = RECORDING_MODE_FLAG.load(Ordering::Acquire);

    match id {
        1..=10 | 26..=30 => {
            let tool = match id {
                1 => MarkupTool::Rectangle,
                2 => MarkupTool::Ellipse,
                3 => MarkupTool::Arrow,
                4 => MarkupTool::Pen,
                5 => MarkupTool::Text,
                6 => MarkupTool::Number,
                7 => MarkupTool::Mosaic,
                8 => MarkupTool::Blur,
                9 => MarkupTool::RoundedRectangle,
                10 => MarkupTool::Spotlight,
                26 => MarkupTool::Line,
                27 => MarkupTool::Highlight,
                28 => MarkupTool::Magnifier,
                29 => MarkupTool::Inpaint,
                _ => MarkupTool::Eraser,
            };
            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                guard.select_markup_tool(tool);
            }
            render_capture_overlay_frame();
            sync_shortcut_hint_for_current_state();
        }
        11 => {
            if is_rec || modeless_pin != 0 {
                handle_toolbar_invoke(12);
                return;
            }
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = payload {
                if crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let save_dir = resolve_capture_save_dir();
                let saved_path = write_image_png_to_dir(&img, &save_dir, "screenshot").ok();
                let copied = write_image_to_clipboard_dib(&img);
                t3k_logging::t3k_info!(
                    "[Capture] 截图已完成: area={}x{}, copied={}, file={}",
                    sel.width(),
                    sel.height(),
                    copied,
                    saved_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                );
            }
        }
        12 => {
            if is_rec {
                let sel_rect = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .and_then(|g| current_selection_rect(&g))
                    .unwrap_or_else(|| RectI::new(200, 160, 1000, 720));
                let countdown = resolve_recording_countdown_sec();
                close_capture_overlay_with_reason("commit");
                let session_id = format!("rec_{}", now_epoch_ms());
                let rec_state = if countdown > 0 {
                    RecordState::Countdown
                } else {
                    RecordState::Recording
                };
                let _ = start_or_update_recording_indicator(
                    session_id.clone(),
                    sel_rect,
                    RecordScopeMode::Region,
                    rec_state,
                    countdown,
                );
                sync_recording_shortcut_hint(rec_state, sel_rect);
                t3k_logging::t3k_info!(
                    "屏幕录制已准备: session={}, countdown={}s, area={}x{}",
                    session_id,
                    countdown,
                    sel_rect.width(),
                    sel_rect.height()
                );
                t3k_logging::flush_global_logger();
                if OverlayIpcClient::global().has_pipe_session() {
                    let _ = OverlayIpcClient::global().notify_host(
                        "recording.startConfirm",
                        json!({
                            "sessionId": session_id,
                            "countdownSec": countdown,
                            "rect": {
                                "x": sel_rect.left,
                                "y": sel_rect.top,
                                "width": sel_rect.width(),
                                "height": sel_rect.height()
                            }
                        }),
                    );
                    let output_path = resolve_recording_save_dir()
                        .join(format!("record_{session_id}.mp4"))
                        .display()
                        .to_string();
                    let sid_for_shm = session_id.clone();
                    let _ = OverlayIpcClient::global().delegate_to_worker(
                        "record-encode",
                        "start",
                        json!({
                            "sessionId": session_id,
                            "outputPath": output_path,
                            "rect": {
                                "x": sel_rect.left,
                                "y": sel_rect.top,
                                "width": sel_rect.width(),
                                "height": sel_rect.height()
                            }
                        }),
                        move |resp| {
                            if resp.get("success") == Some(&serde_json::Value::Bool(true))
                                && let Some(shm) = resp.get("shmName").and_then(serde_json::Value::as_str)
                                && let Some(slot_bytes) = resp.get("frameSlotBytes").and_then(serde_json::Value::as_u64)
                            {
                                let w = resp.get("width").and_then(serde_json::Value::as_u64).unwrap_or(sel_rect.width().max(16) as u64) as u32;
                                let h = resp.get("height").and_then(serde_json::Value::as_u64).unwrap_or(sel_rect.height().max(16) as u64) as u32;
                                let fps = resp.get("fps").and_then(serde_json::Value::as_u64).unwrap_or(30) as u32;
                                crate::studio_ocr::recording_indicator::attach_record_encode_shm(
                                    &sid_for_shm,
                                    shm,
                                    slot_bytes as usize,
                                    w,
                                    h,
                                    fps,
                                );
                                t3k_logging::t3k_info!(
                                    "RecordEncodeWorker: isolated encoder started: session={}",
                                    sid_for_shm
                                );
                                t3k_logging::flush_global_logger();
                                let _ = OverlayIpcClient::global().notify_host(
                                    "recording.encoderReady",
                                    json!({ "sessionId": sid_for_shm }),
                                );
                            } else {
                                t3k_logging::t3k_warn!(
                                    "RecordEncodeWorker start 失败: session={}, resp={}",
                                    sid_for_shm,
                                    resp
                                );
                            }
                        },
                    );
                }
                return;
            }

            if modeless_pin != 0 {
                let (sel_opt, updated_img) = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|g| {
                        let sel = current_selection_rect(&g);
                        let img = sel.and_then(|s| compose_modeless_pin_commit_image(&g, s));
                        (sel, img)
                    })
                    .unwrap_or((None, None));
                close_capture_overlay_with_reason("commit");
                finish_modeless_pin_edit_with_rect(modeless_pin, updated_img, sel_opt);
                return;
            }

            let pin_payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = pin_payload {
                if crate::capture::collage_editor::is_waiting_capture_return() {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let _ = create_pin_from_image(
                    None,
                    img,
                    sel,
                    String::new(),
                    format!("sc_{}", now_epoch_ms()),
                    true,
                );
            }
        }
        13 => {
            let sel_rect = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .and_then(|g| current_selection_rect(&g))
                .unwrap_or_else(|| RectI::new(200, 140, 820, 740));
            close_capture_overlay_with_reason("commit");
            let _ = start_scroll_capture_live(sel_rect, ScrollOverlayMode::Vertical1D);
            let mon = resolve_monitor_work_for_rect(sel_rect.to_rect_f(), &[], sel_rect);
            let work_i = RectI::new(
                mon.bounds.left as i32,
                mon.bounds.top as i32,
                mon.bounds.right as i32,
                mon.bounds.bottom as i32,
            );
            let obstacles = crate::capture::scroll_overlay::ScrollCaptureOverlay::global()
                .lock()
                .ok()
                .map(|ov| {
                    [ov.capture_frame_rect, ov.control_bar_rect, ov.thumbnail_rect]
                        .into_iter()
                        .filter(|r| r.width() > 0 && r.height() > 0)
                        .map(|r| ShortcutObstacle {
                            rect: r.to_rect_f(),
                            priority: ShortcutAvoidPriority::Hard,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            show_shortcut_hint_context(
                ShortcutHintContext::ScrollCapture,
                work_i,
                mon.dpi_scale,
                &obstacles,
            );
            if let Ok(ov) = crate::capture::scroll_overlay::ScrollCaptureOverlay::global().lock() {
                crate::capture::scroll_overlay::enforce_scroll_z_order(&ov);
            }
        }
        14 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.undo_annotation();
            }
            render_capture_overlay_frame();
        }
        15 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.redo_annotation();
            }
            render_capture_overlay_frame();
        }
        16 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.clear_annotations();
            }
            render_capture_overlay_frame();
        }
        17 => {
            if let Some((_sel, img)) = extract_selected_capture_image() {
                match run_ocr_line_boxes(&img, "auto") {
                    Ok(boxes) => {
                        let text: String = boxes
                            .iter()
                            .map(|b| b.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        let _ = self::hud_renderer::copy_text_to_clipboard(&text);
                        if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                            g.loupe_toast_text = OverlayI18n::global().tr("已复制到剪贴板", "Copied");
                            g.loupe_toast_until_ms = now_epoch_ms() + 1400;
                        }
                    }
                    Err(err) => {
                        t3k_logging::t3k_warn!("Capture OCR dispatch: {err}");
                    }
                }
            }
            render_capture_overlay_frame();
        }
        18 => {
            let cap_hwnd = CAPTURE_HWND.load(Ordering::Acquire) as usize;
            if let Some((_sel, img)) = extract_selected_capture_image() {
                let target_lang = OverlayI18n::global().current_language().canonical_tag().to_string();
                spawn_inplace_translate_async(
                    img,
                    target_lang,
                    None,
                    cap_hwnd,
                    WM_APP_TRANSLATE_READY,
                    move |res| {
                        if let Ok(state) = res
                            && let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
                        {
                            g.translate_session = Some(state);
                        }
                    },
                );
            }
        }
        19 => {
            let (mut boxes, ocr_err) = match extract_selected_capture_image() {
                Some((sel, img)) => match run_ocr_line_boxes(&img, "auto") {
                    Ok(mut lines) => {
                        for b in &mut lines {
                            b.rect = RectI::new(
                                b.rect.left + sel.left,
                                b.rect.top + sel.top,
                                b.rect.right + sel.left,
                                b.rect.bottom + sel.top,
                            );
                            for cb in &mut b.char_boxes {
                                *cb = RectI::new(
                                    cb.left + sel.left,
                                    cb.top + sel.top,
                                    cb.right + sel.left,
                                    cb.bottom + sel.top,
                                );
                            }
                        }
                        (lines, None)
                    }
                    Err(e) => (Vec::new(), Some(e)),
                },
                None => (Vec::new(), None),
            };
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.select_markup_tool(MarkupTool::TextReplace);
                if boxes.is_empty()
                    && let Some(ref tr) = g.translate_session
                    && !tr.line_boxes.is_empty()
                    && let Some(sel) = current_selection_rect(&g)
                {
                    boxes = tr
                        .line_boxes
                        .iter()
                        .map(|b| {
                            let mut c = b.clone();
                            c.rect = RectI::new(
                                c.rect.left + sel.left,
                                c.rect.top + sel.top,
                                c.rect.right + sel.left,
                                c.rect.bottom + sel.top,
                            );
                            for cb in &mut c.char_boxes {
                                *cb = RectI::new(
                                    cb.left + sel.left,
                                    cb.top + sel.top,
                                    cb.right + sel.left,
                                    cb.bottom + sel.top,
                                );
                            }
                            c
                        })
                        .collect();
                }
                g.text_replace_session = Some(TextReplaceSessionState {
                    line_boxes: boxes,
                    last_error: ocr_err,
                    ..Default::default()
                });
            }
            render_capture_overlay_frame();
        }
        31 => {
            let decoded_text = extract_selected_capture_image()
                .map(|(_sel, img)| {
                    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
                    let ocr_img = OcrImage {
                        width: bgra.width(),
                        height: bgra.height(),
                        format: OcrPixelFormat::Bgra8,
                        data: bgra.as_bytes().to_vec(),
                    };
                    let codes = detect_barcodes(&ocr_img);
                    if codes.is_empty() {
                        OverlayI18n::global()
                            .tr("未在选区内识别到二维码", "No QR code found in selection")
                    } else {
                        codes
                            .into_iter()
                            .map(|c| c.text)
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                })
                .unwrap_or_else(|| {
                    OverlayI18n::global()
                        .tr("未在选区内识别到二维码", "No QR code found in selection")
                });
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.set_active_popup(ActiveCapturePopup::QrResultPopup(QrResultPopupState {
                    rect: PopupRect::default(),
                    decoded_text,
                    copied: false,
                }));
            }
            render_capture_overlay_frame();
        }
        32 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
                && let Some(ref mut tr) = g.translate_session
            {
                tr.mode = match tr.mode {
                    InPlaceTranslateMode::Translated => InPlaceTranslateMode::Bilingual,
                    InPlaceTranslateMode::Bilingual => InPlaceTranslateMode::Source,
                    InPlaceTranslateMode::Source => InPlaceTranslateMode::Translated,
                };
            }
            render_capture_overlay_frame();
        }
        20 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                g.beauty_shell.enabled = !g.beauty_shell.enabled;
            }
            render_capture_overlay_frame();
        }
        21 => {
            let next_wm = CaptureOverlayMultiMonitor::global()
                .lock()
                .map(|mut g| {
                    g.watermark_enabled = !g.watermark_enabled;
                    g.watermark_enabled
                })
                .unwrap_or(false);
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "capture.toggleWatermark",
                    json!({ "enabled": next_wm }),
                );
            }
            render_capture_overlay_frame();
        }
        22 => {
            if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                if matches!(g.active_popup, ActiveCapturePopup::ToolbarCustomizer(_)) {
                    g.set_active_popup(ActiveCapturePopup::None);
                } else {
                    g.set_active_popup(ActiveCapturePopup::ToolbarCustomizer(
                        ToolbarCustomizerPopupState {
                            rect: PopupRect::default(),
                            dragging_item_id: None,
                            scale: 1.0,
                        },
                    ));
                }
            }
            render_capture_overlay_frame();
        }
        23 => {
            close_capture_overlay_with_reason("cancel");
            if modeless_pin != 0 {
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
        }
        24 => {
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((_sel, img)) = payload {
                if !is_rec
                    && modeless_pin == 0
                    && crate::capture::collage_editor::is_waiting_capture_return()
                {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let save_dir = resolve_capture_save_dir();
                let _ = write_image_png_to_dir(&img, &save_dir, "screenshot");
            }
        }
        25 => {
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((_sel, img)) = payload {
                if !is_rec
                    && modeless_pin == 0
                    && crate::capture::collage_editor::is_waiting_capture_return()
                {
                    let _ = crate::capture::collage_editor::deliver_captured_image_to_collage(img);
                    return;
                }
                let _ = write_image_to_clipboard_dib(&img);
            }
        }
        _ => {}
    }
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

unsafe extern "system" fn capture_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
                let in_chrome = g.scene.primary_toolbar_rect.contains_point(pt_f)
                    || g.scene.secondary_toolbar_rect.contains_point(pt_f)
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
                }
                KeyOutcome::Redraw => {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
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
            match outcome {
                MouseDownOutcome::InvokeCommand(cmd) => {
                    let invoke_id = CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .and_then(|mut g| apply_toolbar_command(&mut g, cmd));
                    if let Some(id) = invoke_id {
                        handle_toolbar_invoke(id);
                        return LRESULT(0);
                    }
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                }
                MouseDownOutcome::CloseWithCancel => {
                    handle_toolbar_invoke(23);
                }
                MouseDownOutcome::Handled => {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            update_shortcut_hint_cursor_fade((pt.x, pt.y));
            INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    handle_mouse_move(&mut g, &mut st, (pt.x, pt.y));
                    let _ = g.on_pointer_move(pt.x, pt.y, now_epoch_ms() as f64);
                }
            });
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
            INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    handle_left_button_up(&mut g, &mut st, (pt.x, pt.y));
                }
            });
            render_capture_overlay_frame();
            sync_shortcut_hint_for_current_state();
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let closed_popup = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .is_some_and(|mut g| {
                    if g.active_popup.is_open() {
                        g.set_active_popup(ActiveCapturePopup::None);
                        true
                    } else {
                        false
                    }
                });
            if closed_popup {
                render_capture_overlay_frame();
                return LRESULT(0);
            }
            let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
            close_capture_overlay_with_reason("cancel");
            if modeless_pin != 0 {
                finish_modeless_pin_edit_with_rect(modeless_pin, None, None);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let delta = ((wparam.0 >> 16) as u16) as i16;
            INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    handle_mouse_wheel(&mut g, &mut st, delta);
                }
            });
            render_capture_overlay_frame();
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

fn sync_recording_shortcut_hint(rec_state: RecordState, sel_rect: RectI) {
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

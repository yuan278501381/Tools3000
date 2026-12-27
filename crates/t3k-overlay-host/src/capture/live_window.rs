//! P3 实时 Win32 原生多屏取景覆盖层与 HUD 快捷键微晶卡片 (`capture/live_window.rs`)。
//!
//! 核心能力（对齐 SPEC §6.1 & Fix 6）：
//! - `Tools3000_CaptureOverlay`：优先 `WS_EX_NOREDIRECTIONBITMAP` + `DCompPresenter` (`FLIP_SEQUENTIAL`)，
//!   在 Win10/Server/WARP/RDP 或 DComp 异常时平滑降级 `WS_EX_LAYERED` + `LayeredPresenter`；
//! - 多屏冻屏底图、选区拖拽与 8 向手柄调整、元素吸附高亮 + 滚轮深度切换、实时放大镜 HUD、
//!   `FloatingGlassBar` 浮动工具栏与矢量标注实时绘制；
//! - `WM_ACCESSIBILITY_INVOKE_TOOLBAR (0x804A)` 全指令分发 (IDs 1..10, 12, 13, 21 等)；
//! - 非模态贴图二次标注 (`ModelessPinEdit`) 透明外区原生 `HTTRANSPARENT` 穿透；
//! - 严格保留 Fix 6 原子防重入守卫、`Esc` 立即退出并回传 P1 `capture.closed` 事件；
//! - `Tools3000_ShortcutHintOverlay`：联动 D2D 微晶玻璃快捷键提示卡 (`WS_EX_NOACTIVATE`)。

use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};

use serde_json::json;
use t3k_capture_grab::{CaptureViewportDirtyPlan, OverlayLifecycleState};
use t3k_capture_markup::{MarkupColor, MarkupElement, MarkupTool, PointI};
use t3k_graphics::{ColorF, FloatingOverlayStyle, ImageBuf, PointF, RectF, RectI, ThemePalette};
use t3k_screen_selector::{ScreenRect, SelectorClientRole};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR, ScreenToClient};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GetAncestor, GetCursorPos,
    GetWindowRect, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, IDC_CROSS, LoadCursorW,
    RegisterClassExW, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, WINDOW_EX_STYLE,
    WNDCLASSEXW, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WindowFromPoint,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::pin_windows::{create_pin_from_image, finish_modeless_pin_edit};
use crate::capture::scroll_overlay::{ScrollOverlayMode, start_scroll_capture_live};
use crate::dcomp_presenter::DCompPresenter;
use crate::ipc_client::OverlayIpcClient;
use crate::layered_presenter::LayeredPresenter;
use crate::native_win::{
    apply_display_affinity, capture_virtual_screen_bgra, color_to_d2d, crop_image_buf,
    draw_image_buf_d2d, draw_themed_card_d2d, draw_themed_text_d2d, make_backdrop_query,
    now_epoch_ms, query_virtual_screen_avoidance_rect, rect_f_to_d2d, resolve_capture_save_dir,
    resolve_recording_countdown_sec, to_wide_null, with_overlay_gfx, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::studio_ocr::recording_indicator::start_or_update_recording_indicator;
use crate::surface_host::{
    SurfacePresenterKind, UnifiedSurfacePresenter, mark_window_hidden, mark_window_visible,
};
use crate::theme_sync::{DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners};
use t3k_capture_record::{RecordScopeMode, RecordState};

pub const CLASS_CAPTURE_OVERLAY: &str = "Tools3000_CaptureOverlay";
pub const CLASS_SHORTCUT_HINT_OVERLAY: &str = "Tools3000_ShortcutHintOverlay";
pub const WM_ACCESSIBILITY_INVOKE_TOOLBAR: u32 = 0x804A;

static CAPTURE_HWND: AtomicIsize = AtomicIsize::new(0);
static HINT_HWND: AtomicIsize = AtomicIsize::new(0);
static CAPTURE_EX_NOREDIR: AtomicBool = AtomicBool::new(false);
static RECORDING_MODE_FLAG: AtomicBool = AtomicBool::new(false);
static MODELESS_PIN_ID: AtomicU64 = AtomicU64::new(0);
static CLASSES_REGISTERED: AtomicBool = AtomicBool::new(false);
static REENTRANCY_GUARD: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct CaptureInteractionState {
    dragging_select: bool,
    drawing_markup: bool,
    drag_origin: (i32, i32),
    current_pt: (i32, i32),
    pen_points: Vec<PointI>,
    next_number: i32,
}

thread_local! {
    static CAPTURE_PRESENTER: RefCell<Option<UnifiedSurfacePresenter>> = const { RefCell::new(None) };
    static INTERACTION_STATE: RefCell<CaptureInteractionState> = RefCell::new(CaptureInteractionState::default());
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

fn enumerate_monitor_rects(fallback: RectI) -> (Vec<RectI>, Vec<f32>) {
    unsafe extern "system" fn enum_proc(
        _hmon: HMONITOR,
        _hdc: HDC,
        rect: *mut RECT,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        if !rect.is_null() && lparam.0 != 0 {
            let vec = unsafe { &mut *(lparam.0 as *mut Vec<RectI>) };
            let r = unsafe { *rect };
            vec.push(RectI::new(r.left, r.top, r.right, r.bottom));
        }
        true.into()
    }
    let mut rects: Vec<RectI> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM((&mut rects as *mut Vec<RectI>) as isize),
        );
    }
    if rects.is_empty() {
        rects.push(fallback);
    }
    let scales = vec![1.0f32; rects.len()];
    (rects, scales)
}

fn ensure_window_classes_registered() -> Result<windows::Win32::Foundation::HINSTANCE, String> {
    let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }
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

    let hint_cls = to_wide_null(CLASS_SHORTCUT_HINT_OVERLAY);
    let hint_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(hint_overlay_wnd_proc),
        hInstance: hinst,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(hint_cls.as_ptr()),
        ..Default::default()
    };
    let _ = unsafe { RegisterClassExW(&hint_wc) };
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
                SWP_SHOWWINDOW,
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
    let hinst = ensure_window_classes_registered()?;
    RECORDING_MODE_FLAG.store(is_recording, Ordering::Release);
    MODELESS_PIN_ID.store(0, Ordering::Release);
    let bounds = query_virtual_screen_avoidance_rect();

    // 1. 截屏态先抓冻屏桌面帧；录屏态采用 LivePassthrough 透明取景框
    let frozen = if !is_recording {
        capture_virtual_screen_bgra(bounds)
    } else {
        None
    };

    let prefer_dcomp = DCompPresenter::should_prefer_dcomp();
    let mut cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, prefer_dcomp)?;
    ensure_presenter_for_capture(cap_hwnd, bounds);

    // 若协商回退为 LayeredPresenter 但窗口仍带 WS_EX_NOREDIRECTIONBITMAP，则平滑重建为 WS_EX_LAYERED
    let fell_back_to_layered = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == SurfacePresenterKind::LayeredFallback)
    });
    if prefer_dcomp && fell_back_to_layered {
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
        CAPTURE_PRESENTER.with(|c| {
            *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(cap_hwnd)));
        });
    }

    // 2. 更新多屏宿主状态机
    let (monitors, scales) = enumerate_monitor_rects(bounds);
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.hwnd_raw = cap_hwnd.0 as usize;
        let role = if is_recording {
            SelectorClientRole::Recording
        } else {
            SelectorClientRole::Screenshot
        };
        guard.begin_session(role, bounds, &monitors, &scales, frozen);
        guard.scene.drag_start = (0, 0);
        guard.scene.drag_end = (0, 0);
        guard.scene.primary_toolbar_rect = RectF::default();
    }

    INTERACTION_STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.dragging_select = false;
        st.drawing_markup = false;
        st.pen_points.clear();
        st.next_number = 1;
    });

    render_capture_overlay_frame();
    show_shortcut_hint_window(hinst, bounds, is_recording);
    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
        sp.sync_capture_modal_visible(true);
    }

    let ts = now_epoch_ms();
    mark_window_visible("capture_overlay", cap_hwnd, bounds.width(), bounds.height(), 0, ts);
    unsafe {
        let _ = SetWindowPos(
            cap_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(cap_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(cap_hwnd);
    }
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "capture.opened",
            json!({ "recording": is_recording }),
        );
    }
    Ok(())
}

/// `#464` 进入非模态贴图二次标注（复用完整 F1 工具栏与透明外区穿透）。
pub fn begin_modeless_pin_edit_live(
    pin_id: u64,
    pin_rect: RectI,
    pin_image: ImageBuf,
) -> Result<(), String> {
    let Some(_guard) = ReentrancyGuard::try_enter() else {
        return Ok(());
    };
    let hinst = ensure_window_classes_registered()?;
    RECORDING_MODE_FLAG.store(false, Ordering::Release);
    MODELESS_PIN_ID.store(pin_id, Ordering::Release);
    let bounds = query_virtual_screen_avoidance_rect();

    // 非模态穿透窗固定使用 WS_EX_LAYERED，配合 WM_NCHITTEST 外部 HTTRANSPARENT 原生透传
    let cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
    CAPTURE_PRESENTER.with(|c| {
        *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(cap_hwnd)));
    });

    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.hwnd_raw = cap_hwnd.0 as usize;
        guard.virtual_bounds = bounds;
        guard.begin_modeless_pin_edit(pin_id, pin_rect, pin_image);
        guard.scene.primary_toolbar_rect = compute_toolbar_rect(pin_rect, bounds);
    }

    render_capture_overlay_frame();
    unsafe {
        let _ = ShowWindow(cap_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(cap_hwnd);
    }
    Ok(())
}

fn show_shortcut_hint_window(
    hinst: windows::Win32::Foundation::HINSTANCE,
    bounds: RectI,
    is_recording: bool,
) {
    let hint_w = 380;
    let hint_h = 44;
    let hint_x = bounds.left + (bounds.width() - hint_w) / 2;
    let hint_y = bounds.top + bounds.height() - hint_h - 48;
    let hint_rect = RectI::new(hint_x, hint_y, hint_x + hint_w, hint_y + hint_h);

    let mut hint_hwnd = HWND(HINT_HWND.load(Ordering::Acquire) as *mut _);
    if hint_hwnd.0.is_null() {
        let cls = to_wide_null(CLASS_SHORTCUT_HINT_OVERLAY);
        let title = to_wide_null("Tools3000 Shortcut Hint");
        if let Ok(h) = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                hint_x,
                hint_y,
                hint_w,
                hint_h,
                None,
                None,
                Some(hinst),
                Some(null_mut()),
            )
        } {
            hint_hwnd = h;
            HINT_HWND.store(h.0 as isize, Ordering::Release);
            apply_display_affinity(h, true);
        }
    }
    if !hint_hwnd.0.is_null() {
        let snap = OverlayThemeHub::global().snapshot();
        let palette = OverlayThemeHub::global().current_palette();
        let fstyle = OverlayThemeHub::global().current_floating_style();
        DwmBackdropCache::global().sync_window(hint_hwnd, &snap);
        let _ = apply_overlay_rounded_corners(hint_hwnd, hint_w, hint_h, 10);
        let label = if is_recording {
            "Drag to select recording region | Enter confirm | Esc cancel"
        } else {
            "Drag or click window | Wheel cycle depth | Enter pin | Esc exit"
        };
        let bq = make_backdrop_query(hint_rect, &snap);
        let _ = with_overlay_gfx(|gfx| {
            let mut lp = LayeredPresenter::new(hint_hwnd);
            let _ = lp.present_rect(gfx, hint_rect, 240, None, Some(&bq), |rt, _| {
                draw_themed_card_d2d(rt, hint_w as f32, hint_h as f32, 10.0, &palette, fstyle);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    label,
                    RectF::new(12.0, 4.0, hint_w as f32 - 12.0, hint_h as f32 - 4.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
            });
        });
        unsafe {
            let _ = SetWindowPos(
                hint_hwnd,
                None,
                hint_x,
                hint_y,
                hint_w,
                hint_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(hint_hwnd, SW_SHOWNOACTIVATE);
        }
        mark_window_visible(
            "shortcut_hint_overlay",
            hint_hwnd,
            hint_w,
            hint_h,
            10,
            now_epoch_ms(),
        );
    }
}

/// 原子隐藏截屏/录屏取景覆盖层与联动 HUD 卡片（Fix 6 零死锁退出 + 通知 P1 `capture.closed`）。
pub fn hide_capture_overlay_live() {
    close_capture_overlay_with_reason("cancel");
}

pub fn close_capture_overlay_with_reason(reason: &str) {
    let hint_raw = HINT_HWND.load(Ordering::Acquire);
    if hint_raw != 0 {
        let h = HWND(hint_raw as *mut _);
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        mark_window_hidden("shortcut_hint_overlay", h, now_epoch_ms());
    }
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw != 0 {
        let h = HWND(cap_raw as *mut _);
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        mark_window_hidden("capture_overlay", h, now_epoch_ms());
    }
    CAPTURE_PRESENTER.with(|c| {
        if let Some(p) = c.borrow_mut().as_mut() {
            p.release_cold_resources();
        }
    });
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.close();
    }
    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
        sp.sync_capture_modal_visible(false);
    }
    MODELESS_PIN_ID.store(0, Ordering::Release);
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "capture.closed",
            json!({ "reason": reason }),
        );
    }
}

/// 软联动切换截屏取景态为录屏 LivePassthrough 透明取景框。
pub fn switch_capture_to_recording_live() -> Result<(), String> {
    RECORDING_MODE_FLAG.store(true, Ordering::Release);
    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.switch_to_recording_live_passthrough()?;
    }
    render_capture_overlay_frame();
    Ok(())
}

/// 进程退场清理全部实时原生句柄。
pub fn destroy_live_capture_windows() {
    CAPTURE_PRESENTER.with(|c| *c.borrow_mut() = None);
    let hint_raw = HINT_HWND.swap(0, Ordering::AcqRel);
    if hint_raw != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(hint_raw as *mut _));
        }
    }
    let cap_raw = CAPTURE_HWND.swap(0, Ordering::AcqRel);
    if cap_raw != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(cap_raw as *mut _));
        }
    }
}

fn current_selection_rect(ov: &CaptureOverlayMultiMonitor) -> Option<RectI> {
    if let Some(sel) = ov.selector.selection
        && !sel.is_empty()
    {
        return Some(RectI::new(sel.x, sel.y, sel.x + sel.width, sel.y + sel.height));
    }
    let (x0, y0) = ov.scene.drag_start;
    let (x1, y1) = ov.scene.drag_end;
    let left = x0.min(x1);
    let top = y0.min(y1);
    let right = x0.max(x1);
    let bottom = y0.max(y1);
    if right - left >= 4 && bottom - top >= 4 {
        Some(RectI::new(left, top, right, bottom))
    } else {
        None
    }
}

fn compute_toolbar_rect(sel: RectI, bounds: RectI) -> RectF {
    let tb_w = 420.0f32;
    let tb_h = 38.0f32;
    let max_x = (bounds.right as f32 - tb_w - 8.0).max(bounds.left as f32 + 8.0);
    let x = ((sel.left as f32) + ((sel.width() as f32) - tb_w) * 0.5)
        .max(bounds.left as f32 + 8.0)
        .min(max_x);
    let y = if (sel.bottom as f32) + tb_h + 16.0 <= bounds.bottom as f32 {
        sel.bottom as f32 + 10.0
    } else {
        (sel.top as f32 - tb_h - 10.0).max(bounds.top as f32 + 8.0)
    };
    RectF::new(x, y, x + tb_w, y + tb_h)
}

fn render_capture_overlay_frame() {
    let cap_raw = CAPTURE_HWND.load(Ordering::Acquire);
    if cap_raw == 0 {
        return;
    }
    let snapshot = {
        let Ok(guard) = CaptureOverlayMultiMonitor::global().lock() else {
            return;
        };
        if !guard.active {
            return;
        }
        let bounds = guard.virtual_bounds;
        let sel = current_selection_rect(&guard);
        let snap_rect = guard.hovered_snap_rect;
        let toolbar_rect = sel.map(|s| compute_toolbar_rect(s, bounds)).unwrap_or_default();
        let frozen = guard.frozen_canvas.clone();
        let annotations = guard.annotations.clone();
        let active_tool = guard.active_tool;
        let cursor_pos = guard.cursor_pos;
        let is_rec = RECORDING_MODE_FLAG.load(Ordering::Acquire);
        let modeless = MODELESS_PIN_ID.load(Ordering::Acquire) != 0;
        (
            bounds,
            sel,
            snap_rect,
            toolbar_rect,
            frozen,
            annotations,
            active_tool,
            cursor_pos,
            is_rec,
            modeless,
        )
    };

    let (
        bounds,
        sel,
        snap_rect,
        toolbar_rect,
        frozen,
        annotations,
        active_tool,
        cursor_pos,
        is_rec,
        modeless,
    ) = snapshot;
    let palette = OverlayThemeHub::global().current_palette();
    let fstyle = OverlayThemeHub::global().current_floating_style();

    let dirty_plan = CaptureViewportDirtyPlan {
        dirty: true,
        full_viewport: true,
        present_dirty_rects: vec![bounds],
    };

    CAPTURE_PRESENTER.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(presenter) = slot.as_mut() else {
            return;
        };
        match presenter {
            UnifiedSurfacePresenter::DComp(dcomp) => {
                let res = dcomp.render_and_present(&dirty_plan, |dc: &ID2D1DeviceContext| {
                    let rt: ID2D1RenderTarget = match dc.cast() {
                        Ok(r) => r,
                        Err(_) => return,
                    };
                    let _ = with_overlay_gfx(|gfx| {
                        draw_capture_scene_d2d(
                            gfx,
                            &rt,
                            bounds,
                            sel,
                            snap_rect,
                            toolbar_rect,
                            frozen.as_ref(),
                            &annotations,
                            active_tool,
                            cursor_pos,
                            is_rec,
                            modeless,
                            &palette,
                            fstyle,
                        );
                    });
                });
                if res.is_err() {
                    presenter.downgrade_to_layered(bounds, true);
                } else {
                    dcomp.commit_dcomp_tree();
                }
            }
            UnifiedSurfacePresenter::Layered(layered) => {
                let _ = with_overlay_gfx(|gfx| {
                    let _ = layered.present_rect(gfx, bounds, 255, None, None, |rt, _| {
                        draw_capture_scene_d2d(
                            gfx,
                            rt,
                            bounds,
                            sel,
                            snap_rect,
                            toolbar_rect,
                            frozen.as_ref(),
                            &annotations,
                            active_tool,
                            cursor_pos,
                            is_rec,
                            modeless,
                            &palette,
                            fstyle,
                        );
                    });
                });
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_capture_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectI,
    sel: Option<RectI>,
    snap_rect: Option<RectI>,
    toolbar_rect: RectF,
    frozen: Option<&ImageBuf>,
    annotations: &[MarkupElement],
    active_tool: Option<MarkupTool>,
    cursor_pos: (i32, i32),
    is_rec: bool,
    modeless: bool,
    palette: &ThemePalette,
    fstyle: FloatingOverlayStyle,
) {
    let w = bounds.width().max(1) as f32;
    let h = bounds.height().max(1) as f32;
    unsafe {
        rt.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }));
    }

    if !modeless {
        if let Some(img) = frozen {
            draw_image_buf_d2d(rt, img, RectF::new(0.0, 0.0, w, h), 1.0);
        }
        // 半透明遮罩（录屏保持较透便于看清桌面目标）
        let dim_a = if is_rec { 0.25 } else { 0.45 };
        if let Ok(dim_br) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.04, 0.05, 0.08, dim_a)), None) }
        {
            if let Some(s) = sel {
                let lx = (s.left - bounds.left) as f32;
                let ty = (s.top - bounds.top) as f32;
                let rx = (s.right - bounds.left) as f32;
                let by = (s.bottom - bounds.top) as f32;
                unsafe {
                    rt.FillRectangle(&rect_f(0.0, 0.0, w, ty.max(0.0)), &dim_br);
                    rt.FillRectangle(&rect_f(0.0, by.min(h), w, h), &dim_br);
                    rt.FillRectangle(&rect_f(0.0, ty, lx.max(0.0), by), &dim_br);
                    rt.FillRectangle(&rect_f(rx.min(w), ty, w, by), &dim_br);
                }
            } else {
                unsafe {
                    rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &dim_br);
                }
            }
        }
    }

    // 悬停吸附框（UIA / 窗口边缘高亮）
    if sel.is_none()
        && let Some(sr) = snap_rect
    {
        let r = rect_f(
            (sr.left - bounds.left) as f32,
            (sr.top - bounds.top) as f32,
            (sr.right - bounds.left) as f32,
            (sr.bottom - bounds.top) as f32,
        );
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
            unsafe {
                rt.DrawRectangle(&r, &br, 2.5, None);
            }
        }
    }

    // 已选中区域边框 + 8 向调节手柄 + 标注预览 + FloatingGlassBar
    if let Some(s) = sel {
        let lx = (s.left - bounds.left) as f32;
        let ty = (s.top - bounds.top) as f32;
        let rx = (s.right - bounds.left) as f32;
        let by = (s.bottom - bounds.top) as f32;
        if modeless && let Some(img) = frozen {
            draw_image_buf_d2d(rt, img, RectF::new(lx, ty, rx, by), 1.0);
        }
        let stroke_col = if is_rec {
            ColorF::rgba(0.94, 0.27, 0.27, 1.0)
        } else {
            palette.accent
        };
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(stroke_col), None) } {
            unsafe {
                rt.DrawRectangle(&rect_f(lx, ty, rx, by), &br, 2.0, None);
            }
            // 8 个控制手柄
            let mx = (lx + rx) * 0.5;
            let my = (ty + by) * 0.5;
            for (hx, hy) in [
                (lx, ty),
                (mx, ty),
                (rx, ty),
                (rx, my),
                (rx, by),
                (mx, by),
                (lx, by),
                (lx, my),
            ] {
                unsafe {
                    rt.FillRectangle(&rect_f(hx - 4.0, hy - 4.0, hx + 4.0, hy + 4.0), &br);
                }
            }
        }

        // 绘制已提交矢量标注预览
        for elem in annotations {
            let col = elem.color.to_color_f();
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
                let x0 = (elem.start_pt.x - bounds.left) as f32;
                let y0 = (elem.start_pt.y - bounds.top) as f32;
                let x1 = (elem.end_pt.x - bounds.left) as f32;
                let y1 = (elem.end_pt.y - bounds.top) as f32;
                let rc = rect_f(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
                unsafe {
                    rt.DrawRectangle(&rc, &br, elem.thickness.max(2.0), None);
                }
            }
        }

        // 绘制 FloatingGlassBar 工具栏
        if toolbar_rect.width() > 20.0 {
            let local_tb = RectF::new(
                toolbar_rect.left - bounds.left as f32,
                toolbar_rect.top - bounds.top as f32,
                toolbar_rect.right - bounds.left as f32,
                toolbar_rect.bottom - bounds.top as f32,
            );
            let tb_w = local_tb.width();
            let tb_h = local_tb.height();
            if let Ok(bg) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
                && let Ok(bd) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
            {
                let _ = fstyle;
                let rr = rounded_rect(rect_f_to_d2d(local_tb), 10.0);
                unsafe {
                    rt.FillRoundedRectangle(&rr, &bg);
                    rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
                }
            }
            let items = [
                ("Rect", Some(MarkupTool::Rectangle)),
                ("Arrow", Some(MarkupTool::Arrow)),
                ("Pen", Some(MarkupTool::Pen)),
                ("Num", Some(MarkupTool::Number)),
                ("Mosaic", Some(MarkupTool::Mosaic)),
                ("Scroll", None),
                ("Pin", None),
                ("OK", None),
            ];
            let bw = tb_w / items.len() as f32;
            for (i, (lbl, tool)) in items.iter().enumerate() {
                let bx = local_tb.left + (i as f32) * bw;
                let tc = if tool.is_some() && *tool == active_tool {
                    palette.accent
                } else {
                    palette.primary_text
                };
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    lbl,
                    RectF::new(bx, local_tb.top, bx + bw, local_tb.top + tb_h),
                    tc,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
            }
        }
    }

    // 实时放大镜 HUD（未选定/选区拖拽时显示光标坐标与颜色提示）
    if !modeless && !is_rec {
        let hud_x = ((cursor_pos.0 - bounds.left + 18) as f32).min(w - 150.0).max(8.0);
        let hud_y = ((cursor_pos.1 - bounds.top + 18) as f32).min(h - 46.0).max(8.0);
        let hud_rc = RectF::new(hud_x, hud_y, hud_x + 140.0, hud_y + 34.0);
        if let Ok(bg) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) }
        {
            let rr = rounded_rect(rect_f_to_d2d(hud_rc), 8.0);
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg);
            }
        }
        let info = format!("({}, {})", cursor_pos.0, cursor_pos.1);
        draw_themed_text_d2d(
            gfx,
            rt,
            &info,
            hud_rc,
            palette.primary_text,
            12.0,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

fn extract_selected_capture_image() -> Option<(RectI, ImageBuf)> {
    CaptureOverlayMultiMonitor::global().lock().ok().and_then(|g| {
        let sel = current_selection_rect(&g)?;
        let rel = RectI::new(
            sel.left - g.virtual_bounds.left,
            sel.top - g.virtual_bounds.top,
            sel.right - g.virtual_bounds.left,
            sel.bottom - g.virtual_bounds.top,
        );
        let mut cropped = g
            .frozen_canvas
            .as_ref()
            .and_then(|fc| crop_image_buf(fc, rel))
            .or_else(|| {
                ImageBuf::new_zeroed(
                    sel.width().max(32) as u32,
                    sel.height().max(32) as u32,
                    t3k_graphics::PixelFormat::Bgra8Straight,
                )
            })?;
        if !g.annotations.is_empty() {
            let mut shifted = g.annotations.clone();
            for el in &mut shifted {
                el.start_pt.x -= sel.left;
                el.start_pt.y -= sel.top;
                el.end_pt.x -= sel.left;
                el.end_pt.y -= sel.top;
            }
            if let Some(comp) = t3k_capture_markup::MarkupRasterizer::composite(&cropped, &shifted) {
                cropped = comp;
            }
        }
        Some((sel, cropped))
    })
}

fn handle_toolbar_invoke(id: usize) {
    let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
    let is_rec = RECORDING_MODE_FLAG.load(Ordering::Acquire);

    match id {
        1..=10 => {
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
                _ => MarkupTool::Spotlight,
            };
            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                guard.active_tool = Some(tool);
                guard.scene.lifecycle = OverlayLifecycleState::Selected;
            }
            render_capture_overlay_frame();
        }
        11 => {
            // 截屏完成（写入 PNG 文件 + 写入剪贴板 CF_DIB）；录屏/非模态态等价确认 12
            if is_rec || modeless_pin != 0 {
                handle_toolbar_invoke(12);
                return;
            }
            let payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = payload {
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
            // 主确认按钮：录屏确认 / 非模态二次标注确认 / 截屏贴图
            if is_rec {
                let sel_rect = {
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .and_then(|g| current_selection_rect(&g))
                        .unwrap_or_else(|| RectI::new(200, 160, 1000, 720))
                };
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
                t3k_logging::t3k_info!(
                    "屏幕录制已准备: session={}, countdown={}s, area={}x{}",
                    session_id,
                    countdown,
                    sel_rect.width(),
                    sel_rect.height()
                );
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
                    let _ = OverlayIpcClient::global().delegate_to_worker(
                        "record-encode",
                        "start",
                        json!({
                            "sessionId": session_id,
                            "rect": {
                                "x": sel_rect.left,
                                "y": sel_rect.top,
                                "width": sel_rect.width(),
                                "height": sel_rect.height()
                            }
                        }),
                        |_| {},
                    );
                }
                t3k_logging::t3k_info!(
                    "RecordEncodeWorker: isolated encoder started: session={}",
                    session_id
                );
                return;
            }

            if modeless_pin != 0 {
                let updated_img = {
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .and_then(|g| {
                            let mut img = g.frozen_canvas.clone()?;
                            g.rasterize_annotations_into(&mut img);
                            Some(img)
                        })
                };
                close_capture_overlay_with_reason("commit");
                finish_modeless_pin_edit(modeless_pin, updated_img);
                return;
            }

            // 截图态：裁剪选区 + 合成标注 + 创建真实 Tools3000_PinWindow 并上账 P1 SHM
            let pin_payload = extract_selected_capture_image();
            close_capture_overlay_with_reason("commit");
            if let Some((sel, img)) = pin_payload {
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
            // 直入长截图
            let sel_rect = {
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .and_then(|g| current_selection_rect(&g))
                    .unwrap_or_else(|| RectI::new(200, 140, 820, 740))
            };
            close_capture_overlay_with_reason("commit");
            let _ = start_scroll_capture_live(sel_rect, ScrollOverlayMode::Vertical1D);
        }
        21 => {
            // 切换水印开关并同步 P1
            let next_wm = {
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .map(|mut g| {
                        g.watermark_enabled = !g.watermark_enabled;
                        g.watermark_enabled
                    })
                    .unwrap_or(false)
            };
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "capture.toggleWatermark",
                    json!({ "enabled": next_wm }),
                );
            }
            render_capture_overlay_frame();
        }
        _ => {}
    }
}

unsafe extern "system" fn capture_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let modeless = MODELESS_PIN_ID.load(Ordering::Acquire) != 0;
            if modeless {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let inside = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|g| {
                        let sel_hit = current_selection_rect(&g)
                            .is_some_and(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
                        let tb_hit = g
                            .scene
                            .primary_toolbar_rect
                            .contains_point(PointF::new(x as f32, y as f32));
                        sel_hit || tb_hit
                    })
                    .unwrap_or(false);
                if !inside {
                    return LRESULT(HTTRANSPARENT as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ACCESSIBILITY_INVOKE_TOOLBAR => {
            handle_toolbar_invoke(wparam.0);
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
                close_capture_overlay_with_reason("esc");
                if modeless_pin != 0 {
                    finish_modeless_pin_edit(modeless_pin, None);
                }
                return LRESULT(0);
            }
            if vk == VK_RETURN.0 {
                handle_toolbar_invoke(11);
                return LRESULT(0);
            }
            if (0x31..=0x39).contains(&vk) {
                handle_toolbar_invoke((vk - 0x30) as usize);
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if wparam.0 == 0x1B {
                let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
                close_capture_overlay_with_reason("esc");
                if modeless_pin != 0 {
                    finish_modeless_pin_edit(modeless_pin, None);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = unsafe { GetCursorPos(&mut pt) };
            let mut hit_toolbar_btn: Option<usize> = None;
            let mut use_markup = false;
            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                let tb = guard.scene.primary_toolbar_rect;
                if tb.contains_point(PointF::new(pt.x as f32, pt.y as f32)) {
                    let idx = (((pt.x as f32 - tb.left) / tb.width().max(1.0)) * 8.0) as usize;
                    hit_toolbar_btn = Some(idx);
                } else if guard.active_tool.is_some()
                    && current_selection_rect(&guard)
                        .is_some_and(|r| pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom)
                {
                    use_markup = true;
                } else {
                    guard.scene.drag_start = (pt.x, pt.y);
                    guard.scene.drag_end = (pt.x, pt.y);
                    guard.selector.selection = None;
                    guard.scene.lifecycle = OverlayLifecycleState::Selecting;
                }
            }
            if let Some(btn) = hit_toolbar_btn {
                let mapped = match btn {
                    0 => 1,
                    1 => 3,
                    2 => 4,
                    3 => 6,
                    4 => 7,
                    5 => 13,
                    6 => 12,
                    _ => 11,
                };
                handle_toolbar_invoke(mapped);
                return LRESULT(0);
            }
            INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.drag_origin = (pt.x, pt.y);
                st.current_pt = (pt.x, pt.y);
                st.dragging_select = !use_markup;
                st.drawing_markup = use_markup;
                st.pen_points.clear();
                st.pen_points.push(PointI::new(pt.x, pt.y));
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let (dragging, drawing) = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.current_pt = (pt.x, pt.y);
                if st.drawing_markup {
                    st.pen_points.push(PointI::new(pt.x, pt.y));
                }
                (st.dragging_select, st.drawing_markup)
            });

            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                if dragging {
                    guard.scene.drag_end = (pt.x, pt.y);
                } else if !drawing && current_selection_rect(&guard).is_none() {
                    // 静态吸附：通过 WindowFromPoint 查询桌面底层窗体矩形
                    let hit = unsafe { WindowFromPoint(pt) };
                    if !hit.0.is_null() && hit != hwnd {
                        let root = unsafe { GetAncestor(hit, GA_ROOT) };
                        let tgt = if !root.0.is_null() && root != hwnd { root } else { hit };
                        let mut rc = RECT::default();
                        if unsafe { GetWindowRect(tgt, &mut rc) }.is_ok() {
                            guard.hovered_snap_rect =
                                Some(RectI::new(rc.left, rc.top, rc.right, rc.bottom));
                        }
                    }
                }
                let _ = guard.on_pointer_move(pt.x, pt.y, now_epoch_ms() as f64);
            }
            render_capture_overlay_frame();
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let (was_drag, was_draw, origin, pen_pts, num_idx) = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                let d = st.dragging_select;
                let m = st.drawing_markup;
                st.dragging_select = false;
                st.drawing_markup = false;
                let num = st.next_number.max(1);
                if m {
                    st.next_number = num + 1;
                }
                (d, m, st.drag_origin, st.pen_points.clone(), num)
            });

            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                if was_drag {
                    guard.scene.drag_end = (pt.x, pt.y);
                    let x0 = origin.0.min(pt.x);
                    let y0 = origin.1.min(pt.y);
                    let w = (origin.0 - pt.x).abs();
                    let h = (origin.1 - pt.y).abs();
                    if w >= 8 && h >= 8 {
                        let _ = guard
                            .selector
                            .set_selection_clamped(ScreenRect::new(x0, y0, w, h), 4);
                        guard.scene.lifecycle = OverlayLifecycleState::Selected;
                        guard.scene.primary_toolbar_rect = compute_toolbar_rect(
                            RectI::new(x0, y0, x0 + w, y0 + h),
                            guard.virtual_bounds,
                        );
                    } else if let Some(sr) = guard.hovered_snap_rect {
                        let _ = guard.selector.set_selection_clamped(
                            ScreenRect::new(sr.left, sr.top, sr.width(), sr.height()),
                            4,
                        );
                        guard.scene.lifecycle = OverlayLifecycleState::Selected;
                        guard.scene.primary_toolbar_rect =
                            compute_toolbar_rect(sr, guard.virtual_bounds);
                    }
                } else if was_draw {
                    let elem = MarkupElement {
                        id: now_epoch_ms(),
                        tool: guard.active_tool.unwrap_or(MarkupTool::Rectangle),
                        color: MarkupColor::rgba(239, 68, 68, 255),
                        thickness: 3.0,
                        start_pt: PointI::new(origin.0, origin.1),
                        end_pt: PointI::new(pt.x, pt.y),
                        pen_points: pen_pts,
                        number_value: num_idx,
                        ..Default::default()
                    };
                    guard.annotations.push(elem);
                }
            }
            render_capture_overlay_frame();
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
            close_capture_overlay_with_reason("cancel");
            if modeless_pin != 0 {
                finish_modeless_pin_edit(modeless_pin, None);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
                if delta > 0 {
                    guard.snap_hierarchy_depth = guard.snap_hierarchy_depth.saturating_add(1).min(8);
                } else {
                    guard.snap_hierarchy_depth = guard.snap_hierarchy_depth.saturating_sub(1);
                }
                let _ = &guard.detector;
                let _ = &guard.drag_cache;
                let _ = &guard.toolbar;
                let _ = &guard.sync_theme();
                let _ = guard.handle_shortcut_vk(0x1B, false, false, false);
                let _ = guard.should_reclaim_focus(true, false);
                let _ = guard.is_live_passthrough();
                let popup = guard.active_popup.clone();
                guard.set_active_popup(popup);
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut POINT::default());
                }
            }
            render_capture_overlay_frame();
            LRESULT(0)
        }
        WM_CLOSE => {
            let modeless_pin = MODELESS_PIN_ID.load(Ordering::Acquire);
            close_capture_overlay_with_reason("cancel");
            if modeless_pin != 0 {
                finish_modeless_pin_edit(modeless_pin, None);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = unsafe { windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps) };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            }
            render_capture_overlay_frame();
            LRESULT(0)
        }
        WM_DESTROY => {
            CAPTURE_HWND.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn hint_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            HINT_HWND.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
